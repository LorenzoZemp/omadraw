use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::model::geometry::Aabb;
use crate::model::Page;
use crate::omarchy::{OmarchyTheme, ThemeSnapshot, Translator};
use crate::render::headless::render_canvas_png;
use crate::render::svg::export_svg;
use crate::storage::save_document;
use crate::ui::{render_window_png, OmadrawApp};

use super::lint::lint_page;
use super::ops::{self, apply_batch};
use super::SharedBoard;

static TOKEN_FALLBACK_SEQ: AtomicU64 = AtomicU64::new(1);

/// Metadata describing a live running `omadraw` instance registered on disk.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InstanceInfo {
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub doc_id: String,
    pub name: String,
    pub file_path: Option<String>,
    pub started_at: u64,
    pub focused_at: u64,
}

/// Returns the default directory where running `omadraw` instances register `<pid>.json`.
pub fn instances_dir() -> PathBuf {
    let config_base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
                .join(".config")
        });
    config_base.join("omadraw").join("instances")
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn generate_token() -> String {
    let mut buf = [0u8; 32];
    if let Ok(mut f) = fs::File::open("/dev/urandom") {
        if f.read_exact(&mut buf).is_ok() {
            return hex_encode(&buf);
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let seq = TOKEN_FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(nanos.to_le_bytes());
    hasher.update(pid.to_le_bytes());
    hasher.update(seq.to_le_bytes());
    let digest: [u8; 32] = hasher.finalize().into();
    hex_encode(&digest)
}

fn write_instance_file(path: &Path, info: &InstanceInfo) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            format!(
                "Failed to create instances directory {}: {e}",
                parent.display()
            )
        })?;
    }
    let json = serde_json::to_vec_pretty(info)
        .map_err(|e| format!("Failed to serialize instance info: {e}"))?;

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("instance.json");
    let seq = TOKEN_FALLBACK_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }

    let mut file = opts
        .open(&tmp_path)
        .map_err(|e| format!("Failed to create {}: {e}", tmp_path.display()))?;
    if let Err(e) = file.write_all(&json).and_then(|_| file.flush()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Failed to write {}: {e}", tmp_path.display()));
    }
    drop(file);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600));
    }

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed to rename {} to {}: {e}",
            tmp_path.display(),
            path.display()
        ));
    }

    Ok(())
}

/// Handle owning a running local HTTP agent server and its `<pid>.json` registration file.
pub struct AgentServerHandle {
    info: Arc<Mutex<InstanceInfo>>,
    registry_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    server: Arc<Server>,
    thread: Option<JoinHandle<()>>,
}

impl AgentServerHandle {
    /// Starts the local loopback HTTP server on an ephemeral port (`127.0.0.1:0`),
    /// servicing requests directly against `board` without blocking on GUI repaints.
    pub fn start(
        dir: Option<PathBuf>,
        board: Arc<Mutex<SharedBoard>>,
        theme_snapshot: Arc<dyn Fn() -> ThemeSnapshot + Send + Sync>,
        on_wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, String> {
        let server = Server::http("127.0.0.1:0")
            .map_err(|e| format!("Failed to bind agent HTTP server: {e}"))?;
        let port = server
            .server_addr()
            .to_ip()
            .map(|a| a.port())
            .ok_or_else(|| "Agent HTTP server did not bind an IP port".to_string())?;

        let (doc_id, name, file_path) = {
            let guard = board.lock().expect("shared board lock poisoned");
            (
                guard.doc.id.clone(),
                guard.doc.name.clone(),
                guard
                    .file_path
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string()),
            )
        };

        let pid = std::process::id();
        let now = now_unix_secs();
        let info = InstanceInfo {
            pid,
            port,
            token: generate_token(),
            doc_id,
            name,
            file_path,
            started_at: now,
            focused_at: now,
        };

        let dir = dir.unwrap_or_else(instances_dir);
        let registry_path = dir.join(format!("{pid}.json"));
        write_instance_file(&registry_path, &info)?;

        let info_arc = Arc::new(Mutex::new(info));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let server_arc = Arc::new(server);

        let thread = {
            let server = Arc::clone(&server_arc);
            let info = Arc::clone(&info_arc);
            let registry_path_clone = registry_path.clone();
            let stop_flag = Arc::clone(&stop_flag);
            thread::Builder::new()
                .name("omadraw-agent-server".to_string())
                .spawn(move || {
                    run_server_loop(
                        server,
                        info,
                        registry_path_clone,
                        board,
                        theme_snapshot,
                        on_wake,
                        stop_flag,
                    );
                })
                .map_err(|e| {
                    let _ = fs::remove_file(&registry_path);
                    format!("Failed to spawn agent server thread: {e}")
                })?
        };

        Ok(Self {
            info: info_arc,
            registry_path,
            stop_flag,
            server: server_arc,
            thread: Some(thread),
        })
    }

    /// Returns a snapshot of this server's `InstanceInfo`.
    pub fn info(&self) -> InstanceInfo {
        self.info
            .lock()
            .expect("instance info lock poisoned")
            .clone()
    }

    /// Updates the registered document metadata (`doc_id`, `name`, `file_path`) on disk.
    pub fn update_doc_meta(&self, doc_id: String, name: String, file_path: Option<String>) {
        let snapshot = {
            let mut guard = self.info.lock().expect("instance info lock poisoned");
            guard.doc_id = doc_id;
            guard.name = name;
            guard.file_path = file_path;
            guard.focused_at = now_unix_secs();
            guard.clone()
        };
        let _ = write_instance_file(&self.registry_path, &snapshot);
    }

    /// Updates `focused_at` timestamp in memory and on disk.
    pub fn touch_focus(&self) {
        let snapshot = {
            let mut guard = self.info.lock().expect("instance info lock poisoned");
            guard.focused_at = now_unix_secs();
            guard.clone()
        };
        let _ = write_instance_file(&self.registry_path, &snapshot);
    }
}

impl Drop for AgentServerHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        self.server.unblock();

        let port = self.info().port;
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(50));

        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.registry_path);
    }
}

fn run_server_loop(
    server: Arc<Server>,
    info: Arc<Mutex<InstanceInfo>>,
    registry_path: PathBuf,
    board: Arc<Mutex<SharedBoard>>,
    theme_snapshot: Arc<dyn Fn() -> ThemeSnapshot + Send + Sync>,
    on_wake: Arc<dyn Fn() + Send + Sync>,
    stop_flag: Arc<AtomicBool>,
) {
    while !stop_flag.load(Ordering::Acquire) {
        match server.recv_timeout(Duration::from_millis(250)) {
            Ok(Some(req)) => {
                if stop_flag.load(Ordering::Acquire) {
                    let _ = req.respond(json_response(
                        503,
                        &json!({ "ok": false, "error": "Server shutting down" }),
                    ));
                    break;
                }
                handle_request(
                    req,
                    &info,
                    &registry_path,
                    &board,
                    &theme_snapshot,
                    &on_wake,
                );
            }
            Ok(None) => {}
            Err(_) => {
                if stop_flag.load(Ordering::Acquire) {
                    break;
                }
            }
        }
    }
}

fn json_response(status: u16, body: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    let header = Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
        .expect("valid content-type header");
    Response::from_data(bytes)
        .with_status_code(StatusCode(status))
        .with_header(header)
}

fn split_url(url: &str) -> (&str, Option<&str>) {
    match url.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (url, None),
    }
}

fn query_param(query: Option<&str>, key: &str) -> Option<String> {
    let q = query?;
    for pair in q.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key && !v.is_empty() {
            return Some(percent_decode(v));
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let mut bytes = Vec::with_capacity(s.len());
    let raw = s.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' && i + 2 < raw.len() {
            if let Ok(hex_str) = std::str::from_utf8(&raw[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex_str, 16) {
                    bytes.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if raw[i] == b'+' {
            bytes.push(b' ');
            i += 1;
            continue;
        }
        bytes.push(raw[i]);
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn check_bearer_auth(req: &Request, expected_token: &str) -> bool {
    let Some(header) = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Authorization"))
    else {
        return false;
    };
    let val = header.value.as_str().trim();
    let Some(token) = val
        .strip_prefix("Bearer ")
        .or_else(|| val.strip_prefix("bearer "))
    else {
        return false;
    };
    constant_time_eq(token.trim().as_bytes(), expected_token.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn read_body_string(req: &mut Request) -> Result<String, String> {
    let mut body = String::new();
    req.as_reader()
        .read_to_string(&mut body)
        .map_err(|e| format!("Failed to read request body: {e}"))?;
    Ok(body)
}

fn resolve_page<'a>(
    doc: &'a crate::model::Document,
    page_id: Option<&str>,
) -> Result<&'a Page, String> {
    match page_id {
        Some(pid) => doc
            .page(pid)
            .ok_or_else(|| format!("Page '{pid}' not found")),
        None => doc
            .active_page()
            .ok_or_else(|| "Document has no active page".to_string()),
    }
}

fn update_registry_from_board(
    info: &Arc<Mutex<InstanceInfo>>,
    registry_path: &Path,
    board: &SharedBoard,
) {
    let fp = board
        .file_path
        .as_ref()
        .map(|p| p.to_string_lossy().to_string());
    let snap = {
        let mut guard = info.lock().expect("instance info lock poisoned");
        if guard.doc_id == board.doc.id && guard.name == board.doc.name && guard.file_path == fp {
            return;
        }
        guard.doc_id = board.doc.id.clone();
        guard.name = board.doc.name.clone();
        guard.file_path = fp;
        guard.clone()
    };
    let _ = write_instance_file(registry_path, &snap);
}

fn res_to_http(res: Result<Value, String>) -> (u16, Value) {
    match res {
        Ok(val) => (200, val),
        Err(err) => (400, json!({ "ok": false, "error": err })),
    }
}

fn handle_request(
    mut req: Request,
    info: &Arc<Mutex<InstanceInfo>>,
    registry_path: &Path,
    board: &Arc<Mutex<SharedBoard>>,
    theme_snapshot: &Arc<dyn Fn() -> ThemeSnapshot + Send + Sync>,
    on_wake: &Arc<dyn Fn() + Send + Sync>,
) {
    let method = req.method().clone();
    let url = req.url().to_string();
    let (path, query) = split_url(&url);

    if method == Method::Get && path == "/health" {
        let pid = info.lock().expect("instance info lock poisoned").pid;
        let _ = req.respond(json_response(200, &json!({ "ok": true, "pid": pid })));
        return;
    }

    let expected_token = info
        .lock()
        .expect("instance info lock poisoned")
        .token
        .clone();
    if !check_bearer_auth(&req, &expected_token) {
        let _ = req.respond(json_response(
            401,
            &json!({ "ok": false, "error": "Unauthorized" }),
        ));
        return;
    }

    let page_id = query_param(query, "page");

    let (status, payload) = match (method, path) {
        (Method::Get, "/api/doc") => {
            let guard = board.lock().expect("shared board lock poisoned");
            (
                200,
                json!({
                    "id": guard.doc.id,
                    "name": guard.doc.name,
                    "active_page_id": guard.doc.active_page_id,
                    "file_path": guard.file_path.as_ref().map(|p| p.to_string_lossy().to_string()),
                    "dirty": guard.history.is_dirty(&guard.doc),
                    "pages_count": guard.doc.pages.len(),
                    "assets_count": guard.doc.assets.len(),
                    "comments_count": guard.doc.comments.len(),
                }),
            )
        }
        (Method::Get, "/api/shapes") => {
            let guard = board.lock().expect("shared board lock poisoned");
            res_to_http(
                resolve_page(&guard.doc, page_id.as_deref())
                    .map(|p| json!({ "page_id": p.id, "shapes": p.shapes })),
            )
        }
        (Method::Get, "/api/bindings") => {
            let guard = board.lock().expect("shared board lock poisoned");
            res_to_http(
                resolve_page(&guard.doc, page_id.as_deref())
                    .map(|p| json!({ "page_id": p.id, "bindings": p.bindings })),
            )
        }
        (Method::Get, "/api/pages") => {
            let guard = board.lock().expect("shared board lock poisoned");
            let pages: Vec<Value> = guard
                .doc
                .pages
                .iter()
                .map(|p| {
                    json!({
                        "id": p.id,
                        "name": p.name,
                        "shapes_count": p.shapes.len(),
                        "bindings_count": p.bindings.len(),
                        "active": p.id == guard.doc.active_page_id,
                    })
                })
                .collect();
            (
                200,
                json!({
                    "active_page_id": guard.doc.active_page_id,
                    "pages": pages,
                }),
            )
        }
        (Method::Get, "/api/comments") => {
            let guard = board.lock().expect("shared board lock poisoned");
            let target_pid = page_id.unwrap_or_else(|| guard.doc.active_page_id.clone());
            let comments: Vec<_> = guard
                .doc
                .comments
                .iter()
                .filter(|c| c.page_id == target_pid)
                .cloned()
                .collect();
            (
                200,
                json!({
                    "page_id": target_pid,
                    "comments": comments,
                }),
            )
        }
        (Method::Get, "/api/lint") => {
            let guard = board.lock().expect("shared board lock poisoned");
            res_to_http(resolve_page(&guard.doc, page_id.as_deref()).map(|p| {
                let issues = lint_page(p);
                json!({
                    "page_id": p.id,
                    "count": issues.len(),
                    "issues": issues,
                })
            }))
        }
        (Method::Post, "/api/ops") => match read_body_string(&mut req) {
            Ok(body) => match parse_ops_payload(&body) {
                Ok(ops_list) => {
                    let res = apply_ops_on_board(board, info, registry_path, on_wake, ops_list);
                    res_to_http(res)
                }
                Err(e) => (400, json!({ "ok": false, "error": e })),
            },
            Err(e) => (400, json!({ "ok": false, "error": e })),
        },
        (Method::Post, "/api/mermaid") => match read_body_string(&mut req) {
            Ok(body) => match parse_mermaid_payload(&body) {
                Ok(op) => {
                    let res = apply_ops_on_board(board, info, registry_path, on_wake, vec![op]);
                    res_to_http(res)
                }
                Err(e) => (400, json!({ "ok": false, "error": e })),
            },
            Err(e) => (400, json!({ "ok": false, "error": e })),
        },
        (Method::Post, "/api/save") => match read_body_string(&mut req) {
            Ok(body) => match parse_save_payload(&body) {
                Ok(path_opt) => {
                    let res = {
                        let mut guard = board.lock().expect("shared board lock poisoned");
                        let target = path_opt.or_else(|| guard.file_path.clone());
                        match target {
                            Some(p) => match save_document(&p, &guard.doc) {
                                Ok(()) => {
                                    guard.file_path = Some(p.clone());
                                    let doc_snapshot = guard.doc.clone();
                                    guard.history.mark_saved(&doc_snapshot);
                                    guard.version = guard.version.wrapping_add(1);
                                    update_registry_from_board(info, registry_path, &guard);
                                    Ok(json!({
                                        "saved": true,
                                        "file_path": p.to_string_lossy().to_string(),
                                    }))
                                }
                                Err(e) => Err(e),
                            },
                            None => {
                                Err("Document has no file path; pass `path` to save".to_string())
                            }
                        }
                    };
                    if res.is_ok() {
                        (on_wake)();
                    }
                    res_to_http(res)
                }
                Err(e) => (400, json!({ "ok": false, "error": e })),
            },
            Err(e) => (400, json!({ "ok": false, "error": e })),
        },
        (Method::Post, "/api/screenshot") => match read_body_string(&mut req) {
            Ok(body) => match parse_screenshot_payload(&body) {
                Ok(p) => {
                    let (doc, ui_state, zoom_req) = {
                        let guard = board.lock().expect("shared board lock poisoned");
                        (
                            guard.doc.clone(),
                            guard.ui_state.clone(),
                            guard.zoom_to_fit_requested,
                        )
                    };
                    let snap = (theme_snapshot)();
                    let out_path = p.out.unwrap_or_else(|| {
                        std::env::temp_dir().join(format!("omadraw-shot-{}.png", now_unix_secs()))
                    });
                    let img_res = if p.mode == "window" {
                        let theme = OmarchyTheme::new(None, None, None, None);
                        theme.set_snapshot_for_test(snap);
                        let translator = Translator::new(None, None);
                        let mut preview =
                            OmadrawApp::new(None, Some(theme), Some(translator), None);
                        preview.doc = doc;
                        preview.show_grid = ui_state.show_grid;
                        preview.show_minimap = ui_state.show_minimap;
                        preview.show_comments = ui_state.show_comments;
                        preview.show_shortcuts = ui_state.show_shortcuts;
                        preview.selected_ids = ui_state.selected_ids;
                        if zoom_req {
                            preview.last_canvas_rect = egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(p.width as f32, p.height as f32),
                            );
                            preview.zoom_to_fit();
                        }
                        Ok(render_window_png(&mut preview, p.width, p.height, &[]))
                    } else {
                        let aabb = p.bounds.map(|[x, y, w, h]| Aabb::from_xywh(x, y, w, h));
                        render_canvas_png(
                            &doc,
                            p.page_id.as_deref(),
                            &snap,
                            aabb,
                            p.width,
                            p.height,
                            32.0,
                        )
                    };
                    let res = img_res.and_then(|img| {
                        if let Some(parent) = out_path.parent() {
                            let _ = fs::create_dir_all(parent);
                        }
                        img.save(&out_path)
                            .map_err(|e| format!("Failed to save screenshot: {e}"))?;
                        Ok(json!({
                            "file_path": out_path.to_string_lossy().to_string(),
                            "width": p.width,
                            "height": p.height,
                            "mode": p.mode,
                        }))
                    });
                    res_to_http(res)
                }
                Err(e) => (400, json!({ "ok": false, "error": e })),
            },
            Err(e) => (400, json!({ "ok": false, "error": e })),
        },
        (Method::Post, "/api/export") => match read_body_string(&mut req) {
            Ok(body) => match parse_export_payload(&body) {
                Ok(p) => {
                    let doc = {
                        let guard = board.lock().expect("shared board lock poisoned");
                        guard.doc.clone()
                    };
                    let snap = (theme_snapshot)();
                    let res = match p.format.to_ascii_lowercase().as_str() {
                        "svg" => {
                            export_svg(&doc, p.page_id.as_deref(), &snap, None).and_then(|svg| {
                                fs::write(&p.out, svg)
                                    .map_err(|e| format!("Failed to write SVG: {e}"))
                            })
                        }
                        "png" => render_canvas_png(
                            &doc,
                            p.page_id.as_deref(),
                            &snap,
                            None,
                            1600,
                            1000,
                            32.0,
                        )
                        .and_then(|img| {
                            img.save(&p.out)
                                .map_err(|e| format!("Failed to write PNG: {e}"))
                        }),
                        other => Err(format!("Unsupported export format: {other}")),
                    }
                    .map(|()| {
                        json!({
                            "exported": true,
                            "format": p.format,
                            "out": p.out.to_string_lossy().to_string(),
                        })
                    });
                    res_to_http(res)
                }
                Err(e) => (400, json!({ "ok": false, "error": e })),
            },
            Err(e) => (400, json!({ "ok": false, "error": e })),
        },
        _ => (
            404,
            json!({ "ok": false, "error": format!("Unknown route: {path}") }),
        ),
    };

    let _ = req.respond(json_response(status, &payload));
}

fn apply_ops_on_board(
    board: &Arc<Mutex<SharedBoard>>,
    info: &Arc<Mutex<InstanceInfo>>,
    registry_path: &Path,
    on_wake: &Arc<dyn Fn() + Send + Sync>,
    ops_list: Vec<ops::AgentOp>,
) -> Result<Value, String> {
    let val = {
        let mut guard = board.lock().expect("shared board lock poisoned");
        let SharedBoard {
            ref mut doc,
            ref mut history,
            ..
        } = *guard;
        let batch = apply_batch(doc, history, ops_list)?;
        if batch.zoom_to_fit_requested {
            guard.zoom_to_fit_requested = true;
        }
        guard.version = guard.version.wrapping_add(1);
        update_registry_from_board(info, registry_path, &guard);
        serde_json::to_value(batch).unwrap_or_default()
    };
    (on_wake)();
    Ok(val)
}

fn parse_ops_payload(body: &str) -> Result<Vec<ops::AgentOp>, String> {
    let val: Value =
        serde_json::from_str(body).map_err(|e| format!("Invalid JSON in /api/ops: {e}"))?;
    if val.is_array() {
        serde_json::from_value::<Vec<ops::AgentOp>>(val)
            .map_err(|e| format!("Invalid AgentOp array: {e}"))
    } else if let Some(arr) = val.get("ops").filter(|v| v.is_array()) {
        serde_json::from_value::<Vec<ops::AgentOp>>(arr.clone())
            .map_err(|e| format!("Invalid ops array: {e}"))
    } else {
        let single: ops::AgentOp =
            serde_json::from_value(val).map_err(|e| format!("Invalid AgentOp: {e}"))?;
        Ok(vec![single])
    }
}

#[derive(Deserialize)]
struct MermaidPayload {
    source: String,
    #[serde(default)]
    position: Option<[f32; 2]>,
    #[serde(default)]
    page_id: Option<String>,
}

fn parse_mermaid_payload(body: &str) -> Result<ops::AgentOp, String> {
    let p: MermaidPayload =
        serde_json::from_str(body).map_err(|e| format!("Invalid JSON in /api/mermaid: {e}"))?;
    Ok(ops::AgentOp::Mermaid {
        page_id: p.page_id,
        source: p.source,
        position: p.position,
    })
}

#[derive(Deserialize, Default)]
struct SavePayload {
    #[serde(default)]
    path: Option<PathBuf>,
}

fn parse_save_payload(body: &str) -> Result<Option<PathBuf>, String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let p: SavePayload =
        serde_json::from_str(trimmed).map_err(|e| format!("Invalid JSON in /api/save: {e}"))?;
    Ok(p.path)
}

#[derive(Deserialize)]
struct ScreenshotPayload {
    #[serde(default = "default_shot_mode")]
    mode: String,
    #[serde(default)]
    page_id: Option<String>,
    #[serde(default)]
    bounds: Option<[f32; 4]>,
    #[serde(default = "default_shot_width")]
    width: u32,
    #[serde(default = "default_shot_height")]
    height: u32,
    #[serde(default)]
    out: Option<PathBuf>,
}

fn default_shot_mode() -> String {
    "canvas".to_string()
}

fn default_shot_width() -> u32 {
    1280
}

fn default_shot_height() -> u32 {
    800
}

fn parse_screenshot_payload(body: &str) -> Result<ScreenshotPayload, String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(ScreenshotPayload {
            mode: default_shot_mode(),
            page_id: None,
            bounds: None,
            width: default_shot_width(),
            height: default_shot_height(),
            out: None,
        });
    }
    serde_json::from_str(trimmed).map_err(|e| format!("Invalid JSON in /api/screenshot: {e}"))
}

#[derive(Deserialize)]
struct ExportPayload {
    format: String,
    out: PathBuf,
    #[serde(default)]
    page_id: Option<String>,
}

fn parse_export_payload(body: &str) -> Result<ExportPayload, String> {
    serde_json::from_str(body).map_err(|e| format!("Invalid JSON in /api/export: {e}"))
}

fn is_pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        true
    }
}

/// Discovers live `omadraw` instances registered in `dir` (or `instances_dir()`),
/// pruning stale registry files and returning live instances sorted by `focused_at` descending.
pub fn discover_instances(dir: Option<&Path>) -> Vec<InstanceInfo> {
    let dir = dir.map(PathBuf::from).unwrap_or_else(instances_dir);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };

    let mut live = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Ok(content) = fs::read_to_string(&path) else {
            let _ = fs::remove_file(&path);
            continue;
        };
        let Ok(info) = serde_json::from_str::<InstanceInfo>(&content) else {
            let _ = fs::remove_file(&path);
            continue;
        };
        if !is_pid_alive(info.pid) {
            let _ = fs::remove_file(&path);
            continue;
        }
        let addr = SocketAddr::from(([127, 0, 0, 1], info.port));
        if TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_err() {
            let _ = fs::remove_file(&path);
            continue;
        }
        live.push(info);
    }

    live.sort_by(|a, b| {
        b.focused_at
            .cmp(&a.focused_at)
            .then_with(|| b.started_at.cmp(&a.started_at))
            .then_with(|| b.pid.cmp(&a.pid))
    });
    live
}

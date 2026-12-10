use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use omadraw::agent::cli::{try_run_cli, CliDispatch};
use omadraw::agent::server::AgentServerHandle;
use omadraw::agent::SharedBoard;
use omadraw::omarchy::{OmarchyTheme, SystemFont, Translator, WaylandGestureListener};
use omadraw::ui::{render_window_png, OmadrawApp};
#[cfg(target_os = "linux")]
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

fn install_crash_logger() {
    std::panic::set_hook(Box::new(|info| {
        #[cfg(debug_assertions)]
        let msg = {
            let bt = std::backtrace::Backtrace::force_capture();
            format!("omadraw panic: {info}\n{bt}\n")
        };
        #[cfg(not(debug_assertions))]
        let msg = format!("omadraw panic: {info}\n");
        eprintln!("{msg}");
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            let log_dir = home.join(".local/state/omadraw");
            if std::fs::create_dir_all(&log_dir).is_ok() {
                if let Ok(mut f) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(log_dir.join("crash.log"))
                {
                    let _ = f.write_all(msg.as_bytes());
                }
            }
        }
    }));
}

fn parse_look_size(raw: &str) -> (u32, u32) {
    if let Some((w, h)) = raw.trim().split_once('x') {
        if let (Ok(wi), Ok(hi)) = (w.parse::<u32>(), h.parse::<u32>()) {
            if wi >= 100 && hi >= 100 {
                return (wi, hi);
            }
        }
    }
    (1280, 800)
}

fn main() {
    install_crash_logger();
    let args: Vec<String> = std::env::args().skip(1).collect();

    // `omarchy agent look app` invokes the binary with OMARCHY_LOOK_SCREENSHOT set
    // to capture the full window offscreen without opening a Wayland display.
    if let Ok(shot_path) = std::env::var("OMARCHY_LOOK_SCREENSHOT") {
        if !shot_path.is_empty() {
            let initial_file = args.iter().find(|a| !a.starts_with('-')).map(PathBuf::from);
            let (w, h) = std::env::var("OMARCHY_LOOK_SIZE")
                .map(|s| parse_look_size(&s))
                .unwrap_or((1280, 800));
            let keys: Vec<String> = std::env::var("OMARCHY_LOOK_KEYS")
                .unwrap_or_default()
                .split_whitespace()
                .map(str::to_string)
                .collect();

            let mut app = OmadrawApp::new(initial_file, None, None, None);
            let img = render_window_png(&mut app, w, h, &keys);
            if let Err(e) = img.save(&shot_path) {
                eprintln!("Failed to save look screenshot to {shot_path}: {e}");
                std::process::exit(1);
            }
            return;
        }
    }

    let initial_file = match try_run_cli(&args) {
        CliDispatch::Exit(code) => std::process::exit(code),
        CliDispatch::RunGui(file) => file,
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id("omadraw")
        .with_title("omadraw")
        .with_inner_size([1280.0, 800.0]);
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(icon);
    }

    // Disable EGL vsync so Wayland workspace switches (when the compositor suspends
    // `wl_surface::frame` callbacks) never block `eglSwapBuffers` on the GUI thread.
    let options = eframe::NativeOptions {
        vsync: false,
        viewport,
        ..Default::default()
    };

    if let Err(e) = eframe::run_native(
        "omadraw",
        options,
        Box::new(move |cc| {
            let ctx1 = cc.egui_ctx.clone();
            let theme = Arc::new(OmarchyTheme::new(
                None,
                None,
                None,
                Some(Arc::new(move || ctx1.request_repaint())),
            ));
            let ctx2 = cc.egui_ctx.clone();
            let translator = Translator::new(None, Some(Arc::new(move || ctx2.request_repaint())));
            let ctx_font = cc.egui_ctx.clone();
            let system_font = SystemFont::new(
                None,
                None,
                Some(Arc::new(move || ctx_font.request_repaint())),
            );

            let mut app = OmadrawApp::new(
                initial_file,
                Some(OmarchyTheme::new(
                    None,
                    None,
                    None,
                    Some({
                        let c = cc.egui_ctx.clone();
                        Arc::new(move || c.request_repaint())
                    }),
                )),
                Some(translator),
                None,
            )
            .with_system_font(system_font);
            #[cfg(target_os = "linux")]
            if let (Ok(dh), Ok(wh)) = (cc.display_handle(), cc.window_handle()) {
                let ctx_g = cc.egui_ctx.clone();
                app = app.with_wayland_gestures(WaylandGestureListener::start_from_handles(
                    dh.as_raw(),
                    wh.as_raw(),
                    Arc::new(move || ctx_g.request_repaint()),
                ));
            }
            app.apply_system_font(&cc.egui_ctx);

            let board = Arc::new(Mutex::new(SharedBoard::new(
                app.doc.clone(),
                app.history.clone(),
                app.file_path.clone(),
            )));
            let ctx3 = cc.egui_ctx.clone();
            let theme_for_server = Arc::clone(&theme);
            if let Ok(handle) = AgentServerHandle::start(
                None,
                Arc::clone(&board),
                Arc::new(move || theme_for_server.snapshot()),
                Arc::new(move || ctx3.request_repaint()),
            ) {
                app.attach_shared_board(board, handle);
            }

            Ok(Box::new(app))
        }),
    ) {
        eprintln!("Failed to start omadraw: {e}");
        std::process::exit(1);
    }
}

fn load_window_icon() -> Option<Arc<egui::IconData>> {
    const ICON_BYTES: &[u8] = include_bytes!("../share/omadraw-64.png");
    let decoded = image::load_from_memory(ICON_BYTES).ok()?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(Arc::new(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    }))
}

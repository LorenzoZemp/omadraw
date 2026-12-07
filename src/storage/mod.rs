use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::ImageFormat;
use serde::Serialize;
use sha2::{Digest, Sha256};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::model::geometry::recompute_bound_arrows;
use crate::model::{Asset, CommentThread, Document, Page};

pub mod tldraw_import;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Lightweight asset manifest written into `document.json` inside `.omadraw` archives
/// so raw image bytes live solely in `assets/<id>.<ext>`.
#[derive(Serialize)]
struct AssetManifest<'a> {
    id: &'a str,
    mime: &'a str,
    width: u32,
    height: u32,
}

#[derive(Serialize)]
struct DocumentManifest<'a> {
    version: u32,
    id: &'a str,
    name: &'a str,
    pages: &'a [Page],
    active_page_id: &'a str,
    assets: BTreeMap<&'a str, AssetManifest<'a>>,
    comments: &'a [CommentThread],
}

/// Detects common raster image MIME types from magic bytes.
pub fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some("image/png");
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some("image/gif");
    }
    None
}

fn ext_for_mime(mime: &str) -> &'static str {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        _ => "bin",
    }
}

fn safe_asset_filename(id: &str) -> String {
    id.chars()
        .map(|c| match c {
            '/' | '\\' | '\0' => '_',
            _ => c,
        })
        .collect()
}

/// Validates and decodes an image buffer (PNG, JPEG, or WebP), computes its content-addressed
/// SHA-256 ID (`asset_<first16hex>`), inserts it into `doc.assets`, and returns `(id, width, height)`.
pub fn add_image_asset(doc: &mut Document, bytes: Vec<u8>) -> Result<(String, u32, u32), String> {
    let format = image::guess_format(&bytes)
        .map_err(|e| format!("Unsupported or unrecognized image format: {e}"))?;
    let mime = match format {
        ImageFormat::Png => "image/png",
        ImageFormat::Jpeg => "image/jpeg",
        ImageFormat::WebP => "image/webp",
        other => {
            return Err(format!(
                "Unsupported image format {:?}; only PNG, JPEG, and WebP are supported",
                other
            ));
        }
    };

    let decoded = image::load_from_memory_with_format(&bytes, format)
        .map_err(|e| format!("Failed to decode image data: {e}"))?;
    let width = decoded.width();
    let height = decoded.height();

    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    let id = format!("asset_{hex}");

    doc.assets.entry(id.clone()).or_insert_with(|| Asset {
        id: id.clone(),
        mime: mime.to_string(),
        width,
        height,
        bytes,
    });

    Ok((id, width, height))
}

fn create_sibling_temp_file(parent_dir: &Path, target: &Path) -> Result<(PathBuf, File), String> {
    let stem = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("omadraw");
    let pid = std::process::id();

    for _ in 0..64 {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_name = format!(".{stem}.tmp.{pid}.{seq}");
        let tmp_path = parent_dir.join(tmp_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
        {
            Ok(file) => return Ok((tmp_path, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "Failed to create temporary file {}: {e}",
                    tmp_path.display()
                ));
            }
        }
    }

    Err("Failed to allocate unique temporary file name for save".to_string())
}

/// Atomically saves `doc` as a compressed `.omadraw` ZIP archive at `path`.
///
/// Inside the archive:
/// - `document.json`: JSON of `Document` with `assets` stripped of raw `bytes`
/// - `assets/<asset_id>.<ext>`: raw image bytes for each asset
pub fn save_document(path: &Path, doc: &Document) -> Result<(), String> {
    let parent_dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(parent_dir).map_err(|e| {
        format!(
            "Failed to create parent directory {}: {e}",
            parent_dir.display()
        )
    })?;

    let existing_perms = match std::fs::metadata(path) {
        Ok(meta) => Some(meta.permissions()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Failed to inspect {}: {e}", path.display())),
    };

    let (tmp_path, file) = create_sibling_temp_file(parent_dir, path)?;

    let write_res = write_omadraw_zip(file, doc, existing_perms.as_ref(), &tmp_path);
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed to rename {} to {}: {err}",
            tmp_path.display(),
            path.display()
        ));
    }

    Ok(())
}

fn write_omadraw_zip(
    file: File,
    doc: &Document,
    existing_perms: Option<&std::fs::Permissions>,
    tmp_path: &Path,
) -> Result<(), String> {
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let manifest_assets: BTreeMap<&str, AssetManifest<'_>> = doc
        .assets
        .iter()
        .map(|(k, a)| {
            (
                k.as_str(),
                AssetManifest {
                    id: &a.id,
                    mime: &a.mime,
                    width: a.width,
                    height: a.height,
                },
            )
        })
        .collect();

    let manifest = DocumentManifest {
        version: doc.version,
        id: &doc.id,
        name: &doc.name,
        pages: &doc.pages,
        active_page_id: &doc.active_page_id,
        assets: manifest_assets,
        comments: &doc.comments,
    };

    let json_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| format!("Failed to serialize document JSON: {e}"))?;

    zip.start_file("document.json", options)
        .map_err(|e| format!("Failed to write document.json entry: {e}"))?;
    zip.write_all(&json_bytes)
        .map_err(|e| format!("Failed to write document.json bytes: {e}"))?;

    for asset in doc.assets.values() {
        if asset.bytes.is_empty() {
            continue;
        }
        let ext = ext_for_mime(&asset.mime);
        let entry_name = format!("assets/{}.{}", safe_asset_filename(&asset.id), ext);
        zip.start_file(&entry_name, options)
            .map_err(|e| format!("Failed to start asset entry {entry_name}: {e}"))?;
        zip.write_all(&asset.bytes)
            .map_err(|e| format!("Failed to write asset entry {entry_name}: {e}"))?;
    }

    let mut file = zip
        .finish()
        .map_err(|e| format!("Failed to finalize zip archive: {e}"))?;
    file.flush()
        .map_err(|e| format!("Failed to flush temporary archive: {e}"))?;
    file.sync_all()
        .map_err(|e| format!("Failed to sync temporary archive: {e}"))?;
    drop(file);

    if let Some(perms) = existing_perms {
        std::fs::set_permissions(tmp_path, perms.clone())
            .map_err(|e| format!("Failed to preserve file permissions: {e}"))?;
    }

    Ok(())
}

/// Loads an `.omadraw` archive, standalone JSON `Document`, `.tldr` JSON, or `.tldraw` ZIP archive.
///
/// Recomputes bound arrows on every page after loading.
pub fn load_document(path: &Path) -> Result<Document, String> {
    let bytes =
        std::fs::read(path).map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
    let doc_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Untitled");

    let mut doc = if bytes.starts_with(b"PK\x03\x04") {
        load_zip_document(&bytes, doc_name)?
    } else {
        let text = String::from_utf8(bytes)
            .map_err(|e| format!("File {} is not valid UTF-8 or ZIP: {e}", path.display()))?;
        load_json_document(&text, doc_name)?
    };

    for page in &mut doc.pages {
        recompute_bound_arrows(page);
    }

    Ok(doc)
}

fn load_zip_document(bytes: &[u8], doc_name: &str) -> Result<Document, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("Failed to open ZIP archive: {e}"))?;

    if let Some(doc_json) = read_zip_entry_string(&mut archive, "document.json")? {
        if let Ok(mut doc) = serde_json::from_str::<Document>(&doc_json) {
            hydrate_omadraw_zip_assets(&mut archive, &mut doc)?;
            return Ok(doc);
        }
    }

    drop(archive);
    tldraw_import::import_tldraw_zip(bytes, doc_name)
}

fn read_zip_entry_string(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> Result<Option<String>, String> {
    let mut entry = match archive.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(format!("Failed to open {name} in ZIP: {e}")),
    };
    let mut content = String::new();
    entry
        .read_to_string(&mut content)
        .map_err(|e| format!("Failed to read {name} in ZIP: {e}"))?;
    Ok(Some(content))
}

fn hydrate_omadraw_zip_assets(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    doc: &mut Document,
) -> Result<(), String> {
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Failed to read ZIP entry #{i}: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        let Some(rest) = name.strip_prefix("assets/") else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let asset_id = rest.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(rest);

        let mut asset_bytes = Vec::new();
        entry
            .read_to_end(&mut asset_bytes)
            .map_err(|e| format!("Failed to read asset {name} from ZIP: {e}"))?;

        if let Some(existing) = doc.assets.get_mut(asset_id) {
            existing.bytes = asset_bytes;
        } else if !asset_bytes.is_empty() {
            let mime = detect_image_mime(&asset_bytes)
                .unwrap_or("application/octet-stream")
                .to_string();
            let (width, height) = image::load_from_memory(&asset_bytes)
                .map(|img| (img.width(), img.height()))
                .unwrap_or((0, 0));
            doc.assets.insert(
                asset_id.to_string(),
                Asset {
                    id: asset_id.to_string(),
                    mime,
                    width,
                    height,
                    bytes: asset_bytes,
                },
            );
        }
    }
    Ok(())
}

fn load_json_document(text: &str, doc_name: &str) -> Result<Document, String> {
    match serde_json::from_str::<Document>(text) {
        Ok(doc) => Ok(doc),
        Err(doc_err) => {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(text) {
                let looks_like_tldr = val.get("records").is_some()
                    || val.get("store").is_some()
                    || val.get("tldrawFileFormatVersion").is_some()
                    || val.is_array();
                if looks_like_tldr {
                    return tldraw_import::import_tldr_json(text, doc_name);
                }
            }
            Err(format!("Failed to parse document JSON: {doc_err}"))
        }
    }
}

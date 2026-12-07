use image::ImageFormat;
use std::fmt;
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Abstraction over native file dialogs for headless testability.
pub trait FilePicker: Send + Sync {
    fn open_document(&self) -> Option<PathBuf>;
    fn save_document(&self, default_name: &str) -> Option<PathBuf>;
    fn open_image(&self) -> Option<PathBuf>;
    fn save_export(&self, default_name: &str, ext: &str) -> Option<PathBuf>;
}

/// XDG Desktop Portal file picker backed by `rfd::FileDialog`.
#[derive(Debug, Default, Clone, Copy)]
pub struct PortalFilePicker;

impl FilePicker for PortalFilePicker {
    fn open_document(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .add_filter("Omadraw", &["omadraw"])
            .add_filter("JSON", &["json"])
            .pick_file()
    }

    fn save_document(&self, default_name: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_file_name(default_name)
            .add_filter("Omadraw", &["omadraw"])
            .save_file()
    }

    fn open_image(&self) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
            .pick_file()
    }

    fn save_export(&self, default_name: &str, ext: &str) -> Option<PathBuf> {
        let label = ext.to_ascii_uppercase();
        rfd::FileDialog::new()
            .set_file_name(default_name)
            .add_filter(label, &[ext])
            .save_file()
    }
}

/// Errors produced by Wayland clipboard operations (`wl-copy` / `wl-paste`).
#[derive(Debug)]
pub enum ClipboardError {
    Io(std::io::Error),
    CommandFailed {
        command: &'static str,
        status: Option<i32>,
        stderr: String,
    },
    Empty,
    InvalidUtf8(std::string::FromUtf8Error),
    ImageError(String),
}

impl fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClipboardError::Io(e) => write!(f, "clipboard I/O error: {e}"),
            ClipboardError::CommandFailed {
                command,
                status,
                stderr,
            } => write!(
                f,
                "{command} failed (status {:?}): {}",
                status,
                stderr.trim()
            ),
            ClipboardError::Empty => write!(f, "clipboard has no matching content"),
            ClipboardError::InvalidUtf8(e) => write!(f, "clipboard text is not valid UTF-8: {e}"),
            ClipboardError::ImageError(e) => write!(f, "clipboard image error: {e}"),
        }
    }
}

impl std::error::Error for ClipboardError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ClipboardError::Io(e) => Some(e),
            ClipboardError::InvalidUtf8(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ClipboardError {
    fn from(e: std::io::Error) -> Self {
        ClipboardError::Io(e)
    }
}

impl From<std::string::FromUtf8Error> for ClipboardError {
    fn from(e: std::string::FromUtf8Error) -> Self {
        ClipboardError::InvalidUtf8(e)
    }
}

fn is_empty_clipboard_stderr(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    lower.contains("nothing is copied")
        || lower.contains("no selection")
        || lower.contains("no suitable type")
}

/// Reads plain UTF-8 text from the Wayland clipboard via `wl-paste`.
pub fn read_clipboard_text() -> Result<String, ClipboardError> {
    let output = Command::new("wl-paste").arg("--no-newline").output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if is_empty_clipboard_stderr(&stderr) {
            return Err(ClipboardError::Empty);
        }
        return Err(ClipboardError::CommandFailed {
            command: "wl-paste",
            status: output.status.code(),
            stderr,
        });
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// Writes UTF-8 text to the Wayland clipboard via `wl-copy`.
pub fn write_clipboard_text(text: &str) -> Result<(), ClipboardError> {
    write_via_wl_copy(&["--type", "text/plain;charset=utf-8"], text.as_bytes())
}

/// Reads an image from the Wayland clipboard via `wl-paste`, returning PNG-encoded bytes.
pub fn read_clipboard_image() -> Result<Vec<u8>, ClipboardError> {
    let list = Command::new("wl-paste").arg("--list-types").output()?;
    if !list.status.success() {
        let stderr = String::from_utf8_lossy(&list.stderr).into_owned();
        if is_empty_clipboard_stderr(&stderr) {
            return Err(ClipboardError::Empty);
        }
        return Err(ClipboardError::CommandFailed {
            command: "wl-paste",
            status: list.status.code(),
            stderr,
        });
    }

    let types_raw = String::from_utf8_lossy(&list.stdout);
    let offered: Vec<&str> = types_raw
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    let preferred = ["image/png", "image/webp", "image/jpeg", "image/jpg"];
    let mime = preferred
        .iter()
        .copied()
        .find(|p| offered.contains(p))
        .or_else(|| offered.iter().copied().find(|t| t.starts_with("image/")))
        .ok_or(ClipboardError::Empty)?;

    let output = Command::new("wl-paste").args(["--type", mime]).output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if is_empty_clipboard_stderr(&stderr) {
            return Err(ClipboardError::Empty);
        }
        return Err(ClipboardError::CommandFailed {
            command: "wl-paste",
            status: output.status.code(),
            stderr,
        });
    }

    if output.stdout.is_empty() {
        return Err(ClipboardError::Empty);
    }

    if mime == "image/png" {
        return Ok(output.stdout);
    }

    let img = image::load_from_memory(&output.stdout)
        .map_err(|e| ClipboardError::ImageError(e.to_string()))?;
    let mut png = Cursor::new(Vec::new());
    img.write_to(&mut png, ImageFormat::Png)
        .map_err(|e| ClipboardError::ImageError(e.to_string()))?;
    Ok(png.into_inner())
}

/// Writes PNG image bytes to the Wayland clipboard via `wl-copy`.
pub fn write_clipboard_image(png_bytes: &[u8]) -> Result<(), ClipboardError> {
    if png_bytes.is_empty() {
        return Err(ClipboardError::Empty);
    }
    write_via_wl_copy(&["--type", "image/png"], png_bytes)
}

fn write_via_wl_copy(args: &[&str], payload: &[u8]) -> Result<(), ClipboardError> {
    let mut child = Command::new("wl-copy")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(payload)?;
    }

    let status = child.wait()?;
    if !status.success() {
        return Err(ClipboardError::CommandFailed {
            command: "wl-copy",
            status: status.code(),
            stderr: String::new(),
        });
    }
    Ok(())
}

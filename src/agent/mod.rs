use std::collections::HashSet;
use std::path::PathBuf;

use crate::model::{Document, History};

pub mod cli;
pub mod lint;
pub mod mermaid;
pub mod ops;
pub mod server;

/// Lightweight snapshot of GUI display toggles mirrored for offscreen window screenshots.
#[derive(Debug, Clone)]
pub struct SharedUiSnapshot {
    pub show_grid: bool,
    pub show_minimap: bool,
    pub show_comments: bool,
    pub show_shortcuts: bool,
    pub selected_ids: HashSet<String>,
}

impl Default for SharedUiSnapshot {
    fn default() -> Self {
        Self {
            show_grid: true,
            show_minimap: false,
            show_comments: false,
            show_shortcuts: false,
            selected_ids: HashSet::new(),
        }
    }
}

/// Thread-safe board state shared between the interactive GUI and the local HTTP agent server
/// so agent commands execute immediately even while the window is on another workspace.
#[derive(Debug, Clone)]
pub struct SharedBoard {
    pub doc: Document,
    pub history: History,
    pub file_path: Option<PathBuf>,
    pub version: u64,
    pub zoom_to_fit_requested: bool,
    pub ui_state: SharedUiSnapshot,
}

impl SharedBoard {
    pub fn new(doc: Document, history: History, file_path: Option<PathBuf>) -> Self {
        Self {
            doc,
            history,
            file_path,
            version: 1,
            zoom_to_fit_requested: false,
            ui_state: SharedUiSnapshot::default(),
        }
    }
}

const BUNDLED_SKILL_MD: &str = include_str!("../skill/SKILL.md");
const BUNDLED_REFERENCE_MD: &str = include_str!("../skill/REFERENCE.md");

/// Installs the bundled `omadraw` agent skill (`SKILL.md` + `REFERENCE.md`) into
/// `~/.agents/skills/omadraw/` and links it into `~/.gemini/config/skills/omadraw`
/// and `~/.claude/skills/omadraw` when those parent directories exist.
pub fn install_bundled_skill() -> Result<Vec<PathBuf>, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME environment variable is not set".to_string())?;
    let skill_dir = home.join(".agents").join("skills").join("omadraw");
    std::fs::create_dir_all(&skill_dir).map_err(|e| {
        format!(
            "Failed to create skill directory {}: {e}",
            skill_dir.display()
        )
    })?;

    let mut installed = Vec::new();
    for (filename, content) in [
        ("SKILL.md", BUNDLED_SKILL_MD),
        ("REFERENCE.md", BUNDLED_REFERENCE_MD),
    ] {
        let dest = skill_dir.join(filename);
        std::fs::write(&dest, content)
            .map_err(|e| format!("Failed to write skill file {}: {e}", dest.display()))?;
        installed.push(dest);
    }

    #[cfg(unix)]
    {
        for link_parent in [
            home.join(".gemini").join("config").join("skills"),
            home.join(".claude").join("skills"),
        ] {
            if link_parent.is_dir() {
                let link_path = link_parent.join("omadraw");
                if std::fs::symlink_metadata(&link_path).is_ok() {
                    let _ = std::fs::remove_dir_all(&link_path)
                        .or_else(|_| std::fs::remove_file(&link_path));
                }
                if std::os::unix::fs::symlink(&skill_dir, &link_path).is_ok() {
                    installed.push(link_path);
                }
            }
        }
    }

    Ok(installed)
}

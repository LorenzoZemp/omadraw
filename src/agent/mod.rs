use std::path::PathBuf;
use std::sync::mpsc::Sender;

use serde_json::Value;

pub mod cli;
pub mod lint;
pub mod mermaid;
pub mod ops;
pub mod server;

/// Commands sent from the local HTTP agent server to the live GUI or headless handler.
#[derive(Debug)]
pub enum ServerCommand {
    GetDoc {
        reply: Sender<Result<Value, String>>,
    },
    GetShapes {
        page_id: Option<String>,
        reply: Sender<Result<Value, String>>,
    },
    GetBindings {
        page_id: Option<String>,
        reply: Sender<Result<Value, String>>,
    },
    GetPages {
        reply: Sender<Result<Value, String>>,
    },
    GetComments {
        page_id: Option<String>,
        reply: Sender<Result<Value, String>>,
    },
    GetLint {
        page_id: Option<String>,
        reply: Sender<Result<Value, String>>,
    },
    ApplyOps {
        ops: Vec<ops::AgentOp>,
        reply: Sender<Result<Value, String>>,
    },
    Save {
        path: Option<PathBuf>,
        reply: Sender<Result<Value, String>>,
    },
    Screenshot {
        mode: String,
        page_id: Option<String>,
        bounds: Option<[f32; 4]>,
        width: u32,
        height: u32,
        out: Option<PathBuf>,
        reply: Sender<Result<Value, String>>,
    },
    Export {
        format: String,
        page_id: Option<String>,
        out: PathBuf,
        reply: Sender<Result<Value, String>>,
    },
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

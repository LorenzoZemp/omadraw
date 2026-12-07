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

const BUNDLED_SKILL_MD: &str = r#"---
name: omadraw
description: Create, inspect, edit, lint, and export .omadraw diagrams via the omadraw CLI and live HTTP API.
---

# omadraw

Use `omadraw` to inspect and manipulate `.omadraw` canvases either headlessly (`--file <path>`) or against a running GUI instance (`--doc <id|name>` or most recent window).

## Quick Commands

- `omadraw docs --json` — list running instances
- `omadraw new <name> [--dir <path>] [--headless]` — create a new `.omadraw` file
- `omadraw inspect` / `shapes` / `bindings` / `pages` / `comments` / `lint`
- `omadraw add <geo|text|note|frame|line|draw>` — add shapes
- `omadraw update <id>` / `delete <ids...>` / `connect <from> <to>`
- `omadraw arrange <align|distribute|stack|group|ungroup|reparent|z> ...`
- `omadraw batch` / `mermaid` / `screenshot` / `export` / `save`
"#;

/// Installs the bundled `omadraw` agent skill into `~/.agents/skills/omadraw/SKILL.md`.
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
    let skill_path = skill_dir.join("SKILL.md");
    std::fs::write(&skill_path, BUNDLED_SKILL_MD)
        .map_err(|e| format!("Failed to write skill file {}: {e}", skill_path.display()))?;
    Ok(vec![skill_path])
}

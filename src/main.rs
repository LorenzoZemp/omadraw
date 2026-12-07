use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use omadraw::agent::cli::{try_run_cli, CliDispatch};
use omadraw::agent::server::AgentServerHandle;
use omadraw::omarchy::{OmarchyTheme, Translator};
use omadraw::render::headless::install_fonts;
use omadraw::ui::{render_window_png, OmadrawApp};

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

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("omadraw")
            .with_title("omadraw")
            .with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };

    if let Err(e) = eframe::run_native(
        "omadraw",
        options,
        Box::new(move |cc| {
            install_fonts(&cc.egui_ctx);
            let ctx1 = cc.egui_ctx.clone();
            let theme = OmarchyTheme::new(
                None,
                None,
                None,
                Some(Arc::new(move || ctx1.request_repaint())),
            );
            let ctx2 = cc.egui_ctx.clone();
            let translator = Translator::new(None, Some(Arc::new(move || ctx2.request_repaint())));

            let mut app = OmadrawApp::new(initial_file, Some(theme), Some(translator), None);

            let (cmd_tx, cmd_rx) = mpsc::channel();
            let ctx3 = cc.egui_ctx.clone();
            let fp = app
                .file_path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string());
            if let Ok(handle) = AgentServerHandle::start(
                None,
                app.doc.id.clone(),
                app.doc.name.clone(),
                fp,
                cmd_tx,
                Arc::new(move || ctx3.request_repaint()),
            ) {
                app.attach_agent_server(cmd_rx, handle);
            }

            Ok(Box::new(app))
        }),
    ) {
        eprintln!("Failed to start omadraw: {e}");
        std::process::exit(1);
    }
}

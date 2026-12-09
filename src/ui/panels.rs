use egui::{
    Align2, Button, Color32, CornerRadius, FontId, Id, Order, Pos2, Rect, RichText, Sense,
    SidePanel, Stroke, StrokeKind, TextEdit, Vec2,
};

use crate::model::geometry::{AlignOp, Axis, ZOrderOp};
use crate::model::{
    new_id, CommentMessage, CommentThread, DashStyle, FillStyle, FontFamily, GeoKind, Page,
    PaletteColor, StrokeSize,
};
use crate::omarchy::ThemeSnapshot;
use crate::render::{comment_pin_world_pos, ViewportTransform};

use super::shortcuts::{Tool, SHORTCUT_DOCS};
use super::{OmadrawApp, StylePatch};

mod icons {
    use super::Tool;
    use crate::model::GeoKind;
    use crate::render::headless::has_nerd_font;

    fn pick(nf: &'static str, fallback: &'static str) -> &'static str {
        if has_nerd_font() {
            nf
        } else {
            fallback
        }
    }

    pub fn tool(tool: Tool) -> &'static str {
        match tool {
            Tool::Select => pick("\u{F01C0}", "V"),
            Tool::Hand => pick("\u{F182D}", "H"),
            Tool::Draw => pick("\u{F03EB}", "D"),
            Tool::Eraser => pick("\u{F01FE}", "E"),
            Tool::Arrow => pick("\u{F005C}", "↗"),
            Tool::Line => pick("\u{F055E}", "/"),
            Tool::Text => pick("\u{F0284}", "T"),
            Tool::Note => pick("\u{F039B}", "N"),
            Tool::Geo(GeoKind::Ellipse) => pick("\u{F0766}", "○"),
            Tool::Geo(GeoKind::Diamond) => pick("\u{F070C}", "◇"),
            Tool::Geo(_) => pick("\u{F0763}", "□"),
            Tool::Frame => pick("\u{F0423}", "#"),
            Tool::Comment => pick("\u{F0182}", "C"),
        }
    }

    pub fn image() -> &'static str {
        pick("\u{F0976}", "Img")
    }

    pub fn menu() -> &'static str {
        pick("\u{F035C}", "=")
    }

    pub fn chevron_down() -> &'static str {
        pick("\u{F0140}", "v")
    }

    pub fn grid() -> &'static str {
        pick("\u{F02C1}", "#")
    }

    pub fn minimap() -> &'static str {
        pick("\u{F0982}", "Map")
    }

    pub fn comment() -> &'static str {
        pick("\u{F0182}", "C")
    }

    pub fn help() -> &'static str {
        pick("\u{F0625}", "?")
    }

    pub fn plus() -> &'static str {
        pick("\u{F0415}", "+")
    }

    pub fn minus() -> &'static str {
        pick("\u{F0374}", "-")
    }

    pub fn check() -> &'static str {
        pick("\u{F012C}", "✓")
    }

    pub fn close() -> &'static str {
        pick("\u{F0156}", "×")
    }

    pub fn trash() -> &'static str {
        pick("\u{F0A7A}", "Del")
    }

    pub fn send() -> &'static str {
        pick("\u{F048A}", ">")
    }

    pub fn style() -> &'static str {
        pick("\u{F03D8}", "Style")
    }
}

/// Screen-space bounding boxes of persistent HUD panels from the last rendered frame.
#[derive(Debug, Default, Clone, Copy)]
pub struct HudRects {
    pub top_bar: Option<Rect>,
    pub style_panel: Option<Rect>,
    pub tool_dock: Option<Rect>,
    pub zoom_pill: Option<Rect>,
    pub comments_panel: Option<Rect>,
    pub main_menu: Option<Rect>,
    pub quit_confirm_buttons: Option<[Rect; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopBarTier {
    Full,
    Compact,
    Narrow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolDockMode {
    CenteredLarge,
    CornerMedium,
    CenteredCompact,
    TwoRowCompact,
}

/// Responsive layout decisions derived deterministically from viewport size and open drawers.
#[derive(Debug, Clone, Copy)]
pub struct HudLayout {
    pub rtl: bool,
    pub screen: Rect,
    pub comments_width: f32,
    pub avail_w: f32,
    pub center_shift_x: f32,
    pub top_bar_tier: TopBarTier,
    pub top_bar_max_w: f32,
    pub style_auto_expanded: bool,
    pub style_expanded: bool,
    pub style_is_overlay: bool,
    pub style_compact_chip: bool,
    pub zoom_compact: bool,
    pub zoom_stacked_y: f32,
    pub tool_dock_mode: ToolDockMode,
    pub bottom_clearance: f32,
    pub minimap_bottom_clearance: f32,
}

impl HudLayout {
    pub fn compute(
        screen: Rect,
        show_comments: bool,
        style_override: Option<bool>,
        rtl: bool,
    ) -> Self {
        let comments_width = if show_comments {
            (screen.width() * 0.36)
                .clamp(200.0, 280.0)
                .min((screen.width() - 180.0).max(160.0))
        } else {
            0.0
        };
        let avail_w = (screen.width() - comments_width).max(220.0);
        let center_shift_x = if rtl {
            comments_width * 0.5
        } else {
            -comments_width * 0.5
        };

        let style_auto_expanded = avail_w >= 860.0 && screen.height() >= 560.0;
        let style_expanded = style_override.unwrap_or(style_auto_expanded);
        let style_is_overlay = !style_auto_expanded && style_expanded;
        let style_compact_chip = avail_w < 460.0;

        let top_bar_tier = if avail_w >= 860.0 {
            TopBarTier::Full
        } else if avail_w >= 520.0 {
            TopBarTier::Compact
        } else {
            TopBarTier::Narrow
        };
        let style_reserved = if style_auto_expanded {
            248.0
        } else if style_compact_chip {
            42.0
        } else {
            96.0
        };
        let top_bar_max_w = (avail_w - style_reserved - 38.0).max(140.0);

        let zoom_compact = avail_w < 1340.0;
        let tool_dock_mode = if avail_w >= 1020.0 {
            ToolDockMode::CenteredLarge
        } else if avail_w >= 720.0 {
            ToolDockMode::CornerMedium
        } else if avail_w >= 440.0 {
            ToolDockMode::CenteredCompact
        } else {
            ToolDockMode::TwoRowCompact
        };

        let (zoom_stacked_y, bottom_clearance, minimap_bottom_clearance) = match tool_dock_mode {
            ToolDockMode::CenteredLarge | ToolDockMode::CornerMedium => (-14.0, 74.0, 66.0),
            ToolDockMode::CenteredCompact => (-68.0, 114.0, 112.0),
            ToolDockMode::TwoRowCompact => (-102.0, 148.0, 146.0),
        };

        Self {
            rtl,
            screen,
            comments_width,
            avail_w,
            center_shift_x,
            top_bar_tier,
            top_bar_max_w,
            style_auto_expanded,
            style_expanded,
            style_is_overlay,
            style_compact_chip,
            zoom_compact,
            zoom_stacked_y,
            tool_dock_mode,
            bottom_clearance,
            minimap_bottom_clearance,
        }
    }
}

fn panel_frame(snap: &ThemeSnapshot) -> egui::Frame {
    let r = snap.radius.min(10);
    egui::Frame::NONE
        .fill(snap.surface_bg())
        .stroke(Stroke::new(1.0_f32, snap.surface_border()))
        .corner_radius(CornerRadius::same(r))
        .inner_margin(egui::Margin::symmetric(10, 7))
}

fn chip_radius(snap: &ThemeSnapshot) -> CornerRadius {
    CornerRadius::same(snap.radius.min(6))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MainMenuAction {
    New,
    Open,
    Save,
    SaveAs,
    InsertImage,
    ExportPng,
    ExportSvg,
    Undo,
    Redo,
    Shortcuts,
    Quit,
}

pub(crate) struct MainMenuItem {
    pub label_key: &'static str,
    pub shortcut: &'static str,
    pub action: MainMenuAction,
    pub separator_before: bool,
}

pub(crate) const MAIN_MENU_ITEMS: &[MainMenuItem] = &[
    MainMenuItem {
        label_key: "file.new",
        shortcut: "Ctrl+N",
        action: MainMenuAction::New,
        separator_before: false,
    },
    MainMenuItem {
        label_key: "file.open",
        shortcut: "Ctrl+O",
        action: MainMenuAction::Open,
        separator_before: false,
    },
    MainMenuItem {
        label_key: "file.save",
        shortcut: "Ctrl+S",
        action: MainMenuAction::Save,
        separator_before: false,
    },
    MainMenuItem {
        label_key: "file.save_as",
        shortcut: "Ctrl+Shift+S",
        action: MainMenuAction::SaveAs,
        separator_before: false,
    },
    MainMenuItem {
        label_key: "file.insert_image",
        shortcut: "Ctrl+I",
        action: MainMenuAction::InsertImage,
        separator_before: true,
    },
    MainMenuItem {
        label_key: "file.export_png",
        shortcut: "Ctrl+E",
        action: MainMenuAction::ExportPng,
        separator_before: false,
    },
    MainMenuItem {
        label_key: "file.export_svg",
        shortcut: "Ctrl+Shift+E",
        action: MainMenuAction::ExportSvg,
        separator_before: false,
    },
    MainMenuItem {
        label_key: "edit.undo",
        shortcut: "Ctrl+Z",
        action: MainMenuAction::Undo,
        separator_before: true,
    },
    MainMenuItem {
        label_key: "edit.redo",
        shortcut: "Ctrl+Shift+Z",
        action: MainMenuAction::Redo,
        separator_before: false,
    },
    MainMenuItem {
        label_key: "shortcuts.title",
        shortcut: "?",
        action: MainMenuAction::Shortcuts,
        separator_before: false,
    },
    MainMenuItem {
        label_key: "file.quit",
        shortcut: "Ctrl+Q",
        action: MainMenuAction::Quit,
        separator_before: true,
    },
];

pub(crate) const GEO_PICKER_KINDS: &[(GeoKind, &str)] = &[
    (GeoKind::Rectangle, "tool.rectangle"),
    (GeoKind::Ellipse, "tool.ellipse"),
    (GeoKind::Diamond, "tool.diamond"),
    (GeoKind::Triangle, "tool.triangle"),
    (GeoKind::Pill, "tool.pill"),
    (GeoKind::Cloud, "tool.cloud"),
    (GeoKind::Star, "tool.star"),
];

pub(crate) fn execute_main_menu_action(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    action: MainMenuAction,
) {
    match action {
        MainMenuAction::New => app.request_new(),
        MainMenuAction::Open => app.request_open(ctx),
        MainMenuAction::Save => app.trigger_save(ctx),
        MainMenuAction::SaveAs => app.trigger_save_as(ctx),
        MainMenuAction::InsertImage => app.trigger_insert_image(ctx),
        MainMenuAction::ExportPng => app.trigger_export_png(ctx),
        MainMenuAction::ExportSvg => app.trigger_export_svg(ctx),
        MainMenuAction::Undo => app.undo(),
        MainMenuAction::Redo => app.redo(),
        MainMenuAction::Shortcuts => app.show_shortcuts = true,
        MainMenuAction::Quit => app.request_quit(ctx),
    }
}

fn menu_item(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    label: String,
    shortcut: &str,
    selected: bool,
    width: f32,
    rtl: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::click());
    let cr = chip_radius(snap);
    let highlighted = selected || resp.hovered();
    if highlighted {
        ui.painter().rect_filled(rect, cr, snap.selection());
        if selected {
            ui.painter().rect_stroke(
                rect,
                cr,
                Stroke::new(1.0_f32, snap.accent()),
                StrokeKind::Inside,
            );
        }
    }

    let fg = snap.foreground();
    let show_shortcut = !shortcut.is_empty() && width >= 175.0;
    let sc_galley = if show_shortcut {
        let sc_col = snap.readable_muted();
        Some((
            ui.painter()
                .layout_no_wrap(shortcut.to_string(), FontId::proportional(11.0), sc_col),
            sc_col,
        ))
    } else {
        None
    };

    let sc_reserved = sc_galley
        .as_ref()
        .map(|(g, _)| g.size().x + 12.0)
        .unwrap_or(0.0);
    let label_galley = ui
        .painter()
        .layout_no_wrap(label, FontId::proportional(13.0), fg);
    let label_clip = if rtl {
        Rect::from_min_max(
            Pos2::new(rect.min.x + 8.0 + sc_reserved, rect.min.y),
            Pos2::new((rect.max.x - 8.0).max(rect.min.x + 8.0), rect.max.y),
        )
    } else {
        Rect::from_min_max(
            Pos2::new(rect.min.x + 8.0, rect.min.y),
            Pos2::new(
                (rect.max.x - 8.0 - sc_reserved).max(rect.min.x + 8.0),
                rect.max.y,
            ),
        )
    };
    let label_pos = if rtl {
        Pos2::new(
            rect.max.x - 8.0 - label_galley.size().x,
            rect.center().y - label_galley.size().y * 0.5,
        )
    } else {
        Pos2::new(
            rect.min.x + 8.0,
            rect.center().y - label_galley.size().y * 0.5,
        )
    };
    ui.painter()
        .with_clip_rect(label_clip)
        .galley(label_pos, label_galley, fg);

    if let Some((sc_g, sc_col)) = sc_galley {
        let sc_pos = if rtl {
            Pos2::new(rect.min.x + 8.0, rect.center().y - sc_g.size().y * 0.5)
        } else {
            Pos2::new(
                rect.max.x - 8.0 - sc_g.size().x,
                rect.center().y - sc_g.size().y * 0.5,
            )
        };
        ui.painter().galley(sc_pos, sc_g, sc_col);
    }

    resp
}

pub fn show_top_bar(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    layout: &HudLayout,
) {
    let rtl = layout.rtl;
    let anchor = if rtl {
        Align2::RIGHT_TOP
    } else {
        Align2::LEFT_TOP
    };
    let offset = if rtl {
        Vec2::new(-14.0, 14.0)
    } else {
        Vec2::new(14.0, 14.0)
    };

    let area_resp = egui::Area::new(Id::new("omadraw_top_bar"))
        .anchor(anchor, offset)
        .fade_in(false)
        .order(Order::Middle)
        .show(ctx, |ui| {
            panel_frame(snap).show(ui, |ui| {
                ui.set_max_width(layout.top_bar_max_w);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    let menu_label = if layout.top_bar_tier == TopBarTier::Narrow {
                        icons::menu().to_string()
                    } else {
                        format!("{}  {}", icons::menu(), app.t("file.menu"))
                    };
                    if ui
                        .add(
                            Button::new(
                                RichText::new(menu_label)
                                    .size(13.0)
                                    .color(snap.foreground()),
                            )
                            .corner_radius(chip_radius(snap)),
                        )
                        .on_hover_text(format!("{} (F10 / Alt+M)", app.t("file.menu")))
                        .clicked()
                    {
                        app.show_menu = !app.show_menu;
                        app.show_page_menu = false;
                        app.show_geo_picker = false;
                        app.menu_index = 0;
                    }

                    ui.separator();

                    let raw_page = app
                        .doc
                        .active_page()
                        .map(|p| app.display_str(&p.name))
                        .unwrap_or_else(|| "Page 1".into());
                    let page_name = if layout.top_bar_tier == TopBarTier::Narrow {
                        truncate_label(&raw_page, 8)
                    } else if layout.top_bar_tier == TopBarTier::Compact {
                        truncate_label(&raw_page, 14)
                    } else {
                        raw_page
                    };
                    if ui
                        .add(
                            Button::new(
                                RichText::new(format!("{page_name}  {}", icons::chevron_down()))
                                    .size(13.0)
                                    .color(snap.foreground()),
                            )
                            .corner_radius(chip_radius(snap)),
                        )
                        .on_hover_text(format!("{} (Alt+P)", app.t("page.menu")))
                        .clicked()
                    {
                        app.show_page_menu = !app.show_page_menu;
                        app.show_menu = false;
                        app.show_geo_picker = false;
                        if app.show_page_menu {
                            app.page_menu_index = app
                                .doc
                                .pages
                                .iter()
                                .position(|p| p.id == app.doc.active_page_id)
                                .unwrap_or(0);
                        }
                    }

                    let show_title = match layout.top_bar_tier {
                        TopBarTier::Full => true,
                        TopBarTier::Compact => layout.top_bar_max_w >= 230.0,
                        TopBarTier::Narrow => layout.top_bar_max_w >= 210.0,
                    };
                    if show_title {
                        ui.separator();
                        let raw_title = app.display_str(&app.display_doc_name());
                        let title = match layout.top_bar_tier {
                            TopBarTier::Full => truncate_label(&raw_title, 28),
                            TopBarTier::Compact => truncate_label(&raw_title, 14),
                            TopBarTier::Narrow => truncate_label(&raw_title, 9),
                        };
                        ui.label(
                            RichText::new(title)
                                .strong()
                                .size(13.5)
                                .color(snap.foreground()),
                        );
                    }

                    if app.history.is_dirty(&app.doc) {
                        let badge = app.t("file.unsaved_badge");
                        if layout.top_bar_tier == TopBarTier::Full {
                            ui.label(
                                RichText::new(format!("• {badge}"))
                                    .size(11.5)
                                    .color(snap.accent()),
                            );
                        } else {
                            ui.label(RichText::new("•").size(13.0).color(snap.accent()))
                                .on_hover_text(badge);
                        }
                    }

                    if layout.top_bar_tier == TopBarTier::Full {
                        let shape_count = app
                            .doc
                            .active_page()
                            .map(|p| p.shapes.len() as i64)
                            .unwrap_or(0);
                        ui.label(
                            RichText::new(app.t_n("status.shapes_count", shape_count))
                                .size(11.5)
                                .color(snap.readable_muted()),
                        );
                    }
                });
            });
        });
    app.hud_rects.top_bar = Some(area_resp.response.rect);

    if app.show_menu {
        let menu_offset = if rtl {
            Vec2::new(-14.0, 56.0)
        } else {
            Vec2::new(14.0, 56.0)
        };
        let label_font = FontId::proportional(13.0);
        let sc_font = FontId::proportional(11.0);
        let max_row_w = ctx.fonts(|fonts| {
            MAIN_MENU_ITEMS
                .iter()
                .map(|item| {
                    let label_w = fonts
                        .layout_no_wrap(app.t(item.label_key), label_font.clone(), Color32::WHITE)
                        .size()
                        .x;
                    let sc_w = if item.shortcut.is_empty() {
                        0.0
                    } else {
                        fonts
                            .layout_no_wrap(
                                item.shortcut.to_string(),
                                sc_font.clone(),
                                Color32::WHITE,
                            )
                            .size()
                            .x
                    };
                    8.0 + label_w + if sc_w > 0.0 { 16.0 + sc_w } else { 0.0 } + 8.0
                })
                .fold(0.0_f32, f32::max)
        });
        let natural_w = max_row_w.clamp(196.0, 256.0);
        let max_outer_w = (layout.avail_w - 28.0).max(168.0);
        let menu_inner_w = natural_w.min((max_outer_w - 20.0).max(148.0));
        let max_menu_h = (layout.screen.height() - 80.0).max(120.0);

        let menu_resp = egui::Area::new(Id::new("omadraw_main_menu"))
            .anchor(anchor, menu_offset)
            .fade_in(false)
            .order(Order::Foreground)
            .show(ctx, |ui| {
                panel_frame(snap).show(ui, |ui| {
                    ui.set_width(menu_inner_w);
                    egui::ScrollArea::vertical()
                        .max_height(max_menu_h)
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 2.0;
                                let mut activated: Option<MainMenuAction> = None;
                                let sel_idx = app.menu_index.min(MAIN_MENU_ITEMS.len() - 1);
                                for (idx, item) in MAIN_MENU_ITEMS.iter().enumerate() {
                                    if item.separator_before {
                                        ui.separator();
                                    }
                                    let resp = menu_item(
                                        ui,
                                        snap,
                                        app.t(item.label_key),
                                        item.shortcut,
                                        idx == sel_idx,
                                        menu_inner_w,
                                        rtl,
                                    );
                                    if resp.hovered() {
                                        app.menu_index = idx;
                                    }
                                    if resp.clicked() {
                                        activated = Some(item.action);
                                    }
                                }
                                if let Some(action) = activated {
                                    app.show_menu = false;
                                    execute_main_menu_action(app, ctx, action);
                                }
                            });
                        });
                });
            });
        app.hud_rects.main_menu = Some(menu_resp.response.rect);
    }

    if app.show_page_menu {
        let page_x = if layout.top_bar_tier == TopBarTier::Narrow {
            54.0
        } else {
            90.0
        };
        let page_offset = if rtl {
            Vec2::new(-page_x, 56.0)
        } else {
            Vec2::new(page_x, 56.0)
        };
        let page_max_inner_w = (layout.avail_w - page_x - 14.0 - 20.0).clamp(140.0, 260.0);
        egui::Area::new(Id::new("omadraw_page_menu"))
            .anchor(anchor, page_offset)
            .fade_in(false)
            .order(Order::Foreground)
            .show(ctx, |ui| {
                panel_frame(snap).show(ui, |ui| {
                    ui.set_max_width(page_max_inner_w);
                    ui.set_min_width(180.0_f32.min(page_max_inner_w));
                    let pages: Vec<(String, String)> = app
                        .doc
                        .pages
                        .iter()
                        .map(|p| (p.id.clone(), p.name.clone()))
                        .collect();
                    let active_id = app.doc.active_page_id.clone();

                    let mut switch_page: Option<String> = None;
                    let mut start_rename: Option<(String, String)> = None;
                    let mut commit_rename: Option<(String, String)> = None;
                    let mut delete_page: Option<String> = None;

                    for (idx, (pid, pname)) in pages.iter().enumerate() {
                        let is_active = *pid == active_id;
                        let is_kb_focused = app.page_menu_index == idx;
                        let display_pname = app.display_str(pname);
                        let is_renaming = app
                            .page_rename_buf
                            .as_ref()
                            .is_some_and(|(rid, _)| rid == pid);
                        ui.horizontal(|ui| {
                            if is_renaming {
                                if let Some((_, ref mut buf)) = app.page_rename_buf {
                                    let r = ui.add(TextEdit::singleline(buf).desired_width(120.0));
                                    if app.page_rename_focus {
                                        r.request_focus();
                                        app.page_rename_focus = false;
                                    } else if ctx.input(|i| i.key_pressed(egui::Key::Enter))
                                        || r.lost_focus()
                                    {
                                        commit_rename = Some((pid.clone(), buf.clone()));
                                    }
                                }
                                return;
                            }

                            let mut btn =
                                Button::new(RichText::new(display_pname).color(if is_active {
                                    snap.accent_foreground()
                                } else {
                                    snap.foreground()
                                }))
                                .fill(if is_active {
                                    snap.accent()
                                } else if is_kb_focused {
                                    snap.selection()
                                } else {
                                    snap.surface_bg()
                                })
                                .corner_radius(chip_radius(snap));
                            if is_kb_focused && !is_active {
                                btn = btn.stroke(Stroke::new(1.0_f32, snap.accent()));
                            }

                            let resp = ui.add(btn);
                            if resp.hovered() {
                                app.page_menu_index = idx;
                            }
                            if resp.clicked() {
                                switch_page = Some(pid.clone());
                            }
                            if ui
                                .small_button("✎")
                                .on_hover_text(format!("{} (F2 / R)", app.t("page.rename")))
                                .clicked()
                            {
                                start_rename = Some((pid.clone(), pname.clone()));
                            }
                            if pages.len() > 1
                                && ui
                                    .small_button("×")
                                    .on_hover_text(format!("{} (Del)", app.t("page.delete")))
                                    .clicked()
                            {
                                delete_page = Some(pid.clone());
                            }
                        });
                    }

                    if let Some(pid) = switch_page {
                        app.doc.active_page_id = pid;
                        app.selected_ids.clear();
                        app.show_page_menu = false;
                    }
                    if let Some(pair) = start_rename {
                        app.page_rename_buf = Some(pair);
                        app.page_rename_focus = true;
                    }
                    if let Some((pid, raw_name)) = commit_rename {
                        let new_name = raw_name.trim().to_string();
                        if !new_name.is_empty() {
                            app.history.record(&app.doc);
                            if let Some(p) = app.doc.page_mut(&pid) {
                                p.name = new_name;
                            }
                        }
                        app.page_rename_buf = None;
                        app.page_rename_focus = false;
                    }
                    if let Some(pid) = delete_page {
                        app.history.record(&app.doc);
                        app.doc.pages.retain(|p| p.id != pid);
                        if app.doc.active_page_id == pid {
                            if let Some(first) = app.doc.pages.first() {
                                app.doc.active_page_id = first.id.clone();
                            }
                        }
                        app.selected_ids.clear();
                        let max_idx = app.doc.pages.len();
                        if app.page_menu_index > max_idx {
                            app.page_menu_index = max_idx;
                        }
                    }
                    ui.separator();
                    let new_page_focused = app.page_menu_index == pages.len();
                    let mut new_btn = Button::new(
                        RichText::new(format!("+ {}", app.t("page.new"))).color(snap.foreground()),
                    )
                    .fill(if new_page_focused {
                        snap.selection()
                    } else {
                        snap.surface_bg()
                    })
                    .corner_radius(chip_radius(snap));
                    if new_page_focused {
                        new_btn = new_btn.stroke(Stroke::new(1.0_f32, snap.accent()));
                    }
                    let new_resp = ui.add(new_btn);
                    if new_resp.hovered() {
                        app.page_menu_index = pages.len();
                    }
                    if new_resp.clicked() {
                        app.history.record(&app.doc);
                        let n = (app.doc.pages.len() + 1).to_string();
                        let name = app.translator.tr_args("page.default_name", &[&n]);
                        let new_page = Page::new(new_id("page"), name);
                        app.doc.active_page_id = new_page.id.clone();
                        app.doc.pages.push(new_page);
                        app.selected_ids.clear();
                        app.show_page_menu = false;
                    }
                });
            });
    }
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else if max_chars <= 1 {
        "…".to_string()
    } else {
        let head: String = s.chars().take(max_chars - 1).collect();
        format!("{head}…")
    }
}

pub fn show_style_inspector(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    layout: &HudLayout,
) {
    let rtl = layout.rtl;
    let anchor = if rtl {
        Align2::LEFT_TOP
    } else {
        Align2::RIGHT_TOP
    };
    let comments_shift = layout.comments_width
        + if layout.comments_width > 0.0 {
            14.0
        } else {
            0.0
        };
    let base_offset = if rtl {
        Vec2::new(14.0 + comments_shift, 14.0)
    } else {
        Vec2::new(-14.0 - comments_shift, 14.0)
    };

    if !layout.style_auto_expanded {
        let toggle_resp = egui::Area::new(Id::new("omadraw_style_toggle"))
            .anchor(anchor, base_offset)
            .fade_in(false)
            .order(Order::Middle)
            .show(ctx, |ui| {
                let r = snap.radius.min(10);
                egui::Frame::NONE
                    .fill(snap.surface_bg())
                    .stroke(Stroke::new(1.0_f32, snap.surface_border()))
                    .corner_radius(CornerRadius::same(r))
                    .inner_margin(egui::Margin::symmetric(6, 5))
                    .show(ui, |ui| {
                        let active_col = snap.palette_color(app.current_style.color);
                        let lbl = if layout.style_compact_chip {
                            String::new()
                        } else {
                            app.t("style.title")
                        };
                        let resp = if lbl.is_empty() {
                            icon_chip(
                                ui,
                                snap,
                                icons::style(),
                                13.0,
                                Vec2::new(24.0, 22.0),
                                layout.style_expanded,
                            )
                        } else {
                            icon_label_chip(ui, snap, icons::style(), &lbl, layout.style_expanded)
                        };
                        let dot_pos = Pos2::new(resp.rect.right() - 4.0, resp.rect.top() + 4.0);
                        ui.painter().circle_filled(dot_pos, 3.0, active_col);
                        if resp
                            .on_hover_text(format!("{} (Alt+S)", app.t("style.title")))
                            .clicked()
                        {
                            app.style_panel_override = Some(!layout.style_expanded);
                        }
                    });
            });
        app.hud_rects.style_panel = Some(toggle_resp.response.rect);

        if !layout.style_expanded {
            return;
        }
    }

    let panel_offset = if layout.style_is_overlay {
        Vec2::new(base_offset.x, 56.0)
    } else {
        base_offset
    };
    let top_y = panel_offset.y;
    let panel_w = (layout.avail_w - 48.0).clamp(168.0, 206.0);
    let max_scroll_h = (layout.screen.height() - top_y - layout.bottom_clearance - 20.0).max(80.0);

    let area_resp = egui::Area::new(Id::new("omadraw_style_inspector"))
        .anchor(anchor, panel_offset)
        .fade_in(false)
        .order(if layout.style_is_overlay {
            Order::Foreground
        } else {
            Order::Middle
        })
        .show(ctx, |ui| {
            panel_frame(snap).show(ui, |ui| {
                ui.set_width(panel_w);
                egui::ScrollArea::vertical()
                    .max_height(max_scroll_h)
                    .show(ui, |ui| {
                        show_style_inspector_contents(app, ui, snap, panel_w);
                    });
            });
        });

    if !layout.style_is_overlay {
        app.hud_rects.style_panel = Some(area_resp.response.rect);
    }
}

fn show_style_inspector_contents(
    app: &mut OmadrawApp,
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    panel_w: f32,
) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        let half_w = ((panel_w - 6.0) * 0.5).floor();
        let quarter_w = ((panel_w - 18.0) * 0.25).floor();

        // Color swatches (5x2 grid)
        let palette = [
            PaletteColor::Foreground,
            PaletteColor::Accent,
            PaletteColor::Red,
            PaletteColor::Orange,
            PaletteColor::Yellow,
            PaletteColor::Green,
            PaletteColor::Cyan,
            PaletteColor::Blue,
            PaletteColor::Magenta,
            PaletteColor::Muted,
        ];
        ui.label(
            RichText::new(app.t("style.color"))
                .size(11.5)
                .color(snap.readable_muted()),
        );
        for row in palette.chunks(5) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for &pc in row {
                    let c = snap.palette_color(pc);
                    let selected = app.current_style.color == pc;
                    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
                    let cr = CornerRadius::same(snap.radius.min(5));
                    ui.painter().rect_filled(rect, cr, c);
                    if selected {
                        ui.painter().rect_stroke(
                            rect.expand(2.0),
                            cr,
                            Stroke::new(2.0_f32, snap.accent()),
                            StrokeKind::Outside,
                        );
                    } else {
                        ui.painter().rect_stroke(
                            rect,
                            cr,
                            Stroke::new(1.0_f32, snap.surface_border()),
                            StrokeKind::Inside,
                        );
                    }
                    if resp.clicked() {
                        app.apply_style_patch(StylePatch::Color(pc));
                    }
                }
            });
        }

        // Fill (2x2 uniform grid)
        ui.label(
            RichText::new(app.t("style.fill"))
                .size(11.5)
                .color(snap.readable_muted()),
        );
        let fills = [
            (FillStyle::None, "style.fill.none"),
            (FillStyle::Semi, "style.fill.semi"),
            (FillStyle::Solid, "style.fill.solid"),
            (FillStyle::Pattern, "style.fill.pattern"),
        ];
        for row in fills.chunks(2) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for &(f, key) in row {
                    let active = app.current_style.fill == f;
                    if style_chip_sized(ui, snap, &app.t(key), active, half_w).clicked() {
                        app.apply_style_patch(StylePatch::Fill(f));
                    }
                }
            });
        }

        // Dash (2x2 uniform grid)
        ui.label(
            RichText::new(app.t("style.dash"))
                .size(11.5)
                .color(snap.readable_muted()),
        );
        let dashes = [
            (DashStyle::Draw, "style.dash.draw"),
            (DashStyle::Solid, "style.dash.solid"),
            (DashStyle::Dashed, "style.dash.dashed"),
            (DashStyle::Dotted, "style.dash.dotted"),
        ];
        for row in dashes.chunks(2) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for &(d, key) in row {
                    let active = app.current_style.dash == d;
                    if style_chip_sized(ui, snap, &app.t(key), active, half_w).clicked() {
                        app.apply_style_patch(StylePatch::Dash(d));
                    }
                }
            });
        }

        // Size (4-across uniform row)
        ui.label(
            RichText::new(app.t("style.size"))
                .size(11.5)
                .color(snap.readable_muted()),
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for (sz, lbl) in [
                (StrokeSize::S, "S"),
                (StrokeSize::M, "M"),
                (StrokeSize::L, "L"),
                (StrokeSize::XL, "XL"),
            ] {
                let active = app.current_style.size == sz;
                if style_chip_sized(ui, snap, lbl, active, quarter_w).clicked() {
                    app.apply_style_patch(StylePatch::Size(sz));
                }
            }
        });

        // Font (2x2 uniform grid)
        ui.label(
            RichText::new(app.t("style.font"))
                .size(11.5)
                .color(snap.readable_muted()),
        );
        let fonts = [
            (FontFamily::Draw, "style.font.draw"),
            (FontFamily::Sans, "style.font.sans"),
            (FontFamily::Serif, "style.font.serif"),
            (FontFamily::Mono, "style.font.mono"),
        ];
        for row in fonts.chunks(2) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for &(ff, key) in row {
                    let active = app.current_style.font == ff;
                    if style_chip_sized(ui, snap, &app.t(key), active, half_w).clicked() {
                        app.apply_style_patch(StylePatch::Font(ff));
                    }
                }
            });
        }

        // Contextual selection actions (clean 2-column rows)
        if !app.selected_ids.is_empty() {
            ui.separator();
            let sel_n = app.selected_ids.len() as i64;
            ui.label(
                RichText::new(app.t_n("status.selected_count", sel_n))
                    .size(11.5)
                    .color(snap.accent()),
            );
            #[derive(Clone, Copy)]
            enum SelAction {
                Group,
                Front,
                Back,
                AlignLeft,
                AlignCenter,
                DistributeH,
                Lock,
                Delete,
            }
            let mut actions: Vec<(String, SelAction)> = Vec::new();
            if sel_n >= 2 {
                actions.push((app.t("edit.group"), SelAction::Group));
            }
            actions.push((app.t("edit.bring_to_front"), SelAction::Front));
            actions.push((app.t("edit.send_to_back"), SelAction::Back));
            if sel_n >= 2 {
                actions.push((app.t("edit.align_left"), SelAction::AlignLeft));
                actions.push((app.t("edit.align_center"), SelAction::AlignCenter));
            }
            if sel_n >= 3 {
                actions.push((app.t("edit.distribute_h"), SelAction::DistributeH));
            }
            actions.push((app.t("edit.lock"), SelAction::Lock));
            actions.push((app.t("edit.delete"), SelAction::Delete));

            let mut clicked_action = None;
            for row in actions.chunks(2) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (label, act) in row {
                        if style_chip_sized(ui, snap, label, false, half_w).clicked() {
                            clicked_action = Some(*act);
                        }
                    }
                });
            }
            if let Some(act) = clicked_action {
                match act {
                    SelAction::Group => app.group_selected(),
                    SelAction::Front => app.apply_z_order(ZOrderOp::Front),
                    SelAction::Back => app.apply_z_order(ZOrderOp::Back),
                    SelAction::AlignLeft => app.align_selected(AlignOp::Left),
                    SelAction::AlignCenter => app.align_selected(AlignOp::CenterX),
                    SelAction::DistributeH => app.distribute_selected(Axis::Horizontal),
                    SelAction::Lock => app.toggle_lock_selected(),
                    SelAction::Delete => app.delete_selected(),
                }
            }
        }
    });
}

fn style_chip(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    label: &str,
    active: bool,
) -> egui::Response {
    style_chip_impl(ui, snap, label, active, None)
}

fn style_chip_sized(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    label: &str,
    active: bool,
    width: f32,
) -> egui::Response {
    style_chip_impl(ui, snap, label, active, Some(width))
}

fn style_chip_impl(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    label: &str,
    active: bool,
    width: Option<f32>,
) -> egui::Response {
    let text = RichText::new(label).size(11.5).color(if active {
        snap.accent_foreground()
    } else {
        snap.foreground()
    });
    let mut btn = Button::new(text)
        .fill(if active {
            snap.accent()
        } else {
            snap.background()
        })
        .stroke(Stroke::new(
            1.0_f32,
            if active {
                snap.accent()
            } else {
                snap.surface_border()
            },
        ))
        .corner_radius(CornerRadius::same(snap.radius.min(4)));
    if let Some(w) = width {
        btn = btn.min_size(Vec2::new(w, 24.0));
    }
    ui.add(btn)
}

pub fn show_bottom_dock(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    layout: &HudLayout,
) {
    let (dock_anchor, dock_offset, btn_size, spacing, two_row) = match layout.tool_dock_mode {
        ToolDockMode::CenteredLarge => (
            Align2::CENTER_BOTTOM,
            Vec2::new(layout.center_shift_x, -14.0),
            34.0,
            5.0,
            false,
        ),
        ToolDockMode::CornerMedium => {
            let comments_shift = layout.comments_width
                + if layout.comments_width > 0.0 {
                    14.0
                } else {
                    0.0
                };
            if layout.rtl {
                (
                    Align2::LEFT_BOTTOM,
                    Vec2::new(14.0 + comments_shift, -14.0),
                    30.0,
                    4.0,
                    false,
                )
            } else {
                (
                    Align2::RIGHT_BOTTOM,
                    Vec2::new(-14.0 - comments_shift, -14.0),
                    30.0,
                    4.0,
                    false,
                )
            }
        }
        ToolDockMode::CenteredCompact => (
            Align2::CENTER_BOTTOM,
            Vec2::new(layout.center_shift_x, -14.0),
            28.0,
            3.0,
            false,
        ),
        ToolDockMode::TwoRowCompact => (
            Align2::CENTER_BOTTOM,
            Vec2::new(layout.center_shift_x, -14.0),
            28.0,
            4.0,
            true,
        ),
    };

    if app.show_geo_picker {
        let geo_y = if two_row { -102.0 } else { -68.0 };
        let geo_max_w = (layout.avail_w - 28.0).clamp(180.0, 520.0);
        egui::Area::new(Id::new("omadraw_geo_picker"))
            .anchor(
                Align2::CENTER_BOTTOM,
                Vec2::new(layout.center_shift_x, geo_y),
            )
            .fade_in(false)
            .order(Order::Foreground)
            .show(ctx, |ui| {
                panel_frame(snap).show(ui, |ui| {
                    ui.set_max_width(geo_max_w);
                    ui.horizontal_wrapped(|ui| {
                        let sel_geo_idx = app.geo_picker_index.min(GEO_PICKER_KINDS.len() - 1);
                        for (idx, (geo, key)) in GEO_PICKER_KINDS.iter().copied().enumerate() {
                            let active = app.tool == Tool::Geo(geo);
                            let focused = idx == sel_geo_idx;
                            let text = RichText::new(app.t(key)).size(11.5).color(if active {
                                snap.accent_foreground()
                            } else {
                                snap.foreground()
                            });
                            let mut btn = Button::new(text)
                                .fill(if active {
                                    snap.accent()
                                } else if focused {
                                    snap.selection()
                                } else {
                                    snap.background()
                                })
                                .corner_radius(CornerRadius::same(snap.radius.min(4)));
                            if focused && !active {
                                btn = btn.stroke(Stroke::new(1.0_f32, snap.accent()));
                            }
                            let resp = ui.add(btn);
                            if resp.hovered() {
                                app.geo_picker_index = idx;
                            }
                            if resp.clicked() {
                                app.last_geo = geo;
                                app.tool = Tool::Geo(geo);
                                app.show_geo_picker = false;
                            }
                        }
                    });
                });
            });
    }

    let dock_resp = egui::Area::new(Id::new("omadraw_tool_dock"))
        .anchor(dock_anchor, dock_offset)
        .fade_in(false)
        .order(Order::Middle)
        .show(ctx, |ui| {
            panel_frame(snap).show(ui, |ui| {
                let geo_tool = Tool::Geo(app.last_geo);
                let tools = [
                    (Tool::Select, "tool.select"),
                    (Tool::Hand, "tool.hand"),
                    (Tool::Draw, "tool.draw"),
                    (Tool::Eraser, "tool.eraser"),
                    (Tool::Arrow, "tool.arrow"),
                    (Tool::Line, "tool.line"),
                    (Tool::Text, "tool.text"),
                    (Tool::Note, "tool.note"),
                    (geo_tool, "tool.geo"),
                    (Tool::Frame, "tool.frame"),
                    (Tool::Comment, "tool.comment"),
                ];

                let render_tool_btn =
                    |ui: &mut egui::Ui, t: Tool, key: &str, app: &mut OmadrawApp| {
                        let active = match (app.tool, t) {
                            (Tool::Geo(_), Tool::Geo(_)) => true,
                            _ => app.tool == t,
                        };
                        let resp = paint_tool_button(ui, snap, t, active, btn_size);
                        let tip = format!("{} ({})", app.t(key), t.shortcut_badge());
                        let resp = resp.on_hover_text(tip);
                        if resp.clicked() {
                            if matches!(t, Tool::Geo(_)) && matches!(app.tool, Tool::Geo(_)) {
                                app.show_geo_picker = !app.show_geo_picker;
                                if app.show_geo_picker {
                                    app.geo_picker_index = GEO_PICKER_KINDS
                                        .iter()
                                        .position(|(g, _)| *g == app.last_geo)
                                        .unwrap_or(0);
                                }
                            } else {
                                app.tool = t;
                                app.show_geo_picker = matches!(t, Tool::Geo(_));
                                if app.show_geo_picker {
                                    app.geo_picker_index = GEO_PICKER_KINDS
                                        .iter()
                                        .position(|(g, _)| *g == app.last_geo)
                                        .unwrap_or(0);
                                }
                            }
                        }
                    };

                if two_row {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::splat(spacing);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = spacing;
                            for (t, key) in tools.iter().take(6).copied() {
                                render_tool_btn(ui, t, key, app);
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = spacing;
                            for (t, key) in tools.iter().skip(6).copied() {
                                render_tool_btn(ui, t, key, app);
                            }
                            let img_btn = paint_image_tool_button(ui, snap, btn_size);
                            let img_tip = app.t("tool.image");
                            if img_btn.on_hover_text(img_tip).clicked() {
                                app.trigger_insert_image(ctx);
                            }
                        });
                    });
                } else {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = spacing;
                        for (t, key) in tools {
                            render_tool_btn(ui, t, key, app);
                        }
                        ui.separator();
                        let img_btn = paint_image_tool_button(ui, snap, btn_size);
                        let img_tip = app.t("tool.image");
                        if img_btn.on_hover_text(img_tip).clicked() {
                            app.trigger_insert_image(ctx);
                        }
                    });
                }
            });
        });
    app.hud_rects.tool_dock = Some(dock_resp.response.rect);
}

fn galley_visual_bounds(galley: &egui::Galley) -> Rect {
    let mb = galley.mesh_bounds;
    if mb.is_finite() && mb.width() > 0.0 && mb.height() > 0.0 {
        mb
    } else {
        galley.rect
    }
}

fn paint_centered_icon(
    painter: &egui::Painter,
    center: Pos2,
    icon: &str,
    size: f32,
    color: Color32,
) {
    let font = FontId::new(size, egui::FontFamily::Name("icons".into()));
    let galley = painter.layout_no_wrap(icon.to_string(), font, color);
    let bounds = galley_visual_bounds(&galley);
    let pos = center - bounds.center().to_vec2();
    painter.galley(pos, galley, color);
}

fn chip_colors(snap: &ThemeSnapshot, active: bool, hovered: bool) -> (Color32, Color32) {
    let bg = if active {
        snap.accent()
    } else if hovered {
        snap.selection()
    } else {
        snap.background()
    };
    let fg = if active {
        snap.accent_foreground()
    } else {
        snap.foreground()
    };
    (bg, fg)
}

fn icon_chip(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    icon: &str,
    icon_size: f32,
    size: Vec2,
    active: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let cr = CornerRadius::same(snap.radius.min(4));
    let (bg, fg) = chip_colors(snap, active, resp.hovered());
    ui.painter().rect_filled(rect, cr, bg);
    paint_centered_icon(ui.painter(), rect.center(), icon, icon_size, fg);
    resp
}

fn text_chip(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    label: &str,
    min_width: f32,
    active: bool,
) -> egui::Response {
    let font = FontId::proportional(11.5);
    let preview_galley =
        ui.painter()
            .layout_no_wrap(label.to_string(), font.clone(), snap.foreground());
    let width = (preview_galley.size().x + 10.0).max(min_width);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click());
    let cr = CornerRadius::same(snap.radius.min(4));
    let (bg, fg) = chip_colors(snap, active, resp.hovered());
    ui.painter().rect_filled(rect, cr, bg);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, fg);
    let gsize = galley.size();
    let pos = Pos2::new(
        rect.center().x - gsize.x * 0.5,
        rect.center().y - gsize.y * 0.5,
    );
    ui.painter().galley(pos, galley, fg);
    resp
}

fn icon_label_chip(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    icon: &str,
    label: &str,
    active: bool,
) -> egui::Response {
    let icon_font = FontId::new(13.0, egui::FontFamily::Name("icons".into()));
    let label_font = FontId::proportional(11.5);
    let icon_galley_tmp =
        ui.painter()
            .layout_no_wrap(icon.to_string(), icon_font.clone(), snap.foreground());
    let icon_bounds = galley_visual_bounds(&icon_galley_tmp);
    let label_galley_tmp =
        ui.painter()
            .layout_no_wrap(label.to_string(), label_font.clone(), snap.foreground());

    let pad_x = 6.0;
    let gap = 4.0;
    let total_w = pad_x + icon_bounds.width() + gap + label_galley_tmp.size().x + pad_x;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, 22.0), Sense::click());
    let cr = CornerRadius::same(snap.radius.min(4));
    let (bg, fg) = chip_colors(snap, active, resp.hovered());
    ui.painter().rect_filled(rect, cr, bg);

    let icon_galley = ui.painter().layout_no_wrap(icon.to_string(), icon_font, fg);
    let ib = galley_visual_bounds(&icon_galley);
    let icon_center = Pos2::new(rect.min.x + pad_x + ib.width() * 0.5, rect.center().y);
    ui.painter()
        .galley(icon_center - ib.center().to_vec2(), icon_galley, fg);

    let label_galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), label_font, fg);
    let lsize = label_galley.size();
    let label_pos = Pos2::new(
        rect.min.x + pad_x + ib.width() + gap,
        rect.center().y - lsize.y * 0.5,
    );
    ui.painter().galley(label_pos, label_galley, fg);
    resp
}

fn paint_tool_button(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    tool: Tool,
    active: bool,
    size: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let cr = CornerRadius::same(snap.radius.min(6));
    let (bg, fg) = chip_colors(snap, active, resp.hovered());
    ui.painter().rect_filled(rect, cr, bg);
    let icon_sz = (size * 0.53).clamp(14.0, 18.0);
    paint_centered_icon(ui.painter(), rect.center(), icons::tool(tool), icon_sz, fg);
    if matches!(tool, Tool::Geo(_)) {
        ui.painter()
            .circle_filled(Pos2::new(rect.max.x - 5.0, rect.max.y - 5.0), 1.6, fg);
    }
    resp
}

fn paint_image_tool_button(ui: &mut egui::Ui, snap: &ThemeSnapshot, size: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let cr = CornerRadius::same(snap.radius.min(6));
    let (bg, fg) = chip_colors(snap, false, resp.hovered());
    ui.painter().rect_filled(rect, cr, bg);
    let icon_sz = (size * 0.53).clamp(14.0, 18.0);
    paint_centered_icon(ui.painter(), rect.center(), icons::image(), icon_sz, fg);
    resp
}

pub fn show_zoom_pill(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    layout: &HudLayout,
) {
    let rtl = layout.rtl;
    let stacked = matches!(
        layout.tool_dock_mode,
        ToolDockMode::CenteredCompact | ToolDockMode::TwoRowCompact
    );
    let (anchor, offset) = if stacked {
        (
            Align2::CENTER_BOTTOM,
            Vec2::new(layout.center_shift_x, layout.zoom_stacked_y),
        )
    } else if rtl {
        (Align2::RIGHT_BOTTOM, Vec2::new(-14.0, -14.0))
    } else {
        (Align2::LEFT_BOTTOM, Vec2::new(14.0, -14.0))
    };
    let zoom_pct = app
        .doc
        .active_page()
        .map(|p| (p.camera.zoom * 100.0).round() as i32)
        .unwrap_or(100);

    let area_resp = egui::Area::new(Id::new("omadraw_zoom_pill"))
        .anchor(anchor, offset)
        .fade_in(false)
        .order(Order::Middle)
        .show(ctx, |ui| {
            let r = snap.radius.min(10);
            egui::Frame::NONE
                .fill(snap.surface_bg())
                .stroke(Stroke::new(1.0_f32, snap.surface_border()))
                .corner_radius(CornerRadius::same(r))
                .inner_margin(egui::Margin::symmetric(6, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 3.0;
                        if icon_chip(ui, snap, icons::minus(), 12.5, Vec2::new(22.0, 22.0), false)
                            .on_hover_text(format!("{} (-)", app.t("view.zoom_out")))
                            .clicked()
                        {
                            app.zoom_by(1.0 / 1.2);
                        }
                        if text_chip(ui, snap, &format!("{zoom_pct}%"), 38.0, false)
                            .on_hover_text(app.t("view.zoom_reset"))
                            .clicked()
                        {
                            app.zoom_reset();
                        }
                        if icon_chip(ui, snap, icons::plus(), 12.5, Vec2::new(22.0, 22.0), false)
                            .on_hover_text(format!("{} (+)", app.t("view.zoom_in")))
                            .clicked()
                        {
                            app.zoom_by(1.2);
                        }
                        ui.separator();
                        let grid_resp = if layout.zoom_compact {
                            icon_chip(
                                ui,
                                snap,
                                icons::grid(),
                                13.0,
                                Vec2::new(24.0, 22.0),
                                app.show_grid,
                            )
                            .on_hover_text(format!("{} (G)", app.t("view.toggle_grid")))
                        } else {
                            icon_label_chip(
                                ui,
                                snap,
                                icons::grid(),
                                &app.t("view.toggle_grid"),
                                app.show_grid,
                            )
                        };
                        if grid_resp.clicked() {
                            app.show_grid = !app.show_grid;
                        }

                        let map_resp = if layout.zoom_compact {
                            icon_chip(
                                ui,
                                snap,
                                icons::minimap(),
                                13.0,
                                Vec2::new(24.0, 22.0),
                                app.show_minimap,
                            )
                            .on_hover_text(format!("{} (M)", app.t("view.toggle_minimap")))
                        } else {
                            icon_label_chip(
                                ui,
                                snap,
                                icons::minimap(),
                                &app.t("view.toggle_minimap"),
                                app.show_minimap,
                            )
                        };
                        if map_resp.clicked() {
                            app.show_minimap = !app.show_minimap;
                        }

                        let cmt_resp = if layout.zoom_compact {
                            icon_chip(
                                ui,
                                snap,
                                icons::comment(),
                                13.0,
                                Vec2::new(24.0, 22.0),
                                app.show_comments,
                            )
                            .on_hover_text(app.t("comments.title"))
                        } else {
                            icon_label_chip(
                                ui,
                                snap,
                                icons::comment(),
                                &app.t("comments.title"),
                                app.show_comments,
                            )
                        };
                        if cmt_resp.clicked() {
                            app.show_comments = !app.show_comments;
                        }

                        if icon_chip(
                            ui,
                            snap,
                            icons::help(),
                            13.0,
                            Vec2::new(24.0, 22.0),
                            app.show_shortcuts,
                        )
                        .on_hover_text(app.t("shortcuts.title"))
                        .clicked()
                        {
                            app.show_shortcuts = !app.show_shortcuts;
                        }
                    });
                });
        });
    app.hud_rects.zoom_pill = Some(area_resp.response.rect);
}

pub fn show_comments_panel(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    layout: &HudLayout,
) {
    let side = if layout.rtl {
        egui::panel::Side::Left
    } else {
        egui::panel::Side::Right
    };
    let width = layout.comments_width.max(160.0);
    let panel_resp = SidePanel::new(side, "omadraw_comments_panel")
        .exact_width(width)
        .resizable(false)
        .frame(
            egui::Frame::NONE
                .fill(snap.surface_bg())
                .stroke(Stroke::new(1.0_f32, snap.surface_border()))
                .inner_margin(egui::Margin::same(12)),
        )
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(app.t("comments.title"))
                        .strong()
                        .size(15.0)
                        .color(snap.foreground()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("×").clicked() {
                        app.show_comments = false;
                    }
                    if style_chip(
                        ui,
                        snap,
                        &app.t(if app.comments_open_only {
                            "comments.open_only"
                        } else {
                            "comments.all"
                        }),
                        app.comments_open_only,
                    )
                    .clicked()
                    {
                        app.comments_open_only = !app.comments_open_only;
                    }
                });
            });
            ui.separator();

            let page_id = app.doc.active_page_id.clone();
            let matching_ids: Vec<String> = app
                .doc
                .comments
                .iter()
                .filter(|c| c.page_id == page_id && (!app.comments_open_only || !c.resolved))
                .map(|c| c.id.clone())
                .collect();

            if matching_ids.is_empty() {
                ui.add_space(12.0);
                ui.label(
                    RichText::new(app.t("comments.empty"))
                        .size(12.5)
                        .color(snap.readable_muted()),
                );
                return;
            }

            let mut toggle_resolve: Option<String> = None;
            let mut select_thread: Option<String> = None;

            egui::ScrollArea::vertical().show(ui, |ui| {
                for (idx, cid) in matching_ids.iter().enumerate() {
                    let Some(thread) = app.doc.comments.iter().find(|c| c.id == *cid) else {
                        continue;
                    };
                    let is_sel = app.selected_comment_id.as_deref() == Some(cid.as_str());
                    let card_frame = egui::Frame::NONE
                        .fill(snap.background())
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_sel {
                                snap.accent()
                            } else {
                                snap.surface_border()
                            },
                        ))
                        .corner_radius(chip_radius(snap))
                        .inner_margin(egui::Margin::same(8));

                    card_frame.show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    Button::new(RichText::new(format!("#{}", idx + 1)).color(
                                        if is_sel {
                                            snap.accent_foreground()
                                        } else {
                                            snap.foreground()
                                        },
                                    ))
                                    .fill(if is_sel {
                                        snap.accent()
                                    } else {
                                        snap.surface_bg()
                                    })
                                    .corner_radius(chip_radius(snap)),
                                )
                                .clicked()
                            {
                                select_thread = Some(cid.clone());
                            }
                            if thread.resolved {
                                ui.label(
                                    RichText::new(app.t("comments.resolved_badge"))
                                        .size(11.0)
                                        .color(snap.readable_muted()),
                                );
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let lbl = if thread.resolved {
                                        app.t("comments.reopen")
                                    } else {
                                        app.t("comments.resolve")
                                    };
                                    if ui.small_button(lbl).clicked() {
                                        toggle_resolve = Some(cid.clone());
                                    }
                                },
                            );
                        });
                        for msg in &thread.messages {
                            ui.label(
                                RichText::new(format!(
                                    "{}: {}",
                                    msg.author,
                                    app.display_str(&msg.text)
                                ))
                                .size(12.5)
                                .color(snap.foreground()),
                            );
                        }
                    });
                    ui.add_space(6.0);
                }
            });

            if let Some(cid) = select_thread {
                app.selected_comment_id = Some(cid.clone());
                app.open_comment_popover = Some(cid.clone());
                app.popover_reply_focus = true;
                if let Some(thread) = app.doc.comments.iter().find(|c| c.id == cid) {
                    let anchor = thread.anchor.clone();
                    if let Some(page) = app.doc.active_page_mut() {
                        let wp = comment_pin_world_pos(page, &anchor);
                        page.camera.x = wp[0];
                        page.camera.y = wp[1];
                    }
                }
            }
            if let Some(cid) = toggle_resolve {
                app.history.record(&app.doc);
                if let Some(thread) = app.doc.comments.iter_mut().find(|c| c.id == cid) {
                    thread.resolved = !thread.resolved;
                }
            }

            if let Some(sel_cid) = app.selected_comment_id.clone() {
                ui.separator();
                let placeholder = app.t("comments.reply_placeholder");
                ui.add(
                    TextEdit::singleline(&mut app.comment_draft)
                        .hint_text(placeholder)
                        .desired_width(f32::INFINITY),
                );
                let send_btn = Button::new(
                    RichText::new(app.t("comments.send")).color(snap.accent_foreground()),
                )
                .fill(snap.accent())
                .corner_radius(chip_radius(snap));
                if ui.add(send_btn).clicked() && !app.comment_draft.trim().is_empty() {
                    let text = app.comment_draft.trim().to_string();
                    app.comment_draft.clear();
                    app.history.record(&app.doc);
                    if let Some(thread) = app.doc.comments.iter_mut().find(|c| c.id == sel_cid) {
                        thread.messages.push(CommentMessage {
                            author: "user".into(),
                            text,
                            created_at: super::now_secs(),
                        });
                    }
                }
            }
        });
    app.hud_rects.comments_panel = Some(panel_resp.response.rect);
}

pub fn show_comment_popovers(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    vp: ViewportTransform,
) {
    if app.pending_comment.is_some() {
        show_pending_comment_popover(app, ctx, snap, vp);
    } else if app.open_comment_popover.is_some() {
        show_open_comment_popover(app, ctx, snap, vp);
    }
}

fn clamp_popover_pos(pin_screen: Pos2, card_size: Vec2, bounds: Rect) -> Pos2 {
    let margin = 12.0;
    let mut x = pin_screen.x + 18.0;
    if x + card_size.x > bounds.right() - margin {
        x = pin_screen.x - card_size.x - 18.0;
    }
    x = x.clamp(
        bounds.left() + margin,
        (bounds.right() - card_size.x - margin).max(bounds.left() + margin),
    );
    let y = (pin_screen.y - 14.0).clamp(
        bounds.top() + margin,
        (bounds.bottom() - card_size.y - margin).max(bounds.top() + margin),
    );
    Pos2::new(x, y)
}

fn show_pending_comment_popover(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    vp: ViewportTransform,
) {
    let Some(mut pc) = app.pending_comment.take() else {
        return;
    };
    let Some(page) = app.doc.active_page() else {
        return;
    };
    let wp = comment_pin_world_pos(page, &pc.anchor);
    let pin_screen = vp.world_to_screen(wp);
    let pos = clamp_popover_pos(pin_screen, Vec2::new(268.0, 122.0), vp.canvas_rect);

    let placeholder = app.t("comments.write_placeholder");
    let cancel_label = app.t("quit.cancel");
    let post_label = app.t("comments.post");
    let mut submit = false;
    let mut cancel = false;

    egui::Area::new(Id::new("omadraw_pending_comment_popover"))
        .fixed_pos(pos)
        .fade_in(false)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            panel_frame(snap).show(ui, |ui| {
                ui.set_width(248.0);
                let edit_resp = ui.add(
                    TextEdit::multiline(&mut pc.text)
                        .desired_rows(2)
                        .desired_width(244.0)
                        .hint_text(placeholder),
                );
                if pc.focus_requested {
                    edit_resp.request_focus();
                    pc.focus_requested = false;
                } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    cancel = true;
                } else if ctx.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift)
                    && (edit_resp.has_focus() || edit_resp.lost_focus())
                {
                    submit = true;
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let post_btn =
                            Button::new(RichText::new(&post_label).color(snap.accent_foreground()))
                                .fill(snap.accent())
                                .corner_radius(chip_radius(snap));
                        if ui.add(post_btn).clicked() {
                            submit = true;
                        }
                        if style_chip(ui, snap, &cancel_label, false).clicked() {
                            cancel = true;
                        }
                    });
                });
            });
        });

    if cancel {
        return;
    }
    if submit {
        let trimmed = pc.text.trim().to_string();
        if !trimmed.is_empty() {
            app.history.record(&app.doc);
            let cid = new_id("comment");
            let page_id = app.doc.active_page_id.clone();
            app.doc.comments.push(CommentThread {
                id: cid.clone(),
                page_id,
                anchor: pc.anchor,
                resolved: false,
                messages: vec![CommentMessage {
                    author: "user".into(),
                    text: trimmed,
                    created_at: super::now_secs(),
                }],
            });
            app.selected_comment_id = Some(cid.clone());
            app.open_comment_popover = Some(cid);
            app.popover_reply_focus = false;
            app.tool = Tool::Select;
        }
        return;
    }

    app.pending_comment = Some(pc);
}

fn show_open_comment_popover(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    vp: ViewportTransform,
) {
    let Some(cid) = app.open_comment_popover.clone() else {
        return;
    };
    let page_id = app.doc.active_page_id.clone();
    let Some((pin_idx, anchor, resolved, messages)) = app
        .doc
        .comments
        .iter()
        .filter(|c| c.page_id == page_id)
        .enumerate()
        .find(|(_, c)| c.id == cid)
        .map(|(i, c)| (i + 1, c.anchor.clone(), c.resolved, c.messages.clone()))
    else {
        app.open_comment_popover = None;
        return;
    };
    let Some(page) = app.doc.active_page() else {
        return;
    };
    let wp = comment_pin_world_pos(page, &anchor);
    let pin_screen = vp.world_to_screen(wp);
    let pos = clamp_popover_pos(pin_screen, Vec2::new(288.0, 210.0), vp.canvas_rect);

    let mut close_popover = false;
    let mut toggle_resolve = false;
    let mut delete_thread = false;
    let mut send_reply = false;
    let resolved_badge = app.t("comments.resolved_badge");
    let resolve_lbl = app.t(if resolved {
        "comments.reopen"
    } else {
        "comments.resolve"
    });
    let delete_lbl = app.t("edit.delete");
    let reply_placeholder = app.t("comments.reply_placeholder");
    let send_lbl = app.t("comments.send");

    egui::Area::new(Id::new("omadraw_thread_popover"))
        .fixed_pos(pos)
        .fade_in(false)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            panel_frame(snap).show(ui, |ui| {
                ui.set_width(284.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("#{pin_idx}"))
                            .strong()
                            .color(snap.accent()),
                    );
                    if resolved {
                        ui.label(
                            RichText::new(&resolved_badge)
                                .size(11.0)
                                .color(snap.readable_muted()),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button(icons::close()).clicked() {
                            close_popover = true;
                        }
                        if ui
                            .small_button(format!("{} {}", icons::trash(), delete_lbl))
                            .clicked()
                        {
                            delete_thread = true;
                        }
                        if ui
                            .small_button(format!("{} {}", icons::check(), resolve_lbl))
                            .clicked()
                        {
                            toggle_resolve = true;
                        }
                    });
                });
                ui.separator();

                egui::ScrollArea::vertical()
                    .max_height(150.0)
                    .show(ui, |ui| {
                        for msg in &messages {
                            ui.label(
                                RichText::new(format!(
                                    "{}: {}",
                                    msg.author,
                                    app.display_str(&msg.text)
                                ))
                                .size(12.5)
                                .color(snap.foreground()),
                            );
                            ui.add_space(2.0);
                        }
                    });

                ui.separator();
                ui.horizontal(|ui| {
                    let reply_resp = ui.add(
                        TextEdit::singleline(&mut app.comment_draft)
                            .hint_text(&reply_placeholder)
                            .desired_width(180.0),
                    );
                    if app.popover_reply_focus {
                        reply_resp.request_focus();
                        app.popover_reply_focus = false;
                    } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        close_popover = true;
                    } else if ctx.input(|i| i.key_pressed(egui::Key::Enter) && !i.modifiers.shift)
                        && (reply_resp.has_focus() || reply_resp.lost_focus())
                    {
                        send_reply = true;
                    }
                    let send_btn = Button::new(
                        RichText::new(format!("{} {}", icons::send(), send_lbl))
                            .color(snap.accent_foreground()),
                    )
                    .fill(snap.accent())
                    .corner_radius(chip_radius(snap));
                    if ui.add(send_btn).clicked() {
                        send_reply = true;
                    }
                });
            });
        });

    if delete_thread {
        app.history.record(&app.doc);
        app.doc.comments.retain(|c| c.id != cid);
        app.open_comment_popover = None;
        if app.selected_comment_id.as_deref() == Some(cid.as_str()) {
            app.selected_comment_id = None;
        }
        return;
    }
    if toggle_resolve {
        app.history.record(&app.doc);
        if let Some(t) = app.doc.comments.iter_mut().find(|c| c.id == cid) {
            t.resolved = !t.resolved;
        }
    }
    if send_reply && !app.comment_draft.trim().is_empty() {
        let text = app.comment_draft.trim().to_string();
        app.comment_draft.clear();
        app.history.record(&app.doc);
        if let Some(t) = app.doc.comments.iter_mut().find(|c| c.id == cid) {
            t.messages.push(CommentMessage {
                author: "user".into(),
                text,
                created_at: super::now_secs(),
            });
        }
        app.popover_reply_focus = true;
    }
    if close_popover {
        app.open_comment_popover = None;
    }
}

pub fn show_shortcuts_modal(app: &mut OmadrawApp, ctx: &egui::Context, snap: &ThemeSnapshot) {
    let screen = ctx.screen_rect();
    egui::Area::new(Id::new("omadraw_shortcuts_backdrop"))
        .fixed_pos(screen.min)
        .fade_in(false)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            ui.painter().rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(0, 0, 0, 145),
            );
        });

    let modal_w = (screen.width() - 48.0).clamp(260.0, 640.0);
    let max_body_h = (screen.height() - 120.0).max(120.0);

    egui::Area::new(Id::new("omadraw_shortcuts_modal"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fade_in(false)
        .order(Order::Tooltip)
        .show(ctx, |ui| {
            let r = snap.radius.min(12);
            egui::Frame::NONE
                .fill(snap.surface_bg())
                .stroke(Stroke::new(1.5_f32, snap.surface_border()))
                .corner_radius(CornerRadius::same(r))
                .inner_margin(egui::Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width(modal_w);
                    ui.spacing_mut().item_spacing.x = 16.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(app.t("shortcuts.title"))
                                .strong()
                                .size(17.0)
                                .color(snap.foreground()),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    Button::new(
                                        RichText::new(app.t("shortcuts.close"))
                                            .color(snap.foreground()),
                                    )
                                    .fill(snap.background())
                                    .stroke(Stroke::new(1.0_f32, snap.surface_border()))
                                    .corner_radius(chip_radius(snap)),
                                )
                                .clicked()
                            {
                                app.show_shortcuts = false;
                            }
                        });
                    });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height(max_body_h)
                        .show(ui, |ui| {
                            let render_entry =
                                |ui: &mut egui::Ui, entry: &super::shortcuts::ShortcutDoc| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(app.t(entry.action_key))
                                                .size(12.5)
                                                .color(snap.foreground()),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(entry.keys)
                                                        .monospace()
                                                        .size(11.5)
                                                        .color(snap.accent()),
                                                );
                                            },
                                        );
                                    });
                                };

                            if modal_w >= 520.0 {
                                ui.columns(2, |cols| {
                                    let mid = SHORTCUT_DOCS.len().div_ceil(2);
                                    for (col_idx, slice) in
                                        [&SHORTCUT_DOCS[..mid], &SHORTCUT_DOCS[mid..]]
                                            .iter()
                                            .enumerate()
                                    {
                                        let col = &mut cols[col_idx];
                                        for entry in *slice {
                                            render_entry(col, entry);
                                        }
                                    }
                                });
                            } else {
                                ui.vertical(|ui| {
                                    for entry in SHORTCUT_DOCS {
                                        render_entry(ui, entry);
                                    }
                                });
                            }
                        });
                });
        });
}

pub(crate) struct ParsedMnemonic {
    pub plain: String,
    pub mnemonic_char: Option<char>,
    pub underline_byte_index: Option<usize>,
}

/// Parses a Qt-style `&Save` / `&&` mnemonic label into plain text, access key, and underline byte offset.
pub(crate) fn parse_mnemonic(raw: &str) -> ParsedMnemonic {
    let mut plain = String::with_capacity(raw.len());
    let mut mnemonic_char = None;
    let mut underline_byte_index = None;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if let Some(next) = chars.next() {
                if next == '&' {
                    plain.push('&');
                } else {
                    if mnemonic_char.is_none() && !next.is_whitespace() {
                        mnemonic_char = next.to_uppercase().next();
                        underline_byte_index = Some(plain.len());
                    }
                    plain.push(next);
                }
            }
        } else {
            plain.push(c);
        }
    }
    ParsedMnemonic {
        plain,
        mnemonic_char,
        underline_byte_index,
    }
}

fn lerp_color32(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| -> u8 {
        ((x as f32) + ((y as f32) - (x as f32)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

fn shade_color32(c: Color32, factor: f32) -> Color32 {
    if factor >= 1.0 {
        lerp_color32(c, Color32::WHITE, (factor - 1.0).clamp(0.0, 1.0))
    } else {
        lerp_color32(Color32::BLACK, c, factor.clamp(0.0, 1.0))
    }
}

fn build_square_dialog_label_galley(
    ui: &egui::Ui,
    app: &OmadrawApp,
    parsed: &ParsedMnemonic,
    color: Color32,
    rtl: bool,
) -> std::sync::Arc<egui::Galley> {
    let font = FontId::monospace(12.5);
    if rtl {
        return ui
            .painter()
            .layout_no_wrap(app.display_str(&parsed.plain), font, color);
    }
    let mut job = egui::text::LayoutJob::default();
    let base_fmt = egui::TextFormat {
        font_id: font.clone(),
        color,
        ..Default::default()
    };
    if let Some(byte_idx) = parsed.underline_byte_index {
        if let Some(ch) = parsed.plain[byte_idx..].chars().next() {
            let end_idx = byte_idx + ch.len_utf8();
            if byte_idx > 0 {
                job.append(&parsed.plain[..byte_idx], 0.0, base_fmt.clone());
            }
            let mut underlined = base_fmt.clone();
            underlined.underline = Stroke::new(1.0_f32, color);
            job.append(&parsed.plain[byte_idx..end_idx], 0.0, underlined);
            if end_idx < parsed.plain.len() {
                job.append(&parsed.plain[end_idx..], 0.0, base_fmt);
            }
            return ui.fonts(|f| f.layout_job(job));
        }
    }
    ui.painter()
        .layout_no_wrap(parsed.plain.clone(), font, color)
}

#[allow(clippy::too_many_arguments)]
fn square_dialog_button(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    dialog_bg: Color32,
    galley: std::sync::Arc<egui::Galley>,
    size: Vec2,
    primary: bool,
    focused: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let cr = CornerRadius::same(snap.radius.min(4));
    let pressed = resp.is_pointer_button_down_on();
    let hovered = resp.hovered();

    let fill = if primary {
        let base = snap.accent();
        if pressed {
            shade_color32(base, 0.85)
        } else if hovered {
            shade_color32(base, 1.10)
        } else {
            base
        }
    } else if pressed {
        lerp_color32(
            dialog_bg,
            snap.foreground(),
            if snap.light { 0.14 } else { 0.12 },
        )
    } else if hovered {
        lerp_color32(dialog_bg, snap.foreground(), 0.08)
    } else {
        lerp_color32(dialog_bg, snap.foreground(), 0.04)
    };

    let (border_w, border_col) = if focused {
        (1.25_f32, snap.foreground())
    } else if primary {
        (1.0_f32, shade_color32(snap.accent(), 0.88))
    } else {
        (
            1.0_f32,
            lerp_color32(
                dialog_bg,
                snap.foreground(),
                if snap.light { 0.24 } else { 0.22 },
            ),
        )
    };

    ui.painter().rect_filled(rect, cr, fill);
    ui.painter().rect_stroke(
        rect,
        cr,
        Stroke::new(border_w, border_col),
        StrokeKind::Inside,
    );

    let gsize = galley.size();
    let text_color = if primary {
        snap.accent_foreground()
    } else {
        snap.foreground()
    };
    let pos = Pos2::new(
        rect.center().x - gsize.x * 0.5,
        rect.center().y - gsize.y * 0.5,
    );
    ui.painter().galley(pos, galley, text_color);
    resp
}

pub fn show_quit_confirm_modal(app: &mut OmadrawApp, ctx: &egui::Context, snap: &ThemeSnapshot) {
    let screen = ctx.screen_rect();
    let bg = snap.background();
    egui::Area::new(Id::new("omadraw_quit_backdrop"))
        .fixed_pos(screen.min)
        .fade_in(false)
        .order(Order::Foreground)
        .show(ctx, |ui| {
            ui.allocate_rect(screen, Sense::click_and_drag());
            ui.painter().rect_filled(
                screen,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(bg.r(), bg.g(), bg.b(), 204),
            );
        });

    let dialog_bg = if snap.light {
        Color32::WHITE
    } else {
        snap.color("dark_background")
            .unwrap_or_else(|| shade_color32(bg, 0.78))
    };
    let dialog_border = lerp_color32(
        dialog_bg,
        snap.foreground(),
        if snap.light { 0.18 } else { 0.16 },
    );

    let rtl = app.translator.is_rtl();
    let cancel_parsed = parse_mnemonic(&app.translator.tr("quit.cancel_btn"));
    let discard_parsed = parse_mnemonic(&app.translator.tr("quit.discard_btn"));
    let save_parsed = parse_mnemonic(&app.translator.tr("quit.save_btn"));

    let mut pad_x = 16.0_f32;
    let mut min_btn_w = 88.0_f32;
    let btn_h = 34.0_f32;
    let mut gap = 8.0_f32;

    let measure_plain = |parsed: &ParsedMnemonic| -> f32 {
        let txt = if rtl {
            app.display_str(&parsed.plain)
        } else {
            parsed.plain.clone()
        };
        ctx.fonts(|f| {
            f.layout_no_wrap(txt, FontId::monospace(12.5), Color32::WHITE)
                .size()
                .x
        })
    };
    let lw_cancel = measure_plain(&cancel_parsed);
    let lw_discard = measure_plain(&discard_parsed);
    let lw_save = measure_plain(&save_parsed);

    let natural_w_for = |lw: f32, px: f32, mw: f32| (lw + 2.0 * px).max(mw);
    let natural_row_w = natural_w_for(lw_cancel, pad_x, min_btn_w)
        + natural_w_for(lw_discard, pad_x, min_btn_w)
        + natural_w_for(lw_save, pad_x, min_btn_w)
        + 2.0 * gap;

    let max_dialog_w = (screen.width() - 48.0).max(260.0);
    let dialog_w = (natural_row_w + 40.0).max(420.0).min(max_dialog_w);
    let inner_w = (dialog_w - 40.0).max(220.0);

    if natural_row_w > inner_w {
        min_btn_w = 0.0;
        let tight_row = (lw_cancel + lw_discard + lw_save) + 6.0 * pad_x + 2.0 * gap;
        if tight_row > inner_w {
            gap = 6.0;
            let avail_for_pad = (inner_w - (lw_cancel + lw_discard + lw_save) - 2.0 * gap).max(0.0);
            pad_x = (avail_for_pad / 6.0).clamp(4.0, 16.0);
        }
    }

    let mut w_cancel = natural_w_for(lw_cancel, pad_x, min_btn_w);
    let mut w_discard = natural_w_for(lw_discard, pad_x, min_btn_w);
    let mut w_save = natural_w_for(lw_save, pad_x, min_btn_w);
    let total_w = w_cancel + w_discard + w_save + 2.0 * gap;
    if total_w > inner_w {
        let scale = ((inner_w - 2.0 * gap).max(90.0)) / (w_cancel + w_discard + w_save).max(1.0);
        w_cancel = (w_cancel * scale).floor();
        w_discard = (w_discard * scale).floor();
        w_save = (w_save * scale).floor();
    }
    let actual_row_w = w_cancel + w_discard + w_save + 2.0 * gap;

    let mut action_cancel = false;
    let mut action_discard = false;
    let mut action_save = false;
    let mut btn_rects = [Rect::NOTHING; 3];

    egui::Area::new(Id::new("omadraw_quit_confirm"))
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .fade_in(false)
        .order(Order::Tooltip)
        .show(ctx, |ui| {
            let r = snap.radius.min(6);
            egui::Frame::NONE
                .fill(dialog_bg)
                .stroke(Stroke::new(1.0_f32, dialog_border))
                .corner_radius(CornerRadius::same(r))
                .inner_margin(egui::Margin::same(20))
                .show(ui, |ui| {
                    ui.set_width(inner_w);
                    ui.label(
                        RichText::new(app.t("quit.title"))
                            .font(FontId::new(
                                16.0,
                                egui::FontFamily::Name("mono_bold".into()),
                            ))
                            .color(snap.foreground()),
                    );
                    ui.add_space(12.0);
                    let fname = app.display_doc_filename();
                    ui.add(
                        egui::Label::new(
                            RichText::new(app.t_args("quit.message", &[&fname]))
                                .font(FontId::monospace(13.0))
                                .color(snap.foreground()),
                        )
                        .wrap(),
                    );
                    ui.add_space(24.0);

                    let cancel_galley = build_square_dialog_label_galley(
                        ui,
                        app,
                        &cancel_parsed,
                        snap.foreground(),
                        rtl,
                    );
                    let discard_galley = build_square_dialog_label_galley(
                        ui,
                        app,
                        &discard_parsed,
                        snap.foreground(),
                        rtl,
                    );
                    let save_galley = build_square_dialog_label_galley(
                        ui,
                        app,
                        &save_parsed,
                        snap.accent_foreground(),
                        rtl,
                    );

                    let focus_idx = app.quit_confirm_index.min(2);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        if !rtl {
                            let lead = (inner_w - actual_row_w).max(0.0);
                            if lead > 0.0 {
                                ui.add_space(lead);
                            }
                            let c_resp = square_dialog_button(
                                ui,
                                snap,
                                dialog_bg,
                                cancel_galley,
                                Vec2::new(w_cancel, btn_h),
                                false,
                                focus_idx == 0,
                            );
                            btn_rects[0] = c_resp.rect;
                            if c_resp.clicked() {
                                app.quit_confirm_index = 0;
                                action_cancel = true;
                            }

                            let d_resp = square_dialog_button(
                                ui,
                                snap,
                                dialog_bg,
                                discard_galley,
                                Vec2::new(w_discard, btn_h),
                                false,
                                focus_idx == 1,
                            );
                            btn_rects[1] = d_resp.rect;
                            if d_resp.clicked() {
                                app.quit_confirm_index = 1;
                                action_discard = true;
                            }

                            let s_resp = square_dialog_button(
                                ui,
                                snap,
                                dialog_bg,
                                save_galley,
                                Vec2::new(w_save, btn_h),
                                true,
                                focus_idx == 2,
                            );
                            btn_rects[2] = s_resp.rect;
                            if s_resp.clicked() {
                                app.quit_confirm_index = 2;
                                action_save = true;
                            }
                        } else {
                            let s_resp = square_dialog_button(
                                ui,
                                snap,
                                dialog_bg,
                                save_galley,
                                Vec2::new(w_save, btn_h),
                                true,
                                focus_idx == 2,
                            );
                            btn_rects[2] = s_resp.rect;
                            if s_resp.clicked() {
                                app.quit_confirm_index = 2;
                                action_save = true;
                            }

                            let d_resp = square_dialog_button(
                                ui,
                                snap,
                                dialog_bg,
                                discard_galley,
                                Vec2::new(w_discard, btn_h),
                                false,
                                focus_idx == 1,
                            );
                            btn_rects[1] = d_resp.rect;
                            if d_resp.clicked() {
                                app.quit_confirm_index = 1;
                                action_discard = true;
                            }

                            let c_resp = square_dialog_button(
                                ui,
                                snap,
                                dialog_bg,
                                cancel_galley,
                                Vec2::new(w_cancel, btn_h),
                                false,
                                focus_idx == 0,
                            );
                            btn_rects[0] = c_resp.rect;
                            if c_resp.clicked() {
                                app.quit_confirm_index = 0;
                                action_cancel = true;
                            }
                        }
                    });
                });
        });

    app.hud_rects.quit_confirm_buttons = Some(btn_rects);
    if action_cancel {
        app.cancel_unsaved_confirm();
    } else if action_discard {
        app.discard_unsaved_confirm(ctx);
    } else if action_save {
        app.save_unsaved_confirm(ctx);
    }
}

pub fn show_toast(
    _app: &OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    layout: &HudLayout,
    message: &str,
    is_error: bool,
) {
    let max_w = (layout.avail_w - 32.0).max(160.0);
    egui::Area::new(Id::new("omadraw_toast"))
        .anchor(
            Align2::CENTER_BOTTOM,
            Vec2::new(layout.center_shift_x, -layout.bottom_clearance),
        )
        .fade_in(false)
        .order(Order::Tooltip)
        .show(ctx, |ui| {
            let border = if is_error {
                snap.palette_color(PaletteColor::Red)
            } else {
                snap.accent()
            };
            egui::Frame::NONE
                .fill(snap.surface_bg())
                .stroke(Stroke::new(1.2_f32, border))
                .corner_radius(chip_radius(snap))
                .inner_margin(egui::Margin::symmetric(14, 7))
                .show(ui, |ui| {
                    ui.set_max_width(max_w);
                    ui.label(RichText::new(message).size(12.5).color(snap.foreground()));
                });
        });
}

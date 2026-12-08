use egui::{
    Align2, Button, Color32, CornerRadius, FontId, Id, Order, Pos2, Rect, RichText, Sense,
    SidePanel, Stroke, StrokeKind, TextEdit, Vec2, ViewportCommand,
};

use crate::model::geometry::{AlignOp, Axis, ZOrderOp};
use crate::model::{
    new_id, CommentMessage, CommentThread, DashStyle, FillStyle, FontFamily, GeoKind, Page,
    PaletteColor, StrokeSize,
};
use crate::omarchy::ThemeSnapshot;
use crate::render::{comment_pin_world_pos, ViewportTransform};

use super::shortcuts::{Tool, SHORTCUT_DOCS};
use super::OmadrawApp;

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
        MainMenuAction::New => app.new_document(),
        MainMenuAction::Open => app.trigger_open(ctx),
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
) -> egui::Response {
    let width = ui.available_width().max(185.0);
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
    let label_galley = ui
        .painter()
        .layout_no_wrap(label, FontId::proportional(13.0), fg);
    let label_pos = Pos2::new(
        rect.min.x + 8.0,
        rect.center().y - label_galley.size().y * 0.5,
    );
    ui.painter().galley(label_pos, label_galley, fg);

    if !shortcut.is_empty() {
        let sc_col = snap.readable_muted();
        let sc_galley =
            ui.painter()
                .layout_no_wrap(shortcut.to_string(), FontId::proportional(11.0), sc_col);
        let sc_pos = Pos2::new(
            rect.max.x - 8.0 - sc_galley.size().x,
            rect.center().y - sc_galley.size().y * 0.5,
        );
        ui.painter().galley(sc_pos, sc_galley, sc_col);
    }

    resp
}

pub fn show_top_bar(app: &mut OmadrawApp, ctx: &egui::Context, snap: &ThemeSnapshot, rtl: bool) {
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

    egui::Area::new(Id::new("omadraw_top_bar"))
        .anchor(anchor, offset)
        .fade_in(false)
        .order(Order::Middle)
        .show(ctx, |ui| {
            panel_frame(snap).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    if ui
                        .add(
                            Button::new(
                                RichText::new(format!("{}  {}", icons::menu(), app.t("file.menu")))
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

                    let page_name = app
                        .doc
                        .active_page()
                        .map(|p| app.display_str(&p.name))
                        .unwrap_or_else(|| "Page 1".into());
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

                    ui.separator();

                    let title = app.display_doc_name();
                    ui.label(
                        RichText::new(app.display_str(&title))
                            .strong()
                            .size(13.5)
                            .color(snap.foreground()),
                    );

                    if app.history.is_dirty(&app.doc) {
                        let badge = app.t("file.unsaved_badge");
                        ui.label(
                            RichText::new(format!("• {badge}"))
                                .size(11.5)
                                .color(snap.accent()),
                        );
                    }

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
                });
            });
        });

    if app.show_menu {
        let menu_offset = if rtl {
            Vec2::new(-14.0, 56.0)
        } else {
            Vec2::new(14.0, 56.0)
        };
        egui::Area::new(Id::new("omadraw_main_menu"))
            .anchor(anchor, menu_offset)
            .fade_in(false)
            .order(Order::Foreground)
            .show(ctx, |ui| {
                panel_frame(snap).show(ui, |ui| {
                    ui.set_min_width(210.0);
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
    }

    if app.show_page_menu {
        let page_offset = if rtl {
            Vec2::new(-90.0, 56.0)
        } else {
            Vec2::new(90.0, 56.0)
        };
        egui::Area::new(Id::new("omadraw_page_menu"))
            .anchor(anchor, page_offset)
            .fade_in(false)
            .order(Order::Foreground)
            .show(ctx, |ui| {
                panel_frame(snap).show(ui, |ui| {
                    ui.set_min_width(190.0);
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

pub fn show_style_inspector(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    rtl: bool,
) {
    let anchor = if rtl {
        Align2::LEFT_TOP
    } else {
        Align2::RIGHT_TOP
    };
    let comments_shift = if app.show_comments { 294.0 } else { 0.0 };
    let offset = if rtl {
        Vec2::new(14.0 + comments_shift, 14.0)
    } else {
        Vec2::new(-14.0 - comments_shift, 14.0)
    };

    egui::Area::new(Id::new("omadraw_style_inspector"))
        .anchor(anchor, offset)
        .fade_in(false)
        .order(Order::Middle)
        .show(ctx, |ui| {
            panel_frame(snap).show(ui, |ui| {
                ui.set_max_width(226.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let mut style_changed = false;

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
                                let (rect, resp) =
                                    ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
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
                                    app.current_style.color = pc;
                                    style_changed = true;
                                }
                            }
                        });
                    }

                    // Fill
                    ui.label(
                        RichText::new(app.t("style.fill"))
                            .size(11.5)
                            .color(snap.readable_muted()),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (f, key) in [
                            (FillStyle::None, "style.fill.none"),
                            (FillStyle::Semi, "style.fill.semi"),
                            (FillStyle::Solid, "style.fill.solid"),
                            (FillStyle::Pattern, "style.fill.pattern"),
                        ] {
                            let active = app.current_style.fill == f;
                            if style_chip(ui, snap, &app.t(key), active).clicked() {
                                app.current_style.fill = f;
                                style_changed = true;
                            }
                        }
                    });

                    // Dash
                    ui.label(
                        RichText::new(app.t("style.dash"))
                            .size(11.5)
                            .color(snap.readable_muted()),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (d, key) in [
                            (DashStyle::Draw, "style.dash.draw"),
                            (DashStyle::Solid, "style.dash.solid"),
                            (DashStyle::Dashed, "style.dash.dashed"),
                            (DashStyle::Dotted, "style.dash.dotted"),
                        ] {
                            let active = app.current_style.dash == d;
                            if style_chip(ui, snap, &app.t(key), active).clicked() {
                                app.current_style.dash = d;
                                style_changed = true;
                            }
                        }
                    });

                    // Size
                    ui.label(
                        RichText::new(app.t("style.size"))
                            .size(11.5)
                            .color(snap.readable_muted()),
                    );
                    ui.horizontal(|ui| {
                        for (sz, lbl) in [
                            (StrokeSize::S, "S"),
                            (StrokeSize::M, "M"),
                            (StrokeSize::L, "L"),
                            (StrokeSize::XL, "XL"),
                        ] {
                            let active = app.current_style.size == sz;
                            if style_chip(ui, snap, lbl, active).clicked() {
                                app.current_style.size = sz;
                                style_changed = true;
                            }
                        }
                    });

                    // Font
                    ui.label(
                        RichText::new(app.t("style.font"))
                            .size(11.5)
                            .color(snap.readable_muted()),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (ff, key) in [
                            (FontFamily::Draw, "style.font.draw"),
                            (FontFamily::Sans, "style.font.sans"),
                            (FontFamily::Serif, "style.font.serif"),
                            (FontFamily::Mono, "style.font.mono"),
                        ] {
                            let active = app.current_style.font == ff;
                            if style_chip(ui, snap, &app.t(key), active).clicked() {
                                app.current_style.font = ff;
                                style_changed = true;
                            }
                        }
                    });

                    if style_changed {
                        app.apply_style_to_selected();
                    }

                    // Contextual selection actions
                    if !app.selected_ids.is_empty() {
                        ui.separator();
                        let sel_n = app.selected_ids.len() as i64;
                        ui.label(
                            RichText::new(app.t_n("status.selected_count", sel_n))
                                .size(11.5)
                                .color(snap.accent()),
                        );
                        ui.horizontal_wrapped(|ui| {
                            if sel_n >= 2
                                && style_chip(ui, snap, &app.t("edit.group"), false).clicked()
                            {
                                app.group_selected();
                            }
                            if style_chip(ui, snap, &app.t("edit.bring_to_front"), false).clicked()
                            {
                                app.apply_z_order(ZOrderOp::Front);
                            }
                            if style_chip(ui, snap, &app.t("edit.send_to_back"), false).clicked() {
                                app.apply_z_order(ZOrderOp::Back);
                            }
                            if sel_n >= 2
                                && style_chip(ui, snap, &app.t("edit.align_left"), false).clicked()
                            {
                                app.align_selected(AlignOp::Left);
                            }
                            if sel_n >= 2
                                && style_chip(ui, snap, &app.t("edit.align_center"), false)
                                    .clicked()
                            {
                                app.align_selected(AlignOp::CenterX);
                            }
                            if sel_n >= 3
                                && style_chip(ui, snap, &app.t("edit.distribute_h"), false)
                                    .clicked()
                            {
                                app.distribute_selected(Axis::Horizontal);
                            }
                            if style_chip(ui, snap, &app.t("edit.lock"), false).clicked() {
                                app.toggle_lock_selected();
                            }
                            if style_chip(ui, snap, &app.t("edit.delete"), false).clicked() {
                                app.delete_selected();
                            }
                        });
                    }
                });
            });
        });
}

fn style_chip(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    label: &str,
    active: bool,
) -> egui::Response {
    let text = RichText::new(label).size(11.5).color(if active {
        snap.accent_foreground()
    } else {
        snap.foreground()
    });
    let btn = Button::new(text)
        .fill(if active {
            snap.accent()
        } else {
            snap.background()
        })
        .corner_radius(CornerRadius::same(snap.radius.min(4)));
    ui.add(btn)
}

pub fn show_bottom_dock(app: &mut OmadrawApp, ctx: &egui::Context, snap: &ThemeSnapshot) {
    if app.show_geo_picker {
        egui::Area::new(Id::new("omadraw_geo_picker"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(60.0, -68.0))
            .fade_in(false)
            .order(Order::Foreground)
            .show(ctx, |ui| {
                panel_frame(snap).show(ui, |ui| {
                    ui.horizontal(|ui| {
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

    egui::Area::new(Id::new("omadraw_tool_dock"))
        .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -14.0))
        .fade_in(false)
        .order(Order::Middle)
        .show(ctx, |ui| {
            panel_frame(snap).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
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

                    for (t, key) in tools {
                        let active = match (app.tool, t) {
                            (Tool::Geo(_), Tool::Geo(_)) => true,
                            _ => app.tool == t,
                        };
                        let resp = paint_tool_button(ui, snap, t, active);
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
                    }

                    ui.separator();
                    // Image insert button
                    let img_btn = paint_image_tool_button(ui, snap);
                    let img_tip = app.t("tool.image");
                    if img_btn.on_hover_text(img_tip).clicked() {
                        app.trigger_insert_image(ctx);
                    }
                });
            });
        });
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
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    let cr = CornerRadius::same(snap.radius.min(6));
    let (bg, fg) = chip_colors(snap, active, resp.hovered());
    ui.painter().rect_filled(rect, cr, bg);
    paint_centered_icon(ui.painter(), rect.center(), icons::tool(tool), 18.0, fg);
    if matches!(tool, Tool::Geo(_)) {
        ui.painter()
            .circle_filled(Pos2::new(rect.max.x - 5.0, rect.max.y - 5.0), 1.6, fg);
    }
    resp
}

fn paint_image_tool_button(ui: &mut egui::Ui, snap: &ThemeSnapshot) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    let cr = CornerRadius::same(snap.radius.min(6));
    let (bg, fg) = chip_colors(snap, false, resp.hovered());
    ui.painter().rect_filled(rect, cr, bg);
    paint_centered_icon(ui.painter(), rect.center(), icons::image(), 18.0, fg);
    resp
}

pub fn show_zoom_pill(app: &mut OmadrawApp, ctx: &egui::Context, snap: &ThemeSnapshot, rtl: bool) {
    let anchor = if rtl {
        Align2::RIGHT_BOTTOM
    } else {
        Align2::LEFT_BOTTOM
    };
    let offset = if rtl {
        Vec2::new(-14.0, -14.0)
    } else {
        Vec2::new(14.0, -14.0)
    };
    let zoom_pct = app
        .doc
        .active_page()
        .map(|p| (p.camera.zoom * 100.0).round() as i32)
        .unwrap_or(100);

    egui::Area::new(Id::new("omadraw_zoom_pill"))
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
                            .clicked()
                        {
                            app.zoom_by(1.2);
                        }
                        ui.separator();
                        if icon_label_chip(
                            ui,
                            snap,
                            icons::grid(),
                            &app.t("view.toggle_grid"),
                            app.show_grid,
                        )
                        .clicked()
                        {
                            app.show_grid = !app.show_grid;
                        }
                        if icon_label_chip(
                            ui,
                            snap,
                            icons::minimap(),
                            &app.t("view.toggle_minimap"),
                            app.show_minimap,
                        )
                        .clicked()
                        {
                            app.show_minimap = !app.show_minimap;
                        }
                        if icon_label_chip(
                            ui,
                            snap,
                            icons::comment(),
                            &app.t("comments.title"),
                            app.show_comments,
                        )
                        .clicked()
                        {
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
}

pub fn show_comments_panel(
    app: &mut OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    rtl: bool,
) {
    let side = if rtl {
        egui::panel::Side::Left
    } else {
        egui::panel::Side::Right
    };
    SidePanel::new(side, "omadraw_comments_panel")
        .default_width(280.0)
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
                    ui.set_min_width(640.0);
                    ui.spacing_mut().item_spacing.x = 24.0;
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
                    ui.columns(2, |cols| {
                        let mid = SHORTCUT_DOCS.len().div_ceil(2);
                        for (col_idx, slice) in [&SHORTCUT_DOCS[..mid], &SHORTCUT_DOCS[mid..]]
                            .iter()
                            .enumerate()
                        {
                            let col = &mut cols[col_idx];
                            for entry in *slice {
                                col.horizontal(|ui| {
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
                            }
                        }
                    });
                });
        });
}

pub fn show_quit_confirm_modal(app: &mut OmadrawApp, ctx: &egui::Context, snap: &ThemeSnapshot) {
    let screen = ctx.screen_rect();
    egui::Area::new(Id::new("omadraw_quit_backdrop"))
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

    egui::Area::new(Id::new("omadraw_quit_confirm"))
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
                    ui.set_min_width(340.0);
                    ui.label(
                        RichText::new(app.t("quit.title"))
                            .strong()
                            .size(16.0)
                            .color(snap.foreground()),
                    );
                    ui.add_space(6.0);
                    let name = app.display_doc_name();
                    ui.label(
                        RichText::new(app.t_args("quit.message", &[&name]))
                            .size(13.0)
                            .color(snap.foreground()),
                    );
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        let focus_idx = app.quit_confirm_index.min(2);
                        let save_resp = ui.add(
                            Button::new(
                                RichText::new(format!("{} (S)", app.t("quit.save")))
                                    .color(snap.accent_foreground()),
                            )
                            .fill(snap.accent())
                            .stroke(Stroke::new(
                                if focus_idx == 0 { 2.0_f32 } else { 0.0_f32 },
                                snap.foreground(),
                            ))
                            .corner_radius(chip_radius(snap)),
                        );
                        if save_resp.hovered() {
                            app.quit_confirm_index = 0;
                        }
                        if save_resp.clicked() {
                            app.pending_close_confirm = false;
                            app.trigger_save_and_quit(ctx);
                        }

                        let discard_resp = ui.add(
                            Button::new(
                                RichText::new(format!("{} (D)", app.t("quit.discard")))
                                    .color(snap.foreground()),
                            )
                            .fill(if focus_idx == 1 {
                                snap.selection()
                            } else {
                                snap.background()
                            })
                            .stroke(Stroke::new(
                                if focus_idx == 1 { 1.5_f32 } else { 1.0_f32 },
                                if focus_idx == 1 {
                                    snap.accent()
                                } else {
                                    snap.palette_color(PaletteColor::Red)
                                },
                            ))
                            .corner_radius(chip_radius(snap)),
                        );
                        if discard_resp.hovered() {
                            app.quit_confirm_index = 1;
                        }
                        if discard_resp.clicked() {
                            app.pending_close_confirm = false;
                            app.allow_close_once = true;
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }

                        let cancel_resp = ui.add(
                            Button::new(
                                RichText::new(format!("{} (Esc)", app.t("quit.cancel")))
                                    .color(snap.foreground()),
                            )
                            .fill(if focus_idx == 2 {
                                snap.selection()
                            } else {
                                snap.background()
                            })
                            .stroke(Stroke::new(
                                if focus_idx == 2 { 1.5_f32 } else { 1.0_f32 },
                                if focus_idx == 2 {
                                    snap.accent()
                                } else {
                                    snap.surface_border()
                                },
                            ))
                            .corner_radius(chip_radius(snap)),
                        );
                        if cancel_resp.hovered() {
                            app.quit_confirm_index = 2;
                        }
                        if cancel_resp.clicked() {
                            app.pending_close_confirm = false;
                        }
                    });
                });
        });
}

pub fn show_toast(
    _app: &OmadrawApp,
    ctx: &egui::Context,
    snap: &ThemeSnapshot,
    message: &str,
    is_error: bool,
) {
    egui::Area::new(Id::new("omadraw_toast"))
        .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -68.0))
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
                    ui.label(RichText::new(message).size(12.5).color(snap.foreground()));
                });
        });
}

use egui::{
    epaint::PathShape, Align2, Button, Color32, CornerRadius, FontId, Id, Order, Pos2, Rect,
    RichText, Sense, SidePanel, Stroke, StrokeKind, TextEdit, Vec2, ViewportCommand,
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

fn menu_item(ui: &mut egui::Ui, snap: &ThemeSnapshot, label: String, shortcut: &str) -> bool {
    ui.horizontal(|ui| {
        let clicked = ui
            .add(
                Button::new(label)
                    .frame(false)
                    .corner_radius(chip_radius(snap)),
            )
            .clicked();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(shortcut).size(11.0).color(snap.muted()));
        });
        clicked
    })
    .inner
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
                            Button::new(RichText::new(app.t("file.menu")).size(13.0))
                                .corner_radius(chip_radius(snap)),
                        )
                        .clicked()
                    {
                        app.show_menu = !app.show_menu;
                        app.show_page_menu = false;
                    }

                    ui.separator();

                    let page_name = app
                        .doc
                        .active_page()
                        .map(|p| app.display_str(&p.name))
                        .unwrap_or_else(|| "Page 1".into());
                    if ui
                        .add(
                            Button::new(RichText::new(format!("{page_name} v")).size(13.0))
                                .corner_radius(chip_radius(snap)),
                        )
                        .clicked()
                    {
                        app.show_page_menu = !app.show_page_menu;
                        app.show_menu = false;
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
                            .color(snap.muted()),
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
                    ui.set_min_width(185.0);
                    ui.vertical(|ui| {
                        if menu_item(ui, snap, app.t("file.new"), "Ctrl+N") {
                            app.new_document();
                            app.show_menu = false;
                        }
                        if menu_item(ui, snap, app.t("file.open"), "Ctrl+O") {
                            app.trigger_open(ctx);
                            app.show_menu = false;
                        }
                        if menu_item(ui, snap, app.t("file.save"), "Ctrl+S") {
                            app.trigger_save(ctx);
                            app.show_menu = false;
                        }
                        if menu_item(ui, snap, app.t("file.save_as"), "Ctrl+Shift+S") {
                            app.trigger_save_as(ctx);
                            app.show_menu = false;
                        }
                        ui.separator();
                        if menu_item(ui, snap, app.t("file.insert_image"), "") {
                            app.trigger_insert_image(ctx);
                            app.show_menu = false;
                        }
                        if menu_item(ui, snap, app.t("file.export_png"), "") {
                            app.trigger_export_png(ctx);
                            app.show_menu = false;
                        }
                        if menu_item(ui, snap, app.t("file.export_svg"), "") {
                            app.trigger_export_svg(ctx);
                            app.show_menu = false;
                        }
                        ui.separator();
                        if menu_item(ui, snap, app.t("edit.undo"), "Ctrl+Z") {
                            app.undo();
                            app.show_menu = false;
                        }
                        if menu_item(ui, snap, app.t("edit.redo"), "Ctrl+Shift+Z") {
                            app.redo();
                            app.show_menu = false;
                        }
                        if menu_item(ui, snap, app.t("shortcuts.title"), "?") {
                            app.show_shortcuts = true;
                            app.show_menu = false;
                        }
                        ui.separator();
                        if menu_item(ui, snap, app.t("file.quit"), "Q") {
                            app.show_menu = false;
                            app.request_quit(ctx);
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

                    for (pid, pname) in &pages {
                        let is_active = *pid == active_id;
                        let display_pname = app.display_str(pname);
                        let is_renaming = app
                            .page_rename_buf
                            .as_ref()
                            .is_some_and(|(rid, _)| rid == pid);
                        ui.horizontal(|ui| {
                            if is_renaming {
                                if let Some((_, ref mut buf)) = app.page_rename_buf {
                                    let r = ui.add(TextEdit::singleline(buf).desired_width(120.0));
                                    if r.lost_focus()
                                        || ctx.input(|i| i.key_pressed(egui::Key::Enter))
                                    {
                                        commit_rename = Some((pid.clone(), buf.clone()));
                                    }
                                }
                                return;
                            }

                            let btn =
                                Button::new(RichText::new(display_pname).color(if is_active {
                                    snap.accent_foreground()
                                } else {
                                    snap.foreground()
                                }))
                                .fill(if is_active {
                                    snap.accent()
                                } else {
                                    snap.surface_bg()
                                })
                                .corner_radius(chip_radius(snap));

                            if ui.add(btn).clicked() {
                                switch_page = Some(pid.clone());
                            }
                            if ui.small_button("✎").clicked() {
                                start_rename = Some((pid.clone(), pname.clone()));
                            }
                            if pages.len() > 1 && ui.small_button("×").clicked() {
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
                    }
                    ui.separator();
                    if ui.button(format!("+ {}", app.t("page.new"))).clicked() {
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
                            .color(snap.muted()),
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
                            .color(snap.muted()),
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
                            .color(snap.muted()),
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
                            .color(snap.muted()),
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
                            .color(snap.muted()),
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
                        for (geo, key) in [
                            (GeoKind::Rectangle, "tool.rectangle"),
                            (GeoKind::Ellipse, "tool.ellipse"),
                            (GeoKind::Diamond, "tool.diamond"),
                            (GeoKind::Triangle, "tool.triangle"),
                            (GeoKind::Pill, "tool.pill"),
                            (GeoKind::Cloud, "tool.cloud"),
                            (GeoKind::Star, "tool.star"),
                        ] {
                            let active = app.tool == Tool::Geo(geo);
                            if style_chip(ui, snap, &app.t(key), active).clicked() {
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
                            } else {
                                app.tool = t;
                                app.show_geo_picker = matches!(t, Tool::Geo(_));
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

fn paint_tool_button(
    ui: &mut egui::Ui,
    snap: &ThemeSnapshot,
    tool: Tool,
    active: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    let cr = CornerRadius::same(snap.radius.min(6));
    let bg = if active {
        snap.accent()
    } else if resp.hovered() {
        snap.selection()
    } else {
        snap.background()
    };
    let fg = if active {
        snap.accent_foreground()
    } else {
        snap.foreground()
    };
    ui.painter().rect_filled(rect, cr, bg);

    let c = rect.center();
    let s = Stroke::new(1.7_f32, fg);
    let p = ui.painter();
    match tool {
        Tool::Select => {
            let pts = vec![
                Pos2::new(c.x - 5.0, c.y - 7.0),
                Pos2::new(c.x - 5.0, c.y + 7.0),
                Pos2::new(c.x - 1.0, c.y + 3.0),
                Pos2::new(c.x + 5.0, c.y + 5.0),
                Pos2::new(c.x - 5.0, c.y - 7.0),
            ];
            p.add(PathShape::line(pts, s));
        }
        Tool::Hand => {
            p.circle_stroke(Pos2::new(c.x, c.y + 2.0), 5.5, s);
            p.line_segment(
                [
                    Pos2::new(c.x - 3.0, c.y - 2.0),
                    Pos2::new(c.x - 3.0, c.y - 8.0),
                ],
                s,
            );
            p.line_segment([Pos2::new(c.x, c.y - 3.0), Pos2::new(c.x, c.y - 9.0)], s);
            p.line_segment(
                [
                    Pos2::new(c.x + 3.0, c.y - 2.0),
                    Pos2::new(c.x + 3.0, c.y - 8.0),
                ],
                s,
            );
        }
        Tool::Draw => {
            p.line_segment(
                [
                    Pos2::new(c.x - 6.0, c.y + 6.0),
                    Pos2::new(c.x + 6.0, c.y - 6.0),
                ],
                s,
            );
            p.circle_filled(Pos2::new(c.x - 6.0, c.y + 6.0), 2.0, fg);
        }
        Tool::Eraser => {
            let r = Rect::from_center_size(c, Vec2::new(14.0, 10.0));
            p.rect_stroke(r, CornerRadius::same(2), s, StrokeKind::Inside);
            p.line_segment([Pos2::new(c.x, r.min.y), Pos2::new(c.x, r.max.y)], s);
        }
        Tool::Arrow => {
            let tip = Pos2::new(c.x + 7.0, c.y - 7.0);
            p.line_segment([Pos2::new(c.x - 7.0, c.y + 7.0), tip], s);
            p.line_segment([tip, Pos2::new(tip.x - 6.0, tip.y + 1.0)], s);
            p.line_segment([tip, Pos2::new(tip.x - 1.0, tip.y + 6.0)], s);
        }
        Tool::Line => {
            p.line_segment(
                [
                    Pos2::new(c.x - 7.0, c.y + 7.0),
                    Pos2::new(c.x + 7.0, c.y - 7.0),
                ],
                s,
            );
        }
        Tool::Text => {
            p.text(
                c,
                Align2::CENTER_CENTER,
                "T",
                FontId::proportional(17.0),
                fg,
            );
        }
        Tool::Note => {
            let r = Rect::from_center_size(c, Vec2::splat(15.0));
            p.rect_stroke(r, CornerRadius::same(2), s, StrokeKind::Inside);
            p.line_segment(
                [
                    Pos2::new(r.max.x - 5.0, r.max.y),
                    Pos2::new(r.max.x, r.max.y - 5.0),
                ],
                s,
            );
        }
        Tool::Geo(GeoKind::Ellipse) => {
            p.circle_stroke(c, 7.5, s);
        }
        Tool::Geo(_) => {
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::splat(15.0)),
                CornerRadius::same(2),
                s,
                StrokeKind::Inside,
            );
        }
        Tool::Frame => {
            p.line_segment(
                [
                    Pos2::new(c.x - 4.0, c.y - 8.0),
                    Pos2::new(c.x - 4.0, c.y + 8.0),
                ],
                s,
            );
            p.line_segment(
                [
                    Pos2::new(c.x + 4.0, c.y - 8.0),
                    Pos2::new(c.x + 4.0, c.y + 8.0),
                ],
                s,
            );
            p.line_segment(
                [
                    Pos2::new(c.x - 8.0, c.y - 4.0),
                    Pos2::new(c.x + 8.0, c.y - 4.0),
                ],
                s,
            );
            p.line_segment(
                [
                    Pos2::new(c.x - 8.0, c.y + 4.0),
                    Pos2::new(c.x + 8.0, c.y + 4.0),
                ],
                s,
            );
        }
        Tool::Comment => {
            let r = Rect::from_center_size(Pos2::new(c.x, c.y - 1.0), Vec2::new(15.0, 12.0));
            p.rect_stroke(r, CornerRadius::same(3), s, StrokeKind::Inside);
            p.line_segment(
                [
                    Pos2::new(c.x - 3.0, r.max.y),
                    Pos2::new(c.x - 6.0, r.max.y + 4.0),
                ],
                s,
            );
        }
    }
    resp
}

fn paint_image_tool_button(ui: &mut egui::Ui, snap: &ThemeSnapshot) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::click());
    let cr = CornerRadius::same(snap.radius.min(6));
    let bg = if resp.hovered() {
        snap.selection()
    } else {
        snap.background()
    };
    ui.painter().rect_filled(rect, cr, bg);
    let c = rect.center();
    let s = Stroke::new(1.6_f32, snap.foreground());
    let r = Rect::from_center_size(c, Vec2::new(16.0, 13.0));
    ui.painter()
        .rect_stroke(r, CornerRadius::same(2), s, StrokeKind::Inside);
    ui.painter().circle_filled(
        Pos2::new(r.min.x + 4.5, r.min.y + 4.5),
        1.8,
        snap.foreground(),
    );
    ui.painter().line_segment(
        [
            Pos2::new(r.min.x + 2.0, r.max.y - 2.0),
            Pos2::new(c.x + 1.0, c.y),
        ],
        s,
    );
    ui.painter().line_segment(
        [
            Pos2::new(c.x + 1.0, c.y),
            Pos2::new(r.max.x - 2.0, r.max.y - 2.0),
        ],
        s,
    );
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
            panel_frame(snap).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if style_chip(ui, snap, "-", false).clicked() {
                        app.zoom_by(1.0 / 1.2);
                    }
                    if style_chip(ui, snap, &format!("{zoom_pct}%"), false)
                        .on_hover_text(app.t("view.zoom_reset"))
                        .clicked()
                    {
                        app.zoom_reset();
                    }
                    if style_chip(ui, snap, "+", false).clicked() {
                        app.zoom_by(1.2);
                    }
                    ui.separator();
                    if style_chip(ui, snap, &app.t("view.toggle_grid"), app.show_grid).clicked() {
                        app.show_grid = !app.show_grid;
                    }
                    if style_chip(ui, snap, &app.t("view.toggle_minimap"), app.show_minimap)
                        .clicked()
                    {
                        app.show_minimap = !app.show_minimap;
                    }
                    if style_chip(ui, snap, &app.t("comments.title"), app.show_comments).clicked() {
                        app.show_comments = !app.show_comments;
                    }
                    if style_chip(ui, snap, "?", app.show_shortcuts).clicked() {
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
                        .color(snap.muted()),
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
                                    Button::new(format!("#{}", idx + 1))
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
                                        .color(snap.muted()),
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
                                .size(12.5),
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
                ui.set_width(268.0);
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
                                .color(snap.muted()),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("×").clicked() {
                            close_popover = true;
                        }
                        if ui.small_button(&delete_lbl).clicked() {
                            delete_thread = true;
                        }
                        if ui.small_button(&resolve_lbl).clicked() {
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
                                .size(12.5),
                            );
                            ui.add_space(2.0);
                        }
                    });

                ui.separator();
                ui.horizontal(|ui| {
                    let reply_resp = ui.add(
                        TextEdit::singleline(&mut app.comment_draft)
                            .hint_text(&reply_placeholder)
                            .desired_width(196.0),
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
                    let send_btn =
                        Button::new(RichText::new(&send_lbl).color(snap.accent_foreground()))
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
                                    Button::new(app.t("shortcuts.close"))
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
                                    ui.label(RichText::new(app.t(entry.action_key)).size(12.5));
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
                    ui.label(RichText::new(app.t("quit.title")).strong().size(16.0));
                    ui.add_space(6.0);
                    let name = app.display_doc_name();
                    ui.label(RichText::new(app.t_args("quit.message", &[&name])).size(13.0));
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                Button::new(
                                    RichText::new(app.t("quit.save"))
                                        .color(snap.accent_foreground()),
                                )
                                .fill(snap.accent())
                                .corner_radius(chip_radius(snap)),
                            )
                            .clicked()
                        {
                            app.pending_close_confirm = false;
                            app.trigger_save_and_quit(ctx);
                        }
                        if ui
                            .add(
                                Button::new(app.t("quit.discard")).corner_radius(chip_radius(snap)),
                            )
                            .clicked()
                        {
                            app.pending_close_confirm = false;
                            app.allow_close_once = true;
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                        }
                        if ui
                            .add(Button::new(app.t("quit.cancel")).corner_radius(chip_radius(snap)))
                            .clicked()
                        {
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

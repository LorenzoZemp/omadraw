use egui::Key;

use crate::model::geometry::{reorder_z, ZOrderOp};
use crate::model::{new_id, GeoKind, Page};

use super::panels::{execute_main_menu_action, parse_mnemonic, GEO_PICKER_KINDS, MAIN_MENU_ITEMS};
use super::{OmadrawApp, PendingUnsavedAction};

/// Active interactive canvas tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Hand,
    Draw,
    Eraser,
    Arrow,
    Line,
    Text,
    Note,
    Geo(GeoKind),
    Frame,
    Comment,
}

impl Tool {
    pub fn shortcut_badge(self) -> &'static str {
        match self {
            Tool::Select => "V",
            Tool::Hand => "H",
            Tool::Draw => "D",
            Tool::Eraser => "E",
            Tool::Arrow => "A",
            Tool::Line => "L",
            Tool::Text => "T",
            Tool::Note => "N",
            Tool::Geo(GeoKind::Ellipse) => "O",
            Tool::Geo(_) => "R",
            Tool::Frame => "F",
            Tool::Comment => "C",
        }
    }
}

pub struct ShortcutDoc {
    pub section_key: &'static str,
    pub action_key: &'static str,
    pub keys: &'static str,
}

pub const SHORTCUT_DOCS: &[ShortcutDoc] = &[
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.select",
        keys: "V / 1",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.hand",
        keys: "H / Space",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.draw",
        keys: "D / 2",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.eraser",
        keys: "E / 3",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.arrow",
        keys: "A / 4",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.line",
        keys: "L",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.text",
        keys: "T / 5",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.note",
        keys: "N / 6",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.rectangle",
        keys: "R / 7",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.ellipse",
        keys: "O",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "tool.frame",
        keys: "F",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.tools",
        action_key: "comments.title",
        keys: "C",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "view.zoom_in",
        keys: "+ / = / Ctrl+Scroll",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "view.zoom_out",
        keys: "-",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "view.zoom_reset",
        keys: "Shift+0",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "view.zoom_to_fit",
        keys: "Shift+1",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "view.toggle_grid",
        keys: "G",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "view.toggle_minimap",
        keys: "M",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "shortcuts.title",
        keys: "? / F1",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.undo",
        keys: "Ctrl+Z",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.redo",
        keys: "Ctrl+Shift+Z",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "file.save",
        keys: "Ctrl+S",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "file.open",
        keys: "Ctrl+O",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.copy",
        keys: "Ctrl+C",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.paste",
        keys: "Ctrl+V",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.duplicate",
        keys: "Ctrl+D",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.group",
        keys: "Ctrl+G",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.ungroup",
        keys: "Ctrl+Shift+G",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.lock",
        keys: "Ctrl+L",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.bring_to_front",
        keys: "] / Shift+]",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.send_to_back",
        keys: "[ / Shift+[",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "edit.delete",
        keys: "Del / Backspace",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "file.quit",
        keys: "Ctrl+Q",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "file.menu",
        keys: "F10 / Alt+M / Ctrl+K",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "page.menu",
        keys: "Alt+P",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.canvas",
        action_key: "style.title",
        keys: "Alt+S",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "file.insert_image",
        keys: "Ctrl+I",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "file.export_png",
        keys: "Ctrl+E",
    },
    ShortcutDoc {
        section_key: "shortcuts.section.edit",
        action_key: "file.export_svg",
        keys: "Ctrl+Shift+E",
    },
];

/// Processes global and single-key shortcuts for `OmadrawApp`.
/// Single-key shortcuts are suppressed whenever any text field or inline editor has focus.
pub fn handle_keyboard_shortcuts(app: &mut OmadrawApp, ctx: &egui::Context, text_focused: bool) {
    let (
        cmd,
        shift,
        alt,
        escape,
        f1,
        f2,
        f10,
        enter,
        tab,
        home,
        end,
        question_text,
        space_down,
        space_pressed,
        q_pressed,
        z_pressed,
        y_pressed,
        s_pressed,
        o_pressed,
        n_pressed,
        c_pressed,
        v_pressed,
        d_pressed,
        a_pressed,
        g_pressed,
        l_pressed,
        m_pressed,
        p_pressed,
        k_pressed,
        i_pressed,
        e_pressed,
        j_pressed,
        r_pressed,
        h_pressed,
        del_pressed,
        plus_pressed,
        minus_pressed,
        zero_pressed,
        one_pressed,
        two_pressed,
        three_pressed,
        four_pressed,
        five_pressed,
        six_pressed,
        seven_pressed,
        bracket_l,
        bracket_r,
        arrow_left,
        arrow_right,
        arrow_up,
        arrow_down,
    ) = ctx.input(|i| {
        let m = i.modifiers;
        let q_text = i.events.iter().any(|e| match e {
            egui::Event::Text(t) => t == "?",
            _ => false,
        });
        (
            m.command || m.ctrl,
            m.shift,
            m.alt,
            i.key_pressed(Key::Escape),
            i.key_pressed(Key::F1),
            i.key_pressed(Key::F2),
            i.key_pressed(Key::F10),
            i.key_pressed(Key::Enter),
            i.key_pressed(Key::Tab),
            i.key_pressed(Key::Home),
            i.key_pressed(Key::End),
            q_text,
            i.key_down(Key::Space),
            i.key_pressed(Key::Space),
            i.key_pressed(Key::Q),
            i.key_pressed(Key::Z),
            i.key_pressed(Key::Y),
            i.key_pressed(Key::S),
            i.key_pressed(Key::O),
            i.key_pressed(Key::N),
            i.key_pressed(Key::C),
            i.key_pressed(Key::V),
            i.key_pressed(Key::D),
            i.key_pressed(Key::A),
            i.key_pressed(Key::G),
            i.key_pressed(Key::L),
            i.key_pressed(Key::M),
            i.key_pressed(Key::P),
            i.key_pressed(Key::K),
            i.key_pressed(Key::I),
            i.key_pressed(Key::E),
            i.key_pressed(Key::J),
            i.key_pressed(Key::R),
            i.key_pressed(Key::H),
            i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
            i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals),
            i.key_pressed(Key::Minus),
            i.key_pressed(Key::Num0),
            i.key_pressed(Key::Num1),
            i.key_pressed(Key::Num2),
            i.key_pressed(Key::Num3),
            i.key_pressed(Key::Num4),
            i.key_pressed(Key::Num5),
            i.key_pressed(Key::Num6),
            i.key_pressed(Key::Num7),
            i.key_pressed(Key::OpenBracket),
            i.key_pressed(Key::CloseBracket),
            i.key_pressed(Key::ArrowLeft),
            i.key_pressed(Key::ArrowRight),
            i.key_pressed(Key::ArrowUp),
            i.key_pressed(Key::ArrowDown),
        )
    });

    app.space_panning = !text_focused
        && !app.pending_close_confirm
        && !app.show_menu
        && !app.show_page_menu
        && !app.show_shortcuts
        && space_down;

    // 1. Unsaved changes modal captures keyboard exclusively (including Alt+S / F10 / Alt+M).
    if app.pending_close_confirm {
        if escape {
            app.cancel_unsaved_confirm();
            return;
        }
        let cancel_m = parse_mnemonic(&app.translator.tr("quit.cancel_btn")).mnemonic_char;
        let discard_m = parse_mnemonic(&app.translator.tr("quit.discard_btn")).mnemonic_char;
        let save_m = parse_mnemonic(&app.translator.tr("quit.save_btn")).mnemonic_char;

        if mnemonic_pressed(ctx, cancel_m, 'C') {
            app.cancel_unsaved_confirm();
            return;
        }
        if mnemonic_pressed(ctx, discard_m, 'D') {
            app.discard_unsaved_confirm(ctx);
            return;
        }
        if mnemonic_pressed(ctx, save_m, 'S') {
            app.save_unsaved_confirm(ctx);
            return;
        }

        let rtl = app.translator.is_rtl();
        let visual_prev = arrow_left || (!cmd && !alt && h_pressed);
        let visual_next = arrow_right || (!cmd && !alt && l_pressed);
        let step_prev = (tab && shift) || if rtl { visual_next } else { visual_prev };
        let step_next = (tab && !shift) || if rtl { visual_prev } else { visual_next };

        if step_prev {
            app.quit_confirm_index = (app.quit_confirm_index + 2) % 3;
            return;
        }
        if step_next {
            app.quit_confirm_index = (app.quit_confirm_index + 1) % 3;
            return;
        }
        if enter || space_pressed {
            match app.quit_confirm_index.min(2) {
                0 => app.cancel_unsaved_confirm(),
                1 => app.discard_unsaved_confirm(ctx),
                _ => app.save_unsaved_confirm(ctx),
            }
            return;
        }
        return;
    }

    // 2. Global menu/palette toggles (Alt+M, Alt+P, F10, Ctrl+K)
    if (!text_focused && f10) || (alt && !cmd && m_pressed) || (cmd && !alt && k_pressed) {
        toggle_main_menu(app);
        return;
    }
    if alt && !cmd && p_pressed {
        toggle_page_menu(app);
        return;
    }
    if alt && !cmd && s_pressed {
        let screen = ctx.screen_rect();
        let layout = super::panels::HudLayout::compute(
            screen,
            app.show_comments,
            app.style_panel_override,
            app.translator.is_rtl(),
        );
        app.style_panel_override = Some(!layout.style_expanded);
        return;
    }

    // 3. Main Menu keyboard control.
    if app.show_menu && !text_focused {
        let len = MAIN_MENU_ITEMS.len();
        if escape {
            app.show_menu = false;
            return;
        }
        if arrow_down || (!cmd && !alt && j_pressed) || (tab && !shift) {
            app.menu_index = (app.menu_index + 1) % len;
            return;
        }
        if arrow_up || (!cmd && !alt && k_pressed) || (tab && shift) {
            app.menu_index = (app.menu_index + len - 1) % len;
            return;
        }
        if home {
            app.menu_index = 0;
            return;
        }
        if end {
            app.menu_index = len - 1;
            return;
        }
        if arrow_right {
            toggle_page_menu(app);
            return;
        }
        if enter || space_pressed {
            let idx = app.menu_index.min(len - 1);
            let action = MAIN_MENU_ITEMS[idx].action;
            app.show_menu = false;
            execute_main_menu_action(app, ctx, action);
            return;
        }
        return;
    }

    // 4. Page Menu keyboard control.
    if app.show_page_menu {
        if app.page_rename_buf.is_some() {
            if escape {
                app.page_rename_buf = None;
                app.page_rename_focus = false;
            }
            return;
        }
        let total = app.doc.pages.len() + 1;
        if escape {
            app.show_page_menu = false;
            return;
        }
        if arrow_down || (!cmd && !alt && j_pressed) || (tab && !shift) {
            app.page_menu_index = (app.page_menu_index + 1) % total;
            return;
        }
        if arrow_up || (!cmd && !alt && k_pressed) || (tab && shift) {
            app.page_menu_index = (app.page_menu_index + total - 1) % total;
            return;
        }
        if home {
            app.page_menu_index = 0;
            return;
        }
        if end {
            app.page_menu_index = total - 1;
            return;
        }
        if arrow_left {
            toggle_main_menu(app);
            return;
        }
        if enter || space_pressed {
            let idx = app.page_menu_index.min(total - 1);
            if idx < app.doc.pages.len() {
                app.doc.active_page_id = app.doc.pages[idx].id.clone();
                app.selected_ids.clear();
                app.show_page_menu = false;
            } else {
                app.history.record(&app.doc);
                let n = (app.doc.pages.len() + 1).to_string();
                let name = app.translator.tr_args("page.default_name", &[&n]);
                let new_page = Page::new(new_id("page"), name);
                app.doc.active_page_id = new_page.id.clone();
                app.doc.pages.push(new_page);
                app.selected_ids.clear();
                app.show_page_menu = false;
            }
            return;
        }
        if (f2 || (!cmd && !alt && r_pressed)) && app.page_menu_index < app.doc.pages.len() {
            let p = &app.doc.pages[app.page_menu_index];
            app.page_rename_buf = Some((p.id.clone(), p.name.clone()));
            app.page_rename_focus = true;
            return;
        }
        if del_pressed && app.doc.pages.len() > 1 && app.page_menu_index < app.doc.pages.len() {
            let pid = app.doc.pages[app.page_menu_index].id.clone();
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
            return;
        }
        return;
    }

    // 5. Geo shape picker keyboard control.
    if app.show_geo_picker && !text_focused {
        let len = GEO_PICKER_KINDS.len();
        if escape {
            app.show_geo_picker = false;
            return;
        }
        if arrow_left || (!cmd && !alt && h_pressed) || (tab && shift) {
            app.geo_picker_index = (app.geo_picker_index + len - 1) % len;
            return;
        }
        if arrow_right || (!cmd && !alt && l_pressed) || (tab && !shift) {
            app.geo_picker_index = (app.geo_picker_index + 1) % len;
            return;
        }
        if enter || space_pressed {
            let idx = app.geo_picker_index.min(len - 1);
            let geo = GEO_PICKER_KINDS[idx].0;
            app.last_geo = geo;
            app.tool = Tool::Geo(geo);
            app.show_geo_picker = false;
            return;
        }
    }

    // 6. Shortcuts modal blocks canvas single-key shortcuts while open.
    if app.show_shortcuts {
        if escape || f1 || (!text_focused && question_text) {
            app.show_shortcuts = false;
        }
        return;
    }

    if escape {
        if let Some(true) = app.style_panel_override {
            let layout = super::panels::HudLayout::compute(
                ctx.screen_rect(),
                app.show_comments,
                app.style_panel_override,
                app.translator.is_rtl(),
            );
            if layout.style_is_overlay {
                app.style_panel_override = None;
                return;
            }
        }
        if app.pending_comment.is_some() {
            app.pending_comment = None;
            return;
        }
        if app.open_comment_popover.is_some() {
            app.open_comment_popover = None;
            return;
        }
        if app.editing_shape_id.is_some() {
            app.commit_inline_edit();
            return;
        }
        app.cancel_active_interaction();
        app.selected_ids.clear();
        app.tool = Tool::Select;
        return;
    }

    if f1 || (!text_focused && question_text) {
        app.show_shortcuts = !app.show_shortcuts;
        return;
    }

    // Modifier shortcuts work globally (except text-field copy/paste/undo when typing into a field).
    if cmd && !alt {
        if q_pressed {
            app.request_quit(ctx);
            return;
        }
        if s_pressed {
            if shift {
                app.trigger_save_as(ctx);
            } else {
                app.trigger_save(ctx);
            }
            return;
        }
        if o_pressed {
            app.request_open(ctx);
            return;
        }
        if n_pressed {
            app.request_new();
            return;
        }
        if i_pressed {
            app.trigger_insert_image(ctx);
            return;
        }
        if e_pressed {
            if shift {
                app.trigger_export_svg(ctx);
            } else {
                app.trigger_export_png(ctx);
            }
            return;
        }
        if !text_focused {
            if z_pressed {
                if shift {
                    app.redo();
                } else {
                    app.undo();
                }
                return;
            }
            if y_pressed {
                app.redo();
                return;
            }
            if c_pressed {
                if shift {
                    app.copy_canvas_png_to_clipboard();
                } else {
                    app.copy_selected_shapes();
                }
                return;
            }
            if v_pressed {
                app.paste_from_clipboard();
                return;
            }
            if d_pressed {
                app.duplicate_selected();
                return;
            }
            if a_pressed {
                app.select_all();
                return;
            }
            if g_pressed {
                if shift {
                    app.ungroup_selected();
                } else {
                    app.group_selected();
                }
                return;
            }
            if l_pressed {
                app.toggle_lock_selected();
                return;
            }
        }
    }

    // Bare single-key shortcuts are strictly disabled when typing into any text field.
    if text_focused || cmd || alt {
        return;
    }

    if del_pressed {
        app.delete_selected();
        return;
    }

    if shift {
        if one_pressed {
            app.zoom_to_fit();
            return;
        }
        if two_pressed {
            app.zoom_to_selection();
            return;
        }
        if zero_pressed {
            app.zoom_reset();
            return;
        }
    }

    if plus_pressed {
        app.zoom_by(1.2);
        return;
    }
    if minus_pressed {
        app.zoom_by(1.0 / 1.2);
        return;
    }

    if bracket_r {
        let op = if shift {
            ZOrderOp::Front
        } else {
            ZOrderOp::Forward
        };
        app.apply_z_order(op);
        return;
    }
    if bracket_l {
        let op = if shift {
            ZOrderOp::Back
        } else {
            ZOrderOp::Backward
        };
        app.apply_z_order(op);
        return;
    }

    let step = if shift { 10.0 } else { 1.0 };
    if arrow_left {
        app.nudge_selected(-step, 0.0);
        return;
    }
    if arrow_right {
        app.nudge_selected(step, 0.0);
        return;
    }
    if arrow_up {
        app.nudge_selected(0.0, -step);
        return;
    }
    if arrow_down {
        app.nudge_selected(0.0, step);
        return;
    }

    let letter = ctx.input(|i| {
        if i.key_pressed(Key::V) || one_pressed {
            Some('v')
        } else if i.key_pressed(Key::H) {
            Some('h')
        } else if i.key_pressed(Key::D) || two_pressed {
            Some('d')
        } else if i.key_pressed(Key::E) || three_pressed {
            Some('e')
        } else if i.key_pressed(Key::A) || four_pressed {
            Some('a')
        } else if i.key_pressed(Key::L) {
            Some('l')
        } else if i.key_pressed(Key::T) || five_pressed {
            Some('t')
        } else if i.key_pressed(Key::N) || six_pressed {
            Some('n')
        } else if i.key_pressed(Key::R) || seven_pressed {
            Some('r')
        } else if i.key_pressed(Key::O) {
            Some('o')
        } else if i.key_pressed(Key::F) {
            Some('f')
        } else if i.key_pressed(Key::C) {
            Some('c')
        } else if i.key_pressed(Key::G) {
            Some('g')
        } else if i.key_pressed(Key::M) {
            Some('m')
        } else {
            None
        }
    });

    if let Some(ch) = letter {
        apply_single_key(app, ch);
    }
}

fn apply_single_key(app: &mut OmadrawApp, ch: char) {
    match ch {
        'v' | '1' => app.tool = Tool::Select,
        'h' => app.tool = Tool::Hand,
        'd' | '2' => app.tool = Tool::Draw,
        'e' | '3' => app.tool = Tool::Eraser,
        'a' | '4' => app.tool = Tool::Arrow,
        'l' => app.tool = Tool::Line,
        't' | '5' => app.tool = Tool::Text,
        'n' | '6' => app.tool = Tool::Note,
        'r' | '7' => {
            app.last_geo = GeoKind::Rectangle;
            app.tool = Tool::Geo(GeoKind::Rectangle);
        }
        'o' => {
            app.last_geo = GeoKind::Ellipse;
            app.tool = Tool::Geo(GeoKind::Ellipse);
        }
        'f' => app.tool = Tool::Frame,
        'c' => app.tool = Tool::Comment,
        'g' => app.show_grid = !app.show_grid,
        'm' => app.show_minimap = !app.show_minimap,
        '?' => app.show_shortcuts = !app.show_shortcuts,
        _ => {}
    }
}

/// Dispatches an `OMARCHY_LOOK_KEYS` token (e.g., `"?"`, `"C"`, `"M"`, `"R"`, `"Escape"`)
/// cleanly during offscreen visual verification.
pub fn inject_look_key(app: &mut OmadrawApp, token: &str) {
    let trimmed = token.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "menu" | "f10" | "alt+m" | "ctrl+k" => toggle_main_menu(app),
        "pages" | "alt+p" => toggle_page_menu(app),
        "alt+s" | "style" => {
            app.style_panel_override = Some(!app.style_panel_override.unwrap_or(false));
        }
        "?" | "f1" | "question" => app.show_shortcuts = !app.show_shortcuts,
        "escape" | "esc" => {
            if app.pending_close_confirm {
                app.cancel_unsaved_confirm();
            } else if app.show_menu {
                app.show_menu = false;
            } else if app.show_page_menu {
                app.show_page_menu = false;
                app.page_rename_buf = None;
                app.page_rename_focus = false;
            } else if app.show_geo_picker {
                app.show_geo_picker = false;
            } else if app.show_shortcuts {
                app.show_shortcuts = false;
            } else if app.pending_comment.is_some() {
                app.pending_comment = None;
            } else if app.open_comment_popover.is_some() {
                app.open_comment_popover = None;
            } else {
                app.selected_ids.clear();
                app.tool = Tool::Select;
            }
        }
        "comments" | "shift+c" => {
            app.show_comments = !app.show_comments;
        }
        "q" => {
            if app.history.is_dirty(&app.doc) {
                app.open_unsaved_confirm(PendingUnsavedAction::Close);
            }
        }
        "unsaved" => app.open_unsaved_confirm(PendingUnsavedAction::Close),
        "shift+1" => app.zoom_to_fit(),
        "shift+0" => app.zoom_reset(),
        "+" | "=" => app.zoom_by(1.2),
        "-" => app.zoom_by(1.0 / 1.2),
        "]" => app.apply_z_order(ZOrderOp::Forward),
        "[" => app.apply_z_order(ZOrderOp::Backward),
        "shift+]" => app.apply_z_order(ZOrderOp::Front),
        "shift+[" => app.apply_z_order(ZOrderOp::Back),
        other if other.chars().count() == 1 => {
            if let Some(ch) = other.chars().next() {
                apply_single_key(app, ch);
            }
        }
        _ => {}
    }
}

fn toggle_main_menu(app: &mut OmadrawApp) {
    app.show_menu = !app.show_menu;
    app.show_page_menu = false;
    app.show_geo_picker = false;
    app.page_rename_buf = None;
    app.page_rename_focus = false;
    if app.show_menu {
        app.menu_index = 0;
    }
}

fn toggle_page_menu(app: &mut OmadrawApp) {
    app.show_page_menu = !app.show_page_menu;
    app.show_menu = false;
    app.show_geo_picker = false;
    app.page_rename_buf = None;
    app.page_rename_focus = false;
    if app.show_page_menu {
        app.page_menu_index = app
            .doc
            .pages
            .iter()
            .position(|p| p.id == app.doc.active_page_id)
            .unwrap_or(0);
    }
}

fn ascii_letter_to_key(ch: char) -> Option<Key> {
    match ch.to_ascii_uppercase() {
        'A' => Some(Key::A),
        'B' => Some(Key::B),
        'C' => Some(Key::C),
        'D' => Some(Key::D),
        'E' => Some(Key::E),
        'F' => Some(Key::F),
        'G' => Some(Key::G),
        'H' => Some(Key::H),
        'I' => Some(Key::I),
        'J' => Some(Key::J),
        'K' => Some(Key::K),
        'L' => Some(Key::L),
        'M' => Some(Key::M),
        'N' => Some(Key::N),
        'O' => Some(Key::O),
        'P' => Some(Key::P),
        'Q' => Some(Key::Q),
        'R' => Some(Key::R),
        'S' => Some(Key::S),
        'T' => Some(Key::T),
        'U' => Some(Key::U),
        'V' => Some(Key::V),
        'W' => Some(Key::W),
        'X' => Some(Key::X),
        'Y' => Some(Key::Y),
        'Z' => Some(Key::Z),
        _ => None,
    }
}

fn mnemonic_pressed(ctx: &egui::Context, mnemonic: Option<char>, fallback: char) -> bool {
    let target = match mnemonic {
        Some(ch) if ch.is_ascii_alphabetic() => ch,
        _ => fallback,
    };
    let key_match = ascii_letter_to_key(target).is_some_and(|k| {
        ctx.input(|i| !i.modifiers.command && !i.modifiers.ctrl && i.key_pressed(k))
    });
    if key_match {
        return true;
    }
    if let Some(m) = mnemonic {
        if !m.is_ascii_alphabetic() {
            return ctx.input(|i| {
                !i.modifiers.command
                    && !i.modifiers.ctrl
                    && !i.modifiers.alt
                    && i.events.iter().any(|ev| match ev {
                        egui::Event::Text(txt) => txt
                            .chars()
                            .any(|c| c == m || c.to_uppercase().eq(m.to_uppercase())),
                        _ => false,
                    })
            });
        }
    }
    false
}

impl OmadrawApp {
    pub(crate) fn apply_z_order(&mut self, op: ZOrderOp) {
        if self.selected_ids.is_empty() {
            return;
        }
        let ids: Vec<String> = self.selected_ids.iter().cloned().collect();
        self.history.record(&self.doc);
        if let Some(page) = self.doc.active_page_mut() {
            reorder_z(page, &ids, op);
        }
    }
}

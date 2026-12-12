# omadraw

![omadraw in Tokyo Night dark theme](docs/screenshot.png)

A fast, native Rust infinite-canvas and diagramming app inspired by [tldraw](https://github.com/tldraw/tldraw), built for [Omarchy](https://omarchy.org).

## Features

- **Native Speed & Tiny Binary**: Single ~4.7 MB Rust binary (`eframe`/`egui` GPU canvas + shared offscreen rasterizer and standalone SVG exporter) with bundled fonts and pure-Rust portal/Wayland integration.
- **Live Omarchy Integration**:
  - Follows `~/.local/state/omarchy/current/theme/colors.toml` (light & dark themes) live with accessible text contrast across dialogs and surfaces.
  - Follows the user's system font live via `fontconfig` for the default UI font.
  - Follows Hyprland's `decoration:rounding` via `hyprctl` and Hyprland's `configreloaded` socket event.
  - Follows `~/.config/omarchy/language` live with English, Danish, and Arabic (including contextual Arabic glyph shaping and RTL layout mirroring).
  - Theme-adaptive Omarchy app icon (`share/omadraw.svg.tpl` + standalone `share/omadraw.svg`) that redraws automatically on every theme switch.
  - Native `xdg-desktop-portal` Open/Save/Export dialogs and Wayland clipboard (`wl-paste`/`wl-copy`) screenshot pasting.
- **Responsive Drawing, Gestures & Canvas Controls**:
  - **Velocity-Based Freehand Drawing**: Zoom-invariant tapered ink strokes rendered as smooth filled outlines across the GPU canvas, PNG rasterizer, and SVG export.
  - **Native Wayland Trackpad Gestures**: Direct `pointer_gestures_unstable_v1` integration for immediate two-finger pan and smooth incremental pinch-to-zoom at cursor, alongside `Scroll`, `Shift+Scroll`, and `Ctrl+Scroll`.
  - **Live Eraser Preview**: Shapes crossed by the eraser dim before deletion; press `Escape` to cancel.
  - **Compact Inline Text Editing**: Double-click to edit labels inline or create text on empty canvas; selection handles hide automatically while typing and live style updates apply immediately.
  - **Adaptive HUD & Keyboard-First Menus**: Compact, responsive HUD and menus that adapt cleanly to small and tiled windows, full keyboard navigation across menus and dialogs, and an Omawrite-style unsaved-changes confirmation modal.
  - **Full Toolset**: Zero-lag drag & proportional multi-resize, draggable start/bend/end arrow handles, Nerd Font tool dock & HUD icons, right-click context menu, Bound Arrows & Lines, Geo shapes with embedded labels, Sticky Notes, Frames, Images, multi-page switcher, full-viewport dot grid, smart alignment guides, minimap, and instant-typing floating comment popovers.
- **Bundled Fonts & Visual Styles**:
  - Ships with **L Handwriting v2.0** bundled as the default `Hand` font (with user override support), alongside `Sans`, `Serif`, and `Mono`.
  - Toggleable `Sketch` (hand-drawn), `Solid`, `Dashed`, and `Dotted` strokes with `None`, `Semi`, `Solid`, and `Pattern` (hachure) fills rendered consistently across live canvas, PNG, and SVG.
- **Portable Storage**: Single-file `.omadraw` ZIP bundle (`document.json` + content-addressed `assets/`) with atomic saves, content-based dirty tracking, and best-effort `.tldr`/`.tldraw` import.
- **First-Class Non-Blocking Agent Control**: Every open window exposes an authenticated local HTTP server (`~/.config/omadraw/instances/<pid>.json`) backed by a thread-safe shared board (responsive even when on another workspace), paired with the `omadraw` CLI (`--json` on every command, live or headless `--file`), atomic `batch` ops, pure-Rust Mermaid auto-layout (`flowchart`, `sequenceDiagram`, `stateDiagram`, `mindmap`), layout linter, and screenshot/export commands.

### Live Light Theme Adaptation

![omadraw in Catppuccin Latte light theme](docs/screenshot-light.png)

## Keyboard Shortcuts

| Action | Shortcut |
| --- | --- |
| Pan / Horizontal Pan / Zoom | `Scroll` / `Shift+Scroll` / `Ctrl+Scroll` or Trackpad `Pinch` |
| Select | `V` / `1` |
| Hand (Pan) | `H` / hold `Space` |
| Freehand Draw (velocity-tapered) | `D` / `2` |
| Eraser (press `Escape` to cancel mid-stroke) | `E` / `3` |
| Arrow / Line | `A` / `4` and `L` |
| Text / Sticky Note | `T` / `5` and `N` / `6` |
| Rectangle / Ellipse / Frame | `R` / `7`, `O`, `F` |
| Comment Tool | `C` |
| Toggle Grid / Minimap | `G` / `M` |
| Zoom In / Out / Reset / Fit | `+`, `-`, `Shift+0`, `Shift+1` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Copy / Paste (shapes or clipboard image) / Duplicate | `Ctrl+C` / `Ctrl+V` / `Ctrl+D` |
| Group / Ungroup / Lock | `Ctrl+G` / `Ctrl+Shift+G` / `Ctrl+L` |
| Bring Forward / Send Backward / Front / Back | `]` / `[` / `Shift+]` / `Shift+[` |
| Save / Save As / Open / New | `Ctrl+S` / `Ctrl+Shift+S` / `Ctrl+O` / `Ctrl+N` |
| Insert Image / Export PNG / Export SVG | `Ctrl+I` / `Ctrl+E` / `Ctrl+Shift+E` |
| Open Menu / Pages Menu / Style Panel | `F10` / `Alt+M` / `Ctrl+K`, `Alt+P`, `Alt+S` |
| Navigate Menus & Dialogs | `Arrow Keys` / `Tab`, `Enter`, `Escape` |
| Shortcuts Overlay | `?` / `F1` |
| Quit (asks if unsaved) | `Ctrl+Q` |

*(Single-key shortcuts are automatically disabled while editing text.)*

## Agent CLI & Bundled Skill

Install the bundled agent skill (`~/.agents/skills/omadraw` plus symlinks for Gemini and Claude):

```bash
omadraw skill install
```

Drive a live open window or edit a `.omadraw` file headlessly with `--file`:

```bash
# List running omadraw windows
omadraw docs --json

# Render a Mermaid flowchart into bound shapes
omadraw mermaid --file architecture.omadraw --json "flowchart LR
  Client[Desktop Client] --> Gateway{API Gateway}
  Gateway --> Engine[Canvas Engine]"

# Paste a Wayland clipboard screenshot onto the live canvas
omadraw image --clipboard --x 200 --y 200 --json

# Run layout lints and inspect an offscreen screenshot
omadraw lint --file architecture.omadraw --json
omadraw screenshot --file architecture.omadraw --out /tmp/preview.png --json
```

## Build, Test, & Install

```bash
./bin/test
./bin/build

install -Dm755 target/release/omadraw ~/.local/bin/omadraw
install -Dm644 share/omadraw.desktop ~/.local/share/applications/omadraw.desktop
for set in papercraft original arcade; do
  install -Dm644 share/omadraw.svg.tpl ~/.config/omarchy/icons/$set/omadraw.svg.tpl
done
omarchy-theme-set-icons 2>/dev/null || install -Dm644 share/omadraw.svg ~/.local/share/icons/hicolor/scalable/apps/omadraw.svg
update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

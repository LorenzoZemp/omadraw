# omadraw

![omadraw](docs/screenshot.png)

A fast, native Rust infinite-canvas and diagramming app inspired by [tldraw](https://github.com/tldraw/tldraw), built for [Omarchy](https://omarchy.org).

## Features

- **Native Speed & Small Binary**: Single 4.8 MB Rust binary (`eframe`/`egui` GPU canvas + shared offscreen rasterizer and standalone SVG exporter).
- **Live Omarchy Integration**:
  - Follows `~/.local/state/omarchy/current/theme/colors.toml` (light & dark themes) live.
  - Follows Hyprland's `decoration:rounding` via `hyprctl` and Hyprland's `configreloaded` socket event.
  - Follows `~/.config/omarchy/language` live with English, Danish, and Arabic (including contextual Arabic glyph shaping and RTL layout mirroring).
  - Native `xdg-desktop-portal` Open/Save/Export dialogs and Wayland clipboard (`wl-paste`/`wl-copy`) screenshot pasting.
- **tldraw-style Canvas & Controls**: Scroll/two-finger trackpad pan, `Shift+Scroll` horizontal pan, `Ctrl+Scroll`/pinch zoom-at-cursor, zero-lag drag & proportional multi-resize, draggable start/bend/end arrow handles, double-click inline editing & empty-canvas Text creation, Nerd Font tool dock & HUD icons, right-click context menu, Freehand Draw, Eraser, Bound Arrows & Lines, Geo shapes with embedded labels, Sticky Notes, Frames, Images, multi-page switcher, full-viewport dot grid, smart alignment guides, minimap, and instant-typing floating comment popovers.
- **Toggleable Visual Style**: Hand-drawn sketchy `draw` strokes (default) or clean `solid`, `dashed`, and `dotted` strokes with `none`, `semi`, `solid`, and `pattern` (hachure) fills.
- **Portable Storage**: Single-file `.omadraw` ZIP bundle (`document.json` + content-addressed `assets/`) with atomic saves, content-based dirty tracking, and best-effort `.tldr`/`.tldraw` import.
- **First-Class Non-Blocking Agent Control**: Every open window exposes an authenticated local HTTP server (`~/.config/omadraw/instances/<pid>.json`) backed by a thread-safe shared board (responsive even when on another workspace), paired with the `omadraw` CLI (`--json` on every command, live or headless `--file`), atomic `batch` ops, pure-Rust Mermaid auto-layout (`flowchart`, `sequenceDiagram`, `stateDiagram`, `mindmap`), layout linter, and screenshot/export commands.

## Keyboard Shortcuts

| Action | Shortcut |
| --- | --- |
| Pan / Horizontal Pan / Zoom | `Scroll` / `Shift+Scroll` / `Ctrl+Scroll` |
| Select | `V` / `1` |
| Hand (Pan) | `H` / hold `Space` |
| Freehand Draw | `D` / `2` |
| Eraser | `E` / `3` |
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

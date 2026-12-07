# omadraw

![omadraw](docs/screenshot.png)

A fast, native Rust infinite-canvas and diagramming app inspired by [tldraw](https://github.com/tldraw/tldraw), built for [Omarchy](https://omarchy.org).

## Features

- **Native Speed & Small Binary**: Single 11 MB Rust binary (`eframe`/`egui` GPU canvas + shared offscreen rasterizer and standalone SVG exporter).
- **Live Omarchy Integration**:
  - Follows `~/.local/state/omarchy/current/theme/colors.toml` (light & dark themes) live.
  - Follows Hyprland's `decoration:rounding` via `hyprctl` and Hyprland's `configreloaded` socket event.
  - Follows `~/.config/omarchy/language` live with English, Danish, and Arabic (including contextual Arabic glyph shaping and RTL layout mirroring).
  - Native `xdg-desktop-portal` Open/Save/Export dialogs and Wayland clipboard (`wl-paste`/`wl-copy`) screenshot pasting.
- **tldraw-style Canvas & Tools**: Select/transform/rotate, Hand pan, Freehand Draw, Eraser, Bound Arrows (straight, curved, elbow) & Lines, Geo shapes (`Rectangle`, `Ellipse`, `Diamond`, `Triangle`, `Pill`, `Cloud`, `Star`) with embedded labels, Sticky Notes, Frames, Images, multi-page switcher, dot grid & smart alignment guides, corner minimap, and anchored comment threads.
- **Toggleable Visual Style**: Hand-drawn sketchy `draw` strokes (default) or clean `solid`, `dashed`, and `dotted` strokes with `none`, `semi`, `solid`, and `pattern` (hachure) fills.
- **Portable Storage**: Single-file `.omadraw` ZIP bundle (`document.json` + content-addressed `assets/`) with atomic saves, content-based dirty tracking, and best-effort `.tldr`/`.tldraw` import.
- **First-Class Agent Control**: Every open window exposes an authenticated local HTTP server (`~/.config/omadraw/instances/<pid>.json`), paired with the `omadraw` CLI (`--json` on every command, live or headless `--file`), atomic `batch` ops, pure-Rust Mermaid auto-layout (`flowchart`, `sequenceDiagram`, `stateDiagram`, `mindmap`), layout linter, and screenshot/export commands.

## Keyboard Shortcuts

| Action | Shortcut |
| --- | --- |
| Select | `V` / `1` |
| Hand (Pan) | `H` / hold `Space` |
| Freehand Draw | `D` / `2` |
| Eraser | `E` / `3` |
| Arrow / Line | `A` / `4` and `L` |
| Text / Sticky Note | `T` / `5` and `N` / `6` |
| Rectangle / Ellipse / Frame | `R` / `7`, `O`, `F` |
| Comments Panel | `C` |
| Toggle Grid / Minimap | `G` / `M` |
| Zoom In / Out / Reset / Fit | `+`, `-`, `Shift+0`, `Shift+1` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Copy / Paste (shapes or clipboard image) / Duplicate | `Ctrl+C` / `Ctrl+V` / `Ctrl+D` |
| Group / Ungroup / Lock | `Ctrl+G` / `Ctrl+Shift+G` / `Ctrl+L` |
| Bring Forward / Send Backward / Front / Back | `]` / `[` / `Shift+]` / `Shift+[` |
| Save / Save As / Open / New | `Ctrl+S` / `Ctrl+Shift+S` / `Ctrl+O` / `Ctrl+N` |
| Shortcuts Overlay | `?` / `F1` |
| Quit (asks if unsaved) | `Q` / `Ctrl+Q` |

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
install -Dm644 share/omadraw.svg ~/.local/share/icons/hicolor/scalable/apps/omadraw.svg
update-desktop-database ~/.local/share/applications 2>/dev/null || true
```

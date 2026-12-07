---
name: omadraw
description: Operate omadraw canvases and .omadraw/.tldr files via the omadraw CLI and local HTTP API. Use when inspecting shapes, drawing or connecting diagrams, generating Mermaid flowcharts/sequence/state/mindmap charts, pasting or inserting screenshots, linting layouts, or replying to canvas comment threads.
---

# omadraw canvas operator

Drive live `omadraw` windows or headless `.omadraw` files through `omadraw` CLI subcommands (`omadraw --help` lists every flag; append `--json` on every call for structured output).

## Workflow

1. **Discover and inspect first.**
   - Live window: run `omadraw docs --json` to list active instances, then target `--doc <id|name>` (or omit `--doc` when one window is focused).
   - File on disk: pass `--file <path>` on every command, or create a board with `omadraw new <name> [--headless] --json`.
   - Read current state before editing: `omadraw inspect --json` and `omadraw shapes --json` (add `omadraw bindings --json` for connections and `omadraw comments --json` when acting on feedback).

2. **Choose the minimal write primitive.**
   - **Structured diagrams** (flowchart, sequence, state, mindmap): pass Mermaid source directly to `omadraw mermaid` (`--stdin` or `--mermaid-file`) so `omadraw` creates bound shapes, subgraphs, and clean spacing automatically. Set `--x` and `--y` when placing multiple diagrams side by side.
   - **Custom multi-shape scenes**: send one atomic `omadraw batch` (`--stdin` or `--ops-file`) assigning explicit `id`s on `add_shape` so `connect`, `arrange`, and `add_comment` bind in the same single-undo transaction.
   - **Connections**: bind every meaningful edge with `connect` (or the `connect` op) so arrows stay attached to shape outlines across moves and resizes.
   - **Screenshots & images**: insert with `omadraw image <path>` or `omadraw image --clipboard` (reads Wayland clipboard PNG).
   - **Layout adjustments**: reposition existing shapes with `omadraw arrange` (`align`, `distribute`, `stack`, `group`, `reparent`) rather than hand-computing coordinates.
   - **Text placement**: embed labels inside `geo` / `note` / `arrow` `text` fields; keep standalone `text` shapes either completely inside a container or completely outside it.

3. **Act on comment threads in context.**
   - Read open threads with `omadraw comments --json`, inspect each thread's anchored shape or coordinates, apply requested edits, then reply (`reply_comment`) and mark resolved (`resolve_comment`) inside the same `batch` when finished. Leave threads addressed to others untouched.

4. **Verify lints, visual placement, and save.**
   - Every mutating command returns `lints: { new, resolved }`. Resolve every `new` issue (`overlapping-shapes`, `unbound-arrow`, `text-crosses-container`, `shape-outside-frame`, `text-overflow`) before reporting done.
   - When layout certainty requires visual proof, run `omadraw screenshot --json` and open the returned `file_path` image to inspect it.
   - Save live local boards that have a `file_path` with `omadraw save --json`.

For the JSON schema of `batch` operations, shape `kind` / `style` enums, `lintIgnore` opt-outs, and direct HTTP endpoints (`~/.config/omadraw/instances/<pid>.json`), read [`REFERENCE.md`](REFERENCE.md).

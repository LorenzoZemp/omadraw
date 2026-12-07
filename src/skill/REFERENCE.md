# omadraw Reference

## Live HTTP API (Direct Access)

Each open GUI window binds `127.0.0.1:<port>` and writes `~/.config/omadraw/instances/<pid>.json` (`port`, `token`, `doc_id`, `name`, `file_path`, `focused_at`).

- Send `Authorization: Bearer <token>` on every request except `GET /health`.
- Read endpoints: `GET /api/doc`, `GET /api/shapes`, `GET /api/bindings`, `GET /api/pages`, `GET /api/comments`, `GET /api/lint` (optional `?page=<page_id>`).
- Write & render endpoints:
  - `POST /api/ops` — single op object, array `[...]`, or `{"ops": [...]}`
  - `POST /api/mermaid` — `{"source": "...", "position": [x, y], "page_id": "..."}`
  - `POST /api/save` — `{"path": "..."}` (optional when `file_path` is set)
  - `POST /api/screenshot` — `{"mode": "canvas"|"window", "bounds": [x,y,w,h], "width": 1280, "height": 800, "out": "..."}`
  - `POST /api/export` — `{"format": "png"|"svg", "out": "...", "page_id": "..."}`

## Atomic `batch` Operations (`POST /api/ops` / `omadraw batch`)

Pass a JSON array of `AgentOp` objects tagged by `"op"`:

```json
[
  {
    "op": "add_shape",
    "id": "api",
    "x": 120,
    "y": 100,
    "style": { "color": "blue", "fill": "semi", "dash": "draw", "size": "m", "font": "draw" },
    "kind": { "type": "geo", "geo": "rectangle", "w": 180, "h": 90, "text": "API Gateway" }
  },
  {
    "op": "add_shape",
    "id": "db",
    "x": 420,
    "y": 100,
    "kind": { "type": "geo", "geo": "ellipse", "w": 160, "h": 90, "text": "Postgres" }
  },
  {
    "op": "connect",
    "from": "api",
    "to": "db",
    "label": "SQL",
    "routing": "straight",
    "arrowhead_end": "arrow"
  },
  {
    "op": "zoom_to_fit"
  }
]
```

### Supported `op` variants
- `add_shape`: `{ id?, page_id?, parent_id?, x, y, rotation?, opacity?, is_locked?, style?, meta?, kind }`
- `update_shape`: `{ id, page_id?, x?, y?, w?, h?, text?, name?, rotation?, opacity?, is_locked?, style?, color?, fill?, dash?, size?, font?, meta? }`
- `delete_shapes`: `{ ids: [...], page_id? }`
- `connect`: `{ id?, page_id?, from, to, label?, routing?, arrowhead_start?, arrowhead_end?, style?, bend? }`
- `add_image`: `{ id?, page_id?, path?, bytes_base64?, x, y, w?, h?, alt? }`
- `arrange`: `{ page_id?, action: { kind: "align"|"distribute"|"stack"|"group"|"ungroup"|"reparent"|"z_order", ... } }`
- `mermaid`: `{ page_id?, source, position?: [x, y] }`
- `add_comment`: `{ id?, page_id?, anchor: { kind: "page", x, y } | { kind: "shape", shape_id, offset: [0,0] }, author?, text }`
- `reply_comment`: `{ id, author?, text }`
- `resolve_comment`: `{ id, resolved }`
- `add_page` / `rename_page` / `delete_page` / `switch_page` / `clear_page` / `zoom_to_fit`

### Shape `kind` & `style` enums
- `kind.type`: `geo` (`geo`: `rectangle` | `ellipse` | `diamond` | `triangle` | `pill` | `cloud` | `star`), `note`, `text`, `frame`, `line`, `draw`, `arrow`, `image`, `group`
- `style.color`: `foreground` | `accent` | `red` | `orange` | `yellow` | `green` | `cyan` | `blue` | `magenta` | `muted`
- `style.fill`: `none` | `semi` | `solid` | `pattern`
- `style.dash`: `draw` | `solid` | `dashed` | `dotted`
- `style.size`: `s` | `m` | `l` | `xl`
- `style.font`: `draw` | `sans` | `serif` | `mono`

### Intentional Lint Opt-out
Set `meta.lintIgnore` on a specific shape to `true` or `["unbound-arrow"]` / `["overlapping-shapes"]` only when an overlap or decorative unbound arrow is intentional.

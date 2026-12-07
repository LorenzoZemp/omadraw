use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::model::geometry::{
    estimate_text_size, page_content_bounds, recompute_bound_arrows, Aabb,
};
use crate::model::{
    new_id, ArrowRouting, ArrowTerminal, Arrowhead, Binding, DashStyle, FillStyle, GeoKind, Page,
    PaletteColor, Shape, ShapeKind, StrokeSize, TextAlign, VerticalAlign,
};

/// Summary of shapes and bindings generated from a Mermaid diagram.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MermaidReport {
    pub diagram_type: String,
    pub created_shape_ids: Vec<String>,
    pub created_binding_ids: Vec<String>,
}

/// Parses a Mermaid diagram (`flowchart`/`graph`, `sequenceDiagram`, `stateDiagram`/`stateDiagram-v2`,
/// or `mindmap`) and renders it onto `page` using real shapes and bound arrows.
pub fn render_mermaid_into_page(
    page: &mut Page,
    source: &str,
    position: Option<[f32; 2]>,
) -> Result<MermaidReport, String> {
    let lines = preprocess_lines(source);
    if lines.is_empty() {
        return Err("Empty Mermaid diagram source".to_string());
    }

    let origin = resolve_origin(page, position);
    let header_raw = lines[0].1.trim();
    let header_lower = header_raw.to_ascii_lowercase();
    let first_word = header_lower.split_whitespace().next().unwrap_or("");

    let mut report = match first_word {
        "flowchart" | "graph" => render_flowchart(page, &lines, origin)?,
        "sequencediagram" => render_sequence_diagram(page, &lines[1..], origin)?,
        "statediagram" | "statediagram-v2" => render_state_diagram(page, &lines[1..], origin)?,
        "mindmap" => render_mindmap(page, &lines[1..], origin)?,
        _ => {
            return Err(format!(
                "Unsupported Mermaid diagram type: '{}'",
                header_raw
            ))
        }
    };

    recompute_bound_arrows(page);

    // Prune any orphaned bindings if something unexpected happened, keeping report accurate.
    let existing_bindings: HashSet<String> = page.bindings.iter().map(|b| b.id.clone()).collect();
    report
        .created_binding_ids
        .retain(|id| existing_bindings.contains(id));

    Ok(report)
}

fn resolve_origin(page: &Page, position: Option<[f32; 2]>) -> [f32; 2] {
    if let Some(pos) = position {
        return pos;
    }
    match page_content_bounds(page) {
        Some(bounds) => [bounds.min_x.max(80.0), bounds.max_y + 120.0],
        None => [80.0, 80.0],
    }
}

/// Returns `(indent_spaces, trimmed_line)` for non-empty, non-comment lines.
fn preprocess_lines(source: &str) -> Vec<(usize, String)> {
    let clean = source.strip_prefix('\u{feff}').unwrap_or(source);
    let mut out = Vec::new();
    let mut in_directive = false;
    let mut in_frontmatter = false;
    let mut saw_any_non_empty = false;

    for raw in clean.lines() {
        let trimmed = raw.trim();
        if !saw_any_non_empty && trimmed == "---" {
            in_frontmatter = true;
            saw_any_non_empty = true;
            continue;
        }
        if in_frontmatter {
            if trimmed == "---" {
                in_frontmatter = false;
            }
            continue;
        }
        if in_directive {
            if trimmed.contains("}%%") {
                in_directive = false;
            }
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        saw_any_non_empty = true;
        if trimmed.starts_with("%%{") {
            if !trimmed.contains("}%%") {
                in_directive = true;
            }
            continue;
        }
        if trimmed.starts_with("%%") {
            continue;
        }

        let indent = raw
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        out.push((indent, trimmed.to_string()));
    }
    out
}

fn clean_label(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].to_string();
    }
    // Normalize HTML line breaks and escaped newlines.
    for pat in ["<br/>", "<br />", "<br>", "<BR/>", "<BR />", "<BR>", "\\n"] {
        s = s.replace(pat, "\n");
    }
    s.trim().to_string()
}

fn measure_geo_size(text: &str, kind: GeoKind, size: StrokeSize) -> [f32; 2] {
    if text.is_empty() && kind == GeoKind::Ellipse {
        return [28.0, 28.0];
    }
    let font_px = size.font_px();
    let [nat_w, _] = estimate_text_size(text, font_px, 0.0, true);
    let w = match kind {
        GeoKind::Diamond => (nat_w * 1.35 + 48.0).clamp(144.0, 360.0),
        _ => (nat_w + 36.0).clamp(112.0, 320.0),
    };
    let inner_w = (w - 24.0).max(20.0);
    let [_, est_h] = estimate_text_size(text, font_px, inner_w, false);
    let h = match kind {
        GeoKind::Diamond => (est_h * 1.45 + 44.0).max(88.0),
        _ => (est_h + 28.0).max(54.0),
    };
    [w, h]
}

fn measure_note_size(text: &str, size: StrokeSize) -> [f32; 2] {
    let font_px = size.font_px();
    let [nat_w, _] = estimate_text_size(text, font_px, 0.0, true);
    let w = (nat_w + 36.0).clamp(150.0, 320.0);
    let inner_w = (w - 24.0).max(20.0);
    let [_, est_h] = estimate_text_size(text, font_px, inner_w, false);
    let h = (est_h + 30.0).max(68.0);
    [w, h]
}

fn geo_palette(kind: GeoKind) -> PaletteColor {
    match kind {
        GeoKind::Rectangle => PaletteColor::Blue,
        GeoKind::Pill => PaletteColor::Green,
        GeoKind::Diamond => PaletteColor::Yellow,
        GeoKind::Ellipse => PaletteColor::Cyan,
        GeoKind::Cloud => PaletteColor::Magenta,
        GeoKind::Triangle => PaletteColor::Orange,
        GeoKind::Star => PaletteColor::Red,
    }
}

#[allow(clippy::too_many_arguments)]
fn push_bound_arrow(
    page: &mut Page,
    report: &mut MermaidReport,
    from_id: &str,
    to_id: &str,
    start_anchor: [f32; 2],
    end_anchor: [f32; 2],
    is_exact: bool,
    routing: ArrowRouting,
    bend: f32,
    dash: DashStyle,
    size: StrokeSize,
    arrowhead_start: Arrowhead,
    arrowhead_end: Arrowhead,
    color: PaletteColor,
    label: String,
    z_index: i64,
) {
    let arrow_id = new_id("arrow");
    let mut arrow = Shape::new(
        arrow_id.clone(),
        0.0,
        0.0,
        ShapeKind::Arrow {
            start: [0.0, 0.0],
            end: [60.0, 0.0],
            bend,
            routing,
            arrowhead_start,
            arrowhead_end,
            text: label,
        },
    );
    arrow.z_index = z_index;
    arrow.style.dash = dash;
    arrow.style.size = size;
    arrow.style.color = color;
    page.shapes.push(arrow);
    report.created_shape_ids.push(arrow_id.clone());

    let b_start_id = new_id("bind");
    page.bindings.push(Binding {
        id: b_start_id.clone(),
        arrow_id: arrow_id.clone(),
        target_id: from_id.to_string(),
        terminal: ArrowTerminal::Start,
        normalized_anchor: start_anchor,
        is_exact,
    });
    report.created_binding_ids.push(b_start_id);

    let b_end_id = new_id("bind");
    page.bindings.push(Binding {
        id: b_end_id.clone(),
        arrow_id,
        target_id: to_id.to_string(),
        terminal: ArrowTerminal::End,
        normalized_anchor: end_anchor,
        is_exact,
    });
    report.created_binding_ids.push(b_end_id);
}

// ---------------------------------------------------------------------------
// Shared Directed Graph Layout (Flowchart & State Diagram)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlowDir {
    Td,
    Bt,
    Lr,
    Rl,
}

#[derive(Debug, Clone)]
struct GraphNode {
    label: String,
    geo: GeoKind,
    fill: FillStyle,
    color: Option<PaletteColor>,
    subgraph: Option<usize>,
    size: [f32; 2],
    pos: [f32; 2],
    shape_id: String,
}

#[derive(Debug, Clone)]
struct GraphEdge {
    from: usize,
    to: usize,
    label: String,
    dash: DashStyle,
    stroke: StrokeSize,
    arrowhead_start: Arrowhead,
    arrowhead_end: Arrowhead,
}

#[derive(Debug, Clone)]
struct SubgraphDef {
    title: String,
    parent: Option<usize>,
    members: Vec<usize>,
}

struct GraphModel {
    dir: FlowDir,
    nodes: Vec<GraphNode>,
    node_index: HashMap<String, usize>,
    edges: Vec<GraphEdge>,
    subgraphs: Vec<SubgraphDef>,
    sg_stack: Vec<usize>,
}

impl GraphModel {
    fn new(dir: FlowDir) -> Self {
        Self {
            dir,
            nodes: Vec::new(),
            node_index: HashMap::new(),
            edges: Vec::new(),
            subgraphs: Vec::new(),
            sg_stack: Vec::new(),
        }
    }

    fn ensure_node(&mut self, key: &str, explicit: Option<(String, GeoKind)>) -> usize {
        if let Some(&idx) = self.node_index.get(key) {
            if let Some((label, geo)) = explicit {
                self.nodes[idx].label = label;
                self.nodes[idx].geo = geo;
            }
            if self.nodes[idx].subgraph.is_none() {
                if let Some(&sg) = self.sg_stack.last() {
                    self.nodes[idx].subgraph = Some(sg);
                    if !self.subgraphs[sg].members.contains(&idx) {
                        self.subgraphs[sg].members.push(idx);
                    }
                }
            }
            return idx;
        }

        let idx = self.nodes.len();
        let (label, geo) = explicit.unwrap_or_else(|| (key.to_string(), GeoKind::Rectangle));
        let sg = self.sg_stack.last().copied();
        self.nodes.push(GraphNode {
            label,
            geo,
            fill: FillStyle::Semi,
            color: None,
            subgraph: sg,
            size: [120.0, 56.0],
            pos: [0.0, 0.0],
            shape_id: String::new(),
        });
        self.node_index.insert(key.to_string(), idx);
        if let Some(sg_idx) = sg {
            self.subgraphs[sg_idx].members.push(idx);
        }
        idx
    }

    fn push_subgraph(&mut self, title: String) {
        let parent = self.sg_stack.last().copied();
        let idx = self.subgraphs.len();
        self.subgraphs.push(SubgraphDef {
            title,
            parent,
            members: Vec::new(),
        });
        self.sg_stack.push(idx);
    }

    fn pop_subgraph(&mut self) {
        self.sg_stack.pop();
    }
}

fn layout_and_emit_graph(
    page: &mut Page,
    report: &mut MermaidReport,
    graph: &mut GraphModel,
    origin: [f32; 2],
) {
    let n = graph.nodes.len();
    if n == 0 {
        return;
    }

    // 1. Measure all nodes.
    for node in &mut graph.nodes {
        node.size = measure_geo_size(&node.label, node.geo, StrokeSize::M);
    }

    // 2. Break cycles for topological layering via DFS back-edge detection.
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for e in &graph.edges {
        if e.from != e.to {
            adj[e.from].push(e.to);
        }
    }
    let mut state = vec![0u8; n]; // 0 = unvisited, 1 = visiting, 2 = done
    let mut dag_edges: Vec<(usize, usize)> = Vec::with_capacity(graph.edges.len());

    fn dfs_cycle(
        u: usize,
        adj: &[Vec<usize>],
        state: &mut [u8],
        back_edges: &mut HashSet<(usize, usize)>,
    ) {
        state[u] = 1;
        for &v in &adj[u] {
            if state[v] == 1 {
                back_edges.insert((u, v));
            } else if state[v] == 0 {
                dfs_cycle(v, adj, state, back_edges);
            }
        }
        state[u] = 2;
    }

    let mut back_edges = HashSet::new();
    for i in 0..n {
        if state[i] == 0 {
            dfs_cycle(i, &adj, &mut state, &mut back_edges);
        }
    }
    for e in &graph.edges {
        if e.from == e.to {
            continue;
        }
        if back_edges.contains(&(e.from, e.to)) {
            dag_edges.push((e.to, e.from));
        } else {
            dag_edges.push((e.from, e.to));
        }
    }

    // 3. Longest-path layering on the acyclic graph.
    let mut dag_adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut dag_rev: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut in_deg = vec![0usize; n];
    for &(u, v) in &dag_edges {
        if !dag_adj[u].contains(&v) {
            dag_adj[u].push(v);
            dag_rev[v].push(u);
            in_deg[v] += 1;
        }
    }
    let mut q = VecDeque::new();
    for (i, &deg) in in_deg.iter().enumerate().take(n) {
        if deg == 0 {
            q.push_back(i);
        }
    }
    let mut topo = Vec::with_capacity(n);
    while let Some(u) = q.pop_front() {
        topo.push(u);
        for &v in &dag_adj[u] {
            in_deg[v] -= 1;
            if in_deg[v] == 0 {
                q.push_back(v);
            }
        }
    }
    // Fallback if any cycle remained due to duplicate reversed edges.
    if topo.len() < n {
        for i in 0..n {
            if !topo.contains(&i) {
                topo.push(i);
            }
        }
    }

    let mut rank = vec![0usize; n];
    for &u in &topo {
        let mut r = 0usize;
        for &p in &dag_rev[u] {
            r = r.max(rank[p] + 1);
        }
        rank[u] = r;
    }
    let max_rank = rank.iter().copied().max().unwrap_or(0);
    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for i in 0..n {
        layers[rank[i]].push(i);
    }

    // 4. Barycenter ordering (cluster by top-level subgraph when present so frames stay clean).
    let root_sg: Vec<Option<usize>> = (0..n)
        .map(|i| {
            let mut cur = graph.nodes[i].subgraph;
            while let Some(s) = cur {
                if let Some(p) = graph.subgraphs[s].parent {
                    cur = Some(p);
                } else {
                    break;
                }
            }
            cur
        })
        .collect();

    let mut pos_in_layer = vec![0usize; n];
    let update_pos = |layers: &[Vec<usize>], pos: &mut [usize]| {
        for layer in layers {
            for (idx, &node) in layer.iter().enumerate() {
                pos[node] = idx;
            }
        }
    };
    update_pos(&layers, &mut pos_in_layer);

    for _ in 0..6 {
        // Forward sweep
        for r in 1..=max_rank {
            let mut scored: Vec<(Option<usize>, f32, usize)> = layers[r]
                .iter()
                .map(|&u| {
                    let preds = &dag_rev[u];
                    let avg = if preds.is_empty() {
                        pos_in_layer[u] as f32
                    } else {
                        preds.iter().map(|&p| pos_in_layer[p] as f32).sum::<f32>()
                            / preds.len() as f32
                    };
                    (root_sg[u], avg, u)
                })
                .collect();
            scored.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| a.1.total_cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            layers[r] = scored.into_iter().map(|t| t.2).collect();
            update_pos(&layers, &mut pos_in_layer);
        }
        // Backward sweep
        for r in (0..max_rank).rev() {
            let mut scored: Vec<(Option<usize>, f32, usize)> = layers[r]
                .iter()
                .map(|&u| {
                    let succs = &dag_adj[u];
                    let avg = if succs.is_empty() {
                        pos_in_layer[u] as f32
                    } else {
                        succs.iter().map(|&s| pos_in_layer[s] as f32).sum::<f32>()
                            / succs.len() as f32
                    };
                    (root_sg[u], avg, u)
                })
                .collect();
            scored.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| a.1.total_cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            layers[r] = scored.into_iter().map(|t| t.2).collect();
            update_pos(&layers, &mut pos_in_layer);
        }
    }

    // 5. Coordinate assignment.
    let horizontal = matches!(graph.dir, FlowDir::Lr | FlowDir::Rl);
    let reversed = matches!(graph.dir, FlowDir::Bt | FlowDir::Rl);
    let layer_order: Vec<usize> = if reversed {
        (0..=max_rank).rev().collect()
    } else {
        (0..=max_rank).collect()
    };

    let has_edge_labels = graph.edges.iter().any(|e| !e.label.is_empty());
    let primary_gap = if horizontal {
        if has_edge_labels {
            130.0
        } else {
            100.0
        }
    } else if has_edge_labels {
        104.0
    } else {
        84.0
    };
    let sibling_gap = if horizontal { 64.0 } else { 72.0 };
    let sg_extra_gap = 40.0;

    let mut layer_spans: Vec<f32> = vec![0.0; max_rank + 1];
    let mut layer_depths: Vec<f32> = vec![0.0; max_rank + 1];
    for r in 0..=max_rank {
        let layer = &layers[r];
        let mut span = 0.0f32;
        let mut depth = 0.0f32;
        for (i, &u) in layer.iter().enumerate() {
            let [w, h] = graph.nodes[u].size;
            if horizontal {
                span += h;
                depth = depth.max(w);
            } else {
                span += w;
                depth = depth.max(h);
            }
            if i + 1 < layer.len() {
                span += sibling_gap;
                if root_sg[u] != root_sg[layer[i + 1]] {
                    span += sg_extra_gap;
                }
            }
        }
        layer_spans[r] = span;
        layer_depths[r] = depth;
    }

    let max_span = layer_spans.iter().copied().fold(0.0f32, f32::max);
    let sg_pad_x = if graph.subgraphs.is_empty() {
        0.0
    } else {
        36.0
    };
    let sg_pad_top = if graph.subgraphs.is_empty() {
        0.0
    } else {
        48.0
    };

    let mut primary_cursor = if horizontal {
        origin[0] + sg_pad_x
    } else {
        origin[1] + sg_pad_top
    };
    let base_secondary = if horizontal {
        origin[1] + sg_pad_top
    } else {
        origin[0] + sg_pad_x
    };

    for &r in &layer_order {
        let layer = &layers[r];
        let mut sec_cursor = base_secondary + (max_span - layer_spans[r]) * 0.5;
        let depth = layer_depths[r];
        for (i, &u) in layer.iter().enumerate() {
            let [w, h] = graph.nodes[u].size;
            if horizontal {
                graph.nodes[u].pos = [primary_cursor + (depth - w) * 0.5, sec_cursor];
                sec_cursor += h + sibling_gap;
            } else {
                graph.nodes[u].pos = [sec_cursor, primary_cursor + (depth - h) * 0.5];
                sec_cursor += w + sibling_gap;
            }
            if i + 1 < layer.len() && root_sg[u] != root_sg[layer[i + 1]] {
                sec_cursor += sg_extra_gap;
            }
        }
        primary_cursor += depth + primary_gap;
    }

    // 6. Emit subgraph Frames (innermost first so nested frames expand cleanly) and assign z-order.
    let mut z = page.next_z_index();
    let mut sg_shape_ids: Vec<Option<String>> = vec![None; graph.subgraphs.len()];
    let mut sg_aabbs: Vec<Option<Aabb>> = vec![None; graph.subgraphs.len()];
    let mut sg_children: Vec<Vec<usize>> = vec![Vec::new(); graph.subgraphs.len()];
    for (idx, sg) in graph.subgraphs.iter().enumerate() {
        if let Some(p) = sg.parent {
            sg_children[p].push(idx);
        }
    }

    // Process subgraphs in reverse creation order (children before parents).
    for sg_idx in (0..graph.subgraphs.len()).rev() {
        let mut acc: Option<Aabb> = None;
        for &m in &graph.subgraphs[sg_idx].members {
            let nb = Aabb::from_xywh(
                graph.nodes[m].pos[0],
                graph.nodes[m].pos[1],
                graph.nodes[m].size[0],
                graph.nodes[m].size[1],
            );
            acc = Some(match acc {
                Some(prev) => prev.union(nb),
                None => nb,
            });
        }
        for &child_sg in &sg_children[sg_idx] {
            if let Some(cb) = sg_aabbs[child_sg] {
                acc = Some(match acc {
                    Some(prev) => prev.union(cb),
                    None => cb,
                });
            }
        }
        let Some(inner) = acc else {
            continue;
        };
        let pad_x = 36.0;
        let pad_top = 48.0;
        let pad_bottom = 36.0;
        let frame_aabb = Aabb {
            min_x: inner.min_x - pad_x,
            min_y: inner.min_y - pad_top,
            max_x: inner.max_x + pad_x,
            max_y: inner.max_y + pad_bottom,
        };
        sg_aabbs[sg_idx] = Some(frame_aabb);
        sg_shape_ids[sg_idx] = Some(new_id("frame"));
    }

    // Push frames from outermost to innermost so parent frames sit behind child frames.
    for sg_idx in 0..graph.subgraphs.len() {
        let (Some(fid), Some(fb)) = (&sg_shape_ids[sg_idx], sg_aabbs[sg_idx]) else {
            continue;
        };
        let parent_sg = graph.subgraphs[sg_idx].parent;
        let (parent_id, local_x, local_y) = if let Some(psg) = parent_sg {
            if let (Some(pfid), Some(pfb)) = (&sg_shape_ids[psg], sg_aabbs[psg]) {
                (
                    Some(pfid.clone()),
                    fb.min_x - pfb.min_x,
                    fb.min_y - pfb.min_y,
                )
            } else {
                (None, fb.min_x, fb.min_y)
            }
        } else {
            (None, fb.min_x, fb.min_y)
        };
        let mut frame = Shape::new(
            fid.clone(),
            local_x,
            local_y,
            ShapeKind::Frame {
                name: graph.subgraphs[sg_idx].title.clone(),
                w: fb.width(),
                h: fb.height(),
            },
        );
        frame.parent_id = parent_id;
        frame.z_index = z;
        z += 1;
        page.shapes.push(frame);
        report.created_shape_ids.push(fid.clone());
    }

    // 7. Emit node shapes (converting to frame-local coords when inside a subgraph).
    for node in &mut graph.nodes {
        let sid = new_id("shape");
        node.shape_id = sid.clone();
        let (parent_id, lx, ly) = if let Some(sg_idx) = node.subgraph {
            if let (Some(fid), Some(fb)) = (&sg_shape_ids[sg_idx], sg_aabbs[sg_idx]) {
                (
                    Some(fid.clone()),
                    node.pos[0] - fb.min_x,
                    node.pos[1] - fb.min_y,
                )
            } else {
                (None, node.pos[0], node.pos[1])
            }
        } else {
            (None, node.pos[0], node.pos[1])
        };

        let mut shape = Shape::new(
            sid.clone(),
            lx,
            ly,
            ShapeKind::Geo {
                geo: node.geo,
                w: node.size[0],
                h: node.size[1],
                text: node.label.clone(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        );
        shape.parent_id = parent_id;
        shape.z_index = z;
        z += 1;
        shape.style.fill = node.fill;
        shape.style.color = node.color.unwrap_or_else(|| geo_palette(node.geo));
        page.shapes.push(shape);
        report.created_shape_ids.push(sid);
    }

    // 8. Emit bound arrows with smart curve routing for back-edges, skip-layer edges, and parallel pairs.
    let mut pair_counts: HashMap<(usize, usize), usize> = HashMap::new();
    for e in &graph.edges {
        let key = if e.from <= e.to {
            (e.from, e.to)
        } else {
            (e.to, e.from)
        };
        *pair_counts.entry(key).or_insert(0) += 1;
    }
    let mut pair_seen: HashMap<(usize, usize), usize> = HashMap::new();

    for e in &graph.edges {
        let key = if e.from <= e.to {
            (e.from, e.to)
        } else {
            (e.to, e.from)
        };
        let seen = *pair_seen.entry(key).or_insert(0);
        *pair_seen.get_mut(&key).unwrap() += 1;
        let total_pair = pair_counts[&key];

        let r_from = rank[e.from];
        let r_to = rank[e.to];
        let is_self = e.from == e.to;
        let is_back = r_from >= r_to && !is_self;
        let skips_layers = !is_self && r_to.abs_diff(r_from) > 1;

        let (routing, bend, start_anchor, end_anchor, is_exact) = if is_self {
            (ArrowRouting::Curved, 48.0, [1.0, 0.3], [1.0, 0.7], true)
        } else if total_pair > 1 {
            let sign = if seen.is_multiple_of(2) { 1.0 } else { -1.0 };
            (
                ArrowRouting::Curved,
                sign * (36.0 + 18.0 * (seen / 2) as f32),
                [0.5, 0.5],
                [0.5, 0.5],
                false,
            )
        } else if is_back {
            (ArrowRouting::Curved, 52.0, [0.5, 0.5], [0.5, 0.5], false)
        } else if skips_layers {
            (ArrowRouting::Curved, 42.0, [0.5, 0.5], [0.5, 0.5], false)
        } else {
            (ArrowRouting::Straight, 0.0, [0.5, 0.5], [0.5, 0.5], false)
        };

        let from_id = &graph.nodes[e.from].shape_id;
        let to_id = &graph.nodes[e.to].shape_id;
        push_bound_arrow(
            page,
            report,
            from_id,
            to_id,
            start_anchor,
            end_anchor,
            is_exact,
            routing,
            bend,
            e.dash,
            e.stroke,
            e.arrowhead_start,
            e.arrowhead_end,
            PaletteColor::Foreground,
            e.label.clone(),
            z,
        );
        z += 1;
    }
}

// ---------------------------------------------------------------------------
// 1. Flowchart / Graph Parser
// ---------------------------------------------------------------------------

fn render_flowchart(
    page: &mut Page,
    lines: &[(usize, String)],
    origin: [f32; 2],
) -> Result<MermaidReport, String> {
    let header_parts: Vec<&str> = lines[0].1.split_whitespace().collect();
    let dir = match header_parts
        .get(1)
        .map(|s| s.to_ascii_uppercase())
        .as_deref()
    {
        Some("LR") => FlowDir::Lr,
        Some("RL") => FlowDir::Rl,
        Some("BT") => FlowDir::Bt,
        _ => FlowDir::Td,
    };

    let mut graph = GraphModel::new(dir);

    for (_, line) in &lines[1..] {
        for stmt in split_semicolons(line) {
            let s = stmt.trim();
            if s.is_empty() || s.starts_with("%%") {
                continue;
            }
            let lower = s.to_ascii_lowercase();
            if lower.starts_with("classdef ")
                || lower.starts_with("class ")
                || lower.starts_with("style ")
                || lower.starts_with("linkstyle ")
                || lower.starts_with("click ")
                || lower.starts_with("direction ")
            {
                continue;
            }
            if lower == "end" {
                graph.pop_subgraph();
                continue;
            }
            if lower.starts_with("subgraph ") || lower == "subgraph" {
                let title = parse_subgraph_title(s);
                graph.push_subgraph(title);
                continue;
            }

            parse_flowchart_statement(s, &mut graph);
        }
    }

    if graph.nodes.is_empty() {
        return Err("Flowchart contains no nodes".to_string());
    }

    let mut report = MermaidReport {
        diagram_type: "flowchart".to_string(),
        ..Default::default()
    };
    layout_and_emit_graph(page, &mut report, &mut graph, origin);
    Ok(report)
}

fn split_semicolons(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut depth = 0usize;
    for ch in line.chars() {
        match ch {
            '"' => {
                in_quote = !in_quote;
                cur.push(ch);
            }
            '[' | '(' | '{' if !in_quote => {
                depth += 1;
                cur.push(ch);
            }
            ']' | ')' | '}' if !in_quote => {
                depth = depth.saturating_sub(1);
                cur.push(ch);
            }
            ';' if !in_quote && depth == 0 => {
                parts.push(std::mem::take(&mut cur));
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        parts.push(cur);
    }
    parts
}

fn parse_subgraph_title(stmt: &str) -> String {
    let rest = stmt
        .trim()
        .strip_prefix("subgraph")
        .or_else(|| stmt.trim().get(8..))
        .unwrap_or("")
        .trim();
    if rest.is_empty() {
        return "Group".to_string();
    }
    if let (Some(lb), Some(rb)) = (rest.find('['), rest.rfind(']')) {
        if lb < rb {
            let inner = clean_label(&rest[lb + 1..rb]);
            if !inner.is_empty() {
                return inner;
            }
        }
    }
    clean_label(rest)
}

#[derive(Debug, Clone)]
struct EdgeOp {
    label: String,
    dash: DashStyle,
    stroke: StrokeSize,
    arrowhead_start: Arrowhead,
    arrowhead_end: Arrowhead,
}

fn parse_flowchart_statement(stmt: &str, graph: &mut GraphModel) {
    let mut segments: Vec<String> = Vec::new();
    let mut ops: Vec<EdgeOp> = Vec::new();

    let bytes = stmt.as_bytes();
    let mut i = 0usize;
    let mut seg_start = 0usize;
    let mut in_quote = false;
    let mut bracket_depth = 0usize;

    while i < bytes.len() {
        let ch = bytes[i] as char;
        if ch == '"' {
            in_quote = !in_quote;
            i += 1;
            continue;
        }
        if !in_quote {
            match ch {
                '[' | '(' | '{' => {
                    bracket_depth += 1;
                    i += 1;
                    continue;
                }
                ']' | ')' | '}' => {
                    bracket_depth = bracket_depth.saturating_sub(1);
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }

        if !in_quote && bracket_depth == 0 {
            if let Some((op, next_idx)) = try_match_edge_op(stmt, i) {
                segments.push(stmt[seg_start..i].trim().to_string());
                ops.push(op);
                i = next_idx;
                seg_start = i;
                continue;
            }
        }

        i += ch.len_utf8();
    }
    segments.push(stmt[seg_start..].trim().to_string());

    if ops.is_empty() {
        // Standalone node or &-separated nodes.
        for tok in split_ampersands(&segments[0]) {
            if let Some((id, explicit)) = parse_node_token(&tok) {
                graph.ensure_node(&id, explicit);
            }
        }
        return;
    }

    let mut node_groups: Vec<Vec<usize>> = Vec::with_capacity(segments.len());
    for seg in &segments {
        let mut group = Vec::new();
        for tok in split_ampersands(seg) {
            if let Some((id, explicit)) = parse_node_token(&tok) {
                group.push(graph.ensure_node(&id, explicit));
            }
        }
        node_groups.push(group);
    }

    for (idx, op) in ops.into_iter().enumerate() {
        let left = &node_groups[idx];
        let right = &node_groups[idx + 1];
        for &u in left {
            for &v in right {
                graph.edges.push(GraphEdge {
                    from: u,
                    to: v,
                    label: op.label.clone(),
                    dash: op.dash,
                    stroke: op.stroke,
                    arrowhead_start: op.arrowhead_start,
                    arrowhead_end: op.arrowhead_end,
                });
            }
        }
    }
}

fn split_ampersands(seg: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut depth = 0usize;
    for ch in seg.chars() {
        match ch {
            '"' => {
                in_quote = !in_quote;
                cur.push(ch);
            }
            '[' | '(' | '{' if !in_quote => {
                depth += 1;
                cur.push(ch);
            }
            ']' | ')' | '}' if !in_quote => {
                depth = depth.saturating_sub(1);
                cur.push(ch);
            }
            '&' if !in_quote && depth == 0 => {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn try_match_edge_op(s: &str, idx: usize) -> Option<(EdgeOp, usize)> {
    let rest = &s[idx..];
    // Must not start mid-identifier for `o--o` / `x--x` unless preceded by whitespace.
    let prev_ok = idx == 0
        || s[..idx]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_whitespace() || matches!(c, ']' | ')' | '}'));

    // Inline labeled edges: `-- label -->`, `-- label ---`, `-. label .->`, `== label ==>`
    if prev_ok {
        for (start_pat, end_pats, dash, stroke, arrow_end) in [
            (
                "-- ",
                [" -->", " ---"].as_slice(),
                DashStyle::Solid,
                StrokeSize::M,
                Arrowhead::Arrow,
            ),
            (
                "-. ",
                [" .->", " .-"].as_slice(),
                DashStyle::Dashed,
                StrokeSize::M,
                Arrowhead::Arrow,
            ),
            (
                "== ",
                [" ==>", " ==="].as_slice(),
                DashStyle::Solid,
                StrokeSize::L,
                Arrowhead::Arrow,
            ),
        ] {
            if let Some(after_start) = rest.strip_prefix(start_pat) {
                let mut best: Option<(usize, &str)> = None;
                for &ep in end_pats {
                    if let Some(pos) = after_start.find(ep) {
                        if best.is_none_or(|(bpos, _)| pos < bpos) {
                            best = Some((pos, ep));
                        }
                    }
                }
                if let Some((pos, ep)) = best {
                    let label = clean_label(&after_start[..pos]);
                    let end_head = if ep.contains('>') {
                        arrow_end
                    } else {
                        Arrowhead::None
                    };
                    let consumed = start_pat.len() + pos + ep.len();
                    return Some((
                        EdgeOp {
                            label,
                            dash,
                            stroke,
                            arrowhead_start: Arrowhead::None,
                            arrowhead_end: end_head,
                        },
                        idx + consumed,
                    ));
                }
            }
        }
    }

    // Standard operators ordered longest-first.
    let patterns: &[(&str, DashStyle, StrokeSize, Arrowhead, Arrowhead)] = &[
        (
            "<-.->",
            DashStyle::Dashed,
            StrokeSize::M,
            Arrowhead::Arrow,
            Arrowhead::Arrow,
        ),
        (
            "<-->",
            DashStyle::Solid,
            StrokeSize::M,
            Arrowhead::Arrow,
            Arrowhead::Arrow,
        ),
        (
            "<==>",
            DashStyle::Solid,
            StrokeSize::L,
            Arrowhead::Arrow,
            Arrowhead::Arrow,
        ),
        (
            "-.->",
            DashStyle::Dashed,
            StrokeSize::M,
            Arrowhead::None,
            Arrowhead::Arrow,
        ),
        (
            "-.-",
            DashStyle::Dashed,
            StrokeSize::M,
            Arrowhead::None,
            Arrowhead::None,
        ),
        (
            "o--o",
            DashStyle::Solid,
            StrokeSize::M,
            Arrowhead::Dot,
            Arrowhead::Dot,
        ),
        (
            "x--x",
            DashStyle::Solid,
            StrokeSize::M,
            Arrowhead::Diamond,
            Arrowhead::Diamond,
        ),
        (
            "-->",
            DashStyle::Solid,
            StrokeSize::M,
            Arrowhead::None,
            Arrowhead::Arrow,
        ),
        (
            "---",
            DashStyle::Solid,
            StrokeSize::M,
            Arrowhead::None,
            Arrowhead::None,
        ),
        (
            "==>",
            DashStyle::Solid,
            StrokeSize::L,
            Arrowhead::None,
            Arrowhead::Arrow,
        ),
        (
            "===",
            DashStyle::Solid,
            StrokeSize::L,
            Arrowhead::None,
            Arrowhead::None,
        ),
        (
            "--o",
            DashStyle::Solid,
            StrokeSize::M,
            Arrowhead::None,
            Arrowhead::Dot,
        ),
        (
            "--x",
            DashStyle::Solid,
            StrokeSize::M,
            Arrowhead::None,
            Arrowhead::Diamond,
        ),
        (
            "->",
            DashStyle::Solid,
            StrokeSize::M,
            Arrowhead::None,
            Arrowhead::Arrow,
        ),
    ];

    for &(pat, dash, stroke, a_start, a_end) in patterns {
        if rest.starts_with(pat) {
            if (pat.starts_with('o') || pat.starts_with('x')) && !prev_ok {
                continue;
            }
            let mut next_idx = idx + pat.len();
            let mut label = String::new();
            let after = s[next_idx..].trim_start();
            let ws_skipped = s[next_idx..].len() - after.len();
            if let Some(after_pipe) = after.strip_prefix('|') {
                if let Some(end_pipe) = after_pipe.find('|') {
                    label = clean_label(&after_pipe[..end_pipe]);
                    next_idx += ws_skipped + 1 + end_pipe + 1;
                }
            }
            return Some((
                EdgeOp {
                    label,
                    dash,
                    stroke,
                    arrowhead_start: a_start,
                    arrowhead_end: a_end,
                },
                next_idx,
            ));
        }
    }

    None
}

fn parse_node_token(raw: &str) -> Option<(String, Option<(String, GeoKind)>)> {
    let mut tok = raw.trim();
    if tok.is_empty() {
        return None;
    }
    // Strip optional `:::className` suffix.
    if let Some(pos) = tok.rfind(":::") {
        let suffix = &tok[pos + 3..];
        if !suffix.contains([']', ')', '}']) {
            tok = tok[..pos].trim();
        }
    }
    if tok.is_empty() {
        return None;
    }

    // Find first shape delimiter outside quotes.
    let delim_pos = tok.find(['[', '(', '{', '>']);
    let Some(pos) = delim_pos else {
        let id = tok.trim_matches('"').trim();
        if id.is_empty() {
            return None;
        }
        return Some((id.to_string(), None));
    };

    let id = tok[..pos].trim();
    if id.is_empty() {
        return None;
    }
    let shape_part = tok[pos..].trim();

    let (geo, inner) = if let Some(s) = shape_part
        .strip_prefix("(((")
        .and_then(|s| s.strip_suffix(")))"))
    {
        (GeoKind::Ellipse, s)
    } else if let Some(s) = shape_part
        .strip_prefix("((")
        .and_then(|s| s.strip_suffix("))"))
    {
        (GeoKind::Ellipse, s)
    } else if let Some(s) = shape_part
        .strip_prefix("([")
        .and_then(|s| s.strip_suffix("])"))
    {
        (GeoKind::Pill, s)
    } else if let Some(s) = shape_part
        .strip_prefix("[(")
        .and_then(|s| s.strip_suffix(")]"))
    {
        (GeoKind::Pill, s)
    } else if let Some(s) = shape_part
        .strip_prefix("[[")
        .and_then(|s| s.strip_suffix("]]"))
    {
        (GeoKind::Rectangle, s)
    } else if let Some(s) = shape_part
        .strip_prefix("[/")
        .and_then(|s| s.strip_suffix("/]"))
    {
        (GeoKind::Rectangle, s)
    } else if let Some(s) = shape_part
        .strip_prefix("[\\")
        .and_then(|s| s.strip_suffix("\\]"))
    {
        (GeoKind::Rectangle, s)
    } else if let Some(s) = shape_part
        .strip_prefix("{{")
        .and_then(|s| s.strip_suffix("}}"))
    {
        (GeoKind::Diamond, s)
    } else if let Some(s) = shape_part
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
    {
        (GeoKind::Rectangle, s)
    } else if let Some(s) = shape_part
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
    {
        (GeoKind::Pill, s)
    } else if let Some(s) = shape_part
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
    {
        (GeoKind::Diamond, s)
    } else if let Some(s) = shape_part
        .strip_prefix('>')
        .and_then(|s| s.strip_suffix(']'))
    {
        (GeoKind::Rectangle, s)
    } else {
        (GeoKind::Rectangle, shape_part)
    };

    let label = clean_label(inner);
    let label = if label.is_empty() {
        id.to_string()
    } else {
        label
    };
    Some((id.to_string(), Some((label, geo))))
}

// ---------------------------------------------------------------------------
// 2. Sequence Diagram
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct SeqParticipant {
    label: String,
    is_actor: bool,
    size: [f32; 2],
    center_x: f32,
    lifeline_id: String,
}

#[derive(Debug, Clone)]
enum SeqStep {
    Message {
        from: usize,
        to: usize,
        label: String,
        dashed: bool,
    },
    Note {
        left_col: usize,
        right_col: usize,
        placement: NotePlacement,
        text: String,
        size: [f32; 2],
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotePlacement {
    Over,
    LeftOf,
    RightOf,
}

fn render_sequence_diagram(
    page: &mut Page,
    lines: &[(usize, String)],
    origin: [f32; 2],
) -> Result<MermaidReport, String> {
    let mut participants: Vec<SeqParticipant> = Vec::new();
    let mut p_map: HashMap<String, usize> = HashMap::new();
    let mut steps: Vec<SeqStep> = Vec::new();

    let ensure_participant = |participants: &mut Vec<SeqParticipant>,
                              p_map: &mut HashMap<String, usize>,
                              id: &str,
                              label: Option<String>,
                              is_actor: Option<bool>|
     -> usize {
        if let Some(&idx) = p_map.get(id) {
            if let Some(lbl) = label {
                participants[idx].label = lbl;
            }
            if let Some(act) = is_actor {
                participants[idx].is_actor = act;
            }
            return idx;
        }
        let idx = participants.len();
        participants.push(SeqParticipant {
            label: label.unwrap_or_else(|| id.to_string()),
            is_actor: is_actor.unwrap_or(false),
            size: [130.0, 56.0],
            center_x: 0.0,
            lifeline_id: String::new(),
        });
        p_map.insert(id.to_string(), idx);
        idx
    };

    for (_, line) in lines {
        let s = line.trim();
        if s.is_empty() || s.starts_with("%%") {
            continue;
        }
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("participant ") || lower.starts_with("actor ") {
            let is_actor = lower.starts_with("actor ");
            let rest = if is_actor { &s[6..] } else { &s[12..] }.trim();
            let (id, label) = if let Some((l, r)) = split_as_keyword(rest) {
                (l.trim(), Some(clean_label(r)))
            } else {
                (rest, None)
            };
            if !id.is_empty() {
                ensure_participant(&mut participants, &mut p_map, id, label, Some(is_actor));
            }
            continue;
        }
        if lower.starts_with("note ") {
            if let Some(step) = parse_seq_note(s, &mut participants, &mut p_map, ensure_participant)
            {
                steps.push(step);
            }
            continue;
        }
        if lower == "autonumber"
            || lower == "end"
            || lower.starts_with("activate ")
            || lower.starts_with("deactivate ")
            || lower.starts_with("loop ")
            || lower.starts_with("alt ")
            || lower.starts_with("else")
            || lower.starts_with("opt ")
            || lower.starts_with("rect ")
        {
            continue;
        }

        if let Some((from_id, to_id, label, dashed)) = parse_seq_message(s) {
            let from = ensure_participant(&mut participants, &mut p_map, &from_id, None, None);
            let to = ensure_participant(&mut participants, &mut p_map, &to_id, None, None);
            steps.push(SeqStep::Message {
                from,
                to,
                label,
                dashed,
            });
        }
    }

    if participants.is_empty() {
        return Err("Sequence diagram contains no participants or messages".to_string());
    }

    // Measure participants and compute column centers (>= 220px spacing).
    let mut header_h = 56.0f32;
    for p in &mut participants {
        let geo = if p.is_actor {
            GeoKind::Pill
        } else {
            GeoKind::Rectangle
        };
        let sz = measure_geo_size(&p.label, geo, StrokeSize::M);
        p.size = [sz[0].max(130.0), sz[1].max(56.0)];
        header_h = header_h.max(p.size[1]);
    }

    let mut extra_left = 0.0f32;
    for step in &mut steps {
        if let SeqStep::Note {
            left_col,
            placement,
            size,
            text,
            ..
        } = step
        {
            *size = measure_note_size(text, StrokeSize::S);
            if *placement == NotePlacement::LeftOf && *left_col == 0 {
                extra_left = extra_left.max(size[0] + 36.0);
            }
        }
    }

    let mut cur_center_x = origin[0] + extra_left + participants[0].size[0] * 0.5;
    participants[0].center_x = cur_center_x;
    for i in 1..participants.len() {
        let min_step =
            (participants[i - 1].size[0] * 0.5 + participants[i].size[0] * 0.5 + 84.0).max(220.0);
        cur_center_x += min_step;
        participants[i].center_x = cur_center_x;
    }

    // Compute row Y positions.
    let header_y = origin[1];
    let lifeline_start_y = header_y + header_h + 6.0;
    let mut row_y = lifeline_start_y + 42.0;
    let mut step_ys = Vec::with_capacity(steps.len());
    for step in &steps {
        match step {
            SeqStep::Message { .. } => {
                step_ys.push(row_y);
                row_y += 66.0;
            }
            SeqStep::Note { size, .. } => {
                step_ys.push(row_y);
                row_y += size[1] + 28.0;
            }
        }
    }
    let lifeline_end_y = (row_y + 24.0).max(lifeline_start_y + 120.0);
    let lifeline_h = lifeline_end_y - lifeline_start_y;

    let mut report = MermaidReport {
        diagram_type: "sequenceDiagram".to_string(),
        ..Default::default()
    };
    let mut z = page.next_z_index();

    // 1. Lifelines (ShapeKind::Line so overlapping-shapes skips them and bindings snap cleanly).
    for p in &mut participants {
        let lid = new_id("line");
        p.lifeline_id = lid.clone();
        let mut line = Shape::new(
            lid.clone(),
            p.center_x,
            lifeline_start_y,
            ShapeKind::Line {
                points: vec![[0.0, 0.0], [0.0, lifeline_h]],
            },
        );
        line.z_index = z;
        z += 1;
        line.style.dash = DashStyle::Dashed;
        line.style.color = PaletteColor::Muted;
        line.style.size = StrokeSize::S;
        page.shapes.push(line);
        report.created_shape_ids.push(lid);
    }

    // 2. Participant header boxes.
    for p in &participants {
        let sid = new_id("shape");
        let geo = if p.is_actor {
            GeoKind::Pill
        } else {
            GeoKind::Rectangle
        };
        let mut header = Shape::new(
            sid.clone(),
            p.center_x - p.size[0] * 0.5,
            header_y,
            ShapeKind::Geo {
                geo,
                w: p.size[0],
                h: header_h,
                text: p.label.clone(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        );
        header.z_index = z;
        z += 1;
        header.style.fill = FillStyle::Semi;
        header.style.color = if p.is_actor {
            PaletteColor::Cyan
        } else {
            PaletteColor::Blue
        };
        page.shapes.push(header);
        report.created_shape_ids.push(sid);
    }

    // 3. Message arrows & Notes.
    for (step, y) in steps.into_iter().zip(step_ys) {
        match step {
            SeqStep::Message {
                from,
                to,
                label,
                dashed,
            } => {
                let t = ((y - lifeline_start_y) / lifeline_h).clamp(0.02, 0.98);
                let dash = if dashed {
                    DashStyle::Dashed
                } else {
                    DashStyle::Solid
                };
                if from == to {
                    let dt = (24.0 / lifeline_h).min(0.15);
                    let t1 = (t - dt * 0.5).max(0.02);
                    let t2 = (t + dt * 0.5).min(0.98);
                    push_bound_arrow(
                        page,
                        &mut report,
                        &participants[from].lifeline_id,
                        &participants[to].lifeline_id,
                        [0.0, t1],
                        [0.0, t2],
                        true,
                        ArrowRouting::Curved,
                        54.0,
                        dash,
                        StrokeSize::M,
                        Arrowhead::None,
                        Arrowhead::Arrow,
                        PaletteColor::Foreground,
                        label,
                        z,
                    );
                } else {
                    push_bound_arrow(
                        page,
                        &mut report,
                        &participants[from].lifeline_id,
                        &participants[to].lifeline_id,
                        [0.0, t],
                        [0.0, t],
                        true,
                        ArrowRouting::Straight,
                        0.0,
                        dash,
                        StrokeSize::M,
                        Arrowhead::None,
                        Arrowhead::Arrow,
                        PaletteColor::Foreground,
                        label,
                        z,
                    );
                }
                z += 1;
            }
            SeqStep::Note {
                left_col,
                right_col,
                placement,
                text,
                size,
            } => {
                let nid = new_id("note");
                let x = match placement {
                    NotePlacement::Over => {
                        let mid = (participants[left_col].center_x
                            + participants[right_col].center_x)
                            * 0.5;
                        mid - size[0] * 0.5
                    }
                    NotePlacement::LeftOf => participants[left_col].center_x - size[0] - 18.0,
                    NotePlacement::RightOf => participants[left_col].center_x + 18.0,
                };
                let mut note = Shape::new(
                    nid.clone(),
                    x,
                    y - size[1] * 0.5,
                    ShapeKind::Note {
                        text,
                        w: size[0],
                        h: size[1],
                    },
                );
                note.z_index = z;
                z += 1;
                note.style.size = StrokeSize::S;
                note.style.color = PaletteColor::Yellow;
                note.style.fill = FillStyle::Semi;
                page.shapes.push(note);
                report.created_shape_ids.push(nid);
            }
        }
    }

    Ok(report)
}

fn split_as_keyword(s: &str) -> Option<(&str, &str)> {
    // Case-insensitive search for ` as `.
    let lower = s.to_ascii_lowercase();
    let pos = lower.find(" as ")?;
    Some((&s[..pos], &s[pos + 4..]))
}

fn parse_seq_message(s: &str) -> Option<(String, String, String, bool)> {
    let (lhs, label) = if let Some(colon) = s.find(':') {
        (&s[..colon], clean_label(&s[colon + 1..]))
    } else {
        (s, String::new())
    };
    let ops = [
        "-->>", "->>", "-->", "->", "--x", "-x", "--)", "-)", "<<-->>", "<<->>",
    ];
    for op in ops {
        if let Some(pos) = lhs.find(op) {
            let from = lhs[..pos].trim().trim_end_matches(['+', '-']).trim();
            let to = lhs[pos + op.len()..]
                .trim()
                .trim_start_matches(['+', '-'])
                .trim();
            if !from.is_empty() && !to.is_empty() {
                let dashed = op.starts_with("--") || op.starts_with("<<--");
                return Some((from.to_string(), to.to_string(), label, dashed));
            }
        }
    }
    None
}

fn parse_seq_note<F>(
    s: &str,
    participants: &mut Vec<SeqParticipant>,
    p_map: &mut HashMap<String, usize>,
    mut ensure: F,
) -> Option<SeqStep>
where
    F: FnMut(
        &mut Vec<SeqParticipant>,
        &mut HashMap<String, usize>,
        &str,
        Option<String>,
        Option<bool>,
    ) -> usize,
{
    let colon = s.find(':')?;
    let header = s[4..colon].trim(); // skip "note"
    let text = clean_label(&s[colon + 1..]);
    let lower = header.to_ascii_lowercase();

    let (placement, targets_str) = if let Some(rest) = lower.strip_prefix("over ") {
        (NotePlacement::Over, &header[header.len() - rest.len()..])
    } else if let Some(rest) = lower.strip_prefix("left of ") {
        (NotePlacement::LeftOf, &header[header.len() - rest.len()..])
    } else {
        let rest = lower.strip_prefix("right of ")?;
        (NotePlacement::RightOf, &header[header.len() - rest.len()..])
    };

    let targets: Vec<&str> = targets_str
        .split(',')
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .collect();
    if targets.is_empty() {
        return None;
    }
    let first = ensure(participants, p_map, targets[0], None, None);
    let last = if targets.len() > 1 {
        ensure(participants, p_map, targets[targets.len() - 1], None, None)
    } else {
        first
    };
    Some(SeqStep::Note {
        left_col: first,
        right_col: last,
        placement,
        text,
        size: [160.0, 72.0],
    })
}

// ---------------------------------------------------------------------------
// 3. State Diagram
// ---------------------------------------------------------------------------

fn render_state_diagram(
    page: &mut Page,
    lines: &[(usize, String)],
    origin: [f32; 2],
) -> Result<MermaidReport, String> {
    let mut graph = GraphModel::new(FlowDir::Td);

    let ensure_state = |graph: &mut GraphModel, id: &str, as_target: bool| -> usize {
        if id == "[*]" {
            let key = if as_target { "__end__" } else { "__start__" };
            let idx = graph.ensure_node(key, Some((String::new(), GeoKind::Ellipse)));
            graph.nodes[idx].fill = FillStyle::Solid;
            graph.nodes[idx].color = Some(PaletteColor::Foreground);
            idx
        } else if graph.node_index.contains_key(id) {
            graph.ensure_node(id, None)
        } else {
            graph.ensure_node(id, Some((id.to_string(), GeoKind::Pill)))
        }
    };

    for (_, line) in lines {
        let s = line.trim();
        if s.is_empty() || s.starts_with("%%") {
            continue;
        }
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("direction ") {
            if lower.contains("lr") {
                graph.dir = FlowDir::Lr;
            } else if lower.contains("rl") {
                graph.dir = FlowDir::Rl;
            } else if lower.contains("bt") {
                graph.dir = FlowDir::Bt;
            } else {
                graph.dir = FlowDir::Td;
            }
            continue;
        }
        if s == "}" {
            graph.pop_subgraph();
            continue;
        }
        if lower.starts_with("state ") {
            if let Some(before_brace) = s.strip_suffix('{') {
                let title = before_brace[6..].trim();
                let title = if let Some((l, _)) = split_as_keyword(title) {
                    clean_label(l)
                } else {
                    clean_label(title)
                };
                graph.push_subgraph(title);
                continue;
            }
            // `state "My Label" as S1`
            let rest = s[6..].trim();
            if let Some((lhs, rhs)) = split_as_keyword(rest) {
                let id = rhs.trim();
                let label = clean_label(lhs);
                if !id.is_empty() {
                    graph.ensure_node(id, Some((label, GeoKind::Pill)));
                }
                continue;
            }
        }
        if lower.starts_with("note ") || lower == "end note" || lower.starts_with("classdef ") {
            continue;
        }

        // Transition: `A --> B` or `A --> B : label`
        if let Some(arrow_pos) = s.find("-->") {
            let from_raw = s[..arrow_pos].trim();
            let rhs = s[arrow_pos + 3..].trim();
            let (to_raw, label) = if let Some(colon) = rhs.find(':') {
                (rhs[..colon].trim(), clean_label(&rhs[colon + 1..]))
            } else {
                (rhs, String::new())
            };
            if !from_raw.is_empty() && !to_raw.is_empty() {
                let u = ensure_state(&mut graph, from_raw, false);
                let v = ensure_state(&mut graph, to_raw, true);
                graph.edges.push(GraphEdge {
                    from: u,
                    to: v,
                    label,
                    dash: DashStyle::Solid,
                    stroke: StrokeSize::M,
                    arrowhead_start: Arrowhead::None,
                    arrowhead_end: Arrowhead::Arrow,
                });
            }
            continue;
        }

        // `S1 : Description`
        if let Some(colon) = s.find(':') {
            let id = s[..colon].trim();
            let desc = clean_label(&s[colon + 1..]);
            if !id.is_empty() && !id.contains(' ') {
                let label = if desc.is_empty() {
                    id.to_string()
                } else {
                    format!("{id}\n{desc}")
                };
                graph.ensure_node(id, Some((label, GeoKind::Pill)));
            }
        }
    }

    if graph.nodes.is_empty() {
        return Err("State diagram contains no states or transitions".to_string());
    }

    // Preserve explicit labels set via `state "Label" as S1` when `S1` is later referenced in `-->`.
    // Note: `ensure_state` passes `Some((id, Pill))`, which would overwrite an earlier label if not guarded.
    // Wait: let's avoid overwriting explicit labels! Done cleanly by checking before calling `ensure_node` above?
    // Wait: we can check right here? No, `ensure_state` already ran! Let's fix `ensure_state` above.
    let mut report = MermaidReport {
        diagram_type: "stateDiagram".to_string(),
        ..Default::default()
    };
    layout_and_emit_graph(page, &mut report, &mut graph, origin);
    Ok(report)
}

// ---------------------------------------------------------------------------
// 4. Mindmap
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct MindNode {
    label: String,
    geo: GeoKind,
    depth: usize,
    children: Vec<usize>,
    size: [f32; 2],
    subtree_h: f32,
    pos: [f32; 2],
    color: PaletteColor,
    shape_id: String,
}

fn render_mindmap(
    page: &mut Page,
    lines: &[(usize, String)],
    origin: [f32; 2],
) -> Result<MermaidReport, String> {
    let mut nodes: Vec<MindNode> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new(); // (indent, node_idx)

    for (indent, text) in lines {
        let trimmed = text.trim();
        if trimmed.is_empty() || trimmed.starts_with("::") {
            continue;
        }
        let is_root = nodes.is_empty();
        let (label, geo) = parse_mindmap_node(trimmed, is_root);
        let idx = nodes.len();

        let (parent_idx, depth) = if is_root {
            (None, 0usize)
        } else {
            while stack.len() > 1 && stack.last().is_some_and(|(ind, _)| *ind >= *indent) {
                stack.pop();
            }
            let p = stack.last().map(|(_, p)| *p).unwrap_or(0);
            let d = nodes[p].depth + 1;
            (Some(p), d)
        };

        let stroke_size = if depth == 0 {
            StrokeSize::M
        } else {
            StrokeSize::S
        };
        let size = measure_geo_size(&label, geo, stroke_size);
        nodes.push(MindNode {
            label,
            geo,
            depth,
            children: Vec::new(),
            size,
            subtree_h: size[1],
            pos: [0.0, 0.0],
            color: PaletteColor::Accent,
            shape_id: String::new(),
        });
        if let Some(p) = parent_idx {
            nodes[p].children.push(idx);
        }
        stack.push((*indent, idx));
    }

    if nodes.is_empty() {
        return Err("Mindmap contains no nodes".to_string());
    }

    // Assign branch palette colors per top-level branch.
    let branch_colors = [
        PaletteColor::Blue,
        PaletteColor::Green,
        PaletteColor::Orange,
        PaletteColor::Magenta,
        PaletteColor::Cyan,
        PaletteColor::Yellow,
        PaletteColor::Red,
    ];
    fn assign_branch_color(nodes: &mut [MindNode], idx: usize, color: PaletteColor) {
        nodes[idx].color = color;
        let children = nodes[idx].children.clone();
        for c in children {
            assign_branch_color(nodes, c, color);
        }
    }
    nodes[0].color = PaletteColor::Accent;
    let root_children = nodes[0].children.clone();
    for (i, &c) in root_children.iter().enumerate() {
        assign_branch_color(&mut nodes, c, branch_colors[i % branch_colors.len()]);
    }

    // Compute depth column widths and subtree heights.
    let max_depth = nodes.iter().map(|n| n.depth).max().unwrap_or(0);
    let mut depth_max_w = vec![0.0f32; max_depth + 1];
    for node in &nodes {
        depth_max_w[node.depth] = depth_max_w[node.depth].max(node.size[0]);
    }
    let mut depth_x = vec![origin[0]; max_depth + 1];
    for d in 1..=max_depth {
        depth_x[d] = depth_x[d - 1] + depth_max_w[d - 1] + 90.0;
    }

    let gap_y = 26.0f32;
    fn compute_subtree_h(nodes: &mut [MindNode], idx: usize, gap_y: f32) -> f32 {
        let children = nodes[idx].children.clone();
        if children.is_empty() {
            nodes[idx].subtree_h = nodes[idx].size[1];
            return nodes[idx].subtree_h;
        }
        let mut total_c = 0.0f32;
        for (i, &c) in children.iter().enumerate() {
            total_c += compute_subtree_h(nodes, c, gap_y);
            if i + 1 < children.len() {
                total_c += gap_y;
            }
        }
        nodes[idx].subtree_h = nodes[idx].size[1].max(total_c);
        nodes[idx].subtree_h
    }
    compute_subtree_h(&mut nodes, 0, gap_y);

    fn place_subtree(nodes: &mut [MindNode], idx: usize, top_y: f32, depth_x: &[f32], gap_y: f32) {
        let d = nodes[idx].depth;
        let sub_h = nodes[idx].subtree_h;
        let node_h = nodes[idx].size[1];
        nodes[idx].pos = [depth_x[d], top_y + (sub_h - node_h) * 0.5];

        let children = nodes[idx].children.clone();
        if children.is_empty() {
            return;
        }
        let children_total_h: f32 = children.iter().map(|&c| nodes[c].subtree_h).sum::<f32>()
            + gap_y * (children.len().saturating_sub(1) as f32);
        let mut cur_y = top_y + (sub_h - children_total_h) * 0.5;
        for c in children {
            let ch = nodes[c].subtree_h;
            place_subtree(nodes, c, cur_y, depth_x, gap_y);
            cur_y += ch + gap_y;
        }
    }
    place_subtree(&mut nodes, 0, origin[1], &depth_x, gap_y);

    let mut report = MermaidReport {
        diagram_type: "mindmap".to_string(),
        ..Default::default()
    };
    let mut z = page.next_z_index();

    for node in &mut nodes {
        let sid = new_id("shape");
        node.shape_id = sid.clone();
        let mut shape = Shape::new(
            sid.clone(),
            node.pos[0],
            node.pos[1],
            ShapeKind::Geo {
                geo: node.geo,
                w: node.size[0],
                h: node.size[1],
                text: node.label.clone(),
                align: TextAlign::Middle,
                vertical_align: VerticalAlign::Middle,
            },
        );
        shape.z_index = z;
        z += 1;
        shape.style.fill = FillStyle::Semi;
        shape.style.color = node.color;
        shape.style.size = if node.depth == 0 {
            StrokeSize::M
        } else {
            StrokeSize::S
        };
        page.shapes.push(shape);
        report.created_shape_ids.push(sid);
    }

    for i in 0..nodes.len() {
        let parent_id = nodes[i].shape_id.clone();
        let parent_cy = nodes[i].pos[1] + nodes[i].size[1] * 0.5;
        for &c in &nodes[i].children {
            let child_id = nodes[c].shape_id.clone();
            let child_cy = nodes[c].pos[1] + nodes[c].size[1] * 0.5;
            let dy = child_cy - parent_cy;
            let bend = if dy.abs() < 4.0 {
                0.0
            } else if dy > 0.0 {
                18.0
            } else {
                -18.0
            };
            push_bound_arrow(
                page,
                &mut report,
                &parent_id,
                &child_id,
                [1.0, 0.5],
                [0.0, 0.5],
                true,
                ArrowRouting::Curved,
                bend,
                DashStyle::Solid,
                StrokeSize::S,
                Arrowhead::None,
                Arrowhead::None,
                nodes[c].color,
                String::new(),
                z,
            );
            z += 1;
        }
    }

    Ok(report)
}

fn parse_mindmap_node(raw: &str, is_root: bool) -> (String, GeoKind) {
    let default_geo = if is_root {
        GeoKind::Ellipse
    } else {
        GeoKind::Pill
    };
    let s = raw.trim();

    // Check optional `id((...))`, `id([...])`, `id(...)`, `id[...]`, `id{{...}}`, `id))...((`
    for (open, close, geo) in [
        ("((", "))", GeoKind::Ellipse),
        ("([", "])", GeoKind::Pill),
        ("{{", "}}", GeoKind::Diamond),
        ("))", "((", GeoKind::Cloud),
        ("[", "]", GeoKind::Rectangle),
        ("(", ")", GeoKind::Pill),
    ] {
        if let Some(op) = s.find(open) {
            if let Some(rest) = s[op + open.len()..].strip_suffix(close) {
                let prefix = s[..op].trim();
                // Allow either no prefix or an identifier prefix (no spaces inside prefix).
                if prefix.is_empty() || !prefix.contains(' ') {
                    let lbl = clean_label(rest);
                    if !lbl.is_empty() {
                        return (lbl, geo);
                    }
                }
            }
        }
    }

    (clean_label(s), default_geo)
}

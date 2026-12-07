use std::collections::{BTreeMap, HashMap};
use std::io::{Cursor, Read};

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine as _;
use serde_json::Value;
use zip::ZipArchive;

use crate::model::geometry::recompute_bound_arrows;
use crate::model::{
    new_id, ArrowRouting, ArrowTerminal, Arrowhead, Asset, Binding, Camera, DashStyle, Document,
    DrawPoint, FillStyle, FontFamily, GeoKind, Page, PaletteColor, Shape, ShapeKind, ShapeStyle,
    StrokeSize, TextAlign, VerticalAlign,
};

use super::{add_image_asset, detect_image_mime};

/// Best-effort importer for `.tldr` JSON files (supports `records` v2 arrays and `store` maps).
pub fn import_tldr_json(json_str: &str, name: &str) -> Result<Document, String> {
    let val: Value =
        serde_json::from_str(json_str).map_err(|e| format!("Invalid tldraw JSON: {e}"))?;
    let records = extract_records_from_value(&val).ok_or_else(|| {
        "Unrecognized tldraw JSON structure (expected records or store)".to_string()
    })?;
    let empty_assets = HashMap::new();
    build_document_from_records(records, &empty_assets, name)
}

/// Best-effort importer for `.tldraw` ZIP archives (supports embedded `records` / `store` JSON
/// and `assets/*` files).
pub fn import_tldraw_zip(bytes: &[u8], name: &str) -> Result<Document, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("Failed to open .tldraw ZIP archive: {e}"))?;

    let mut records: Vec<Value> = Vec::new();
    let mut found_tldraw_json = false;
    let mut zip_assets: HashMap<String, Vec<u8>> = HashMap::new();

    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("Failed to read ZIP entry #{i}: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let entry_name = entry.name().to_string();
        let norm_name = entry_name.trim_start_matches("./").trim_start_matches('/');

        let mut buf = Vec::new();
        entry
            .read_to_end(&mut buf)
            .map_err(|e| format!("Failed to read {entry_name} from ZIP: {e}"))?;

        let is_asset_path = norm_name.starts_with("assets/")
            || norm_name.starts_with("images/")
            || detect_image_mime(&buf).is_some();

        if is_asset_path && !norm_name.to_ascii_lowercase().ends_with(".json") {
            register_zip_asset_keys(&mut zip_assets, norm_name, buf);
            continue;
        }

        if norm_name.to_ascii_lowercase().ends_with(".json")
            || (!buf.is_empty() && matches!(buf[0], b'{' | b'['))
        {
            if let Ok(text) = std::str::from_utf8(&buf) {
                if let Ok(val) = serde_json::from_str::<Value>(text) {
                    if let Some(mut extracted) = extract_records_from_value(&val) {
                        found_tldraw_json = true;
                        records.append(&mut extracted);
                    } else if is_record_object(&val) {
                        found_tldraw_json = true;
                        records.push(val);
                    } else if val.get("schema").is_some()
                        || val.get("tldrawFileFormatVersion").is_some()
                    {
                        found_tldraw_json = true;
                    }
                }
            }
        }
    }

    if !found_tldraw_json && records.is_empty() {
        return Err("No tldraw JSON records found inside ZIP archive".to_string());
    }

    build_document_from_records(records, &zip_assets, name)
}

fn register_zip_asset_keys(map: &mut HashMap<String, Vec<u8>>, norm_name: &str, bytes: Vec<u8>) {
    map.insert(norm_name.to_string(), bytes.clone());
    if let Some(base) = norm_name.rsplit('/').next() {
        map.entry(base.to_string()).or_insert_with(|| bytes.clone());
        if let Some((stem, _)) = base.rsplit_once('.') {
            map.entry(stem.to_string()).or_insert_with(|| bytes.clone());
        }
    }
}

fn is_record_object(val: &Value) -> bool {
    val.as_object()
        .is_some_and(|obj| obj.get("typeName").and_then(Value::as_str).is_some())
}

fn extract_records_from_value(val: &Value) -> Option<Vec<Value>> {
    if let Some(arr) = val.as_array() {
        return Some(arr.clone());
    }
    let obj = val.as_object()?;
    if let Some(records) = obj.get("records").and_then(Value::as_array) {
        return Some(records.clone());
    }
    if let Some(store) = obj.get("store").and_then(Value::as_object) {
        return Some(store.values().cloned().collect());
    }
    if let Some(doc) = obj.get("document") {
        if let Some(inner) = extract_records_from_value(doc) {
            return Some(inner);
        }
    }
    // Flat map of id -> record object
    let record_vals: Vec<Value> = obj
        .values()
        .filter(|v| is_record_object(v))
        .cloned()
        .collect();
    if !record_vals.is_empty() {
        return Some(record_vals);
    }
    if obj.get("tldrawFileFormatVersion").is_some() {
        return Some(Vec::new());
    }
    None
}

struct PageEntry {
    index: String,
    order: usize,
    page: Page,
}

struct ShapeEntry {
    id: String,
    index: String,
    order: usize,
    raw_parent_id: Option<String>,
    shape: Shape,
}

fn build_document_from_records(
    records: Vec<Value>,
    zip_assets: &HashMap<String, Vec<u8>>,
    name: &str,
) -> Result<Document, String> {
    let mut doc = Document::new(if name.is_empty() { "Imported" } else { name });
    doc.pages.clear();

    let mut page_entries: Vec<PageEntry> = Vec::new();
    let mut cameras: HashMap<String, Camera> = HashMap::new();
    let mut active_page_hint: Option<String> = None;
    let mut asset_records: Vec<Value> = Vec::new();
    let mut shape_records: Vec<(usize, Value)> = Vec::new();
    let mut binding_records: Vec<Value> = Vec::new();

    for (order, rec) in records.into_iter().enumerate() {
        let Some(type_name) = rec.get("typeName").and_then(Value::as_str) else {
            continue;
        };
        match type_name {
            "page" => {
                let id = rec
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| new_id("page"));
                let page_name = rec
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("Page")
                    .to_string();
                let index = rec
                    .get("index")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                page_entries.push(PageEntry {
                    index,
                    order,
                    page: Page::new(id, page_name),
                });
            }
            "camera" => {
                let page_id = rec
                    .get("pageId")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| {
                        rec.get("id")
                            .and_then(Value::as_str)
                            .and_then(|s| s.strip_prefix("camera:"))
                            .map(str::to_string)
                    });
                if let Some(pid) = page_id {
                    let x = as_f32(rec.get("x")).unwrap_or(0.0);
                    let y = as_f32(rec.get("y")).unwrap_or(0.0);
                    let zoom = as_f32(rec.get("z")).unwrap_or(1.0).clamp(0.05, 32.0);
                    cameras.insert(pid, Camera { x, y, zoom });
                }
            }
            "instance" => {
                if let Some(pid) = rec.get("currentPageId").and_then(Value::as_str) {
                    active_page_hint = Some(pid.to_string());
                }
            }
            "asset" => asset_records.push(rec),
            "shape" => shape_records.push((order, rec)),
            "binding" => binding_records.push(rec),
            _ => {}
        }
    }

    if page_entries.is_empty() {
        page_entries.push(PageEntry {
            index: "a1".to_string(),
            order: 0,
            page: Page::new(new_id("page"), "Page 1"),
        });
    }

    page_entries.sort_by(|a, b| a.index.cmp(&b.index).then_with(|| a.order.cmp(&b.order)));

    let mut page_index_by_id: HashMap<String, usize> = HashMap::new();
    for (idx, mut entry) in page_entries.into_iter().enumerate() {
        if let Some(cam) = cameras.get(&entry.page.id) {
            entry.page.camera = *cam;
        }
        page_index_by_id.insert(entry.page.id.clone(), idx);
        doc.pages.push(entry.page);
    }

    doc.active_page_id = active_page_hint
        .filter(|id| page_index_by_id.contains_key(id))
        .unwrap_or_else(|| doc.pages[0].id.clone());

    // Import assets first so image shapes can resolve deduplicated asset IDs.
    let mut asset_id_map: HashMap<String, String> = HashMap::new();
    for rec in asset_records {
        import_asset_record(&rec, zip_assets, &mut doc, &mut asset_id_map);
    }

    // Parse shapes and track parent relationships for page resolution.
    let mut parsed_shapes: Vec<ShapeEntry> = Vec::new();
    let mut parent_lookup: HashMap<String, Option<String>> = HashMap::new();
    let mut inline_bindings: Vec<Binding> = Vec::new();

    for (order, rec) in shape_records {
        let Some(id) = rec.get("id").and_then(Value::as_str).map(str::to_string) else {
            continue;
        };
        let raw_parent = rec
            .get("parentId")
            .and_then(Value::as_str)
            .map(str::to_string);
        parent_lookup.insert(id.clone(), raw_parent.clone());

        if let Some(shape) = convert_shape_record(&rec, &id, &asset_id_map, &mut inline_bindings) {
            let index = rec
                .get("index")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            parsed_shapes.push(ShapeEntry {
                id,
                index,
                order,
                raw_parent_id: raw_parent,
                shape,
            });
        }
    }

    // Group shapes per page, sort by fractional index, and assign z_index.
    let mut page_shapes: Vec<Vec<ShapeEntry>> = (0..doc.pages.len()).map(|_| Vec::new()).collect();
    let mut shape_page_map: HashMap<String, usize> = HashMap::new();

    for mut entry in parsed_shapes {
        let page_idx = resolve_page_index(
            entry.raw_parent_id.as_deref(),
            &page_index_by_id,
            &parent_lookup,
        );
        // Top-level shapes on a page have `parent_id = None`; children of frames/groups keep `parent_id`.
        entry.shape.parent_id = match entry.raw_parent_id.take() {
            Some(ref pid) if page_index_by_id.contains_key(pid) => None,
            other => other,
        };
        shape_page_map.insert(entry.id.clone(), page_idx);
        page_shapes[page_idx].push(entry);
    }

    for (page_idx, mut list) in page_shapes.into_iter().enumerate() {
        list.sort_by(|a, b| a.index.cmp(&b.index).then_with(|| a.order.cmp(&b.order)));
        for (z, mut entry) in list.into_iter().enumerate() {
            entry.shape.z_index = (z + 1) as i64;
            doc.pages[page_idx].shapes.push(entry.shape);
        }
    }

    // Apply explicit binding records, then legacy inline bindings if not already covered.
    let mut seen_terminals: HashMap<(String, ArrowTerminal), bool> = HashMap::new();
    for rec in binding_records {
        if let Some(binding) = convert_binding_record(&rec) {
            if let Some(&page_idx) = shape_page_map.get(&binding.arrow_id) {
                seen_terminals.insert((binding.arrow_id.clone(), binding.terminal), true);
                doc.pages[page_idx].bindings.push(binding);
            }
        }
    }
    for binding in inline_bindings {
        if seen_terminals.contains_key(&(binding.arrow_id.clone(), binding.terminal)) {
            continue;
        }
        if let Some(&page_idx) = shape_page_map.get(&binding.arrow_id) {
            doc.pages[page_idx].bindings.push(binding);
        }
    }

    for page in &mut doc.pages {
        recompute_bound_arrows(page);
    }

    Ok(doc)
}

fn resolve_page_index(
    raw_parent: Option<&str>,
    page_index_by_id: &HashMap<String, usize>,
    parent_lookup: &HashMap<String, Option<String>>,
) -> usize {
    let mut cur = raw_parent;
    for _ in 0..32 {
        let Some(pid) = cur else {
            break;
        };
        if let Some(&idx) = page_index_by_id.get(pid) {
            return idx;
        }
        cur = parent_lookup.get(pid).and_then(|p| p.as_deref());
    }
    0
}

fn import_asset_record(
    rec: &Value,
    zip_assets: &HashMap<String, Vec<u8>>,
    doc: &mut Document,
    asset_id_map: &mut HashMap<String, String>,
) {
    let Some(old_id) = rec.get("id").and_then(Value::as_str) else {
        return;
    };
    let props = rec.get("props").unwrap_or(&Value::Null);
    let src = props.get("src").and_then(Value::as_str).unwrap_or("");
    let mime_hint = props
        .get("mimeType")
        .and_then(Value::as_str)
        .unwrap_or("image/png");
    let width_hint = as_f32(props.get("w")).unwrap_or(0.0).max(0.0) as u32;
    let height_hint = as_f32(props.get("h")).unwrap_or(0.0).max(0.0) as u32;

    let decoded_bytes =
        decode_data_uri(src).or_else(|| find_zip_asset_bytes(old_id, src, props, zip_assets));

    if let Some(bytes) = decoded_bytes {
        if let Ok((new_id_str, _, _)) = add_image_asset(doc, bytes.clone()) {
            asset_id_map.insert(old_id.to_string(), new_id_str);
            return;
        }
        let mime = detect_image_mime(&bytes).unwrap_or(mime_hint).to_string();
        doc.assets.insert(
            old_id.to_string(),
            Asset {
                id: old_id.to_string(),
                mime,
                width: width_hint,
                height: height_hint,
                bytes,
            },
        );
        asset_id_map.insert(old_id.to_string(), old_id.to_string());
    } else {
        doc.assets.insert(
            old_id.to_string(),
            Asset {
                id: old_id.to_string(),
                mime: mime_hint.to_string(),
                width: width_hint,
                height: height_hint,
                bytes: Vec::new(),
            },
        );
        asset_id_map.insert(old_id.to_string(), old_id.to_string());
    }
}

fn decode_data_uri(src: &str) -> Option<Vec<u8>> {
    let rest = src.strip_prefix("data:")?;
    let (meta, data) = rest.split_once(',')?;
    if !meta.to_ascii_lowercase().contains(";base64") {
        return None;
    }
    let clean: String = data.chars().filter(|c| !c.is_whitespace()).collect();
    decode_base64_any(&clean)
}

fn find_zip_asset_bytes(
    old_id: &str,
    src: &str,
    props: &Value,
    zip_assets: &HashMap<String, Vec<u8>>,
) -> Option<Vec<u8>> {
    if zip_assets.is_empty() {
        return None;
    }
    let mut candidates: Vec<String> = Vec::new();
    if !src.is_empty() && !src.starts_with("http://") && !src.starts_with("https://") {
        let s = src.trim_start_matches("./").trim_start_matches('/');
        candidates.push(s.to_string());
        if let Some(base) = s.rsplit('/').next() {
            candidates.push(base.to_string());
        }
    }
    candidates.push(old_id.to_string());
    if let Some(stripped) = old_id.strip_prefix("asset:") {
        candidates.push(stripped.to_string());
        candidates.push(format!("assets/{stripped}"));
        candidates.push(format!("asset_{stripped}"));
    }
    if let Some(fname) = props.get("name").and_then(Value::as_str) {
        candidates.push(fname.to_string());
        candidates.push(format!("assets/{fname}"));
    }

    for key in &candidates {
        if let Some(bytes) = zip_assets.get(key) {
            return Some(bytes.clone());
        }
    }
    None
}

fn convert_shape_record(
    rec: &Value,
    id: &str,
    asset_id_map: &HashMap<String, String>,
    inline_bindings: &mut Vec<Binding>,
) -> Option<Shape> {
    let shape_type = rec.get("type").and_then(Value::as_str)?;
    let props = rec.get("props").unwrap_or(&Value::Null);

    let x = as_f32(rec.get("x")).unwrap_or(0.0);
    let y = as_f32(rec.get("y")).unwrap_or(0.0);
    let rotation = as_f32(rec.get("rotation")).unwrap_or(0.0);
    let opacity = as_f32(rec.get("opacity")).unwrap_or(1.0).clamp(0.0, 1.0);
    let is_locked = rec
        .get("isLocked")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let style = ShapeStyle {
        color: map_color(props.get("color").and_then(Value::as_str)),
        fill: map_fill(props.get("fill").and_then(Value::as_str)),
        dash: map_dash(props.get("dash").and_then(Value::as_str)),
        size: map_size(props.get("size").and_then(Value::as_str)),
        font: map_font(props.get("font").and_then(Value::as_str)),
    };

    let kind = match shape_type {
        "geo" => {
            let geo = map_geo(props.get("geo").and_then(Value::as_str));
            let w = as_f32(props.get("w")).unwrap_or(100.0).max(1.0);
            let h = as_f32(props.get("h")).unwrap_or(100.0).max(1.0);
            let text = extract_text_from_props(props);
            let align = map_align(
                props
                    .get("align")
                    .or_else(|| props.get("textAlign"))
                    .and_then(Value::as_str),
                TextAlign::Middle,
            );
            let vertical_align =
                map_vertical_align(props.get("verticalAlign").and_then(Value::as_str));
            ShapeKind::Geo {
                geo,
                w,
                h,
                text,
                align,
                vertical_align,
            }
        }
        "draw" | "highlight" => {
            let points = extract_draw_points(props);
            let is_closed = props
                .get("isClosed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let is_complete = props
                .get("isComplete")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            ShapeKind::Draw {
                points,
                is_closed,
                is_complete,
            }
        }
        "arrow" => {
            let start = parse_arrow_endpoint(
                props.get("start"),
                id,
                ArrowTerminal::Start,
                inline_bindings,
            );
            let end =
                parse_arrow_endpoint(props.get("end"), id, ArrowTerminal::End, inline_bindings);
            let bend = as_f32(props.get("bend")).unwrap_or(0.0);
            let routing = match props.get("kind").and_then(Value::as_str) {
                Some("elbow") => ArrowRouting::Elbow,
                Some("arc") => {
                    if bend.abs() > 0.01 {
                        ArrowRouting::Curved
                    } else {
                        ArrowRouting::Straight
                    }
                }
                _ => {
                    if bend.abs() > 0.01 {
                        ArrowRouting::Curved
                    } else {
                        ArrowRouting::Straight
                    }
                }
            };
            let arrowhead_start = map_arrowhead(
                props.get("arrowheadStart").and_then(Value::as_str),
                Arrowhead::None,
            );
            let arrowhead_end = map_arrowhead(
                props.get("arrowheadEnd").and_then(Value::as_str),
                Arrowhead::Arrow,
            );
            let text = extract_text_from_props(props);
            ShapeKind::Arrow {
                start,
                end,
                bend,
                routing,
                arrowhead_start,
                arrowhead_end,
                text,
            }
        }
        "line" => {
            let points = extract_line_points(props);
            ShapeKind::Line { points }
        }
        "text" => {
            let text = extract_text_from_props(props);
            let w = as_f32(props.get("w")).unwrap_or(200.0).max(8.0);
            let auto_size = props
                .get("autoSize")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let align = map_align(
                props
                    .get("textAlign")
                    .or_else(|| props.get("align"))
                    .and_then(Value::as_str),
                TextAlign::Start,
            );
            ShapeKind::Text {
                text,
                w,
                auto_size,
                align,
            }
        }
        "note" => {
            let text = extract_text_from_props(props);
            let w = as_f32(props.get("w")).unwrap_or(200.0).max(20.0);
            let h = as_f32(props.get("h")).unwrap_or(200.0).max(20.0);
            ShapeKind::Note { text, w, h }
        }
        "frame" => {
            let name = props
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Frame")
                .to_string();
            let w = as_f32(props.get("w")).unwrap_or(400.0).max(20.0);
            let h = as_f32(props.get("h")).unwrap_or(300.0).max(20.0);
            ShapeKind::Frame { name, w, h }
        }
        "image" => {
            let raw_asset_id = props
                .get("assetId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let asset_id = asset_id_map
                .get(&raw_asset_id)
                .cloned()
                .unwrap_or(raw_asset_id);
            let w = as_f32(props.get("w")).unwrap_or(200.0).max(1.0);
            let h = as_f32(props.get("h")).unwrap_or(200.0).max(1.0);
            let alt = props
                .get("altText")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            ShapeKind::Image {
                asset_id,
                w,
                h,
                alt,
            }
        }
        "group" => ShapeKind::Group,
        _ => return None,
    };

    let mut meta = BTreeMap::new();
    if let Some(meta_obj) = rec.get("meta").and_then(Value::as_object) {
        for (k, v) in meta_obj {
            meta.insert(k.clone(), v.clone());
        }
    }

    Some(Shape {
        id: id.to_string(),
        parent_id: None,
        x,
        y,
        rotation,
        opacity,
        is_locked,
        z_index: 1,
        style,
        meta,
        kind,
    })
}

fn convert_binding_record(rec: &Value) -> Option<Binding> {
    let arrow_id = rec.get("fromId").and_then(Value::as_str)?.to_string();
    let target_id = rec.get("toId").and_then(Value::as_str)?.to_string();
    let props = rec.get("props").unwrap_or(&Value::Null);

    let terminal = match props.get("terminal").and_then(Value::as_str) {
        Some("start") => ArrowTerminal::Start,
        _ => ArrowTerminal::End,
    };
    let anchor = props.get("normalizedAnchor");
    let ax = as_f32(anchor.and_then(|a| a.get("x")))
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let ay = as_f32(anchor.and_then(|a| a.get("y")))
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let is_exact = props
        .get("isExact")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let id = rec
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| new_id("binding"));

    Some(Binding {
        id,
        arrow_id,
        target_id,
        terminal,
        normalized_anchor: [ax, ay],
        is_exact,
    })
}

fn parse_arrow_endpoint(
    val: Option<&Value>,
    arrow_id: &str,
    terminal: ArrowTerminal,
    inline_bindings: &mut Vec<Binding>,
) -> [f32; 2] {
    let Some(v) = val else {
        return [0.0, 0.0];
    };
    if let Some(arr) = v.as_array() {
        let x = as_f32(arr.first()).unwrap_or(0.0);
        let y = as_f32(arr.get(1)).unwrap_or(0.0);
        return [x, y];
    }
    if v.get("type").and_then(Value::as_str) == Some("binding") {
        if let Some(target_id) = v.get("boundShapeId").and_then(Value::as_str) {
            let anchor = v.get("normalizedAnchor");
            let ax = as_f32(anchor.and_then(|a| a.get("x")))
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            let ay = as_f32(anchor.and_then(|a| a.get("y")))
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            let is_exact = v.get("isExact").and_then(Value::as_bool).unwrap_or(false);
            inline_bindings.push(Binding {
                id: new_id("binding"),
                arrow_id: arrow_id.to_string(),
                target_id: target_id.to_string(),
                terminal,
                normalized_anchor: [ax, ay],
                is_exact,
            });
        }
        return [0.0, 0.0];
    }
    let x = as_f32(v.get("x")).unwrap_or(0.0);
    let y = as_f32(v.get("y")).unwrap_or(0.0);
    [x, y]
}

fn extract_line_points(props: &Value) -> Vec<[f32; 2]> {
    let mut pts = Vec::new();
    match props.get("points") {
        Some(Value::Object(map)) => {
            let mut entries: Vec<(&str, &str, [f32; 2])> = map
                .iter()
                .filter_map(|(k, v)| {
                    let x = as_f32(v.get("x"))?;
                    let y = as_f32(v.get("y"))?;
                    let idx = v.get("index").and_then(Value::as_str).unwrap_or(k.as_str());
                    Some((idx, k.as_str(), [x, y]))
                })
                .collect();
            entries.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(b.1)));
            pts.extend(entries.into_iter().map(|e| e.2));
        }
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some([x, y, _]) = parse_point_value(item) {
                    pts.push([x, y]);
                }
            }
        }
        _ => {}
    }
    if pts.is_empty() {
        pts.push([0.0, 0.0]);
        pts.push([1.0, 1.0]);
    }
    pts
}

fn extract_draw_points(props: &Value) -> Vec<DrawPoint> {
    let mut out = Vec::new();

    if let Some(segments) = props.get("segments").and_then(Value::as_array) {
        for seg in segments {
            if let Some(pts) = seg.get("points").and_then(Value::as_array) {
                for p in pts {
                    if let Some([x, y, z]) = parse_point_value(p) {
                        out.push(DrawPoint {
                            x,
                            y,
                            p: z.clamp(0.05, 1.0),
                        });
                    }
                }
            } else if let Some(path_b64) = seg.get("path").and_then(Value::as_str) {
                decode_b64_vecs_path(path_b64, &mut out);
            }
        }
    }

    if out.is_empty() {
        if let Some(pts) = props.get("points").and_then(Value::as_array) {
            for p in pts {
                if let Some([x, y, z]) = parse_point_value(p) {
                    out.push(DrawPoint {
                        x,
                        y,
                        p: z.clamp(0.05, 1.0),
                    });
                }
            }
        }
    }

    if out.is_empty() {
        out.push(DrawPoint {
            x: 0.0,
            y: 0.0,
            p: 0.5,
        });
    }

    out
}

fn parse_point_value(val: &Value) -> Option<[f32; 3]> {
    if let Some(arr) = val.as_array() {
        let x = as_f32(arr.first())?;
        let y = as_f32(arr.get(1))?;
        let z = as_f32(arr.get(2)).unwrap_or(0.5);
        return Some([x, y, z]);
    }
    let x = as_f32(val.get("x"))?;
    let y = as_f32(val.get("y"))?;
    let z = as_f32(val.get("z")).unwrap_or(0.5);
    Some([x, y, z])
}

/// Best-effort decoder for tldraw's `b64Vecs` delta-encoded stroke `path` string:
/// 12-byte little-endian `(f32, f32, f32)` start point followed by 6-byte `(f16, f16, f16)` deltas.
fn decode_b64_vecs_path(encoded: &str, out: &mut Vec<DrawPoint>) {
    let Some(bytes) = decode_base64_any(encoded.trim()) else {
        return;
    };
    if bytes.len() < 12 {
        return;
    }

    let mut x = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let mut y = f32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let mut z = f32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    if !is_reasonable_coord(x) || !is_reasonable_coord(y) || !z.is_finite() {
        return;
    }

    let mut decoded = Vec::with_capacity(1 + (bytes.len() - 12) / 6);
    decoded.push(DrawPoint {
        x,
        y,
        p: z.clamp(0.05, 1.0),
    });

    let rest = &bytes[12..];
    if rest.len().is_multiple_of(6) {
        for chunk in rest.as_chunks::<6>().0 {
            let dx = f16_to_f32(u16::from_le_bytes([chunk[0], chunk[1]]));
            let dy = f16_to_f32(u16::from_le_bytes([chunk[2], chunk[3]]));
            let dz = f16_to_f32(u16::from_le_bytes([chunk[4], chunk[5]]));
            x += dx;
            y += dy;
            z += dz;
            if !is_reasonable_coord(x) || !is_reasonable_coord(y) || !z.is_finite() {
                return;
            }
            decoded.push(DrawPoint {
                x,
                y,
                p: z.clamp(0.05, 1.0),
            });
        }
    }

    out.extend(decoded);
}

fn is_reasonable_coord(v: f32) -> bool {
    v.is_finite() && v.abs() <= 1e7
}

fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits & 0x8000) as u32) << 16;
    let exp = (bits & 0x7C00) >> 10;
    let mant = (bits & 0x03FF) as u32;
    let f32_bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut m = mant;
            let mut e = 127_u32 - 14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            sign | (e << 23) | (m << 13)
        }
    } else if exp == 0x1F {
        sign | 0x7F80_0000 | (mant << 13)
    } else {
        sign | (((exp as u32) + (127 - 15)) << 23) | (mant << 13)
    };
    f32::from_bits(f32_bits)
}

fn decode_base64_any(input: &str) -> Option<Vec<u8>> {
    STANDARD
        .decode(input)
        .or_else(|_| STANDARD_NO_PAD.decode(input))
        .or_else(|_| URL_SAFE.decode(input))
        .or_else(|_| URL_SAFE_NO_PAD.decode(input))
        .ok()
}

fn extract_text_from_props(props: &Value) -> String {
    if let Some(s) = props.get("text").and_then(Value::as_str) {
        if !s.is_empty() || props.get("richText").is_none() {
            return s.to_string();
        }
    }
    if let Some(rich) = props.get("richText") {
        return extract_rich_text(rich);
    }
    String::new()
}

fn extract_rich_text(val: &Value) -> String {
    if let Some(s) = val.as_str() {
        return s.to_string();
    }
    let Some(obj) = val.as_object() else {
        return String::new();
    };
    let node_type = obj.get("type").and_then(Value::as_str).unwrap_or("");
    if node_type == "text" {
        return obj
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
    }
    if node_type == "hardBreak" {
        return "\n".to_string();
    }

    let Some(content) = obj.get("content").and_then(Value::as_array) else {
        return obj
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
    };

    let is_block_container = matches!(
        node_type,
        "doc" | "bulletList" | "orderedList" | "blockquote" | "listItem"
    );

    if is_block_container {
        let parts: Vec<String> = content.iter().map(extract_rich_text).collect();
        parts.join("\n")
    } else {
        let mut out = String::new();
        for child in content {
            out.push_str(&extract_rich_text(child));
        }
        out
    }
}

fn as_f32(val: Option<&Value>) -> Option<f32> {
    val.and_then(Value::as_f64)
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
}

fn map_color(s: Option<&str>) -> PaletteColor {
    match s.unwrap_or("black") {
        "black" | "white" => PaletteColor::Foreground,
        "grey" | "gray" => PaletteColor::Muted,
        "light-violet" | "violet" => PaletteColor::Magenta,
        "blue" | "light-blue" => PaletteColor::Blue,
        "green" | "light-green" => PaletteColor::Green,
        "yellow" => PaletteColor::Yellow,
        "orange" => PaletteColor::Orange,
        "red" | "light-red" => PaletteColor::Red,
        "cyan" => PaletteColor::Cyan,
        _ => PaletteColor::Foreground,
    }
}

fn map_fill(s: Option<&str>) -> FillStyle {
    match s.unwrap_or("none") {
        "none" => FillStyle::None,
        "semi" => FillStyle::Semi,
        "solid" | "fill" => FillStyle::Solid,
        "pattern" => FillStyle::Pattern,
        _ => FillStyle::None,
    }
}

fn map_dash(s: Option<&str>) -> DashStyle {
    match s.unwrap_or("draw") {
        "draw" => DashStyle::Draw,
        "solid" => DashStyle::Solid,
        "dashed" => DashStyle::Dashed,
        "dotted" => DashStyle::Dotted,
        _ => DashStyle::Draw,
    }
}

fn map_size(s: Option<&str>) -> StrokeSize {
    match s.unwrap_or("m") {
        "s" => StrokeSize::S,
        "m" => StrokeSize::M,
        "l" => StrokeSize::L,
        "xl" => StrokeSize::XL,
        _ => StrokeSize::M,
    }
}

fn map_font(s: Option<&str>) -> FontFamily {
    match s.unwrap_or("draw") {
        "draw" => FontFamily::Draw,
        "sans" => FontFamily::Sans,
        "serif" => FontFamily::Serif,
        "mono" => FontFamily::Mono,
        _ => FontFamily::Draw,
    }
}

fn map_geo(s: Option<&str>) -> GeoKind {
    match s.unwrap_or("rectangle") {
        "ellipse" | "oval" => GeoKind::Ellipse,
        "diamond" | "rhombus" | "rhombus-2" => GeoKind::Diamond,
        "triangle" => GeoKind::Triangle,
        "pill" => GeoKind::Pill,
        "cloud" => GeoKind::Cloud,
        "star" => GeoKind::Star,
        _ => GeoKind::Rectangle,
    }
}

fn map_align(s: Option<&str>, default: TextAlign) -> TextAlign {
    match s {
        Some("start" | "left") => TextAlign::Start,
        Some("middle" | "center") => TextAlign::Middle,
        Some("end" | "right") => TextAlign::End,
        _ => default,
    }
}

fn map_vertical_align(s: Option<&str>) -> VerticalAlign {
    match s {
        Some("start" | "top") => VerticalAlign::Start,
        Some("middle" | "center") => VerticalAlign::Middle,
        Some("end" | "bottom") => VerticalAlign::End,
        _ => VerticalAlign::Middle,
    }
}

fn map_arrowhead(s: Option<&str>, default: Arrowhead) -> Arrowhead {
    match s {
        Some("none") => Arrowhead::None,
        Some("arrow") => Arrowhead::Arrow,
        Some("triangle") => Arrowhead::Triangle,
        Some("dot") => Arrowhead::Dot,
        Some("diamond") => Arrowhead::Diamond,
        _ => default,
    }
}

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::geometry::{estimate_text_size, shape_world_bounds};
use crate::model::{ArrowTerminal, Page, Shape, ShapeKind};

/// A single layout or structural issue detected on a page.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LintIssue {
    pub code: String,
    pub severity: String,
    pub shape_ids: Vec<String>,
    pub message: String,
}

/// Difference between two lint snapshots (`before` vs `after` an edit).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintDelta {
    pub new: Vec<LintIssue>,
    pub resolved: Vec<LintIssue>,
}

/// Returns `true` if `shape.meta["lintIgnore"]` opts out of `code` (either `true`, `"<code>"`, or `["<code>", ...]`).
pub fn is_lint_ignored(shape: &Shape, code: &str) -> bool {
    let Some(val) = shape.meta.get("lintIgnore") else {
        return false;
    };
    match val {
        Value::Bool(b) => *b,
        Value::String(s) => s == code,
        Value::Array(items) => items.iter().any(|item| item.as_str() == Some(code)),
        _ => false,
    }
}

fn is_overlap_candidate(kind: &ShapeKind) -> bool {
    !matches!(
        kind,
        ShapeKind::Frame { .. }
            | ShapeKind::Arrow { .. }
            | ShapeKind::Line { .. }
            | ShapeKind::Draw { .. }
            | ShapeKind::Group
    )
}

/// Runs all layout, binding, framing, and text-fit checks on `page`.
pub fn lint_page(page: &Page) -> Vec<LintIssue> {
    let mut issues = Vec::new();
    let bounds: Vec<_> = page
        .shapes
        .iter()
        .map(|s| shape_world_bounds(page, s))
        .collect();

    // 1. overlapping-shapes (warning)
    for i in 0..page.shapes.len() {
        let a = &page.shapes[i];
        if !is_overlap_candidate(&a.kind) || is_lint_ignored(a, "overlapping-shapes") {
            continue;
        }
        let ba = bounds[i];
        let area_a = ba.area();
        if area_a <= 1.0 {
            continue;
        }
        for j in (i + 1)..page.shapes.len() {
            let b = &page.shapes[j];
            if !is_overlap_candidate(&b.kind)
                || a.parent_id != b.parent_id
                || is_lint_ignored(b, "overlapping-shapes")
            {
                continue;
            }
            let bb = bounds[j];
            let area_b = bb.area();
            if area_b <= 1.0 {
                continue;
            }
            let inter = ba.intersection_area(bb);
            if inter > 0.15 * area_a.min(area_b) {
                let mut shape_ids = vec![a.id.clone(), b.id.clone()];
                shape_ids.sort();
                issues.push(LintIssue {
                    code: "overlapping-shapes".to_string(),
                    severity: "warning".to_string(),
                    shape_ids,
                    message: format!(
                        "Shapes '{}' and '{}' overlap significantly ({:.0} px^2)",
                        a.id, b.id, inter
                    ),
                });
            }
        }
    }

    // 2. unbound-arrow (warning)
    for shape in &page.shapes {
        if !matches!(shape.kind, ShapeKind::Arrow { .. }) || is_lint_ignored(shape, "unbound-arrow")
        {
            continue;
        }
        let has_start = page
            .bindings
            .iter()
            .any(|b| b.arrow_id == shape.id && b.terminal == ArrowTerminal::Start);
        let has_end = page
            .bindings
            .iter()
            .any(|b| b.arrow_id == shape.id && b.terminal == ArrowTerminal::End);
        if !has_start || !has_end {
            let missing = match (has_start, has_end) {
                (false, false) => "both start and end",
                (false, true) => "start",
                (true, false) => "end",
                (true, true) => unreachable!(),
            };
            issues.push(LintIssue {
                code: "unbound-arrow".to_string(),
                severity: "warning".to_string(),
                shape_ids: vec![shape.id.clone()],
                message: format!("Arrow '{}' is missing {} binding", shape.id, missing),
            });
        }
    }

    // 3. text-crosses-container (error)
    for (i, text_shape) in page.shapes.iter().enumerate() {
        if !matches!(text_shape.kind, ShapeKind::Text { .. })
            || is_lint_ignored(text_shape, "text-crosses-container")
        {
            continue;
        }
        let text_b = bounds[i];
        for (j, container) in page.shapes.iter().enumerate() {
            if !matches!(
                container.kind,
                ShapeKind::Geo { .. } | ShapeKind::Frame { .. }
            ) || is_lint_ignored(container, "text-crosses-container")
            {
                continue;
            }
            let container_b = bounds[j];
            if container_b.intersects(text_b) && !container_b.expand(2.0).contains_aabb(text_b) {
                issues.push(LintIssue {
                    code: "text-crosses-container".to_string(),
                    severity: "error".to_string(),
                    shape_ids: vec![text_shape.id.clone(), container.id.clone()],
                    message: format!(
                        "Text '{}' crosses boundary of container '{}'",
                        text_shape.id, container.id
                    ),
                });
            }
        }
    }

    // 4. shape-outside-frame (error)
    for (i, shape) in page.shapes.iter().enumerate() {
        let Some(pid) = shape.parent_id.as_deref() else {
            continue;
        };
        if is_lint_ignored(shape, "shape-outside-frame") {
            continue;
        }
        let Some((frame_idx, frame)) = page.shapes.iter().enumerate().find(|(_, s)| s.id == pid)
        else {
            continue;
        };
        if !matches!(frame.kind, ShapeKind::Frame { .. })
            || is_lint_ignored(frame, "shape-outside-frame")
        {
            continue;
        }
        let frame_bounds = bounds[frame_idx];
        let shape_bounds = bounds[i];
        if !frame_bounds.expand(2.0).contains_aabb(shape_bounds) {
            issues.push(LintIssue {
                code: "shape-outside-frame".to_string(),
                severity: "error".to_string(),
                shape_ids: vec![shape.id.clone(), frame.id.clone()],
                message: format!(
                    "Shape '{}' extends outside parent frame '{}'",
                    shape.id, frame.id
                ),
            });
        }
    }

    // 5. text-overflow (warning)
    for shape in &page.shapes {
        if is_lint_ignored(shape, "text-overflow") {
            continue;
        }
        let (text, w, h) = match &shape.kind {
            ShapeKind::Geo { text, w, h, .. } | ShapeKind::Note { text, w, h } => {
                (text.as_str(), *w, *h)
            }
            _ => continue,
        };
        if text.is_empty() {
            continue;
        }
        let inner_w = (w - 24.0).max(20.0);
        let avail_w = w - 20.0;
        let avail_h = h - 20.0;
        let [_, est_h] = estimate_text_size(text, shape.style.size.font_px(), inner_w, false);
        if est_h > avail_h + 6.0 {
            issues.push(LintIssue {
                code: "text-overflow".to_string(),
                severity: "warning".to_string(),
                shape_ids: vec![shape.id.clone()],
                message: format!(
                    "Text in '{}' ({:.0}px tall) overflows interior bounds ({:.0}x{:.0}px)",
                    shape.id, est_h, avail_w, avail_h
                ),
            });
        }
    }

    issues
}

/// Computes newly introduced and resolved lint issues between `before` and `after`.
pub fn diff_lints(before: &[LintIssue], after: &[LintIssue]) -> LintDelta {
    let before_set: HashSet<&LintIssue> = before.iter().collect();
    let after_set: HashSet<&LintIssue> = after.iter().collect();

    let new = after
        .iter()
        .filter(|issue| !before_set.contains(issue))
        .cloned()
        .collect();
    let resolved = before
        .iter()
        .filter(|issue| !after_set.contains(issue))
        .cloned()
        .collect();

    LintDelta { new, resolved }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{new_id, Binding, GeoKind};

    #[test]
    fn lint_ignore_variants() {
        let mut s = Shape::new("s1", 0.0, 0.0, ShapeKind::Group);
        assert!(!is_lint_ignored(&s, "overlapping-shapes"));

        s.meta.insert("lintIgnore".into(), Value::Bool(true));
        assert!(is_lint_ignored(&s, "overlapping-shapes"));

        s.meta.insert(
            "lintIgnore".into(),
            Value::String("overlapping-shapes".into()),
        );
        assert!(is_lint_ignored(&s, "overlapping-shapes"));
        assert!(!is_lint_ignored(&s, "unbound-arrow"));

        s.meta.insert(
            "lintIgnore".into(),
            Value::Array(vec![Value::String("unbound-arrow".into())]),
        );
        assert!(is_lint_ignored(&s, "unbound-arrow"));
        assert!(!is_lint_ignored(&s, "overlapping-shapes"));
    }

    #[test]
    fn detects_all_five_lint_rules_and_diffs() {
        let mut page = Page::new("p1", "Test");
        let frame = Shape::new(
            "f1",
            0.0,
            0.0,
            ShapeKind::Frame {
                name: "Frame".into(),
                w: 200.0,
                h: 200.0,
            },
        );
        let a = Shape::new(
            "a",
            10.0,
            10.0,
            ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 100.0,
                h: 60.0,
                text: "Short".into(),
                align: Default::default(),
                vertical_align: Default::default(),
            },
        );
        let b = Shape::new(
            "b",
            20.0,
            20.0,
            ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 100.0,
                h: 60.0,
                text: "B".into(),
                align: Default::default(),
                vertical_align: Default::default(),
            },
        );
        let mut outside = Shape::new(
            "out",
            180.0,
            180.0,
            ShapeKind::Geo {
                geo: GeoKind::Rectangle,
                w: 80.0,
                h: 80.0,
                text: "This is a very long label that will definitely wrap and overflow a tiny box height".into(),
                align: Default::default(),
                vertical_align: Default::default(),
            },
        );
        outside.parent_id = Some("f1".into());
        if let ShapeKind::Geo { h, .. } = &mut outside.kind {
            *h = 30.0;
        }

        let txt = Shape::new(
            "t1",
            150.0,
            10.0,
            ShapeKind::Text {
                text: "Crossing text label here".into(),
                w: 120.0,
                auto_size: true,
                align: Default::default(),
            },
        );
        let arrow = Shape::new(
            "arr1",
            0.0,
            0.0,
            ShapeKind::Arrow {
                start: [0.0, 0.0],
                end: [50.0, 50.0],
                bend: 0.0,
                routing: Default::default(),
                arrowhead_start: Default::default(),
                arrowhead_end: Default::default(),
                text: String::new(),
            },
        );

        page.shapes.extend([frame, a, b, outside, txt, arrow]);
        let before = lint_page(&page);
        let codes: HashSet<&str> = before.iter().map(|i| i.code.as_str()).collect();
        assert!(codes.contains("overlapping-shapes"));
        assert!(codes.contains("unbound-arrow"));
        assert!(codes.contains("text-crosses-container"));
        assert!(codes.contains("shape-outside-frame"));
        assert!(codes.contains("text-overflow"));

        // Bind the arrow and verify unbound-arrow is resolved in diff_lints
        page.bindings.push(Binding {
            id: new_id("bind"),
            arrow_id: "arr1".into(),
            target_id: "a".into(),
            terminal: ArrowTerminal::Start,
            normalized_anchor: [0.5, 0.5],
            is_exact: false,
        });
        page.bindings.push(Binding {
            id: new_id("bind"),
            arrow_id: "arr1".into(),
            target_id: "b".into(),
            terminal: ArrowTerminal::End,
            normalized_anchor: [0.5, 0.5],
            is_exact: false,
        });
        let after = lint_page(&page);
        let delta = diff_lints(&before, &after);
        assert!(delta.new.is_empty());
        assert_eq!(delta.resolved.len(), 1);
        assert_eq!(delta.resolved[0].code, "unbound-arrow");
    }
}

//! Pure semantic target resolution, inspection and predicate evaluation.
//! Shared by workflow guards, `wait` until predicates and standalone `inspect`.

use std::collections::HashMap;

use crate::desktop::Rect;
use crate::desktop::semantic::{NodeInspection, SemanticNode};
use crate::models::{
    LabelQuery, NodeSelector, Predicate, PredicateCondition, RelativeRelation, StateFilter, Target,
    parse_label_query,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LabelMiss {
    Missing,
    Ambiguous,
}

fn is_static_label_role(role: &str) -> bool {
    let role = role.trim().to_ascii_lowercase();
    role.ends_with("statictext") || matches!(role.as_str(), "label" | "text" | "static text")
}

fn same_label(name: &str, label: &str) -> bool {
    name.trim().eq_ignore_ascii_case(label.trim())
}

fn same_row(a: Rect, b: Rect) -> bool {
    let top = a.y.max(b.y);
    let bottom = (a.y + a.height as i32).min(b.y + b.height as i32);
    let overlap = bottom - top;
    overlap > 0 && overlap * 2 >= a.height.min(b.height) as i32
}

fn same_column(a: Rect, b: Rect) -> bool {
    let left = a.x.max(b.x);
    let right = (a.x + a.width as i32).min(b.x + b.width as i32);
    let overlap = right - left;
    overlap > 0 && overlap * 2 >= a.width.min(b.width) as i32
}

fn dedup_bounds<'a>(nodes: impl IntoIterator<Item = &'a SemanticNode>) -> Vec<&'a SemanticNode> {
    let mut unique: Vec<&SemanticNode> = Vec::new();
    for node in nodes {
        if !unique.iter().any(|seen| seen.bounds == node.bounds) {
            unique.push(node);
        }
    }
    unique
}

/// Label text matching honours the visible bounds requirement used for
/// choosing actionable controls and row anchors.
fn labeled_nodes<'a>(nodes: &'a [SemanticNode], label: &str, exact: bool) -> Vec<&'a SemanticNode> {
    nodes
        .iter()
        .filter(|node| {
            !node.protected
                && node.bounds.is_some()
                && node.name.as_deref().is_some_and(|name| {
                    if exact {
                        name.trim() == label.trim()
                    } else {
                        same_label(name, label)
                    }
                })
        })
        .collect()
}

fn labeled_exact_or_insensitive<'a>(
    nodes: &'a [SemanticNode],
    label: &str,
) -> Vec<&'a SemanticNode> {
    let exact = dedup_bounds(labeled_nodes(nodes, label, true));
    if exact.is_empty() {
        dedup_bounds(labeled_nodes(nodes, label, false))
    } else {
        exact
    }
}

fn actionable_label_matches<'a>(nodes: &'a [SemanticNode], label: &str) -> Vec<&'a SemanticNode> {
    let exact = dedup_bounds(
        labeled_nodes(nodes, label, true)
            .into_iter()
            .filter(|node| !is_static_label_role(&node.role))
            .collect::<Vec<_>>(),
    );
    if exact.is_empty() {
        dedup_bounds(
            labeled_nodes(nodes, label, false)
                .into_iter()
                .filter(|node| !is_static_label_role(&node.role))
                .collect::<Vec<_>>(),
        )
    } else {
        exact
    }
}

fn unique_control(nodes: Vec<&SemanticNode>) -> Result<&SemanticNode, LabelMiss> {
    let controls = dedup_bounds(
        nodes
            .into_iter()
            .filter(|node| !is_static_label_role(&node.role)),
    );
    match controls.as_slice() {
        [only] => Ok(*only),
        [] => Err(LabelMiss::Missing),
        _ => Err(LabelMiss::Ambiguous),
    }
}

fn pick(nodes: Vec<&SemanticNode>, nth: Option<u32>) -> Result<&SemanticNode, LabelMiss> {
    if let Some(index) = nth {
        let index = index as usize;
        return nodes.get(index).copied().ok_or(LabelMiss::Missing);
    }
    match nodes.as_slice() {
        [only] => Ok(*only),
        [] => Err(LabelMiss::Missing),
        _ => Err(LabelMiss::Ambiguous),
    }
}

fn in_rows<'a>(nodes: &'a [SemanticNode], label: &str, anchors: &[Rect]) -> Vec<&'a SemanticNode> {
    for exact in [true, false] {
        let matches: Vec<&SemanticNode> = labeled_nodes(nodes, label, exact)
            .into_iter()
            .filter(|node| {
                !is_static_label_role(&node.role)
                    && node.bounds.is_some_and(|bounds| {
                        anchors.iter().any(|anchor| same_row(*anchor, bounds))
                    })
            })
            .collect();
        if !matches.is_empty() {
            return matches;
        }
    }
    Vec::new()
}

fn contains_point(rect: Rect, point: (i32, i32)) -> bool {
    let right = i64::from(rect.x) + i64::from(rect.width);
    let bottom = i64::from(rect.y) + i64::from(rect.height);
    i64::from(point.0) >= i64::from(rect.x)
        && i64::from(point.1) >= i64::from(rect.y)
        && i64::from(point.0) < right
        && i64::from(point.1) < bottom
}

fn center(rect: Rect) -> (f64, f64) {
    (
        f64::from(rect.x) + f64::from(rect.width) / 2.0,
        f64::from(rect.y) + f64::from(rect.height) / 2.0,
    )
}

fn relation_matches(anchor: Rect, candidate: Rect, relation: RelativeRelation) -> bool {
    let anchor_right = i64::from(anchor.x) + i64::from(anchor.width);
    let anchor_bottom = i64::from(anchor.y) + i64::from(anchor.height);
    match relation {
        RelativeRelation::Above => {
            i64::from(candidate.y) + i64::from(candidate.height) <= i64::from(anchor.y)
        }
        RelativeRelation::Below => i64::from(candidate.y) >= anchor_bottom,
        RelativeRelation::Left => {
            i64::from(candidate.x) + i64::from(candidate.width) <= i64::from(anchor.x)
        }
        RelativeRelation::Right => i64::from(candidate.x) >= anchor_right,
        RelativeRelation::SameRow => same_row(anchor, candidate),
        RelativeRelation::SameColumn => same_column(anchor, candidate),
    }
}

fn state_matches(node: &SemanticNode, state: StateFilter) -> bool {
    match state {
        StateFilter::Enabled => node.enabled == Some(true),
        StateFilter::Disabled => node.enabled == Some(false),
        StateFilter::Checked => node.checked == Some(true),
        StateFilter::Unchecked => node.checked == Some(false),
        StateFilter::Selected => node.selected == Some(true),
        StateFilter::Unselected => node.selected == Some(false),
        StateFilter::Expanded => node.expanded == Some(true),
        StateFilter::Collapsed => node.expanded == Some(false),
        StateFilter::Focused => node.focused == Some(true),
        StateFilter::Unfocused => node.focused == Some(false),
    }
}

fn role_is(role: &str, wanted: &str) -> bool {
    role.trim().eq_ignore_ascii_case(wanted.trim())
}

fn role_contains(role: &str, needle: &str) -> bool {
    role.trim().to_ascii_lowercase().contains(needle)
}

fn row_column(
    nodes: &[SemanticNode],
    by_id: &HashMap<u32, usize>,
    node: &SemanticNode,
) -> (Option<u32>, Option<u32>) {
    if node.row.is_some() || node.column.is_some() {
        return (node.row, node.column);
    }
    let mut children: HashMap<Option<u32>, Vec<u32>> = HashMap::new();
    for item in nodes {
        children.entry(item.parent).or_default().push(item.id);
    }
    let parent_of = |id: u32| -> Option<u32> { by_id.get(&id).and_then(|&i| nodes[i].parent) };
    let lookup = |id: u32| -> Option<&SemanticNode> { by_id.get(&id).map(|&i| &nodes[i]) };
    let mut row = None;
    let mut cell = None;
    let mut current = Some(node.id);
    while let Some(id) = current {
        let Some(item) = lookup(id) else { break };
        if cell.is_none() && role_contains(&item.role, "cell") {
            cell = Some(item.id);
        }
        if row.is_none()
            && (role_contains(&item.role, "row") || role_is(&item.role, "listitem"))
            && !role_is(&item.role, "arrow")
        {
            row = Some(item.id);
        }
        current = parent_of(id);
    }
    let index_in_parent = |id: u32, filter: &dyn Fn(&SemanticNode) -> bool| -> Option<u32> {
        let parent = parent_of(id);
        let siblings = children.get(&parent)?;
        let mut index = 0u32;
        for sibling in siblings {
            let Some(item) = lookup(*sibling) else {
                continue;
            };
            if !filter(item) {
                continue;
            }
            if *sibling == id {
                return Some(index);
            }
            index += 1;
        }
        None
    };
    let row_index = row.and_then(|id| {
        index_in_parent(id, &|item| {
            role_contains(&item.role, "row") || role_is(&item.role, "listitem")
        })
    });
    let column_index = cell.and_then(|id| {
        index_in_parent(id, &|item| {
            role_contains(&item.role, "cell") || role_contains(&item.role, "columnheader")
        })
    });
    (row_index, column_index)
}

fn selector_matches<'a>(
    nodes: &'a [SemanticNode],
    selector: &NodeSelector,
    by_id: &HashMap<u32, usize>,
) -> Result<Vec<&'a SemanticNode>, LabelMiss> {
    let mut candidates: Vec<&SemanticNode> = nodes.iter().filter(|node| !node.protected).collect();
    if let Some(role) = &selector.role {
        candidates.retain(|node| role_is(&node.role, role));
    }
    if let Some(value) = &selector.value {
        candidates.retain(|node| node.value.as_deref() == Some(value.as_str()));
    }
    if let Some(state) = selector.state {
        candidates.retain(|node| state_matches(node, state));
    }
    if let Some(row) = selector.row {
        candidates.retain(|node| row_column(nodes, by_id, node).0 == Some(row));
    }
    if let Some(column) = selector.column {
        candidates.retain(|node| row_column(nodes, by_id, node).1 == Some(column));
    }
    if let Some(within) = &selector.within {
        let anchor_bounds: Vec<Rect> = labeled_exact_or_insensitive(nodes, within)
            .into_iter()
            .filter_map(|node| node.bounds)
            .collect();
        if anchor_bounds.is_empty() {
            return Err(LabelMiss::Missing);
        }
        candidates.retain(|node| {
            node.bounds
                .is_some_and(|bounds| anchor_bounds.iter().any(|anchor| same_row(*anchor, bounds)))
        });
    }
    let name = selector.name.as_deref().or(selector.label.as_deref());
    if let Some(label) = name {
        let exact: Vec<&SemanticNode> = candidates
            .iter()
            .copied()
            .filter(|node| {
                node.name
                    .as_deref()
                    .is_some_and(|name| name.trim() == label.trim())
            })
            .collect();
        candidates = if exact.is_empty() {
            candidates
                .into_iter()
                .filter(|node| {
                    node.name
                        .as_deref()
                        .is_some_and(|name| same_label(name, label))
                })
                .collect()
        } else {
            exact
        };
        if selector.name.is_none() || selector.label.is_some() {
            // Preserve label semantics: static text is an anchor, not a click target.
            candidates.retain(|node| !is_static_label_role(&node.role));
        }
    }
    if let (Some(anchor), Some(relation)) = (&selector.anchor, selector.relation) {
        let anchor_node = resolve_target_node(nodes, anchor, None, by_id)?;
        let anchor_bounds = anchor_node.bounds.ok_or(LabelMiss::Missing)?;
        candidates.retain(|node| {
            node.bounds
                .is_some_and(|bounds| relation_matches(anchor_bounds, bounds, relation))
        });
        if candidates.len() > 1 && selector.nth.is_none() {
            let anchor_center = center(anchor_bounds);
            let mut ranked: Vec<(f64, &SemanticNode)> = candidates
                .into_iter()
                .filter_map(|node| {
                    let bounds = node.bounds?;
                    let (x, y) = center(bounds);
                    Some((
                        (x - anchor_center.0).powi(2) + (y - anchor_center.1).powi(2),
                        node,
                    ))
                })
                .collect();
            ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
            if ranked.len() > 1 && (ranked[1].0 - ranked[0].0).abs() < f64::EPSILON {
                return Err(LabelMiss::Ambiguous);
            }
            if let Some((_, nearest)) = ranked.into_iter().next() {
                return Ok(vec![nearest]);
            }
            return Err(LabelMiss::Missing);
        }
    }
    let candidates = dedup_bounds(candidates);
    if candidates.is_empty() {
        return Err(LabelMiss::Missing);
    }
    if selector.nth.is_some() {
        return Ok(candidates);
    }
    Ok(candidates)
}

fn query_candidates<'a>(
    nodes: &'a [SemanticNode],
    query: &LabelQuery,
    by_id: &HashMap<u32, usize>,
) -> Result<Vec<&'a SemanticNode>, LabelMiss> {
    match query {
        LabelQuery::Label(label) => {
            let controls = actionable_label_matches(nodes, label);
            if controls.is_empty() {
                Err(LabelMiss::Missing)
            } else {
                Ok(controls)
            }
        }
        LabelQuery::Scoped { label, within } => {
            let anchors: Vec<Rect> = labeled_exact_or_insensitive(nodes, within)
                .into_iter()
                .filter_map(|node| node.bounds)
                .collect();
            if anchors.is_empty() {
                return Err(LabelMiss::Missing);
            }
            let controls = dedup_bounds(in_rows(nodes, label, &anchors));
            if controls.is_empty() {
                Err(LabelMiss::Missing)
            } else {
                Ok(controls)
            }
        }
        LabelQuery::Node(selector) => selector_matches(nodes, selector, by_id),
    }
}

fn resolve_query<'a>(
    nodes: &'a [SemanticNode],
    query: &LabelQuery,
    by_id: &HashMap<u32, usize>,
) -> Result<&'a SemanticNode, LabelMiss> {
    match query {
        LabelQuery::Label(label) => unique_control(actionable_label_matches(nodes, label)),
        LabelQuery::Scoped { label, within } => {
            let anchors: Vec<Rect> = labeled_exact_or_insensitive(nodes, within)
                .into_iter()
                .filter_map(|node| node.bounds)
                .collect();
            if anchors.is_empty() {
                return Err(LabelMiss::Missing);
            }
            unique_control(in_rows(nodes, label, &anchors))
        }
        LabelQuery::Node(selector) => {
            let candidates = selector_matches(nodes, selector, by_id)?;
            pick(candidates, selector.nth)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OptionMiss {
    Missing,
    Ambiguous,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResolvedOption {
    Named(Rect),
    Index(Rect),
}

fn role_looks_like_option(role: &str) -> bool {
    let role = role.trim().to_ascii_lowercase();
    [
        "menu",
        "option",
        "listitem",
        "list item",
        "row",
        "cell",
        "radio",
        "tab",
        "item",
    ]
    .iter()
    .any(|needle| role.contains(needle))
}

fn visible_center(bounds: Rect, frame_bounds: Option<Rect>) -> Option<(i32, i32)> {
    if bounds.width == 0 || bounds.height == 0 {
        return None;
    }
    let (x, y) = center(bounds);
    let point = (x.round() as i32, y.round() as i32);
    if frame_bounds.is_some_and(|frame| !contains_point(frame, point)) {
        return None;
    }
    Some(point)
}

/// Resolve an option choice from a fresh semantic snapshot. Label/value matches
/// take precedence over a zero-based numeric index among option-like rows.
pub(crate) fn resolve_option(
    nodes: &[SemanticNode],
    option: &str,
    exclude: Option<(i32, i32)>,
    frame_bounds: Option<Rect>,
) -> Result<ResolvedOption, OptionMiss> {
    let trimmed = option.trim();
    let base: Vec<&SemanticNode> = nodes
        .iter()
        .filter(|node| {
            !node.protected
                && node.bounds.is_some_and(|bounds| {
                    visible_center(bounds, frame_bounds).is_some()
                        && !exclude.is_some_and(|point| contains_point(bounds, point))
                })
                && !is_static_label_role(&node.role)
        })
        .collect();
    let mut named: Vec<&SemanticNode> = base
        .iter()
        .copied()
        .filter(|node| {
            node.name.as_deref().map(str::trim) == Some(trimmed)
                || node.value.as_deref() == Some(trimmed)
        })
        .collect();
    if named.is_empty() {
        named = base
            .iter()
            .copied()
            .filter(|node| {
                node.name
                    .as_deref()
                    .is_some_and(|name| name.trim().eq_ignore_ascii_case(trimmed))
                    || node
                        .value
                        .as_deref()
                        .is_some_and(|value| value.eq_ignore_ascii_case(trimmed))
            })
            .collect();
    }
    if !named.is_empty() {
        let unique = dedup_bounds(named);
        return match unique.as_slice() {
            [only] => {
                if only.enabled == Some(false) {
                    Err(OptionMiss::Disabled)
                } else {
                    only.bounds
                        .map(ResolvedOption::Named)
                        .ok_or(OptionMiss::Missing)
                }
            }
            [] => Err(OptionMiss::Missing),
            _ => Err(OptionMiss::Ambiguous),
        };
    }
    let Some(index) = trimmed.parse::<usize>().ok() else {
        return Err(OptionMiss::Missing);
    };
    let mut options: Vec<&SemanticNode> = dedup_bounds(
        base.into_iter()
            .filter(|node| role_looks_like_option(&node.role))
            .collect::<Vec<_>>(),
    );
    options.sort_by_key(|node| {
        node.bounds
            .map(|bounds| (bounds.y, bounds.x, node.id))
            .unwrap_or((i32::MAX, i32::MAX, node.id))
    });
    let Some(node) = options.get(index) else {
        return Err(OptionMiss::Missing);
    };
    if node.enabled == Some(false) {
        return Err(OptionMiss::Disabled);
    }
    node.bounds
        .map(ResolvedOption::Index)
        .ok_or(OptionMiss::Missing)
}

pub(crate) fn node_value_at(nodes: &[SemanticNode], point: (i32, i32)) -> Option<String> {
    nodes
        .iter()
        .filter(|node| {
            !node.protected
                && node
                    .bounds
                    .is_some_and(|bounds| contains_point(bounds, point))
        })
        .min_by_key(|node| {
            node.bounds.map_or(i64::MAX, |rect| {
                i64::from(rect.width) * i64::from(rect.height)
            })
        })
        .and_then(|node| node.value.clone())
}

pub(crate) fn dialog_present(nodes: &[SemanticNode]) -> bool {
    nodes.iter().any(|node| {
        if node.protected {
            return false;
        }
        let role = node.role.trim().to_ascii_lowercase();
        let name = node
            .name
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        role.contains("dialog")
            || role.contains("sheet")
            || role.contains("alert")
            || (role.contains("window")
                && ["open", "save", "choose", "dialog", "alert"]
                    .iter()
                    .any(|word| name.contains(word)))
    })
}

fn indexes(nodes: &[SemanticNode]) -> HashMap<u32, usize> {
    nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id, index))
        .collect()
}

pub(crate) fn resolve_query_node<'a>(
    nodes: &'a [SemanticNode],
    query: &LabelQuery,
) -> Result<&'a SemanticNode, LabelMiss> {
    let by_id = indexes(nodes);
    resolve_query(nodes, query, &by_id)
}

pub(crate) fn label_bounds(nodes: &[SemanticNode], query: &LabelQuery) -> Result<Rect, LabelMiss> {
    let node = resolve_query_node(nodes, query)?;
    node.bounds.ok_or(LabelMiss::Missing)
}

fn resolve_target_node<'a>(
    nodes: &'a [SemanticNode],
    target: &Target,
    frame_bounds: Option<Rect>,
    by_id: &HashMap<u32, usize>,
) -> Result<&'a SemanticNode, LabelMiss> {
    match target {
        Target::Query(query) => {
            let parsed = parse_label_query(query).ok_or(LabelMiss::Missing)?;
            resolve_query(nodes, &parsed, by_id)
        }
        Target::Node(id) => nodes
            .iter()
            .find(|node| !node.protected && u64::from(node.id) == *id)
            .ok_or(LabelMiss::Missing),
        Target::Point(point) => {
            let bounds = frame_bounds.ok_or(LabelMiss::Missing)?;
            let pixel = point.to_pixel(bounds).map_err(|_| LabelMiss::Missing)?;
            nodes
                .iter()
                .filter(|node| {
                    !node.protected && node.bounds.is_some_and(|rect| contains_point(rect, pixel))
                })
                .min_by_key(|node| {
                    node.bounds.map_or(i64::MAX, |rect| {
                        i64::from(rect.width) * i64::from(rect.height)
                    })
                })
                .ok_or(LabelMiss::Missing)
        }
    }
}

pub(crate) fn select_target_node<'a>(
    nodes: &'a [SemanticNode],
    target: &Target,
    frame_bounds: Option<Rect>,
) -> Result<&'a SemanticNode, LabelMiss> {
    let by_id = indexes(nodes);
    resolve_target_node(nodes, target, frame_bounds, &by_id)
}

pub(crate) fn target_bounds(
    nodes: &[SemanticNode],
    target: &Target,
    frame_bounds: Option<Rect>,
) -> Result<Rect, LabelMiss> {
    select_target_node(nodes, target, frame_bounds)?
        .bounds
        .ok_or(LabelMiss::Missing)
}

fn target_raw_matches<'a>(
    nodes: &'a [SemanticNode],
    target: &Target,
    frame_bounds: Option<Rect>,
) -> Result<Vec<&'a SemanticNode>, LabelMiss> {
    match target {
        Target::Query(query) => {
            let parsed = parse_label_query(query).ok_or(LabelMiss::Missing)?;
            let by_id = indexes(nodes);
            query_candidates(nodes, &parsed, &by_id)
        }
        Target::Node(id) => nodes
            .iter()
            .filter(|node| !node.protected && u64::from(node.id) == *id)
            .collect::<Vec<_>>()
            .into_iter()
            .next()
            .map(|node| vec![node])
            .ok_or(LabelMiss::Missing),
        Target::Point(point) => {
            let bounds = frame_bounds.ok_or(LabelMiss::Missing)?;
            let pixel = point.to_pixel(bounds).map_err(|_| LabelMiss::Missing)?;
            let matches: Vec<&SemanticNode> = nodes
                .iter()
                .filter(|node| {
                    !node.protected && node.bounds.is_some_and(|rect| contains_point(rect, pixel))
                })
                .collect();
            if matches.is_empty() {
                Err(LabelMiss::Missing)
            } else {
                Ok(matches)
            }
        }
    }
}

pub(crate) fn inspect_target(
    nodes: &[SemanticNode],
    target: &Target,
    frame_bounds: Option<Rect>,
) -> Result<NodeInspection, LabelMiss> {
    let node = select_target_node(nodes, target, frame_bounds)?;
    let by_id = indexes(nodes);
    let (row, column) = row_column(nodes, &by_id, node);
    Ok(node.inspection(row, column))
}

fn condition_holds(node: &SemanticNode, predicate: &Predicate) -> bool {
    match predicate.condition {
        PredicateCondition::Exists | PredicateCondition::Stable => true,
        PredicateCondition::Absent => false,
        PredicateCondition::Enabled => node.enabled == Some(true),
        PredicateCondition::Disabled => node.enabled == Some(false),
        PredicateCondition::Checked => node.checked == Some(true),
        PredicateCondition::Unchecked => node.checked == Some(false),
        PredicateCondition::Selected => node.selected == Some(true),
        PredicateCondition::Unselected => node.selected == Some(false),
        PredicateCondition::Expanded => node.expanded == Some(true),
        PredicateCondition::Collapsed => node.expanded == Some(false),
        PredicateCondition::Focused => node.focused == Some(true),
        PredicateCondition::Unfocused => node.focused == Some(false),
        PredicateCondition::Value => predicate.value.is_some() && node.value == predicate.value,
    }
}

pub(crate) fn evaluate_predicate(
    nodes: &[SemanticNode],
    predicate: &Predicate,
    frame_bounds: Option<Rect>,
) -> bool {
    match predicate.condition {
        PredicateCondition::Absent => {
            match target_raw_matches(nodes, &predicate.target, frame_bounds) {
                Ok(matches) => matches.is_empty(),
                Err(LabelMiss::Missing) => true,
                Err(LabelMiss::Ambiguous) => false,
            }
        }
        _ => select_target_node(nodes, &predicate.target, frame_bounds)
            .is_ok_and(|node| condition_holds(node, predicate)),
    }
}

pub(crate) fn predicate_signature(
    nodes: &[SemanticNode],
    predicate: &Predicate,
    frame_bounds: Option<Rect>,
) -> Option<String> {
    let node = select_target_node(nodes, &predicate.target, frame_bounds).ok()?;
    Some(format!(
        "{}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        node.id,
        node.role,
        node.name,
        node.bounds,
        node.value,
        node.enabled,
        node.checked,
        node.selected,
        node.expanded,
        node.focused,
        predicate.condition,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn node(id: u32, role: &str, name: &str, bounds: Rect) -> SemanticNode {
        SemanticNode {
            id,
            role: role.into(),
            name: Some(name.into()),
            bounds: Some(bounds),
            enabled: Some(true),
            ..Default::default()
        }
    }

    fn target(value: serde_json::Value) -> Target {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn structured_selectors_filter_role_state_index_and_table_position() {
        let mut nodes = vec![
            node(1, "AXRow", "", rect(0, 0, 100, 20)),
            node(2, "AXCell", "", rect(0, 0, 100, 20)),
            node(3, "AXButton", "Edit", rect(10, 0, 40, 20)),
            node(4, "AXRow", "", rect(0, 30, 100, 20)),
            node(5, "AXCell", "", rect(0, 30, 100, 20)),
            node(6, "AXButton", "Edit", rect(10, 30, 40, 20)),
        ];
        nodes[0].parent = None;
        nodes[1].parent = Some(1);
        nodes[2].parent = Some(2);
        nodes[3].parent = None;
        nodes[4].parent = Some(4);
        nodes[5].parent = Some(5);
        nodes[2].enabled = Some(false);
        let selector = target(serde_json::json!({
            "role": "AXButton",
            "name": "Edit",
            "state": "enabled",
            "row": 1
        }));
        let found = select_target_node(&nodes, &selector, Some(rect(0, 0, 600, 400))).unwrap();
        assert_eq!(found.id, 6);
        let by_nth = target(serde_json::json!({
            "role": "AXButton",
            "name": "Edit",
            "nth": 1
        }));
        assert_eq!(
            select_target_node(&nodes, &by_nth, Some(rect(0, 0, 600, 400)))
                .unwrap()
                .id,
            6
        );
        let disabled = target(serde_json::json!({
            "label": "Edit",
            "state": "disabled"
        }));
        assert_eq!(
            select_target_node(&nodes, &disabled, Some(rect(0, 0, 600, 400)))
                .unwrap()
                .id,
            3
        );
    }

    #[test]
    fn relative_targets_follow_the_nearest_anchor_direction() {
        let nodes = vec![
            node(1, "AXButton", "Save", rect(100, 100, 40, 20)),
            node(2, "AXButton", "Cancel", rect(40, 100, 40, 20)),
            node(3, "AXButton", "Help", rect(300, 100, 40, 20)),
            node(4, "AXButton", "Below", rect(100, 140, 40, 20)),
        ];
        let left = target(serde_json::json!({
            "role": "AXButton",
            "anchor": {"label": "Save"},
            "relation": "left"
        }));
        assert_eq!(
            select_target_node(&nodes, &left, Some(rect(0, 0, 600, 400)))
                .unwrap()
                .name
                .as_deref(),
            Some("Cancel")
        );
        let below = target(serde_json::json!({
            "role": "AXButton",
            "anchor": {"label": "Save"},
            "relation": "below"
        }));
        assert_eq!(
            select_target_node(&nodes, &below, Some(rect(0, 0, 600, 400)))
                .unwrap()
                .name
                .as_deref(),
            Some("Below")
        );
    }

    #[test]
    fn option_resolution_is_label_value_index_and_disabled_aware() {
        let mut nodes = vec![
            node(1, "menu item", "North", rect(100, 20, 80, 20)),
            node(2, "menu item", "South", rect(100, 50, 80, 20)),
            node(3, "menu item", "East", rect(100, 80, 80, 20)),
        ];
        nodes[2].enabled = Some(false);
        let frame = Some(rect(0, 0, 600, 400));
        assert_eq!(
            resolve_option(&nodes, "South", Some((50, 50)), frame),
            Ok(ResolvedOption::Named(rect(100, 50, 80, 20)))
        );
        assert_eq!(
            resolve_option(&nodes, "1", Some((50, 50)), frame),
            Ok(ResolvedOption::Index(rect(100, 50, 80, 20)))
        );
        assert_eq!(
            resolve_option(&nodes, "East", Some((50, 50)), frame),
            Err(OptionMiss::Disabled)
        );
        assert_eq!(
            resolve_option(&nodes, "West", Some((50, 50)), frame),
            Err(OptionMiss::Missing)
        );
        nodes.push(node(4, "menu item", "South", rect(100, 110, 80, 20)));
        assert_eq!(
            resolve_option(&nodes, "South", Some((50, 50)), frame),
            Err(OptionMiss::Ambiguous)
        );
    }

    #[test]
    fn inspection_predicates_and_dialog_detection_report_structured_state() {
        let mut field = node(1, "text field", "Field", rect(10, 10, 100, 20));
        field.value = Some("ready".into());
        field.focused = Some(true);
        let mut checked = node(2, "checkbox", "Enabled", rect(10, 40, 100, 20));
        checked.checked = Some(true);
        let sheet = node(3, "AXSheet", "Confirm", rect(10, 80, 100, 20));
        let nodes = vec![field, checked, sheet];
        let inspection = inspect_target(
            &nodes,
            &target(serde_json::json!({"label": "Field"})),
            Some(rect(0, 0, 600, 400)),
        )
        .unwrap();
        assert_eq!(inspection.value.as_deref(), Some("ready"));
        assert_eq!(inspection.focused, Some(true));
        let value_ready = Predicate {
            target: target(serde_json::json!({"label": "Field"})),
            condition: PredicateCondition::Value,
            value: Some("ready".into()),
        };
        let value_old = Predicate {
            value: Some("old".into()),
            ..value_ready.clone()
        };
        assert!(evaluate_predicate(
            &nodes,
            &value_ready,
            Some(rect(0, 0, 600, 400))
        ));
        assert!(!evaluate_predicate(
            &nodes,
            &value_old,
            Some(rect(0, 0, 600, 400))
        ));
        let absent = Predicate {
            target: target(serde_json::json!({"label": "Missing"})),
            condition: PredicateCondition::Absent,
            value: None,
        };
        assert!(evaluate_predicate(
            &nodes,
            &absent,
            Some(rect(0, 0, 600, 400))
        ));
        assert!(dialog_present(&nodes));
        assert_eq!(node_value_at(&nodes, (50, 20)).as_deref(), Some("ready"));
    }
}

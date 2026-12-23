//! Flatten the cached entity tree into owned [`RowSnapshot`]s and expose it as a
//! [`KeyedSnapshot`] for the reactive keyed list (the list driver diffs
//! `(key, hash)` and rebuilds only changed rows).
//!
//! The flatten is O(visible rows) and allocates per row (name + parent-lines +
//! hash), so doing it every frame inside the snapshot (which the keyed-list
//! driver calls unconditionally) tanks the framerate once a big model is
//! expanded. Instead, [`update_flatten_cache`] rebuilds the flattened rows only
//! when something that affects them actually changes (tree cache version,
//! expansion, filter, search, rename), stashing the result in [`HierFlatCache`].
//! The per-frame [`hierarchy_snapshot`] then just hands back the cached
//! `(key, hash)` list + a builder over the cached rows.

use std::sync::Arc;

use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use renzora_ui::reactive::Rx;
use renzora_ui::reactive::KeyedSnapshot;

use crate::cache::HierarchyTreeCache;
use crate::state::EntityNode;

use super::row::{build_row, RowSnapshot};
use super::HierExpanded;


/// Cached flatten of the tree, rebuilt only on change by [`update_flatten_cache`].
#[derive(Resource, Default)]
pub(crate) struct HierFlatCache {
    /// `(key, content-hash)` per visible row, in display order — what the keyed
    /// list diffs against. Cloned cheaply each frame by [`hierarchy_snapshot`].
    pub items: Vec<(u64, u64)>,
    /// The owned row data, shared into the build closure via `Arc` (no per-frame
    /// clone of the row `String`s / `Vec`s).
    pub rows: Arc<Vec<RowSnapshot>>,
    /// Visible entity order (parallel to `rows`) so per-frame consumers (parent
    /// stacking) get it without re-flattening the tree.
    pub order: Vec<Entity>,
    /// Bumped every time the flattened rows are rebuilt. The virtualized list
    /// reads this as its dirty token so it skips re-running the snapshot on
    /// frames where the visible rows didn't change (see [`hier_flat_version`]).
    pub version: u64,
}

fn c32([r, g, b]: [u8; 3]) -> Color {
    Color::srgba_u8(r, g, b, 255)
}

#[allow(clippy::too_many_arguments)]
fn flatten(
    nodes: &[EntityNode],
    expanded: &HashSet<Entity>,
    renaming: Option<Entity>,
    indent: f32,
    parent_lines: &mut Vec<bool>,
    // The ancestor entity at each depth (parallel to `parent_lines`), so each
    // row's connector lines know which parent they belong to — used by the drag
    // highlight to light up only the prospective drop parent's guides.
    lineage: &mut Vec<Entity>,
    out: &mut Vec<RowSnapshot>,
) {
    let count = nodes.len();
    for (i, node) in nodes.iter().enumerate() {
        let is_last = i == count - 1;
        let has_children = !node.children.is_empty();
        let is_expanded = expanded.contains(&node.entity);
        out.push(RowSnapshot {
            entity: node.entity,
            name: node.name.clone(),
            icon: node.icon,
            // The entity a colour was set on wears it on its icon; rows that
            // only inherit it keep their type colour (see `label_color_own`).
            icon_color: match node.label_color {
                Some(c) if node.label_color_own => super::row::soft_label(c),
                _ => c32(node.icon_color),
            },
            label_color: node.label_color,
            label_color_own: node.label_color_own,
            is_visible: node.is_visible,
            is_locked: node.is_locked,
            is_default_camera: node.is_default_camera,
            has_script: node.has_script,
            has_material: node.has_material,
            is_emitting: node.is_emitting,
            depth: parent_lines.len(),
            indent,
            is_last,
            parent_lines: parent_lines.clone(),
            ancestors: lineage.clone(),
            is_expanded,
            has_children,
            is_renaming: renaming == Some(node.entity),
        });
        if has_children && is_expanded {
            parent_lines.push(!is_last);
            lineage.push(node.entity);
            flatten(&node.children, expanded, renaming, indent, parent_lines, lineage, out);
            lineage.pop();
            parent_lines.pop();
        }
    }
}

/// Collect every entity in `nodes` (recursively) — used to force-expand the
/// filtered tree while searching.
fn collect_entities(nodes: &[crate::state::EntityNode], out: &mut HashSet<Entity>) {
    for n in nodes {
        out.insert(n.entity);
        collect_entities(&n.children, out);
    }
}

/// Rebuild [`HierFlatCache`] when (and only when) the flatten inputs change.
/// Runs every frame but early-returns in O(1) unless the tree cache version,
/// expansion set, filter, search, rename target, or indent changed since last run.
#[allow(clippy::too_many_arguments)]
pub(crate) fn update_flatten_cache(
    mut flat: ResMut<HierFlatCache>,
    cache: Res<HierarchyTreeCache>,
    expanded: Res<HierExpanded>,
    filter: Res<super::filter::HierFilter>,
    search: Res<super::filter::HierSearch>,
    rename: Res<super::rename::HierRename>,
    settings: Res<renzora_editor_framework::EditorSettings>,
    mut inited: Local<bool>,
    mut last_ver: Local<u64>,
    mut last_indent: Local<f32>,
) {
    // Compared by value: the settings resource changes for every other
    // preference too, and none of those need the tree flattened again.
    let indent = settings.hierarchy_indent_px();
    let dirty = !*inited
        || indent != *last_indent
        || cache.version != *last_ver
        || expanded.is_changed()
        || filter.is_changed()
        || search.is_changed()
        || rename.is_changed();
    if !dirty {
        return;
    }
    *inited = true;
    *last_ver = cache.version;
    *last_indent = indent;

    // Active filters: the funnel's component-type set + the search box's name
    // text. Either prunes the tree (and search force-expands so matches show).
    let type_set = &filter.types;
    let query = search.query.trim();
    let type_active = !type_set.is_empty();
    let search_active = !query.is_empty();
    let filtered = (type_active || search_active).then(|| {
        let mut nodes = cache.nodes.clone();
        if type_active {
            nodes = crate::state::filter_tree_by_type(nodes, type_set);
        }
        if search_active {
            nodes = crate::state::filter_tree(nodes, query);
        }
        nodes
    });
    let nodes: &[EntityNode] = match &filtered {
        Some(v) => v.as_slice(),
        None => cache.nodes.as_slice(),
    };
    // While searching, force every (matching) node open so deep hits are visible.
    let mut all_exp;
    let exp_ref: &HashSet<Entity> = if search_active {
        all_exp = HashSet::new();
        collect_entities(nodes, &mut all_exp);
        &all_exp
    } else {
        &expanded.0
    };
    let renaming = rename.0;

    let mut rows = Vec::new();
    {
        let mut parent_lines = Vec::new();
        let mut lineage = Vec::new();
        flatten(nodes, exp_ref, renaming, indent, &mut parent_lines, &mut lineage, &mut rows);
    }
    // A row's hash is its own content only. Rows used to fold in their odd/even
    // parity for the stripe, so adding or removing one entity rebuilt every row
    // below it; with flat rows, only rows whose content changed rebuild.
    flat.items = rows.iter().map(|r| (r.key(), r.content_hash())).collect();
    flat.order = rows.iter().map(|r| r.entity).collect();
    flat.rows = Arc::new(rows);
    flat.version = flat.version.wrapping_add(1);
}

/// Dirty token for the hierarchy's virtualized list: the flatten version, which
/// bumps whenever the visible rows are rebuilt. The scroll window is folded in
/// by `virtual_scroll_versioned`, so this only needs to track content changes.
pub(crate) fn hier_flat_version(world: &Rx) -> u64 {
    world
        .get_resource::<HierFlatCache>()
        .map(|f| f.version)
        .unwrap_or(0)
}

/// The keyed-list snapshot: the **full** row list (one `(key, hash)` per visible
/// tree row) plus a builder over the cached rows. Virtualization — building only
/// the rows in the scroll window — is handled generically by
/// [`renzora_ui::virtual_scroll`], which wraps this. Cheap per frame: a clone
/// of the cached `items` + an `Arc` clone of the row data.
pub(crate) fn hierarchy_snapshot(world: &Rx) -> KeyedSnapshot {
    let Some(flat) = world.get_resource::<HierFlatCache>() else {
        return empty_snapshot();
    };
    if flat.rows.is_empty() {
        return empty_snapshot();
    }

    let items = flat.items.clone();
    let rows = flat.rows.clone();
    KeyedSnapshot {
        items,
        build: Box::new(move |commands, fonts, i| build_row(commands, fonts, &rows[i])),
    }
}

fn empty_snapshot() -> KeyedSnapshot {
    KeyedSnapshot {
        items: Vec::new(),
        build: Box::new(|_, _, _| Entity::PLACEHOLDER),
    }
}


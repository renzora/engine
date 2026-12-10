//! Generic list/grid virtualization for ember panels.
//!
//! A scrollable panel that builds one UI entity per item pays for *every* item
//! each frame — layout, change-detection, render — even the thousands scrolled
//! off screen. [`virtual_scroll`] fixes that for any panel: it wraps a normal
//! [`keyed_list`] snapshot so only the items inside (or near) the viewport are
//! actually built, with two empty spacer nodes standing in for the rows above
//! and below so the scrollbar and total height stay correct.
//!
//! It's the one shared implementation — the hierarchy and the asset browser both
//! build on it rather than hand-rolling their own windowing.
//!
//! ### Self-measuring
//! Item heights vary (the asset grid's tiles scale with a zoom slider) and the
//! column count depends on the panel width, so the panel doesn't declare any of
//! that. Instead [`update_virtual_metrics`] reads the *laid-out* children each
//! frame and derives the row stride and column count from their actual
//! positions, so it adapts to zoom, DPI and resizes for free.
//!
//! ### Before the first measurement
//! A list has nothing to measure until some rows are laid out, and every pane
//! is rebuilt when its tab or workspace is shown, so every list starts
//! unmeasured. It used to build *every* item until two rows had been laid out:
//! the hierarchy with a 1,024-chunk terrain expanded built ~18,000 nodes on a
//! workspace switch and tore all but a screenful down again a frame later,
//! which was most of the switch's hitch. Now an unmeasured list builds a small
//! probe batch of [`PROBE_ITEMS`] plus one spacer standing in for the rest, and
//! windows from the next frame's measurement.
//!
//! The spacer is deliberately too tall ([`PROBE_ITEM_HEIGHT`] per item). The
//! scroll area restores a remembered offset the first frame its content has any
//! height, clamped to that height; a content height shorter than the real list
//! would clamp a saved position further down and lose it.

use bevy::prelude::*;
use bevy::ui::{ComputedNode, ScrollPosition, UiGlobalTransform};

use crate::reactive::Rx;
use crate::reactive::KeyedSnapshot;
use crate::reactive::tracked::keyed_list_tokened;
use crate::reactive::tracked::{keyed_list};

/// Sentinel keys for the top/bottom spacer rows. Astronomically unlikely to
/// collide with a real item key (an entity bits / path hash), and each list has
/// its own diff map anyway.
const SPACER_TOP_KEY: u64 = u64::MAX;
const SPACER_BOT_KEY: u64 = u64::MAX - 1;

/// Items an unmeasured list builds to measure its rows from: enough for two
/// rows of the widest grid a panel shows.
const PROBE_ITEMS: usize = 48;
/// Height reserved per unbuilt item while probing, in logical px. More than any
/// list's per-item height (a single-column row is ~26 px, an asset tile row
/// ~150 px shared by three or more columns), so the reserved total is never
/// shorter than the real list. See the module docs for why that matters.
const PROBE_ITEM_HEIGHT: f32 = 64.0;

/// Marks a content node as a virtualized list. Added by [`virtual_scroll`].
#[derive(Component, Clone, Copy)]
pub struct VirtualList {
    /// Extra rows built above and below the viewport so a fast scroll doesn't
    /// flash empty before the next frame's window catches up.
    pub overscan: usize,
}

/// Live scroll/layout measurement for a [`VirtualList`], refreshed each frame by
/// [`update_virtual_metrics`] and read by the windowing snapshot.
#[derive(Component, Clone, Copy, Default)]
pub struct VirtualMetrics {
    /// Scroll offset of the viewport (logical px).
    pub offset: f32,
    /// Visible height of the viewport (logical px).
    pub viewport_h: f32,
    /// Measured vertical stride between rows incl. gap (logical px).
    pub row_h: f32,
    /// Measured number of items per row.
    pub columns: usize,
    /// True once at least two rows have been measured (so `row_h`/`columns` are
    /// trustworthy). While false the list renders everything.
    pub measured: bool,
}

/// Tags a spacer node so the measurement pass skips it.
#[derive(Component)]
pub struct VirtualSpacer;

/// Wrap a keyed-list `snapshot` so only the visible window is built.
///
/// `snapshot` is the panel's normal full-list snapshot: `items` holds one
/// `(key, hash)` per item in display order, and `build(commands, fonts, i)`
/// builds the item at the **full** index `i`. `virtual_scroll` slices that to
/// the viewport and remaps indices, so a panel adopts it by swapping its
/// `keyed_list(.., snapshot)` call for `virtual_scroll(.., overscan, snapshot)`
/// — no change to the snapshot itself. `container` is the same content node it
/// would pass to `keyed_list` (the one wrapped in a `scroll_view`).
pub fn virtual_scroll<F>(
    commands: &mut Commands,
    container: Entity,
    overscan: usize,
    snapshot: F,
) where
    F: Fn(&Rx) -> KeyedSnapshot + Send + Sync + 'static,
{
    virtual_scroll_impl(commands, container, overscan, None, snapshot);
}

/// Like [`virtual_scroll`], but skips re-running `snapshot` on frames where
/// neither the data nor the scroll window changed. `version` is a cheap
/// `&World -> u64` that bumps whenever the underlying list contents change;
/// the scroll position and viewport size are folded in automatically, so the
/// window still rebuilds while scrolling/resizing. Use this when the snapshot
/// is expensive to build (large lists) and the consumer can supply a version.
pub fn virtual_scroll_versioned<V, F>(
    commands: &mut Commands,
    container: Entity,
    overscan: usize,
    version: V,
    snapshot: F,
) where
    V: Fn(&Rx) -> u64 + Send + Sync + 'static,
    F: Fn(&Rx) -> KeyedSnapshot + Send + Sync + 'static,
{
    virtual_scroll_impl(commands, container, overscan, Some(Box::new(version)), snapshot);
}

fn virtual_scroll_impl<F>(
    commands: &mut Commands,
    container: Entity,
    overscan: usize,
    version: Option<Box<dyn Fn(&Rx) -> u64 + Send + Sync>>,
    snapshot: F,
) where
    F: Fn(&Rx) -> KeyedSnapshot + Send + Sync + 'static,
{
    commands
        .entity(container)
        .insert((VirtualList { overscan }, VirtualMetrics::default()));

    let windowed = move |world: &Rx| {
        let m = world
            .get::<VirtualMetrics>(container)
            .copied()
            .unwrap_or_default();
        let full = snapshot(world);
        let total = full.items.len();

        if total == 0 {
            return full;
        }
        if !m.measured || m.row_h <= 0.0 || m.columns == 0 || m.viewport_h <= 0.0 {
            // A short list is built whole, and so is one whose probe batch all
            // landed in a single row: there is no second row to measure from,
            // and building only the probe would hide the rest for good.
            if total <= PROBE_ITEMS || m.columns >= PROBE_ITEMS {
                return full;
            }
            let rest_h = (total - PROBE_ITEMS) as f32 * PROBE_ITEM_HEIGHT;
            let mut items: Vec<(u64, u64)> = Vec::with_capacity(PROBE_ITEMS + 1);
            items.extend_from_slice(&full.items[..PROBE_ITEMS]);
            items.push((SPACER_BOT_KEY, rest_h.to_bits() as u64));
            let inner = full.build;
            return KeyedSnapshot {
                items,
                build: Box::new(move |c, f, i| {
                    if i < PROBE_ITEMS {
                        inner(c, f, i)
                    } else {
                        spacer(c, rest_h)
                    }
                }),
            };
        }

        let cols = m.columns;
        let row_h = m.row_h;
        let total_rows = total.div_ceil(cols);

        let first_row = (m.offset / row_h).floor().max(0.0) as usize;
        // The window moves in steps of `overscan` rows, not one row at a time.
        // Every row entering or leaving the window is a spawn or a despawn, and
        // each of those makes Bevy walk every UI node, so a window that slid a
        // row per frame made scrolling a long list a full layout walk on nearly
        // every frame. Snapped, scrolling within a step changes nothing at all.
        // Coverage holds: the snap moves the start back by less than a step, so
        // the start is never above `first_row - 2 * overscan + 1`, and the end
        // (start + rows in view + 2 * overscan) still reaches past the view.
        let step = overscan.max(1);
        let start_row = (first_row.saturating_sub(overscan) / step) * step;
        let rows_in_view = (m.viewport_h / row_h).ceil() as usize + 1;
        let end_row = (start_row + rows_in_view + overscan * 2).min(total_rows);

        let start = (start_row * cols).min(total);
        let end = (end_row * cols).min(total);
        let top_h = start_row as f32 * row_h;
        let bot_h = total_rows.saturating_sub(end_row) as f32 * row_h;

        let mut items: Vec<(u64, u64)> = Vec::with_capacity(end - start + 2);
        items.push((SPACER_TOP_KEY, top_h.to_bits() as u64));
        items.extend_from_slice(&full.items[start..end]);
        items.push((SPACER_BOT_KEY, bot_h.to_bits() as u64));

        let inner = full.build;
        let count = items.len();
        KeyedSnapshot {
            items,
            build: Box::new(move |c, f, i| {
                if i == 0 {
                    spacer(c, top_h)
                } else if i + 1 == count {
                    spacer(c, bot_h)
                } else {
                    // Map the windowed index back to the full list index so
                    // zebra striping / row data stay stable across scroll.
                    inner(c, f, start + (i - 1))
                }
            }),
        }
    };

    match version {
        Some(v) => keyed_list_tokened(
            commands,
            container,
            move |world: &Rx| {
                use std::hash::{Hash, Hasher};
                let m = world
                    .get::<VirtualMetrics>(container)
                    .copied()
                    .unwrap_or_default();
                // Rebuild only when the data version or the visible window moves.
                let mut h = std::collections::hash_map::DefaultHasher::new();
                v(world).hash(&mut h);
                m.offset.to_bits().hash(&mut h);
                m.viewport_h.to_bits().hash(&mut h);
                m.row_h.to_bits().hash(&mut h);
                m.columns.hash(&mut h);
                m.measured.hash(&mut h);
                h.finish()
            },
            windowed,
        ),
        None => keyed_list(commands, container, windowed),
    }
}

/// A zero-content filler reserving `height` px for the rows outside the window.
/// No `Name`, so it never shows in a hierarchy or dirties a tree cache.
fn spacer(commands: &mut Commands, height: f32) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(height.max(0.0)),
                flex_shrink: 0.0,
                ..default()
            },
            VirtualSpacer,
        ))
        .id()
}

/// Plugin: registers the per-frame measurement system.
pub struct VirtualScrollPlugin;

impl Plugin for VirtualScrollPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, update_virtual_metrics.run_if(any_with_component::<VirtualList>));
    }
}

/// Measure each virtual list's scroll offset, viewport height, row stride and
/// column count from the laid-out children, into its [`VirtualMetrics`].
///
/// Row stride and columns come from the children's actual positions, so they're
/// exact regardless of zoom, gaps, padding or DPI — no per-panel constants.
/// Reads the previous frame's computed layout (a frame of lag the overscan
/// absorbs).
fn update_virtual_metrics(
    mut lists: Query<(Entity, &VirtualList, &mut VirtualMetrics, &Children)>,
    parents: Query<&ChildOf>,
    viewports: Query<(&ScrollPosition, &ComputedNode)>,
    items: Query<(&ComputedNode, &UiGlobalTransform), Without<VirtualSpacer>>,
) {
    for (entity, _vl, mut m, children) in &mut lists {
        let Some((offset, viewport_h, inv)) = nearest_viewport(entity, &parents, &viewports) else {
            continue;
        };
        // Ignore a degenerate viewport instead of recording it. A list inside a
        // collapsed dock tab or a closed popup measures `viewport_h == 0`, and
        // storing that trips the `m.viewport_h <= 0.0` fallback in
        // `virtual_scroll_impl` — so the next time the panel is shown it builds
        // EVERY row for a frame before the real measurement lands. Keeping the
        // last good measurement means a re-shown list is windowed immediately.
        if viewport_h > 0.0 {
            m.offset = offset;
            m.viewport_h = viewport_h;
        }

        // Collect (top-edge y, height) for the real (non-spacer) children, in
        // logical px. UiGlobalTransform.translation is the node centre.
        let mut rows: Vec<(f32, f32)> = Vec::new();
        for child in children.iter() {
            if let Ok((cn, ugt)) = items.get(child) {
                let size = cn.size() * inv;
                let top = ugt.translation.y * inv - size.y * 0.5;
                rows.push((top, size.y));
            }
        }
        if rows.is_empty() {
            continue;
        }

        // First row = the minimum top edge; columns = how many share it.
        let row0 = rows.iter().map(|r| r.0).fold(f32::INFINITY, f32::min);
        const EPS: f32 = 2.0;
        let columns = rows.iter().filter(|r| (r.0 - row0).abs() < EPS).count().max(1);
        // Stride = distance to the next distinct row. Only trust the window
        // (measured = true) once we've actually seen a second row.
        let row1 = rows
            .iter()
            .map(|r| r.0)
            .filter(|&y| y > row0 + EPS)
            .fold(f32::INFINITY, f32::min);

        m.columns = columns;
        if row1.is_finite() {
            m.row_h = (row1 - row0).max(1.0);
            m.measured = true;
        } else if !m.measured {
            // No second row yet and we've never measured one — we genuinely
            // can't derive a stride, so keep rendering everything.
            m.measured = false;
        }
        // Otherwise: we HAVE measured a stride before and are now down to a
        // single visible row (a filter narrowed the list, or the pane shrank).
        // Deliberately keep the previous `row_h`/`measured` rather than
        // discarding them. Clearing here re-armed the render-everything path, so
        // a search that narrowed to one hit and was then backspaced rebuilt the
        // entire list for a frame — the exact burst virtualization exists to
        // avoid. A stale stride only mis-sizes the spacers for one frame and is
        // corrected as soon as two rows are visible again; rendering every row
        // costs far more.
    }
}

/// Walk up from `node` to the nearest ancestor that is a scroll viewport
/// (carries `ScrollPosition` + `ComputedNode`). Returns
/// `(scroll_offset, viewport_height_logical, inverse_scale_factor)`.
fn nearest_viewport(
    node: Entity,
    parents: &Query<&ChildOf>,
    viewports: &Query<(&ScrollPosition, &ComputedNode)>,
) -> Option<(f32, f32, f32)> {
    let mut e = node;
    for _ in 0..8 {
        let parent = parents.get(e).ok()?.parent();
        if let Ok((sp, cn)) = viewports.get(parent) {
            let inv = cn.inverse_scale_factor();
            return Some((sp.y, cn.size().y * inv, inv));
        }
        e = parent;
    }
    None
}

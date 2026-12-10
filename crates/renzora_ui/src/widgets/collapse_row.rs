//! A one-line bar that sheds its least important items when it is too narrow,
//! instead of letting them overlap.
//!
//! The title bar and the status bar cannot wrap the way the viewport toolbar
//! does (see [`super::overflow_row`]): they are one line tall by definition. So
//! each item says how long it deserves to stay ([`Collapsible`]), and when the
//! row's content is wider than the row, items are taken away in that order. An
//! item can first be **compacted** (its text label hidden, leaving the icon) and
//! only later hidden outright, so "Menu" becomes a hamburger glyph long before
//! it disappears.
//!
//! WHY the decision is made against a *natural* width rather than the live one:
//! a hidden item measures zero, so the row would look as though it had room,
//! the item would come back, the row would overflow again, and it would blink
//! every frame. Each item remembers the width it had while fully shown, and the
//! row adds back what it has already taken away. The sum is the width the row
//! would need with everything on screen, which does not depend on what is
//! currently hidden, so the same window size always gives the same answer.
//!
//! WHY there is a dead band ([`SETTLE_PX`]): a live readout such as the frame
//! rate changes its width by a few pixels every frame, and right at the edge
//! that alone would hide and show an item over and over.
//!
//! WHY a [`CollapseSpacer`]: the content width is the sum of the row's children,
//! and a child that grows to fill the free space measures the free space, not
//! its content. A bar that wants its items pushed apart uses a spacer for it,
//! and the spacer is left out of the sum.
//!
//! Something else may own an item's visibility too (the update chip hides when
//! there is no update). The row only writes `display` when its own decision for
//! the item changes, and it treats an item someone else hid as not there.

use bevy::prelude::*;
use bevy::ui::ComputedNode;

/// Changes in the shortfall smaller than this keep the current arrangement.
/// See the module docs.
const SETTLE_PX: f32 = 6.0;

/// How far up the tree an item looks for the row it belongs to.
const MAX_DEPTH: usize = 16;

/// A one-line row whose [`Collapsible`] descendants are compacted or hidden,
/// lowest priority first, until its content fits. The row should fill the width
/// it is given, lay its children out without shrinking them, and put any free
/// space in a [`CollapseSpacer`].
#[derive(Component, Default)]
pub struct CollapseRow {
    /// The shortfall the current arrangement was chosen for.
    settled: f32,
}

/// The stretchy gap in a [`CollapseRow`]: its width is free space, not content.
#[derive(Component)]
pub struct CollapseSpacer;

/// An item a [`CollapseRow`] may shorten or remove. It can sit anywhere under
/// the row, not only as a direct child: a status segment lives inside a list
/// inside the bar.
///
/// Priorities are compared across the whole row: lower goes first. A compact
/// step always happens before the same item's hide step.
#[derive(Component, Clone)]
pub struct Collapsible {
    hide_at: Option<i32>,
    compact: Option<(Entity, i32)>,
    row: Option<Entity>,
    /// Width while fully shown plus the gap beside it: what hiding saves.
    full: f32,
    /// The label's width plus the gap beside it: what compacting saves.
    label: f32,
    state: CollapseState,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CollapseState {
    Full,
    Compact,
    Hidden,
}

impl Collapsible {
    /// Hidden outright at priority `at`.
    pub fn hide(at: i32) -> Self {
        Self {
            hide_at: Some(at),
            compact: None,
            row: None,
            full: 0.0,
            label: 0.0,
            state: CollapseState::Full,
        }
    }

    /// Never hidden, but its `label` is dropped at priority `at`, leaving the
    /// rest (normally an icon).
    pub fn compact_only(label: Entity, at: i32) -> Self {
        Self { hide_at: None, ..Self::hide(0) }.with_compact(label, at)
    }

    /// Also drop `label` at priority `at`, before the item is hidden.
    pub fn compact(self, label: Entity, at: i32) -> Self {
        self.with_compact(label, at)
    }

    fn with_compact(mut self, label: Entity, at: i32) -> Self {
        // Compacting after hiding would save nothing; keep the order sensible
        // whatever the caller passed.
        let at = match self.hide_at {
            Some(h) => at.min(h),
            None => at,
        };
        self.compact = Some((label, at));
        self
    }

    /// Whether the row has currently hidden this item.
    pub fn is_hidden(&self) -> bool {
        self.state == CollapseState::Hidden
    }
}

/// One thing the row can take away, and what it saves.
struct Step {
    at: i32,
    item: Entity,
    to: CollapseState,
    saves: f32,
}

/// Fit every [`CollapseRow`]: measure what each item needs, then compact and
/// hide items, lowest priority first, until the row's content fits.
///
/// Runs in `Update` against the layout of the frame before, like the overflow
/// strip's fold: what it decides is laid out in this frame's `PostUpdate`.
pub(crate) fn collapse_fit(
    mut rows: Query<(Entity, &mut CollapseRow, &ComputedNode, &Children)>,
    mut items: Query<(Entity, &mut Collapsible)>,
    parents: Query<&ChildOf>,
    is_row: Query<(), With<CollapseRow>>,
    spacers: Query<(), With<CollapseSpacer>>,
    sizes: Query<&ComputedNode>,
    mut nodes: Query<&mut Node>,
) {
    let width = |e: Entity| {
        sizes
            .get(e)
            .map(|cn| cn.size().x * cn.inverse_scale_factor())
            .unwrap_or(0.0)
    };
    let gap_of = |nodes: &Query<&mut Node>, e: Entity| match nodes.get(e).map(|n| n.column_gap) {
        Ok(Val::Px(g)) => g,
        _ => 0.0,
    };
    let parent_gap = |nodes: &Query<&mut Node>, e: Entity| {
        parents.get(e).map(|p| gap_of(nodes, p.parent())).unwrap_or(0.0)
    };
    let displayed = |nodes: &Query<&mut Node>, e: Entity| {
        nodes.get(e).map(|n| n.display != Display::None).unwrap_or(false)
    };

    // Find each item's row once, and refresh what it saves while it is fully
    // on screen. An item hidden by someone else is left out of everything.
    let mut steps: Vec<(Entity, Step)> = Vec::new();
    let mut taken: Vec<(Entity, f32)> = Vec::new();
    for (item, mut c) in &mut items {
        if c.row.is_none() {
            let mut at = item;
            for _ in 0..MAX_DEPTH {
                let Ok(p) = parents.get(at) else { break };
                at = p.parent();
                if is_row.contains(at) {
                    c.row = Some(at);
                    break;
                }
            }
        }
        let Some(row) = c.row else { continue };

        let shown = displayed(&nodes, item);
        if c.state == CollapseState::Hidden && shown {
            // Shown again by whoever else owns it: believe them.
            c.state = CollapseState::Full;
        }
        if c.state != CollapseState::Hidden && !shown {
            // Hidden by someone else. Forget its width so that when it comes
            // back it is measured afresh, and leave it alone until then.
            c.full = 0.0;
            continue;
        }

        if c.state == CollapseState::Full {
            let w = width(item);
            if w > 0.0 {
                c.full = w + parent_gap(&nodes, item);
            }
            if let Some((label, _)) = c.compact {
                let lw = width(label);
                if lw > 0.0 {
                    c.label = lw + parent_gap(&nodes, label);
                }
            }
        }

        // What this item has already given up, to add back for the natural width.
        let given = match c.state {
            CollapseState::Full => 0.0,
            CollapseState::Compact => c.label,
            CollapseState::Hidden => c.full,
        };
        taken.push((row, given));

        // An item is only ever taken away by an amount the row has measured;
        // a new item stays fully shown until it has been laid out once.
        let mut compact_saves = 0.0;
        if let Some((_, at)) = c.compact {
            if c.label > 0.0 {
                compact_saves = c.label;
                steps.push((row, Step { at, item, to: CollapseState::Compact, saves: c.label }));
            }
        }
        if let Some(at) = c.hide_at {
            if c.full > 0.0 {
                let saves = (c.full - compact_saves).max(0.0);
                steps.push((row, Step { at, item, to: CollapseState::Hidden, saves }));
            }
        }
    }

    for (row, mut fit, cn, children) in &mut rows {
        let inv = cn.inverse_scale_factor();
        let room = cn.content_box().width() * inv;
        if room <= 0.0 {
            continue;
        }
        let gap = gap_of(&nodes, row);
        let mut used = 0.0;
        let mut count = 0usize;
        for child in children.iter() {
            let Ok(node) = nodes.get(child) else { continue };
            if node.display == Display::None || node.position_type == PositionType::Absolute {
                continue;
            }
            count += 1;
            if !spacers.contains(child) {
                used += width(child);
            }
        }
        used += gap * count.saturating_sub(1) as f32;
        let natural = used
            + taken
                .iter()
                .filter(|(r, _)| *r == row)
                .map(|(_, w)| w)
                .sum::<f32>();

        let mut short = natural - room;
        if (short - fit.settled).abs() < SETTLE_PX {
            short = fit.settled;
        } else {
            fit.settled = short;
        }

        let mut mine: Vec<&Step> = steps.iter().filter(|(r, _)| *r == row).map(|(_, s)| s).collect();
        // Ties broken by entity so the order is at least stable frame to frame.
        mine.sort_by_key(|s| (s.at, s.to == CollapseState::Hidden, s.item.to_bits()));

        let mut want: Vec<(Entity, CollapseState)> = Vec::new();
        let mut saved = 0.0;
        for step in mine {
            if saved >= short {
                break;
            }
            saved += step.saves;
            match want.iter_mut().find(|(e, _)| *e == step.item) {
                Some(slot) => slot.1 = step.to,
                None => want.push((step.item, step.to)),
            }
        }

        // Apply: every item of this row not named in `want` goes back to full.
        for (item, mut c) in &mut items {
            if c.row != Some(row) {
                continue;
            }
            let target = want
                .iter()
                .find(|(e, _)| *e == item)
                .map(|(_, s)| *s)
                .unwrap_or(CollapseState::Full);
            if target == c.state {
                continue;
            }
            // Leave an item someone else hid to them.
            if c.state != CollapseState::Hidden && !displayed(&nodes, item) {
                continue;
            }
            let label = c.compact.map(|(l, _)| l);
            set_display(&mut nodes, item, target != CollapseState::Hidden);
            if let Some(label) = label {
                set_display(&mut nodes, label, target == CollapseState::Full);
            }
            c.state = target;
        }
    }
}

fn set_display(nodes: &mut Query<&mut Node>, e: Entity, show: bool) {
    let Ok(mut node) = nodes.get_mut(e) else { return };
    let want = if show { Display::Flex } else { Display::None };
    if node.display != want {
        node.display = want;
    }
}

//! Change a node's layout when its own width crosses a threshold: a container
//! query, in CSS terms.
//!
//! WHY the node's own width and never the window's: panels are resized
//! independently of the window. An inspector docked at 220px in a 2560px window
//! is narrow, and a rule keyed on the window would call it wide.
//!
//! WHY a dead band ([`BAND_PX`]): flipping a row to a column changes its height,
//! and a panel that gains a scrollbar from that gets narrower. Without a margin
//! between the width that switches to narrow and the width that switches back,
//! the two layouts can trade places every frame.

use bevy::prelude::*;
use bevy::ui::ComputedNode;

/// A narrow layout is left only once the node is this much wider than the
/// threshold that entered it.
const BAND_PX: f32 = 12.0;

/// Re-shape this node when it is narrower than `below` logical pixels. `apply`
/// is called with `true` on the way into the narrow layout and `false` on the
/// way back out, and edits the node's own [`Node`] to suit.
#[derive(Component)]
pub struct WidthBreakpoint {
    below: f32,
    apply: fn(&mut Node, bool),
    narrow: bool,
}

impl WidthBreakpoint {
    pub fn new(below: f32, apply: fn(&mut Node, bool)) -> Self {
        Self { below, apply, narrow: false }
    }

    /// Whether the node is currently in its narrow layout.
    pub fn is_narrow(&self) -> bool {
        self.narrow
    }
}

/// Switch every [`WidthBreakpoint`] whose node was laid out at a new size.
pub(crate) fn width_breakpoints(
    mut q: Query<(&ComputedNode, &mut WidthBreakpoint, &mut Node), Changed<ComputedNode>>,
) {
    for (cn, mut bp, mut node) in &mut q {
        let w = cn.size().x * cn.inverse_scale_factor();
        // Not laid out yet (or inside something collapsed): no evidence either way.
        if w <= 0.0 {
            continue;
        }
        let narrow = if bp.narrow { w < bp.below + BAND_PX } else { w < bp.below };
        if narrow != bp.narrow {
            bp.narrow = narrow;
            (bp.apply)(&mut node, narrow);
        }
    }
}

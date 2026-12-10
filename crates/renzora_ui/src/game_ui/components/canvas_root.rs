//! How a canvas is laid out: the root `Node` it must have, and the editor
//! preview's scaling of it.
//!
//! The canvas itself is data in the contract (`renzora_ui_api::UiCanvas`). This
//! is the layout half, which needs bevy_ui, so it stays with the framework that
//! lays UI out: the contract is also what a 2D level's shapes come from, and a
//! game with shapes but no UI must not link bevy_ui for them.

use bevy::prelude::*;
use renzora_ui_api::{CanvasScaleMode, UiCanvas};

/// The `Node` a canvas root must have.
///
/// A canvas is the *surface* a template is laid out on, not a box on a surface:
/// there is no outer frame for it to be positioned within, so its rect is not a
/// property anyone gets to author. Where the UI sits on screen is decided by the
/// template's own layout; the canvas only says how big "the screen" is, and that
/// is `reference_width`/`reference_height`, not this.
///
/// What that means geometrically depends on [`CanvasScaleMode`]:
///
/// * `Fit`: the canvas is *literally* the reference box, in authored pixels,
///   centred in the target. The uniform shrink onto the real window is
///   [`UiScale`](bevy::ui::UiScale)'s job, so text re-rasterizes at its true
///   size instead of being resampled, and the layout inside the box never has
///   to know the window changed. Centring is `50%` minus half the box: the
///   scale factor isn't knowable from a `Val`, but "half of what's left" is.
/// * `Expand` / `Constant`: the canvas fills the target, and layout re-flows.
///
/// Several places need the same answer: the editor's spawn, the runtime spawn,
/// the scene-load healer, and the world to screen switch. When it was written
/// out longhand at one spawn site only, nothing else knew what a correct canvas
/// root looked like, and the copy that stayed behind in `spawn_root_canvas` is
/// exactly the drift this warns about.
pub fn canvas_root_node(canvas: &UiCanvas) -> bevy::ui::Node {
    use bevy::ui::{PositionType, UiRect, Val};

    if canvas.scale_mode() != CanvasScaleMode::Fit {
        return bevy::ui::Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            ..default()
        };
    }

    // `max(1.0)`: a zero reference collapses the canvas to nothing, and a
    // canvas at zero size is not a visible mistake. See the healer.
    let w = canvas.reference_width.max(1.0);
    let h = canvas.reference_height.max(1.0);
    bevy::ui::Node {
        position_type: PositionType::Absolute,
        left: Val::Percent(50.0),
        top: Val::Percent(50.0),
        width: Val::Px(w),
        height: Val::Px(h),
        margin: UiRect {
            left: Val::Px(-w / 2.0),
            top: Val::Px(-h / 2.0),
            right: Val::Px(0.0),
            bottom: Val::Px(0.0),
        },
        ..default()
    }
}

/// The editor's viewport preview owns this canvas root's rect for now.
///
/// The root rect is normally an invariant re-established every frame by
/// `heal_canvas_root_geometry`, because nothing should be able to author it.
/// The one legitimate exception is the editor previewing a canvas over a
/// viewport that is not the reference resolution: reproducing the runtime's
/// scaling there means laying the canvas out at `target / scale` and scaling
/// the result down, and the layout half of that is a rect the healer would
/// otherwise revert on the same frame.
///
/// Deliberately **not** `Reflect`, so it cannot reach a saved scene. A scene
/// that came back carrying it would keep the healer off a root whose preview
/// rect is meaningless in the new session, and in a shipped game there is no
/// editor to ever take it off again.
#[derive(Component)]
pub struct CanvasPreviewSized;

/// The offset that keeps a centre-scaled box's top-left corner at the origin.
///
/// `UiTransform` scales a node about its own centre, so a box of logical length
/// `logical` scaled by `scale` leaves its top-left at `logical / 2 * (1 - scale)`
/// instead of at `0`. The preview needs the scaled result flush with the
/// target's corner, not floating in the middle of it, so this is subtracted
/// back off as a translation.
pub fn preview_centre_scale_offset(logical: f32, scale: f32) -> f32 {
    -(logical / 2.0) * (1.0 - scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ui::Val;

    /// The centring offset has to be expressible without knowing the scale
    /// factor, because a `Val` can't see it: half the parent, back half the box.
    #[test]
    fn fit_root_is_the_reference_box_centred() {
        let node = canvas_root_node(&UiCanvas::default());
        assert_eq!(node.width, Val::Px(1280.0));
        assert_eq!(node.height, Val::Px(720.0));
        assert_eq!(node.left, Val::Percent(50.0));
        assert_eq!(node.margin.left, Val::Px(-640.0));
        assert_eq!(node.margin.top, Val::Px(-360.0));
    }

    /// The worked example from issue #110: a `1280x720` reference previewed in
    /// a `1225x551` viewport. Laying out at `target / scale` and scaling back by
    /// `scale` has to land exactly on the target, or an edge-anchored child
    /// misses the edge it was pinned to.
    #[test]
    fn expand_preview_box_scales_back_onto_the_target() {
        let (tw, th) = (1225.0_f32, 551.0_f32);
        let scale = CanvasScaleMode::Expand.scale_for(1280.0, 720.0, tw, th);
        assert!((scale - 551.0 / 720.0).abs() < 1e-6);

        let (lw, lh) = (tw / scale, th / scale);
        assert!((lw - 1600.726).abs() < 1e-3);
        assert!((lh - 720.0).abs() < 1e-3);
        assert!((lw * scale - tw).abs() < 1e-3);
        assert!((lh * scale - th).abs() < 1e-3);

        // A 64px bar authored against the reference renders at ~49px.
        assert!((64.0 * scale - 48.97778).abs() < 1e-4);
    }

    /// Centre-scaling moves a box's top-left corner; the preview needs it flush
    /// with the target's corner, so the offset has to cancel that exactly.
    #[test]
    fn centre_scale_offset_pins_the_top_left() {
        let logical = 1600.726_f32;
        let scale = 1225.0 / logical;
        let offset = preview_centre_scale_offset(logical, scale);

        // Where the corner lands: centre + (0 - centre) * scale, then shifted.
        let centre = logical / 2.0;
        assert!((centre - centre * scale + offset).abs() < 1e-3);
        // An unscaled box needs no correction at all.
        assert_eq!(preview_centre_scale_offset(1280.0, 1.0), 0.0);
    }

    #[test]
    fn expand_root_fills_the_target() {
        let canvas = UiCanvas {
            scale_mode: "expand".into(),
            ..default()
        };
        let node = canvas_root_node(&canvas);
        assert_eq!(node.width, Val::Percent(100.0));
        assert_eq!(node.left, Val::Px(0.0));
    }
}

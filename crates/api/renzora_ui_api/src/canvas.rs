//! The canvas: the surface a UI is laid out on.
//!
//! Only the data is here. How a canvas root is laid out (its `Node`, the
//! editor preview's scaling) needs bevy_ui and lives in the UI framework.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// Marker component for a UI canvas root entity.
///
/// A canvas is a top-level container that groups UI elements. Multiple canvases
/// can exist per scene (a HUD, a pause menu, an inventory).
///
/// A canvas renders either to the **screen** (the normal fullscreen UI) or into
/// **world space**: the same template projected onto a plane in the 3D scene (a
/// monitor on a wall, a floating menu in VR). World space is the unified home of
/// what used to be a separate `WorldUiPanel`: because the template, the script,
/// and the world plane all live on the *one* canvas entity, `{{ }}` bindings
/// resolve against the canvas's own components exactly like a screen canvas,
/// with no separate host entity, so scripts just work.
///
/// The type path is pinned to where the canvas was first defined, inside the UI
/// framework, so scenes saved before it moved into the contract load unchanged.
#[derive(Component, Clone, Debug, Reflect, Serialize, Deserialize)]
#[reflect(Component, Serialize, Deserialize)]
#[type_path = "renzora_ui::game_ui::components::canvas"]
pub struct UiCanvas {
    /// Render order: higher values draw on top.
    pub sort_order: i32,
    /// When to show: "always", "play_only", "editor_only".
    pub visibility_mode: String,
    /// Reference resolution width for UI scaling (design-time canvas width). In
    /// world space this is also the offscreen layout resolution.
    pub reference_width: f32,
    /// Reference resolution height for UI scaling (design-time canvas height). In
    /// world space this is also the offscreen layout resolution.
    pub reference_height: f32,
    /// `"screen"` = normal fullscreen UI; `"world"` = projected onto a plane in
    /// the 3D scene, placed and scaled by the entity's `Transform`.
    #[serde(default = "default_render_space")]
    #[reflect(default = "default_render_space")]
    pub render_space: String,
    /// World space only: `"texture"` = render the UI to an offscreen image shown
    /// on the plane; `"mesh"` = emit the laid-out UI as batched 3D geometry
    /// directly in the scene. Ignored in screen space.
    #[serde(default = "default_render_mode")]
    #[reflect(default = "default_render_mode")]
    pub render_mode: String,
    /// Screen space only: how the reference resolution maps onto the real
    /// window. See [`CanvasScaleMode`]. Ignored in world space, where the
    /// offscreen target *is* the reference resolution.
    #[serde(default = "default_scale_mode")]
    #[reflect(default = "default_scale_mode")]
    pub scale_mode: String,
    /// World space only: shaded by the scene's lights, so the UI darkens with
    /// the room it is in. Off, it shows its own colours whatever the
    /// lighting, as a screen does. Ignored in screen space.
    #[serde(default)]
    #[reflect(default)]
    pub lit: bool,
}

fn default_render_space() -> String {
    "screen".into()
}
fn default_render_mode() -> String {
    "texture".into()
}
fn default_scale_mode() -> String {
    "fit".into()
}

/// How a screen canvas maps its reference resolution onto the real render
/// target when the two don't match, which, outside the UI editor, is almost
/// always.
///
/// The distinction only shows up once a canvas holds more than one thing. A
/// single centred panel looks the same either way; a centred panel *and* a
/// bottom-left dialogue box do not. Under [`Expand`](Self::Expand) each is
/// resolved against the live window, so widening it walks them apart. Under
/// [`Fit`](Self::Fit) the design box moves as one piece and the arrangement is
/// the one the editor showed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CanvasScaleMode {
    /// Lay the canvas out at exactly the reference resolution and scale that
    /// whole box uniformly to fit the window, centred, with bars on the
    /// leftover axis. Composition is preserved exactly: this is what the UI
    /// editor shows you, so it is the default.
    #[default]
    Fit,
    /// Scale text and padding uniformly, but let the canvas fill the window,
    /// so layout re-flows to the real aspect ratio. Right for a HUD whose
    /// pieces are meant to hug the screen edges however wide the screen gets;
    /// wrong for anything whose parts are positioned relative to each other.
    Expand,
    /// No scaling at all. One authored pixel is one target pixel, and the
    /// canvas fills the window. For pixel-art UI that must not resample.
    Constant,
}

impl CanvasScaleMode {
    /// Parse the stored string. Unknown values fall back to the default rather
    /// than erroring: this field arrives from a hand-editable scene file, and a
    /// typo should cost you the mode you asked for, not the UI.
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "expand" => Self::Expand,
            "constant" | "none" => Self::Constant,
            _ => Self::Fit,
        }
    }

    /// The uniform factor to render this canvas's authored pixels at, given the
    /// real target size.
    pub fn scale_for(self, ref_w: f32, ref_h: f32, target_w: f32, target_h: f32) -> f32 {
        match self {
            Self::Constant => 1.0,
            Self::Fit | Self::Expand => (target_w / ref_w).min(target_h / ref_h),
        }
    }
}

impl UiCanvas {
    /// Whether this canvas projects into world space (vs the normal screen UI).
    pub fn is_world(&self) -> bool {
        self.render_space.trim().eq_ignore_ascii_case("world")
    }

    /// World space only: whether the UI is emitted as 3D geometry (vs a texture).
    pub fn is_mesh_mode(&self) -> bool {
        self.render_mode.trim().eq_ignore_ascii_case("mesh")
    }

    /// How this canvas maps its reference resolution onto the window.
    ///
    /// A world canvas is always [`CanvasScaleMode::Constant`] whatever the
    /// field says: its render target is *created* at the reference resolution,
    /// so there is nothing to reconcile.
    pub fn scale_mode(&self) -> CanvasScaleMode {
        if self.is_world() {
            return CanvasScaleMode::Constant;
        }
        CanvasScaleMode::parse(&self.scale_mode)
    }
}

impl Default for UiCanvas {
    fn default() -> Self {
        Self {
            sort_order: 0,
            visibility_mode: "always".into(),
            reference_width: 1280.0,
            reference_height: 720.0,
            render_space: default_render_space(),
            render_mode: default_render_mode(),
            scale_mode: default_scale_mode(),
            lit: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_scale_mode_falls_back_to_fit() {
        assert_eq!(CanvasScaleMode::parse("fit"), CanvasScaleMode::Fit);
        assert_eq!(CanvasScaleMode::parse("  EXPAND "), CanvasScaleMode::Expand);
        assert_eq!(CanvasScaleMode::parse("constant"), CanvasScaleMode::Constant);
        assert_eq!(CanvasScaleMode::parse("wibble"), CanvasScaleMode::Fit);
    }

    /// A world canvas renders into a target it sized itself, so scaling it
    /// again would double-apply.
    #[test]
    fn world_canvas_never_scales() {
        let canvas = UiCanvas {
            render_space: "world".into(),
            scale_mode: "fit".into(),
            ..default()
        };
        assert_eq!(canvas.scale_mode(), CanvasScaleMode::Constant);
    }

    #[test]
    fn fit_takes_the_smaller_axis() {
        // 16:9 design in a 4:3 window: height is the binding constraint.
        let s = CanvasScaleMode::Fit.scale_for(1280.0, 720.0, 1600.0, 720.0);
        assert!((s - 1.0).abs() < 1e-6);
        let s = CanvasScaleMode::Fit.scale_for(1280.0, 720.0, 2560.0, 720.0);
        assert!((s - 1.0).abs() < 1e-6, "width alone must not stretch it");
        let s = CanvasScaleMode::Fit.scale_for(1280.0, 720.0, 2560.0, 1440.0);
        assert!((s - 2.0).abs() < 1e-6);
    }

    #[test]
    fn constant_ignores_the_target() {
        assert_eq!(
            CanvasScaleMode::Constant.scale_for(1280.0, 720.0, 3840.0, 2160.0),
            1.0
        );
    }
}

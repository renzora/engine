//! Every path and example on docs/r1-alpha8/api/ui.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]

use renzora_sdk as renzora;
use renzora::bevy;

mod canvases {
    use super::renzora;
    use renzora::ui::{CanvasScaleMode, UiCanvas};

    fn drawn_at(canvas: &UiCanvas, target_w: f32, target_h: f32) -> f32 {
        let _ = canvas.is_world();
        let mode: CanvasScaleMode = canvas.scale_mode();
        mode.scale_for(canvas.reference_width, canvas.reference_height, target_w, target_h)
    }
}

mod elements {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::ui::{UiAttr, UiMarkup};

    fn warning_label(commands: &mut Commands, canvas: Entity) {
        let mut label = UiMarkup::new("text");
        label.set("font_color", "#F59E0B");
        label.text = "Low fuel".into();
        commands.spawn((Name::new("warning"), label, ChildOf(canvas)));
    }

    fn colour(markup: &UiMarkup) -> Option<&str> {
        let _first: Option<&UiAttr> = markup.attrs.first();
        markup.get("font_color")
    }
}

use renzora::ui::shape::{
    GradientKind, GradientStop, Shape2d, Shape2dKind, ShapeBlend, ShapeGlow, ShapeGradient, ShapeShadow, ShapeStroke,
    StrokeAlign, MAX_GRADIENT_STOPS, MAX_SHADOWS,
};

mod the_shape {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::ui::shape::{Shape2d, Shape2dKind};
    use renzora::ScriptCtx;

    fn spawn_banner(ctx: &mut ScriptCtx, position: Vec3) {
        let mut banner = Shape2d { kind: Shape2dKind::Skew, size: Vec2::new(220.0, 64.0), skew: 14.0, ..default() };
        banner.color = [0.49, 0.23, 0.93, 1.0];
        ctx.world().spawn((Name::new("banner"), Transform::from_translation(position), banner));
    }
}

mod paint {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::ui::shape::{GradientKind, GradientStop, Shape2d, ShapeShadow};

    /// A slot pressed into a panel: its shadow falls inside it.
    fn recessed_slot() -> Shape2d {
        let mut slot = Shape2d::rect(Vec2::new(64.0, 64.0));
        slot.shadow = ShapeShadow { enabled: true, offset: Vec2::new(0.0, -3.0), blur: 10.0, inset: true, ..default() };
        slot
    }

    /// A light shaft added over the scene, and the mode read from CSS's name.
    fn light_shaft() -> Shape2d {
        let mut shaft = Shape2d::rect(Vec2::new(80.0, 400.0));
        shaft.color = [1.0, 0.9, 0.6, 0.4];
        shaft.blend = renzora::ui::shape::ShapeBlend::parse("plus-lighter").unwrap_or_default();
        assert!(shaft.blend.by_hardware());
        shaft
    }

    /// A drop zone: a dashed frame, then the same as dots.
    fn drop_zone(dotted: bool) -> Shape2d {
        let mut zone = Shape2d::rect(Vec2::new(200.0, 120.0));
        zone.stroke.enabled = true;
        zone.stroke.width = 3.0;
        (zone.stroke.dash, zone.stroke.gap) = if dotted { (0.0, 6.0) } else { (10.0, 6.0) };
        zone.stroke.round_dashes = dotted;
        assert!(zone.stroke.is_dashed());
        zone
    }

    /// A tab: rounded along its top, square where it meets the panel.
    fn tab() -> Shape2d {
        Shape2d { corners: Some(Vec4::new(10.0, 10.0, 0.0, 0.0)), ..Shape2d::rect(Vec2::new(120.0, 36.0)) }
    }

    fn glowing_button() -> Shape2d {
        let mut shape = Shape2d::rect(Vec2::new(270.0, 70.0));
        shape.corner_radius = 12.0;
        shape.gradient.kind = GradientKind::Linear;
        shape.gradient.angle = 0.0;
        shape.gradient.stops = vec![
            GradientStop::new([0.49, 0.23, 0.93, 1.0], 0.0),
            GradientStop::new([0.75, 0.15, 0.83, 1.0], 0.55),
            GradientStop::new([0.86, 0.15, 0.47, 1.0], 1.0),
        ];
        shape.glow.enabled = true;
        shape.glow.size = 22.0;
        shape.glow.color = [0.66, 0.33, 0.97, 0.55];
        shape
    }
}

mod geometry {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::ui::shape::outline::contains;
    use renzora::ui::shape::Shape2d;

    fn hit(shape: &Shape2d, at: Vec2) -> bool {
        let _ = (shape.bounds(), shape.reach(), shape.to_polygon());
        contains(&shape.outline(), at)
    }
}

mod drawing {
    use super::{bevy, renzora};
    use bevy::prelude::*;
    use renzora::ui::shape::{
        BackdropCapture, Shape2d, ShapeBackdrop, ShapeBuildSet, ShapeClip, ShapeClipOutline, ShapeClipRadius, ShapeFilter, ShapeFrame, ShapeIn3d, ShapeLateBuildSet, ShapeOutlineOnly,
        ShapePointsEditing, ShapeRenderer, ShapeSlice, ShapeTexture, ShapeTexturePremultiplied, ShapeTextureRegion,
    };

    /// What a camera drew over a clear picture, on a card.
    fn camera_picture(commands: &mut Commands, drawn: Handle<Image>) {
        commands.spawn((Shape2d::rect(Vec2::new(64.0, 64.0)), ShapeTexture(drawn), ShapeTexturePremultiplied));
    }

    /// A card lying on a sign in the 3D scene, measured from the sign's centre
    /// 40 units to its left, drawn over what the sign holds under it, and
    /// shaded by the scene's lights.
    fn on_a_sign(commands: &mut Commands) {
        let card = Shape2d::rect(Vec2::new(80.0, 40.0));
        commands.spawn((card, ShapeIn3d { sort_point: Vec3::new(-40.0, 0.0, 0.0), sort_bias: 0.01, lit: true }));
    }

    fn sorted_from_the_origin(mut mesh: Mesh) -> Mesh {
        renzora::ui::shape::centre_mesh_on(&mut mesh, Vec3::ZERO);
        mesh
    }

    fn portrait(commands: &mut Commands, picture: Handle<Image>, window: Rect) {
        let mut frame = Shape2d::rect(Vec2::new(128.0, 128.0));
        frame.corner_radius = 16.0;
        frame.texture_size = Vec2::new(128.0, 128.0);
        frame.texture_offset = Vec2::new(64.0, -64.0);
        // The right half of the picture, mirrored.
        let half = ShapeTextureRegion { uv_start: Vec2::new(1.0, 0.0), uv_end: Vec2::new(0.5, 1.0), slice: None };
        commands.spawn((frame, ShapeTexture(picture), ShapeClip(window), ShapeClipRadius(12.0), half));
        // The same picture cut to a diamond.
        let diamond = vec![Vec2::new(0.0, 64.0), Vec2::new(64.0, 0.0), Vec2::new(0.0, -64.0), Vec2::new(-64.0, 0.0)];
        commands.spawn((Shape2d::rect(Vec2::splat(128.0)), ShapeClip(window), ShapeClipOutline(diamond)));
        // Greyed and dimmed, as a locked card is.
        let locked = ShapeFilter { saturation: 0.0, brightness: 0.6 }.then(ShapeFilter::default());
        assert!(!locked.is_identity());
        let _grey: Vec3 = locked.apply(Vec3::new(1.0, 0.5, 0.0));
        commands.spawn((Shape2d::rect(Vec2::splat(128.0)), locked));
    }

    /// A frosted panel over what `game` draws, drawn by `overlay`.
    fn frosted(commands: &mut Commands, game: Entity, overlay: Entity, blurred: Handle<Image>) {
        commands.entity(overlay).insert(BackdropCapture { source: game, image: blurred.clone() });
        let mut panel = Shape2d::rect(Vec2::new(400.0, 240.0));
        panel.color = [1.0, 1.0, 1.0, 0.08];
        let filter = ShapeFilter { saturation: 1.4, brightness: 0.9 };
        commands.spawn((panel, ShapeBackdrop { image: blurred, blur: 16.0, filter }));
    }

    fn panel(commands: &mut Commands, sheet: Handle<Image>) {
        let mut box_ = Shape2d::rect(Vec2::new(300.0, 120.0));
        box_.texture_size = box_.size;
        box_.texture_offset = Vec2::new(150.0, -60.0);
        let slice = ShapeSlice {
            border: Vec4::splat(16.0),
            border_uv: Vec4::splat(0.25),
            sides_repeat: Vec2::ZERO,
            center_repeat: Vec2::new(32.0, 32.0),
        };
        commands.spawn((box_, ShapeTexture(sheet), ShapeTextureRegion { slice: Some(slice), ..default() }));
    }

    fn installed(renderer: Option<Res<ShapeRenderer>>) -> bool {
        renderer.is_some()
    }

    fn ordering(app: &mut App) {
        app.add_systems(PostUpdate, (|| {}).before(ShapeBuildSet));
        app.add_systems(PostUpdate, (|| {}).after(TransformSystems::Propagate).before(ShapeLateBuildSet));
    }

    /// A shape its owner draws, placed for the point editor by hand.
    fn outline(commands: &mut Commands, entity: Entity, at: Vec2) {
        commands.entity(entity).insert((
            ShapeOutlineOnly,
            ShapeFrame { to_world: GlobalTransform::from_translation(at.extend(0.0)), drawn_on: None },
        ));
    }

    /// Whether the point editor is open on an outline.
    fn editing_points(q: Query<(), With<ShapePointsEditing>>, entity: Entity) -> bool {
        q.contains(entity)
    }
}

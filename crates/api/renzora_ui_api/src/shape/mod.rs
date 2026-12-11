//! Filled 2D shapes, as data: what a shape is, its outline, and how it is
//! painted. Plugins and scripts see it as `renzora::ui::shape`.
//!
//! A sprite is an image in a rectangle. A level that is not built from tiles
//! also wants ground with a sloped, uneven top, a cave mouth, a platform cut at
//! an angle, a round lamp glow: art whose outline is the point. [`Shape2d`] is
//! that outline, filled with a colour, a gradient or a texture that repeats
//! across it in world units, with an optional stroke, glow and drop shadows.
//!
//! It is also what a game UI element is painted with: a panel is a rounded
//! rectangle, the Play button a skewed one, an avatar frame a hexagon. Keeping
//! one shape for both is what lets a button's outline be edited point by
//! point, and its glow keyframed on the Timeline, exactly as a 2D shape's are.
//!
//! **Part of the UI contract, not a contract of its own.** A shape is the one
//! thing a level piece and a UI element are both drawn as, so it lives with the
//! rest of the UI vocabulary instead of beside it. The renderer (mesh, material,
//! shader) is not here; this module holds only what a scene saves and what the
//! editor, the UI and scripts need to read or build. The type paths are pinned
//! to `renzora_shape_2d`, where the types were first saved, so every scene
//! written before they moved loads unchanged.

pub mod curve;
pub mod outline;
pub mod style;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

pub use curve::{PointCurve, PointMode};
pub use style::{
    GradientKind, GradientStop, ShapeBlend, ShapeGlow, ShapeGradient, ShapeShadow, ShapeStroke, StrokeAlign,
    MAX_GRADIENT_STOPS, MAX_SHADOWS,
};

/// Which outline a [`Shape2d`] has.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d"]
pub enum Shape2dKind {
    /// `size` wide and high.
    #[default]
    Rectangle,
    /// Fits `size`; a circle when width and height match.
    Ellipse,
    /// `sides` corners on the ellipse that fits `size`, the first at the top.
    RegularPolygon,
    /// The authored [`Shape2d::points`].
    Polygon,
    /// `sides` points on the ellipse that fits `size`, its notches
    /// `star_depth` of the way in.
    Star,
    /// A parallelogram filling `size`, its sides leaning `skew` degrees: a
    /// slanted tab or banner.
    Skew,
    /// A rectangle with its corners cut off by `chamfer`.
    Chamfer,
    /// A slice of the ellipse that fits `size`, from `arc_start` degrees (0 at
    /// the top, turning clockwise) through `arc_sweep` degrees, hollowed out
    /// to `arc_inner` of the way to the middle: a pie slice with no hole, a
    /// band of a ring with one. A cooldown, a dial's arc, a pie chart.
    ///
    /// One outline cannot hold a hole, so a band stops just short of a whole
    /// turn. A whole ring is an [`Shape2dKind::Ellipse`] with only a stroke.
    Arc,
}

impl Shape2dKind {
    /// Every kind, in the order a picker lists them.
    pub const ALL: [Shape2dKind; 8] = [
        Shape2dKind::Rectangle,
        Shape2dKind::Ellipse,
        Shape2dKind::RegularPolygon,
        Shape2dKind::Star,
        Shape2dKind::Skew,
        Shape2dKind::Chamfer,
        Shape2dKind::Arc,
        Shape2dKind::Polygon,
    ];

    /// Whether the outline comes from `size` (and the kind's own settings)
    /// rather than from authored points.
    pub fn is_sized(self) -> bool {
        self != Shape2dKind::Polygon
    }
}

/// A filled 2D shape. See the crate docs.
#[derive(Component, Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default, Serialize, Deserialize)]
#[type_path = "renzora_shape_2d"]
#[serde(default)]
// `Node2d` makes it a 2D node: the editor switches to the 2D view when one is
// selected, gives it the 2D icon, and frames it from its `PickBounds2d`.
#[require(Transform, Visibility, renzora_scene_api::Node2d)]
pub struct Shape2d {
    pub kind: Shape2dKind,
    /// Width and height, in world units, of every kind but a free polygon,
    /// which ignores it.
    pub size: Vec2,
    /// Corners of a [`Shape2dKind::RegularPolygon`], or points of a
    /// [`Shape2dKind::Star`], 3 to 64.
    pub sides: u32,
    /// A free polygon's outline in the entity's local frame, in either
    /// winding. Fewer than three points draws nothing.
    pub points: Vec<Vec2>,
    /// How the outline bends at each of `points`, by index: a sharp corner, an
    /// automatic curve, or a curve shaped by two handles (see [`PointCurve`]).
    /// Shorter than `points` is fine, the rest are sharp, so a shape saved
    /// before curves existed loads unchanged.
    ///
    /// Every field added after the first release carries `reflect(default)`
    /// as well as the struct's `serde(default)`: scenes are rebuilt through
    /// `FromReflect`, which otherwise refuses a saved shape that lacks the
    /// field and drops the whole component.
    #[reflect(default)]
    pub curves: Vec<PointCurve>,
    /// Rounds the corners of every kind but an ellipse, in world units. Each
    /// corner rounds as far as its two edges allow.
    #[reflect(default)]
    pub corner_radius: f32,
    /// A rectangle's corners rounded each its own way, in world units: top
    /// left, top right, bottom right, bottom left (`x, y, z, w`), as CSS
    /// lists them. Set, it takes the place of `corner_radius` on a rectangle,
    /// for a card rounded only along its top or a tab. Other kinds ignore it.
    #[reflect(default)]
    pub corners: Option<Vec4>,
    /// How far in a star's notches go, from 0 (a spike to the middle) to 1
    /// (no notch at all).
    #[reflect(default = "default_star_depth")]
    pub star_depth: f32,
    /// How far a [`Shape2dKind::Skew`]'s sides lean, in degrees. Positive
    /// leans the top to the right.
    #[reflect(default = "default_skew")]
    pub skew: f32,
    /// How much a [`Shape2dKind::Chamfer`] cuts off each corner, in world
    /// units: top-left, top-right, bottom-right, bottom-left.
    #[reflect(default = "default_chamfer")]
    pub chamfer: Vec4,
    /// Where a [`Shape2dKind::Arc`] starts, in degrees from the top, clockwise.
    #[reflect(default)]
    pub arc_start: f32,
    /// How far round a [`Shape2dKind::Arc`] goes, in degrees.
    #[reflect(default = "default_arc_sweep")]
    pub arc_sweep: f32,
    /// How far a [`Shape2dKind::Arc`] is hollowed out, as a share of the
    /// radius: 0 is a pie slice, 0.8 a thin band.
    #[reflect(default)]
    pub arc_inner: f32,
    /// Turns the outline of a regular polygon or a star inside its size, in
    /// degrees: 30 lays a hexagon flat on its side.
    #[reflect(default)]
    pub angle: f32,
    /// Fill colour, sRGB, alpha straight. Multiplies the texture when there is
    /// one, as a sprite's tint does.
    pub color: [f32; 4],
    /// Asset path of the image to fill with; empty for a flat colour.
    pub texture: String,
    /// How much of the world one copy of the texture covers, in world units.
    /// The texture repeats beyond it, so it tiles evenly across any outline.
    pub texture_size: Vec2,
    /// Slides the texture across the shape, in world units, to line a pattern
    /// up with an edge.
    pub texture_offset: Vec2,
    /// Fades the whole shape, its fill, stroke, glow and shadows together.
    #[reflect(default = "full_opacity")]
    pub opacity: f32,
    /// A gradient across the fill. See [`style`].
    #[reflect(default)]
    pub gradient: ShapeGradient,
    #[reflect(default)]
    pub stroke: ShapeStroke,
    #[reflect(default)]
    pub glow: ShapeGlow,
    #[reflect(default)]
    pub shadow: ShapeShadow,
    /// Shadows drawn with `shadow`, for a soft shadow under a sharp one; at
    /// most [`MAX_SHADOWS`] are drawn in all.
    #[reflect(default)]
    pub more_shadows: Vec<ShapeShadow>,
    /// How it mixes with what is under it. See [`ShapeBlend`].
    #[reflect(default)]
    pub blend: ShapeBlend,
}

/// What a shape saved before `opacity` existed gets: fully there. The field's
/// own default, zero, would make every such shape vanish.
fn full_opacity() -> f32 {
    1.0
}

fn default_star_depth() -> f32 {
    0.5
}

fn default_skew() -> f32 {
    14.0
}

fn default_chamfer() -> Vec4 {
    Vec4::splat(12.0)
}

fn default_arc_sweep() -> f32 {
    270.0
}

impl Default for Shape2d {
    fn default() -> Self {
        Self {
            kind: Shape2dKind::Rectangle,
            size: Vec2::new(100.0, 100.0),
            sides: 6,
            points: Vec::new(),
            curves: Vec::new(),
            corner_radius: 0.0,
            corners: None,
            star_depth: default_star_depth(),
            skew: default_skew(),
            chamfer: default_chamfer(),
            arc_start: 0.0,
            arc_sweep: default_arc_sweep(),
            arc_inner: 0.0,
            angle: 0.0,
            color: [1.0, 1.0, 1.0, 1.0],
            texture: String::new(),
            texture_size: Vec2::new(64.0, 64.0),
            texture_offset: Vec2::ZERO,
            opacity: 1.0,
            gradient: ShapeGradient::default(),
            stroke: ShapeStroke::default(),
            glow: ShapeGlow::default(),
            shadow: ShapeShadow::default(),
            more_shadows: Vec::new(),
            blend: ShapeBlend::Normal,
        }
    }
}

impl Shape2d {
    /// A free polygon with these points.
    pub fn polygon(points: Vec<Vec2>) -> Self {
        Self { kind: Shape2dKind::Polygon, points, ..default() }
    }

    /// A rectangle of `size`.
    pub fn rect(size: Vec2) -> Self {
        Self { kind: Shape2dKind::Rectangle, size, ..default() }
    }

    /// The same shape as a free polygon, its outline now points that can be
    /// moved one by one. What the editor's "Edit Points" does to any sized
    /// kind.
    pub fn to_polygon(&self) -> Self {
        // The rounded corners are in the outline now, as points.
        Self { kind: Shape2dKind::Polygon, points: self.outline(), curves: Vec::new(), corner_radius: 0.0, corners: None, ..self.clone() }
    }

    /// Every shadow that is switched on, the main one first, at most
    /// [`MAX_SHADOWS`].
    pub fn shadows(&self) -> impl Iterator<Item = &ShapeShadow> {
        std::iter::once(&self.shadow).chain(self.more_shadows.iter()).filter(|s| s.enabled).take(MAX_SHADOWS)
    }

    /// How far past its outline the shape draws anything: its glow, its
    /// outside stroke and its shadows. What a renderer pads its quad by.
    pub fn reach(&self) -> Vec2 {
        let mut reach = Vec2::ZERO;
        if self.glow.enabled {
            reach = reach.max(Vec2::splat(self.glow.size.max(0.0)));
        }
        if self.stroke.enabled {
            let w = self.stroke.width.max(0.0);
            let out = match self.stroke.align {
                StrokeAlign::Inside => 0.0,
                StrokeAlign::Center => w * 0.5,
                StrokeAlign::Outside => w,
            };
            reach = reach.max(Vec2::splat(out));
        }
        // An inset shadow stays inside the outline.
        for s in self.shadows().filter(|s| !s.inset) {
            reach = reach.max(s.offset.abs() + Vec2::splat(s.blur.max(0.0)));
        }
        reach
    }
}

/// Fills the shape with an image already in memory, in place of the
/// [`Shape2d::texture`] path: a camera's render target, a decoded video frame,
/// a picture game UI was handed as a handle. The tiling still comes from
/// [`Shape2d::texture_size`] and [`Shape2d::texture_offset`].
///
/// Not reflected and never saved: a handle names nothing a scene file could
/// load again, so whatever made it puts it back at run time.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct ShapeTexture(pub Handle<Image>);

/// The [`ShapeTexture`]'s colours are premultiplied by its alpha, as a camera
/// drawing see-through things over a clear picture leaves them. The shape
/// divides it back out, or every soft edge in the picture would come out dark.
/// Insert it with the texture: it is read whenever the texture changes.
///
/// Not reflected and never saved, like the texture.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct ShapeTexturePremultiplied;

/// Draws only the part of the shape inside this rectangle, in world units on
/// the shape's own plane. Game UI clips a box's contents to it this way
/// (`overflow: clip`). Not reflected and never saved, like [`ShapeTexture`].
///
/// On a shape drawn in 3D ([`ShapeIn3d`]) the rectangle is in the shape's own
/// frame instead, the units its `size` is in: a 3D world position says
/// nothing about where on its sign a pixel is.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ShapeClip(pub Rect);

/// Rounds the corners of a [`ShapeClip`] by this radius, in the same units as
/// the rectangle. Game UI sets it when the box doing the clipping has rounded
/// corners, so a picture inside a rounded card is cut to the card's corners
/// rather than poking out of them square. A separate component, not a field
/// of `ShapeClip`, so every `ShapeClip(rect)` already written still builds.
/// Not reflected and never saved, like [`ShapeClip`].
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ShapeClipRadius(pub f32);

/// Cuts the shape to the inside of this outline as well as to its
/// [`ShapeClip`] rectangle: a mask. The points are in the same units and
/// frame as the rectangle, in order round the outline. Game UI sets it when
/// the box doing the clipping has a shape of its own (a hexagon, a star, any
/// polygon), so a picture or a group of elements inside a hexagonal frame
/// shows only inside the hexagon. Up to 256 points are used; a longer outline
/// is thinned evenly. Without a `ShapeClip` it does nothing. Not reflected and
/// never saved, like [`ShapeClip`].
#[derive(Component, Clone, Debug, PartialEq)]
pub struct ShapeClipOutline(pub Vec<Vec2>);

/// A colour filter over everything the shape draws (fill, picture, frame,
/// glow and shadows): how game UI greys out a locked card or dims a cooldown.
/// `saturation` 0 is greyscale and 1 leaves the colours alone (above 1
/// strengthens them); `brightness` multiplies the colours, 1 leaving them
/// alone. Not reflected and never saved, like [`ShapeClip`]: game UI puts it
/// on the shapes of a box with a `filter`, and of everything inside it.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ShapeFilter {
    pub saturation: f32,
    pub brightness: f32,
}

impl Default for ShapeFilter {
    fn default() -> Self {
        Self { saturation: 1.0, brightness: 1.0 }
    }
}

impl ShapeFilter {
    /// This filter after `inner`, as a box's filter applies on top of its
    /// parent's: both are scales, so they multiply.
    pub fn then(self, inner: Self) -> Self {
        Self { saturation: self.saturation * inner.saturation, brightness: self.brightness * inner.brightness }
    }

    /// `colour` (linear RGB) through the filter. The shader does the same;
    /// this is for what is drawn without it, such as text.
    pub fn apply(self, rgb: Vec3) -> Vec3 {
        let luma = rgb.dot(Vec3::new(0.2126, 0.7152, 0.0722));
        (Vec3::splat(luma).lerp(rgb, self.saturation) * self.brightness).max(Vec3::ZERO)
    }

    pub fn is_identity(self) -> bool {
        self == Self::default()
    }
}

/// Frosted glass: the shape's fill is laid over a blurred copy of what is
/// behind it, instead of over nothing.
///
/// `image` is a [`BackdropCapture`]'s, kept by the camera that draws the
/// shape; `blur` is the blur's radius in that camera's pixels (a CSS
/// `blur()`'s standard deviation), and `filter` colours the blurred picture
/// before the fill goes over it. A fill with some alpha (`#FFFFFF1A`) tints
/// the glass; a clear one leaves it plain. Drawn by 2D shapes only; a shape in
/// 3D ignores it. Not reflected and never saved: game UI puts it on the shapes
/// of a box with a `backdrop_filter`.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct ShapeBackdrop {
    pub image: Handle<Image>,
    pub blur: f32,
    pub filter: ShapeFilter,
}

/// On a 2D camera: before it draws, keep a blurred copy of what `source` drew
/// this frame in `image`, for its [`ShapeBackdrop`] shapes to show.
///
/// The shape renderer makes `image` (as a chain of ever blurrier halvings, a
/// shape picking the one its blur asks for) and keeps it the camera's size.
/// `source` has to draw first, which a camera ordered after it on the same
/// target does: game UI's draw cameras are. Not reflected and never saved.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct BackdropCapture {
    pub source: Entity,
    pub image: Handle<Image>,
}

/// On a shape drawn in the 3D scene rather than the 2D one, with the same
/// material and shader. Game UI on a world canvas in mesh mode is drawn this
/// way: every box is a shape lying on the sign's plane, so a sign has the
/// same rounded corners, gradients, glows and pictures as a screen menu.
///
/// A 3D camera sorts blended meshes by the distance to each mesh's centre,
/// and the shapes on one sign all lie in one plane with their centres spread
/// over it: seen at an angle, a button nearer the far edge than its panel's
/// centre would sort behind its panel and vanish. So each shape names
/// `sort_point`, in its own frame, where the renderer measures it from (game
/// UI gives every shape on a sign the sign's centre), and `sort_bias`, added
/// to that distance, puts them in stacking order: larger draws later, on top.
/// `lit` shades it by the scene's lights, as a matte card; otherwise it shows
/// its own colours whatever the lighting, as on a screen.
///
/// Drawn only in a build with 3D rendering. Not reflected and never saved.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct ShapeIn3d {
    pub sort_point: Vec3,
    pub sort_bias: f32,
    pub lit: bool,
}

/// Make `point` the centre of `mesh`'s bounds without changing what it draws:
/// two more vertices, used by no triangle, at the bounds' corners reflected
/// through it.
///
/// A 3D camera sorts a blended mesh by its bounds' centre, and Bevy works
/// that out from every position in the mesh, used or not, so this is how a
/// mesh is sorted from a point of its owner's choosing (see [`ShapeIn3d`]).
/// The bounds grow to cover the reflection; an entity holding the mesh is
/// best marked `NoFrustumCulling` if the mesh is rewritten in place, as its
/// culling bounds are not.
pub fn centre_mesh_on(mesh: &mut Mesh, point: Vec3) {
    use bevy::mesh::VertexAttributeValues as V;
    let Some(V::Float32x3(positions)) = mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION) else {
        return;
    };
    let Some(first) = positions.first().copied() else {
        return;
    };
    let (lo, hi) = positions.iter().fold((Vec3::from(first), Vec3::from(first)), |(lo, hi), p| {
        (lo.min(Vec3::from(*p)), hi.max(Vec3::from(*p)))
    });
    positions.push((2.0 * point - lo).to_array());
    positions.push((2.0 * point - hi).to_array());
    // Every other attribute needs as many entries; what they hold is never
    // read, since no triangle uses these vertices.
    let others: Vec<_> = mesh.attributes().map(|(a, _)| a.id).filter(|id| *id != Mesh::ATTRIBUTE_POSITION.id).collect();
    for id in others {
        match mesh.attribute_mut(id) {
            Some(V::Float32x3(v)) => v.extend([[0.0; 3]; 2]),
            Some(V::Float32x2(v)) => v.extend([[0.0; 2]; 2]),
            Some(V::Float32x4(v)) => v.extend([[0.0; 4]; 2]),
            _ => {}
        }
    }
}

/// Which part of the texture each repeat of it shows, and whether that part is
/// nine-sliced. Without it a repeat is the whole texture.
///
/// Game UI draws a sprite-sheet frame, a cropped or flipped image and a
/// nine-sliced panel this way. Not reflected and never saved, like
/// [`ShapeTexture`]: it is worked out from the UI's image each frame.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct ShapeTextureRegion {
    /// The region's corner at the start of a repeat (its top-left), in texture
    /// coordinates from 0 to 1. A corner past `uv_end` on an axis flips the
    /// image along it.
    pub uv_start: Vec2,
    pub uv_end: Vec2,
    pub slice: Option<ShapeSlice>,
}

impl Default for ShapeTextureRegion {
    fn default() -> Self {
        Self { uv_start: Vec2::ZERO, uv_end: Vec2::ONE, slice: None }
    }
}

/// A nine-sliced region: its corners keep their size, its edges and middle
/// stretch or repeat to fill one repeat of the texture (which for a sliced
/// image is the whole shape).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapeSlice {
    /// How wide each border draws, in world units: left, top, right, bottom.
    pub border: Vec4,
    /// The same borders as a share of the region: left, top, right, bottom.
    pub border_uv: Vec4,
    /// How long one copy of the top and bottom edges (`x`) and of the left and
    /// right edges (`y`) is, in world units; 0 stretches it instead.
    pub sides_repeat: Vec2,
    /// The same for the middle, across (`x`) and down (`y`).
    pub center_repeat: Vec2,
}

/// Where shapes are turned into their mesh and material, in `PostUpdate`
/// before transforms propagate. Anything that writes a [`Shape2d`] late in the
/// frame (game UI sizing a shape from its layout) orders itself before this
/// set, or the shape draws a frame behind. Here rather than in the renderer so
/// such a system can name it without linking the renderer.
#[derive(bevy::ecs::schedule::SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShapeBuildSet;

/// A second pass of shape building, late in `PostUpdate` and before this
/// frame's asset events are published. It catches shapes written after
/// [`ShapeBuildSet`] could run: game UI sizes its shapes from bevy_ui's layout,
/// which comes after transforms propagate, so ordering before
/// [`ShapeBuildSet`] is a schedule cycle. A writer that late orders itself
/// before this set instead. A shape already built this frame is not built
/// again here.
#[derive(bevy::ecs::schedule::SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShapeLateBuildSet;

/// On an entity whose [`Shape2d`] is only an outline, drawn by whatever owns
/// the entity rather than by the shape renderer. A game UI element is one: its
/// shape says what outline the box is painted in, and the box's own fill,
/// border, glow and hover colours are the paint.
///
/// The renderer builds no mesh for such a shape and the Shape 2D card hides
/// its paint and its size (the owner decides how large it is), leaving the
/// outline and its points. Not reflected and never saved: the owner puts it
/// back when the entity is loaded.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct ShapeOutlineOnly;

/// Where a shape whose entity has no `Transform` sits in the 2D world, for
/// the point editor, which uses it in place of the entity's `GlobalTransform`.
/// Kept up to date by the owner (game UI writes it for an element's shape
/// each frame); not reflected and never saved.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct ShapeFrame {
    /// From the shape's own units to the 2D view's world units.
    pub to_world: GlobalTransform,
    /// The camera that draws the owner, when it is not the 2D view's own: its
    /// render layers, and how many of its world units one of the 2D view's
    /// is. The editor draws the shape's handles with that camera too, since
    /// the 2D view's would draw them underneath what they edit.
    pub drawn_on: Option<(bevy::camera::visibility::RenderLayers, f32)>,
}

/// On an outline-only shape while its points are being edited in the 2D view.
///
/// Such a shape's points show only in this mode, entered from the Shape 2D
/// card's Edit Points: a UI element is mostly moved and resized as a box, and
/// points over its box handles would be in the way. The owner hides its own
/// selection chrome while it is here, and is told the editing is over by the
/// marker's removal (selecting something else, Done on the card, `Esc` or
/// `Enter`), which is when game UI fits the element's box to its outline.
/// Editor state only: never reflected or saved.
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct ShapePointsEditing;

/// Present when a renderer for [`Shape2d`] is installed. Without it a shape is
/// data a scene can carry but nothing draws, which is the state of a dedicated
/// server or an export that left 2D rendering out, and a system that would
/// rather draw some other way (game UI falling back to its own rendering)
/// checks for it.
#[derive(Resource, Default)]
pub struct ShapeRenderer;

/// Registers the shape's reflected types, so a scene can save and load them
/// without the renderer (a dedicated server).
pub fn register_types(app: &mut App) {
    app.register_type::<Shape2d>()
        .register_type::<Shape2dKind>()
        .register_type::<PointCurve>()
        .register_type::<PointMode>()
        .register_type::<ShapeGradient>()
        .register_type::<GradientStop>()
        .register_type::<GradientKind>()
        .register_type::<ShapeStroke>()
        .register_type::<StrokeAlign>()
        .register_type::<ShapeGlow>()
        .register_type::<ShapeShadow>();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mesh_centred_on_a_point_keeps_its_triangles_and_every_attribute_in_step() {
        let mut mesh = Mesh::from(Rectangle::new(2.0, 2.0));
        let triangles = mesh.indices().map(|i| i.len());
        let point = Vec3::new(10.0, -4.0, 1.0);
        centre_mesh_on(&mut mesh, point);
        assert_eq!(mesh.indices().map(|i| i.len()), triangles, "nothing more is drawn");
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("no positions");
        };
        let (lo, hi) = p.iter().fold((Vec3::MAX, Vec3::MIN), |(lo, hi), v| (lo.min(Vec3::from(*v)), hi.max(Vec3::from(*v))));
        assert!(((lo + hi) * 0.5 - point).length() < 1e-5);
        // Every attribute still has one entry per vertex.
        let n = mesh.count_vertices();
        assert!(mesh.attributes().all(|(_, v)| v.len() == n));
    }

    /// A shape saved by the first release, before curves and the effects,
    /// still loads, and looks as it did: fully opaque, no effects.
    #[test]
    fn a_shape_saved_before_curves_and_effects_reconstructs_by_reflection() {
        use bevy::reflect::structs::DynamicStruct;
        use bevy::reflect::FromReflect;

        let mut old = DynamicStruct::default();
        old.insert("kind", Shape2dKind::Rectangle);
        old.insert("size", Vec2::new(40.0, 20.0));
        old.insert("sides", 6u32);
        old.insert("points", Vec::<Vec2>::new());
        old.insert("color", [1.0f32, 0.5, 0.25, 1.0]);
        old.insert("texture", String::new());
        old.insert("texture_size", Vec2::splat(64.0));
        old.insert("texture_offset", Vec2::ZERO);

        let shape = Shape2d::from_reflect(&old).expect("missing new fields must default, not fail the load");
        assert_eq!(shape.size, Vec2::new(40.0, 20.0));
        assert_eq!(shape.opacity, 1.0);
        assert!(shape.curves.is_empty() && shape.corner_radius == 0.0);
        assert!(!shape.stroke.enabled && !shape.glow.enabled && !shape.shadow.enabled);
        assert_eq!(shape.gradient.kind, GradientKind::None);
        assert!(shape.gradient.stops.is_empty() && shape.more_shadows.is_empty());
        assert_eq!(shape.star_depth, 0.5);
    }

    /// The saved type path did not move with the crate.
    #[test]
    fn the_type_path_is_where_scenes_saved_it() {
        use bevy::reflect::TypePath;
        assert_eq!(Shape2d::type_path(), "renzora_shape_2d::Shape2d");
        assert_eq!(ShapeGradient::type_path(), "renzora_shape_2d::style::ShapeGradient");
        assert_eq!(PointCurve::type_path(), "renzora_shape_2d::curve::PointCurve");
    }

    #[test]
    fn the_reach_covers_the_furthest_effect() {
        let mut s = Shape2d::default();
        assert_eq!(s.reach(), Vec2::ZERO);
        s.glow.enabled = true;
        s.glow.size = 10.0;
        s.shadow.enabled = true;
        s.shadow.offset = Vec2::new(0.0, -20.0);
        s.shadow.blur = 4.0;
        assert_eq!(s.reach(), Vec2::new(10.0, 24.0));
    }
}

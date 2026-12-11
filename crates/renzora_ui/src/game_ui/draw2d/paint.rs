//! Each box's look, copied onto hidden 2D entities on its canvas's layer.
//!
//! A box gets one entity per thing it draws ([`Role`]): its paint (fill,
//! gradient, border, shadows, or markup's `shape` with its glow), its image,
//! the sides of a border whose sides differ, its outline, and its text. Each is
//! a root entity, not a child of the box: a box is a bevy_ui node with no
//! `Transform`, so a child would have no place to inherit. They are tied to
//! the box by [`UiDrawProxyOf`], so they go when it goes, and are placed from
//! its [`UiGlobalTransform`] every frame.
//!
//! An element with a `Shape2d` of its own (see `game_ui::element_shape`) is
//! painted the same way, in that outline instead of a rectangle; the box's
//! paint is unchanged, so hover colours and fades still reach it. Its outline
//! also gets a [`ShapeFrame`], which is how the 2D view's point editor finds
//! the points of an entity that has no `Transform`.
//!
//! On a world canvas in mesh mode ([`Sign`]) the same parts are placed on the
//! canvas in the 3D scene and marked [`ShapeIn3d`], all but the text.
//!
//! Every value is written only when it differs. A shape rebuilds its mesh and
//! material when its `Shape2d` changes, and the editor's viewport redraws when
//! anything with a transform changes, so a still UI must cost neither.

use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::ecs::query::QueryData;
use bevy::math::Affine2;
use bevy::prelude::*;
use bevy::input_focus::InputFocus;
use bevy::text::{EditableText, TextColor, TextCursorStyle, TextLayoutInfo, TextReadWriteMode};
use bevy::camera::RenderTarget;
use bevy::ui::widget::{NodeImageMode, ViewportNode};
use bevy::ui::{
    BackgroundGradient, BorderGradient, BoxShadow, CalculatedClip, ComputedNode, ComputedStackIndex, Gradient,
    Outline, UiGlobalTransform, Val,
};

use renzora_scene_api::HideInHierarchy;
use renzora_ui_api::shape::{
    GradientKind, GradientStop, PointCurve, Shape2d, Shape2dKind, ShapeClip, ShapeClipOutline, ShapeBackdrop, ShapeClipRadius, ShapeFilter, ShapeFrame, ShapeGlow, ShapeGradient, ShapeIn3d,
    ShapeShadow, ShapeSlice, ShapeStroke, ShapeTexture, ShapeTexturePremultiplied, ShapeTextureRegion, StrokeAlign,
    MAX_SHADOWS,
};

use super::text::UiTextProxy;
use super::{DrawnAs2d, DrawnIn3d, GameUiDrawSet};
use crate::markup::shape::{BoxShape, ShapeKind};

/// How far apart in depth two neighbouring boxes in the stacking order are.
/// Everything one box draws sits inside that gap, in [`Role::depth`] order.
pub(super) const STACK_STEP: f32 = 0.01;

/// Which part of a box a hidden 2D entity draws.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Paint,
    /// A shader widget's shapes (a gauge, a chart), bottom first (see
    /// `widget_materials`).
    Widget(u8),
    Image,
    /// What a `<viewport>`'s camera sees.
    CameraView,
    /// One side of a border whose sides differ: top, right, bottom, left.
    Side(u8),
    Outline,
    /// One row of an editable field's selection, top first.
    Selection(u8),
    Text,
    /// One row of the underline under text an IME is still composing.
    Underline(u8),
    /// An editable field's caret.
    Caret,
    /// On an element on a sign: the picture its particle effect is drawn
    /// into (see `particles`), where its emitter sits on a screen canvas.
    Particles,
}

impl Role {
    /// Where in its box's gap in the stacking order this part draws: the
    /// order bevy_ui draws a box's parts in.
    fn depth(self) -> f32 {
        STACK_STEP
            * match self {
                Role::Paint => 0.0,
                Role::Widget(i) => 0.1 + 0.01 * i as f32,
                Role::Image => 0.2,
                Role::CameraView => 0.25,
                Role::Side(_) => 0.3,
                Role::Outline => 0.4,
                Role::Selection(_) => 0.45,
                Role::Text => 0.5,
                Role::Underline(_) => 0.55,
                Role::Caret => 0.6,
                // The emitter's own depth on a screen canvas (`particles`).
                Role::Particles => 0.7,
            }
    }
}

/// On a hidden 2D entity: the box it draws part of.
#[derive(Component, Clone, Copy, Debug)]
#[relationship(relationship_target = UiDrawProxies)]
pub(crate) struct UiDrawProxyOf(pub Entity);

/// On a box drawn as 2D: the hidden entities drawing it. They are despawned
/// with the box.
#[derive(Component, Debug, Default)]
#[relationship_target(relationship = UiDrawProxyOf, linked_spawn)]
pub(crate) struct UiDrawProxies(Vec<Entity>);

/// Where `paint` places every box's parts, for what builds on those places
/// (a sign's text meshes, `sign_text`) to run after.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct PaintSet;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        PostUpdate,
        sync_paint
            .in_set(GameUiDrawSet)
            .in_set(PaintSet)
            .run_if(
                any_with_component::<DrawnAs2d>
                    .or_eager(any_with_component::<DrawnIn3d>)
                    .or_eager(any_with_component::<UiDrawProxies>),
            ),
    );
}

#[derive(QueryData)]
pub(crate) struct BoxLook {
    computed: &'static ComputedNode,
    /// Read for its `overflow`, to round what a rounded box clips.
    node: &'static Node,
    /// Its own `filter`, added to its ancestors' (see `Inherited`).
    filter: Option<&'static crate::markup::colour_filter::UiFilter>,
    /// Its `backdrop_filter`: frosted glass behind its paint.
    backdrop: Option<&'static crate::markup::colour_filter::UiBackdropFilter>,
    /// The `inset` entries of its `shadow`, cast inside its paint.
    inset: Option<&'static crate::markup::decor::UiInsetShadows>,
    /// Its `border_style`, dashed or dotted.
    border_style: Option<&'static crate::markup::decor::UiBorderStyle>,
    /// Its `mix_blend_mode`.
    blend: Option<&'static crate::markup::colour_filter::UiBlend>,
    transform: &'static UiGlobalTransform,
    stack: &'static ComputedStackIndex,
    visibility: &'static InheritedVisibility,
    clip: Option<&'static CalculatedClip>,
    background: Option<&'static BackgroundColor>,
    border: Option<&'static BorderColor>,
    shadow: Option<&'static BoxShadow>,
    gradient: Option<&'static BackgroundGradient>,
    border_gradient: Option<&'static BorderGradient>,
    image: Option<&'static ImageNode>,
    camera_view: Option<&'static ViewportNode>,
    outline: Option<&'static Outline>,
    text: Option<&'static TextLayoutInfo>,
    field: Option<&'static EditableText>,
    cursor_style: Option<&'static TextCursorStyle>,
    read_write: Option<&'static TextReadWriteMode>,
    text_colour: Option<&'static TextColor>,
    box_shape: Option<&'static BoxShape>,
    proxies: Option<&'static UiDrawProxies>,
    /// The element's own outline (see `game_ui::element_shape`).
    own_shape: Option<&'static Shape2d>,
    frame: Option<&'static ShapeFrame>,
    shader_widget: super::widget_materials::WidgetMaterials,
    /// On a sign's root while its elements play effects.
    sign_particles: Option<&'static super::particles::SignParticleView>,
}

/// One part a box wants drawn this frame.
struct Want {
    role: Role,
    /// `None` for text, which is drawn from the box's own glyphs.
    shape: Option<Shape2d>,
    texture: Option<Handle<Image>>,
    /// The part of `texture` it shows, when that is not the whole picture.
    region: Option<ShapeTextureRegion>,
    /// Where its centre is from the box's, in the box's own pixels, y down.
    offset: Vec2,
    /// Part of an editable field's text, so clipped to the field's content
    /// box: the text scrolls inside it, and bevy_ui cuts it off there.
    in_field: bool,
    /// Frosted glass behind its fill, from the box's `backdrop_filter`.
    backdrop: Option<ShapeBackdrop>,
}

impl Want {
    fn new(role: Role, shape: Option<Shape2d>) -> Self {
        Self { role, shape, texture: None, region: None, offset: Vec2::ZERO, in_field: false, backdrop: None }
    }
}

type ProxyState<'a> = (
    &'a Role,
    Option<&'a mut Shape2d>,
    &'a mut Transform,
    &'a mut GlobalTransform,
    &'a mut Visibility,
    &'a mut RenderLayers,
    Option<&'a ShapeTexture>,
    Option<&'a ShapeClip>,
    Option<&'a ShapeTextureRegion>,
    Option<&'a ShapeIn3d>,
    Option<&'a ShapeClipRadius>,
    Option<&'a ShapeClipOutline>,
    Option<&'a ShapeFilter>,
    Option<&'a ShapeBackdrop>,
);

/// A clip that is more than a rectangle: the rectangle a box cuts its
/// contents to, in the 2D world, with its rounded corners or, for a box with
/// a shape of its own, that shape's outline.
///
/// bevy_ui clips to rectangles only, so a picture filling a rounded card was
/// cut square and its corners showed past the card's, and nothing could be
/// shown inside a hexagonal frame. Each box remembers the nearest such
/// ancestor that clips both ways, and a part whose clip is that ancestor's
/// rectangle (and not something tighter inside it) is cut the same way.
#[derive(Clone)]
struct ClipMask {
    rect: Rect,
    radius: f32,
    /// The clipping box's shape, in the 2D world; shared by every part under
    /// it, so a large group is not handed a copy per part.
    outline: Option<std::sync::Arc<Vec<Vec2>>>,
}

/// What a box hands down to everything inside it: the nearest clip that is
/// more than a rectangle, and the `filter` of it and its ancestors together.
#[derive(Clone, Default)]
struct Inherited {
    mask: Option<ClipMask>,
    filter: ShapeFilter,
}

/// How a part under a [`ClipMask`] is cut.
#[derive(Clone, Debug, Default, PartialEq)]
struct ClipCut {
    radius: f32,
    outline: Option<std::sync::Arc<Vec<Vec2>>>,
}

impl ClipMask {
    /// What `look` cuts its children to, when it is more than a rectangle.
    /// `paint` is the shape the box draws itself with and `placed` where
    /// that shape sits.
    fn of(look: &BoxLookItem, world: Affine2, paint: Option<(&Shape2d, &Transform)>) -> Option<Self> {
        let overflow = look.node.overflow;
        if overflow.x.is_visible() || overflow.y.is_visible() {
            return None;
        }
        let rect = world_rect(world, look.computed.padding_box());
        // Uneven corners have no one radius to cut with, so they clip by the
        // paint's outline, as a shaped box does.
        if let Some((shape, placed)) = paint.filter(|(s, _)| s.kind != Shape2dKind::Rectangle || s.corners.is_some()) {
            let outline = shape.outline().iter().map(|p| placed.transform_point(p.extend(0.0)).truncate()).collect();
            return Some(Self { rect, radius: 0.0, outline: Some(std::sync::Arc::new(outline)) });
        }
        // The children are clipped to the padding box, inside the border,
        // whose corners are the outer ones less the border's width.
        let border = look.computed.border;
        let inset = border.min_inset.max_element().max(border.max_inset.max_element());
        let radius = corner_radius(look.computed) - inset;
        (radius > 0.0).then_some(Self { rect, radius, outline: None })
    }

    /// How to cut a part clipped to `clip`: this way, when `clip` is this
    /// rectangle. A tighter clip inside it (a scrolled list in the card) is
    /// square, as bevy_ui made it.
    fn cut_for(&self, clip: Rect) -> ClipCut {
        let near = |a: Vec2, b: Vec2| (a - b).abs().max_element() <= 1.0;
        if near(clip.min, self.rect.min) && near(clip.max, self.rect.max) {
            ClipCut { radius: self.radius, outline: self.outline.clone() }
        } else {
            ClipCut::default()
        }
    }
}

/// How much a sign's shapes' sort distance moves per unit of depth, in world
/// units (see [`Sign`]). The smallest step between two parts, a twentieth of
/// [`STACK_STEP`], is then a tenth of a millimetre, well clear of the
/// rounding in two transforms of the same point, and a sign a hundred layers
/// deep spans 20 centimetres of sort distance.
const SIGN_SORT_PER_DEPTH: f32 = 0.2;

/// How far apart two neighbouring layers on a sign are along its normal: a
/// quarter of one of the sign's pixels per layer (see [`sign_layers`]). A
/// sign's shapes write depth (see `ShapeMaterial3d`), so each part must stand
/// far enough in front of the one under it that the depth buffer still tells
/// them apart some tens of metres away; the closest two, a twentieth of a
/// layer apart, are 16 micrometres apart on a default sign.
const SIGN_LIFT_PER_DEPTH: f32 = 0.25 / STACK_STEP;

/// Side of a cell of the grid [`sign_layers`] finds overlapping boxes
/// through, in the layout's pixels. A box is tested only against boxes
/// sharing a cell with it, so the pass stays close to one look per box.
const LAYER_CELL: f32 = 64.0;

/// What [`sign_layers`] keeps between frames, so it allocates nothing once
/// warm.
#[derive(Default)]
pub(crate) struct LayerScratch {
    /// Every drawn box under the sign: its stacking index, itself, and the
    /// rectangle it draws in.
    order: Vec<(u32, Entity, Rect)>,
    /// The boxes given a layer so far: where each draws, and its layer.
    placed: Vec<(Rect, u32)>,
    /// For each grid cell, the boxes in `placed` that reach into it.
    cells: Vec<Vec<u32>>,
    /// The answer: each box's layer.
    layers: EntityHashMap<u32>,
}

/// A world canvas in mesh mode, which its boxes are drawn on in 3D.
pub(crate) struct Sign {
    /// From the layout's pixels as [`world_transform`] gives them (y up, the
    /// top-left corner at the origin) to the 3D world.
    to_world: Mat4,
    /// The sign's centre in those pixels. Every shape on the sign is sorted
    /// from here, so none sorts behind another merely for being nearer an
    /// edge that leans away from the camera.
    centre: Vec3,
    /// Just past the deepest part on the sign. Parts sort by their depth less
    /// this, so every sort bias on the sign is below zero and in drawing
    /// order wherever two parts overlap, its text (`sign_text`) included.
    top: f32,
    /// [`UiCanvas::lit`](crate::game_ui::UiCanvas::lit), for every part.
    lit: bool,
}

impl Sign {
    /// The sign `panel` is, when it can be drawn on. `deepest` is its highest
    /// layer (see [`sign_layers`]).
    pub(crate) fn of(panel: (&crate::game_ui::UiCanvas, &GlobalTransform), deepest: u32) -> Option<Self> {
        use crate::game_ui::world_panel::{canvas_resolution, canvas_size};
        let (canvas, global) = panel;
        let res = canvas_resolution(canvas).as_vec2();
        let per_px = canvas_size(canvas) / res;
        let to_local = Mat4::from_translation(Vec3::new(-res.x * 0.5 * per_px.x, res.y * 0.5 * per_px.y, 0.0))
            * Mat4::from_scale(Vec3::new(per_px.x, per_px.y, per_px.x * SIGN_LIFT_PER_DEPTH));
        let to_world = global.to_matrix() * to_local;
        let top = (deepest + 1) as f32 * STACK_STEP;
        let centre = Vec3::new(res.x * 0.5, -res.y * 0.5, 0.0);
        to_world.is_finite().then_some(Self { to_world, centre, top, lit: canvas.lit })
    }

    /// A box's depth on the sign, from its layer.
    fn depth(&self, layer: u32) -> f32 {
        layer as f32 * STACK_STEP
    }

    /// Where a part placed at `flat` in the layout's pixels sits in the 3D
    /// world, and how it is sorted.
    fn place(&self, flat: &Transform) -> (GlobalTransform, ShapeIn3d) {
        let flat = flat.to_matrix();
        let global = GlobalTransform::from(bevy::math::Affine3A::from_mat4(self.to_world * flat));
        let depth = flat.w_axis.z;
        let in_3d = ShapeIn3d {
            sort_point: flat.inverse().transform_point3(self.centre),
            sort_bias: (depth - self.top) * SIGN_SORT_PER_DEPTH,
            lit: self.lit,
        };
        (global, in_3d)
    }

    /// `clip`, from the layout's pixels into the frame of a part placed at
    /// `flat`, which is what a 3D shape's [`ShapeClip`] is measured in.
    fn clip_in_frame(flat: &Transform, clip: Rect) -> Rect {
        let to_frame = flat.to_matrix().inverse();
        let a = to_frame.transform_point3(clip.min.extend(0.0)).truncate();
        let b = to_frame.transform_point3(clip.max.extend(0.0)).truncate();
        Rect::from_corners(a, b)
    }
}

/// Give every drawn box under `root` its layer on the sign, into
/// `scratch.layers`, and return the highest.
///
/// A box's layer is one above the highest box drawn before it that it
/// overlaps, and zero when it overlaps none. Its depth on the sign comes from
/// that, so boxes stand apart along the sign's normal only where the depth
/// buffer has to tell them apart. Depth used to come from the stacking index
/// itself, which counts every box drawn earlier, overlapping or not: a grid
/// lays out top to bottom, so each row stood further out than the one above,
/// and a sign of 56 widgets leaned out of its own plane toward the camera.
///
/// Drawing order is still the stacking index (z-index included), so a box
/// over another always gets the higher layer.
fn sign_layers(
    root: Entity,
    children: &Query<&Children>,
    boxes: &Query<BoxLook, Without<UiDrawProxyOf>>,
    stack: &mut Vec<Entity>,
    scratch: &mut LayerScratch,
) -> u32 {
    let LayerScratch { order, placed, cells, layers } = scratch;
    order.clear();
    layers.clear();
    stack.clear();
    stack.push(root);
    let mut bounds: Option<Rect> = None;
    while let Some(node) = stack.pop() {
        if let Ok(kids) = children.get(node) {
            stack.extend(kids.iter());
        }
        let Ok(look) = boxes.get(node) else { continue };
        let Some(index) = look.stack.get() else { continue };
        if !look.visibility.get() || look.computed.is_empty() {
            continue;
        }
        let particles = look.sign_particles.map(|v| v.size.as_vec2());
        let rect = drawn_rect(look.computed, look.transform, look.shadow, particles);
        bounds = Some(bounds.map_or(rect, |b| b.union(rect)));
        order.push((index, node, rect));
    }
    let Some(bounds) = bounds else { return 0 };
    order.sort_unstable_by_key(|(index, ..)| *index);
    let mut deepest = 0;
    let found = assign_layers(bounds, order.iter().map(|(_, _, rect)| *rect), placed, cells);
    for (&(_, node, _), &(_, layer)) in order.iter().zip(found.iter()) {
        layers.insert(node, layer);
        deepest = deepest.max(layer);
    }
    deepest
}

/// The layer of each of `rects`, given in drawing order and all inside
/// `bounds`, left in `placed` beside its rectangle (see [`sign_layers`]).
fn assign_layers<'a>(
    bounds: Rect,
    rects: impl Iterator<Item = Rect>,
    placed: &'a mut Vec<(Rect, u32)>,
    cells: &mut Vec<Vec<u32>>,
) -> &'a [(Rect, u32)] {
    placed.clear();
    // Bounded, so a sign laid out absurdly large costs a coarser grid, not
    // memory.
    let cols = ((bounds.width() / LAYER_CELL).ceil() as usize).clamp(1, 256);
    let rows = ((bounds.height() / LAYER_CELL).ceil() as usize).clamp(1, 256);
    let cell = (bounds.size() / Vec2::new(cols as f32, rows as f32)).max(Vec2::ONE);
    cells.resize_with(cols * rows, Vec::new);
    for c in cells.iter_mut().take(cols * rows) {
        c.clear();
    }
    let span = |rect: Rect| {
        let lo = ((rect.min - bounds.min) / cell).floor().max(Vec2::ZERO).as_uvec2();
        let hi = ((rect.max - bounds.min) / cell).floor().as_uvec2();
        (lo.x as usize, lo.y as usize, (hi.x as usize).min(cols - 1), (hi.y as usize).min(rows - 1))
    };

    for rect in rects {
        let (c0, r0, c1, r1) = span(rect);
        let mut layer = 0;
        for r in r0..=r1 {
            for c in c0..=c1 {
                for &p in &cells[r * cols + c] {
                    let (under, under_layer) = placed[p as usize];
                    if overlaps(rect, under) {
                        layer = layer.max(under_layer + 1);
                    }
                }
            }
        }
        let id = placed.len() as u32;
        placed.push((rect, layer));
        for r in r0..=r1 {
            for c in c0..=c1 {
                cells[r * cols + c].push(id);
            }
        }
    }
    placed
}

/// Whether two rectangles share some area. Boxes that only touch along an
/// edge, as neighbouring cells of a grid do, can share a layer.
fn overlaps(a: Rect, b: Rect) -> bool {
    a.min.x < b.max.x && b.min.x < a.max.x && a.min.y < b.max.y && b.min.y < a.max.y
}

/// Where a box draws on its sign, in the layout's y-up pixels: the box, grown
/// by what it draws outside itself (its outline, its shadows, the picture
/// its particle effect is drawn into).
fn drawn_rect(
    computed: &ComputedNode,
    transform: &UiGlobalTransform,
    shadow: Option<&BoxShadow>,
    particles: Option<Vec2>,
) -> Rect {
    let scale = 1.0 / computed.inverse_scale_factor.max(1e-6);
    let px = |v: Val| if let Val::Px(p) = v { p * scale } else { 0.0 };
    let mut reach = (computed.outline_width + computed.outline_offset).max(0.0);
    for s in shadow.map(|s| s.0.as_slice()).unwrap_or(&[]) {
        let shift = px(s.x_offset).abs().max(px(s.y_offset).abs());
        reach = reach.max(shift + px(s.blur_radius).max(0.0) + px(s.spread_radius).max(0.0));
    }
    let mut half = computed.size() * 0.5 + Vec2::splat(reach);
    if let Some(picture) = particles {
        half = half.max(picture * 0.5);
    }
    world_rect(Affine2::from(*transform), Rect::from_center_half_size(Vec2::ZERO, half))
}

/// Where one part of a box goes: its place in the layout's pixels, and, on a
/// sign, its place in the 3D world and how it sorts there.
struct Placed {
    transform: Transform,
    global: GlobalTransform,
    in_3d: Option<ShapeIn3d>,
}

/// Bring every drawn box's hidden entities up to date, and take them away
/// from boxes no longer drawn as 2D.
#[allow(clippy::too_many_arguments)]
fn sync_paint(
    mut commands: Commands,
    canvases: Query<(Entity, Option<&DrawnAs2d>, Option<&DrawnIn3d>), Or<(With<DrawnAs2d>, With<DrawnIn3d>)>>,
    children: Query<&Children>,
    // Apart from the proxies, which write the `Shape2d` a box reads.
    boxes: Query<BoxLook, Without<UiDrawProxyOf>>,
    drawn: Query<(Entity, &UiDrawProxies)>,
    mut proxies: Query<ProxyState, With<UiDrawProxyOf>>,
    pairs: Res<super::GameUiLayoutCameras>,
    images: Res<Assets<Image>>,
    layouts: Res<Assets<TextureAtlasLayout>>,
    focus: Option<Res<InputFocus>>,
    targets: Query<&RenderTarget>,
    materials: super::widget_materials::WidgetMaterialAssets,
    panels: Query<(&crate::game_ui::UiCanvas, &GlobalTransform, Option<&RenderLayers>), Without<UiDrawProxyOf>>,
    mut visited: Local<EntityHashSet>,
    mut stack: Local<Vec<Entity>>,
    // The last is what each box's ancestors hand it (see `Inherited`),
    // filled in as the tree is walked.
    mut scratch: Local<(Vec<Want>, Vec<Role>, LayerScratch, EntityHashMap<Inherited>)>,
) {
    let (wants, roles, layering, handed) = &mut *scratch;
    visited.clear();
    handed.clear();
    for (canvas, flat, in_3d) in &canvases {
        let (layers, detail, sign) = match (flat, in_3d) {
            (Some(drawn_as), _) => (drawn_as.render_layers(), pairs.world_detail(drawn_as.layer), None),
            (None, Some(in_3d)) => {
                let Ok((settings, global, panel_layers)) = panels.get(in_3d.panel) else { continue };
                let deepest = sign_layers(canvas, &children, &boxes, &mut stack, layering);
                let Some(sign) = Sign::of((settings, global), deepest) else { continue };
                (panel_layers.cloned().unwrap_or_default(), None, Some(sign))
            }
            (None, None) => continue,
        };
        // Where this canvas's glass gets its blurred backdrop: its draw
        // camera's (see `cameras::backdrop_image`). A sign has no draw camera
        // of its own to take one, so its glass is a plain fill.
        let glass_image = flat.map(|d| super::cameras::backdrop_image(d.layer));
        stack.clear();
        stack.push(canvas);
        while let Some(node) = stack.pop() {
            let kids = children.get(node).ok();
            if let Some(kids) = kids {
                stack.extend(kids.iter());
            }
            let inherited = handed.get(&node).cloned().unwrap_or_default();
            let Ok(look) = boxes.get(node) else {
                if let Some(kids) = kids {
                    handed.extend(kids.iter().map(|k| (k, inherited.clone())));
                }
                continue;
            };
            // This box's own filter on top of its ancestors'.
            let filter = look.filter.map_or(inherited.filter, |f| inherited.filter.then(f.0));
            visited.insert(node);

            wants.clear();
            let focused = focus.as_ref().is_some_and(|f| f.get() == Some(node));
            // A `<viewport>` shows its camera's picture, once that camera
            // draws into an image (bevy_ui sizes the image to the box).
            let camera_view = look
                .camera_view
                .and_then(|v| v.camera)
                .and_then(|c| targets.get(c).ok())
                .and_then(|t| t.as_image());
            box_wants(&look, &images, &layouts, &materials, camera_view, focused, wants);
            let scale = 1.0 / look.computed.inverse_scale_factor.max(1e-6);
            let paint = wants.iter_mut().find(|w| w.role == Role::Paint).and_then(|w| w.shape.as_mut());
            if let Some(paint) = paint {
                if let Some(inset) = look.inset {
                    add_inset_shadows(paint, &inset.0, look.computed.size(), scale);
                }
                // The border is the paint's stroke, plain box or shaped.
                if let (Some(style), true) = (look.border_style, paint.stroke.enabled) {
                    (paint.stroke.dash, paint.stroke.gap, paint.stroke.round_dashes) =
                        style.stroke_pattern(paint.stroke.width, scale);
                }
            }
            if let (Some(image), Some(glass)) = (&glass_image, look.backdrop) {
                // The blur in the camera's pixels, which the box's are.
                let scale = 1.0 / look.computed.inverse_scale_factor.max(1e-6);
                if let Some(paint) = wants.iter_mut().find(|w| w.role == Role::Paint) {
                    paint.backdrop =
                        Some(ShapeBackdrop { image: image.clone(), blur: glass.blur * scale, filter: glass.filter });
                }
            }
            if let Some(blend) = look.blend {
                set_blend(wants, blend, glass_image.as_ref());
            }
            // `None` when clipped away entirely; a box with no clip is
            // `Some(None)`.
            let clip = look.clip.map_or(Some(None), world_clip);
            let shown =
                look.visibility.get() && !look.computed.is_empty() && look.stack.get().is_some() && clip.is_some();
            let clip = clip.flatten();
            let stack_index = look.stack.get().unwrap_or(0);
            let depth = match &sign {
                Some(s) => s.depth(layering.layers.get(&node).copied().unwrap_or(0)),
                None => stack_index as f32 * STACK_STEP,
            };
            let world = Affine2::from(*look.transform);
            if let Some(kids) = kids {
                // Not on a sign: its clips are in each part's own frame
                // there, where a world-space radius or outline means nothing.
                let own = match &sign {
                    None => {
                        let paint = wants.iter().find(|w| w.role == Role::Paint).and_then(|w| {
                            let shape = w.shape.as_ref()?;
                            Some((shape, world_transform(world, w.offset, depth)))
                        });
                        ClipMask::of(&look, world, paint.as_ref().map(|(s, t)| (*s, t)))
                    }
                    Some(_) => None,
                };
                let down = Inherited { mask: own.or_else(|| inherited.mask.clone()), filter };
                handed.extend(kids.iter().map(|k| (k, down.clone())));
            }
            // A field's text is cut off at its content box as well.
            let field_clip = look.field.map(|_| {
                let content = world_rect(world, look.computed.content_box());
                clip.map_or(content, |c| c.intersect(content))
            });

            // Where the outline's points are in the 2D view, for the point
            // editor. Only in the 2D world: drawn over a camera's picture,
            // the UI is not where the 2D view's world is.
            if let Some(outline) = look.own_shape {
                // Handles drawn by this canvas's draw camera, which shows
                // the 2D view's world `d` times larger, over the UI they edit.
                let frame = detail.map(|d| ShapeFrame {
                    to_world: edit_frame(world, outline, look.computed, d),
                    drawn_on: Some((layers.clone(), d)),
                });
                if frame.as_ref() != look.frame {
                    match frame {
                        Some(f) => commands.entity(node).insert(f),
                        None => commands.entity(node).remove::<ShapeFrame>(),
                    };
                }
            }

            // An element's particle effect on a sign, drawn into a picture
            // centred on the element (see `particles`).
            if let (Some(_), Some(view)) = (&sign, look.sign_particles) {
                let size = view.size.as_vec2();
                let mut picture = Shape2d { kind: Shape2dKind::Rectangle, size, ..default() };
                picture.color = [1.0; 4];
                stretch_image(&mut picture, size);
                wants.push(Want { texture: Some(view.image.clone()), ..Want::new(Role::Particles, Some(picture)) });
            }
            let existing: &[Entity] = look.proxies.map(|p| p.0.as_slice()).unwrap_or(&[]);
            roles.clear();
            roles.extend(wants.iter().map(|w| w.role));
            for want in wants.drain(..) {
                let at = depth + want.role.depth();
                let transform = world_transform(world, want.offset, at);
                let mut clip = if want.in_field { field_clip.or(clip) } else { clip };
                let placed = match &sign {
                    Some(sign) => {
                        let (global, in_3d) = sign.place(&transform);
                        clip = clip.map(|c| Sign::clip_in_frame(&transform, c));
                        Placed { transform: global.compute_transform(), global, in_3d: Some(in_3d) }
                    }
                    None => Placed { transform, global: GlobalTransform::from(transform), in_3d: None },
                };
                let cut = match (clip, &inherited.mask, &sign) {
                    (Some(c), Some(mask), None) => mask.cut_for(c),
                    _ => ClipCut::default(),
                };
                let clip = clip.map(|c| (c, cut));
                let found = existing.iter().copied().find(|e| proxies.get(*e).is_ok_and(|p| *p.0 == want.role));
                match found {
                    Some(proxy) => {
                        update_proxy(&mut commands, &mut proxies, proxy, want, placed, shown, &layers, clip, filter);
                    }
                    None => spawn_proxy(&mut commands, node, want, placed, shown, &layers, clip, filter),
                }
            }
            // Parts the box no longer draws.
            for &proxy in existing {
                let Ok(state) = proxies.get(proxy) else { continue };
                if !roles.contains(state.0) {
                    commands.entity(proxy).try_despawn();
                }
            }
        }
    }

    // Boxes no longer on a canvas drawn as 2D: back to bevy_ui alone.
    for (node, parts) in &drawn {
        if visited.contains(&node) {
            continue;
        }
        for &proxy in &parts.0 {
            commands.entity(proxy).try_despawn();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn update_proxy(
    commands: &mut Commands,
    proxies: &mut Query<ProxyState, With<UiDrawProxyOf>>,
    proxy: Entity,
    want: Want,
    placed: Placed,
    shown: bool,
    layers: &RenderLayers,
    clip: Option<(Rect, ClipCut)>,
    filter: ShapeFilter,
) {
    let Ok((
        _,
        shape,
        mut current,
        mut global,
        mut visibility,
        mut current_layers,
        texture,
        current_clip,
        region,
        in_3d,
        rounded,
        mask,
        current_filter,
        current_backdrop,
    )) = proxies.get_mut(proxy)
    else {
        return;
    };
    let cut = clip.as_ref().map(|c| c.1.clone()).unwrap_or_default();
    let radius = cut.radius;
    let clip = clip.map(|c| c.0);
    if *global != placed.global {
        *current = placed.transform;
        // Propagation has run for this frame already (see `GameUiDrawSet`).
        *global = placed.global;
    }
    visibility.set_if_neq(if shown { Visibility::Inherited } else { Visibility::Hidden });
    if *current_layers != *layers {
        *current_layers = layers.clone();
    }
    if let (Some(mut shape), Some(wanted)) = (shape, want.shape) {
        if *shape != wanted {
            *shape = wanted;
        }
    }
    let mut ec = commands.entity(proxy);
    match (texture.map(|t| &t.0), want.texture) {
        (Some(have), Some(wanted)) if *have == wanted => {}
        (_, Some(wanted)) => {
            ec.insert(ShapeTexture(wanted));
        }
        (Some(_), None) => {
            ec.remove::<ShapeTexture>();
        }
        (None, None) => {}
    }
    match (current_clip.map(|c| c.0), clip) {
        (Some(have), Some(wanted)) if have == wanted => {}
        (_, Some(wanted)) => {
            ec.insert(ShapeClip(wanted));
        }
        (Some(_), None) => {
            ec.remove::<ShapeClip>();
        }
        (None, None) => {}
    }
    match (rounded.map(|r| r.0), radius > 0.0) {
        (Some(have), true) if have == radius => {}
        (_, true) => {
            ec.insert(ShapeClipRadius(radius));
        }
        (Some(_), false) => {
            ec.remove::<ShapeClipRadius>();
        }
        (None, false) => {}
    }
    match (mask.map(|m| m.0.as_slice()), cut.outline.as_deref()) {
        (Some(have), Some(wanted)) if have == wanted.as_slice() => {}
        (_, Some(wanted)) => {
            ec.insert(ShapeClipOutline(wanted.clone()));
        }
        (Some(_), None) => {
            ec.remove::<ShapeClipOutline>();
        }
        (None, None) => {}
    }
    match (current_filter.copied(), !filter.is_identity()) {
        (Some(have), true) if have == filter => {}
        (_, true) => {
            ec.insert(filter);
        }
        (Some(_), false) => {
            ec.remove::<ShapeFilter>();
        }
        (None, false) => {}
    }
    match (region, want.region) {
        (Some(have), Some(wanted)) if *have == wanted => {}
        (_, Some(wanted)) => {
            ec.insert(wanted);
        }
        (Some(_), None) => {
            ec.remove::<ShapeTextureRegion>();
        }
        (None, None) => {}
    }
    match (current_backdrop, want.backdrop) {
        (Some(have), Some(wanted)) if *have == wanted => {}
        (_, Some(wanted)) => {
            ec.insert(wanted);
        }
        (Some(_), None) => {
            ec.remove::<ShapeBackdrop>();
        }
        (None, None) => {}
    }
    match (in_3d, placed.in_3d) {
        (Some(have), Some(wanted)) if *have == wanted => {}
        (_, Some(wanted)) => {
            ec.insert((wanted, NoFrustumCulling));
        }
        (Some(_), None) => {
            ec.remove::<(ShapeIn3d, NoFrustumCulling)>();
        }
        (None, None) => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_proxy(
    commands: &mut Commands,
    node: Entity,
    want: Want,
    placed: Placed,
    shown: bool,
    layers: &RenderLayers,
    clip: Option<(Rect, ClipCut)>,
    filter: ShapeFilter,
) {
    let mut ec = commands.spawn((
        want.role,
        UiDrawProxyOf(node),
        placed.transform,
        placed.global,
        if shown { Visibility::Inherited } else { Visibility::Hidden },
        layers.clone(),
        // Not scene content: kept out of the hierarchy, the scene file, the
        // 2D picker and the draw-order pass.
        HideInHierarchy,
    ));
    match want.shape {
        Some(shape) => {
            ec.insert(shape);
        }
        None => {
            ec.insert((UiTextProxy, NoFrustumCulling));
        }
    }
    if let Some(texture) = want.texture {
        ec.insert(ShapeTexture(texture));
    }
    // Drawn by a camera over a clear picture, so premultiplied.
    if want.role == Role::Particles {
        // Named so the one picture a sign shows its effects through can be
        // found among the sign's many unnamed parts.
        ec.insert((ShapeTexturePremultiplied, Name::new("Sign Particle Picture")));
    }
    if let Some((clip, cut)) = clip {
        ec.insert(ShapeClip(clip));
        if cut.radius > 0.0 {
            ec.insert(ShapeClipRadius(cut.radius));
        }
        if let Some(outline) = cut.outline {
            ec.insert(ShapeClipOutline(outline.as_ref().clone()));
        }
    }
    if !filter.is_identity() {
        ec.insert(filter);
    }
    if let Some(region) = want.region {
        ec.insert(region);
    }
    if let Some(backdrop) = want.backdrop {
        ec.insert(backdrop);
    }
    // The shape's mesh is rewritten in place as it changes, which leaves an
    // entity's culling bounds behind, and a sign's shapes are few.
    if let Some(in_3d) = placed.in_3d {
        ec.insert((in_3d, NoFrustumCulling));
    }
}

/// A box's place, turned into the 2D world: bevy_ui's pixels with y up.
/// `offset` moves the part from the box's centre, in the box's own pixels.
pub(super) fn world_transform(world: Affine2, offset: Vec2, depth: f32) -> Transform {
    let placed = world * Affine2::from_translation(offset);
    let m = placed.matrix2;
    let t = placed.translation;
    // Turning y over on both sides: the box's own y-down frame in, the
    // world's y-up frame out.
    let x_axis = Vec2::new(m.x_axis.x, -m.x_axis.y);
    let y_axis = Vec2::new(-m.y_axis.x, m.y_axis.y);
    Transform::from_matrix(Mat4::from_cols(
        x_axis.extend(0.0).extend(0.0),
        y_axis.extend(0.0).extend(0.0),
        Vec4::Z,
        Vec4::new(t.x, -t.y, depth, 1.0),
    ))
}

/// Draw `paint` in an element's own outline (see `game_ui::element_shape`):
/// its kind, corners, cuts and points, at the box's `size` in physical pixels.
/// The paint itself (fill, stroke, glow, shadows) is left as the box gave it.
fn apply_outline(paint: &mut Shape2d, outline: &Shape2d, size: Vec2, scale: f32) {
    paint.kind = outline.kind;
    paint.sides = outline.sides;
    paint.star_depth = outline.star_depth;
    paint.skew = outline.skew;
    paint.angle = outline.angle;
    paint.arc_start = outline.arc_start;
    paint.arc_sweep = outline.arc_sweep;
    paint.arc_inner = outline.arc_inner;
    paint.corner_radius = outline.corner_radius * scale;
    paint.chamfer = outline.chamfer * scale;
    paint.size = size;
    if outline.kind == Shape2dKind::Polygon {
        // Points are in logical pixels at the size they were drawn at; they
        // stretch to the box, then go to physical pixels.
        let k = crate::game_ui::element_shape::stretch(outline, size / scale) * scale;
        paint.points = outline.points.iter().map(|p| *p * k).collect();
        paint.curves = outline
            .curves
            .iter()
            .map(|c| PointCurve { mode: c.mode, handle_in: c.handle_in * k, handle_out: c.handle_out * k })
            .collect();
    } else {
        paint.points.clear();
        paint.curves.clear();
    }
}

/// Where an element's outline points sit in the 2D view's world: the frame
/// the point editor turns them through. The box is placed in its canvas's
/// physical pixels, which are the view's world times `detail` (see
/// `cameras::follow_views`); a point is in logical pixels, stretched with the
/// box when the outline is a free polygon.
fn edit_frame(world: Affine2, outline: &Shape2d, computed: &ComputedNode, detail: f32) -> GlobalTransform {
    let scale = 1.0 / computed.inverse_scale_factor.max(1e-6);
    let k = if outline.kind == Shape2dKind::Polygon {
        crate::game_ui::element_shape::stretch(outline, computed.size() / scale)
    } else {
        Vec2::ONE
    };
    let placed = GlobalTransform::from(world_transform(world, Vec2::ZERO, 0.0));
    GlobalTransform::from_scale(Vec3::splat(1.0 / detail.max(1e-6)))
        * placed
        * GlobalTransform::from_scale((k * scale).extend(1.0))
}

/// A rectangle in a box's own frame (its centre at the origin, y down), as
/// the rectangle round it in the 2D world.
fn world_rect(world: Affine2, rect: Rect) -> Rect {
    let corners = [rect.min, Vec2::new(rect.max.x, rect.min.y), rect.max, Vec2::new(rect.min.x, rect.max.y)].map(|c| {
        let p = world.transform_point2(c);
        Vec2::new(p.x, -p.y)
    });
    let mut bounds = Rect::from_center_size(corners[0], Vec2::ZERO);
    for c in &corners[1..] {
        bounds = bounds.union_point(*c);
    }
    bounds
}

/// The rectangle a box is clipped to, in the 2D world. `None` when it is
/// clipped away entirely, `Some(None)` when it is not clipped. A clip turned
/// with its box is taken as the rectangle round it.
pub(super) fn world_clip(clip: &CalculatedClip) -> Option<Option<Rect>> {
    let rects = clip.rects()?;
    let mut out: Option<Rect> = None;
    // An axis that does not clip is infinite in bevy_ui's rect; turning
    // infinity through a transform gives NaN, so it is cut to a reach no
    // screen has.
    const FAR: f32 = 1.0e7;
    for r in rects {
        let to_world = r.world_to_clip_local.inverse();
        let rect = Rect { min: r.rect.min.max(Vec2::splat(-FAR)), max: r.rect.max.min(Vec2::splat(FAR)) };
        let corners = [rect.min, Vec2::new(rect.max.x, rect.min.y), rect.max, Vec2::new(rect.min.x, rect.max.y)]
        .map(|c| {
            let p = to_world.transform_point2(c);
            Vec2::new(p.x, -p.y)
        });
        let mut bounds = Rect::from_center_size(corners[0], Vec2::ZERO);
        for c in &corners[1..] {
            bounds = bounds.union_point(*c);
        }
        out = Some(match out {
            Some(o) => o.intersect(bounds),
            None => bounds,
        });
    }
    match out {
        Some(r) if r.is_empty() => None,
        other => Some(other),
    }
}

/// Everything a box draws, as the parts to draw it with.
fn box_wants(
    look: &BoxLookItem,
    images: &Assets<Image>,
    layouts: &Assets<TextureAtlasLayout>,
    materials: &super::widget_materials::WidgetMaterialAssets,
    camera_view: Option<&Handle<Image>>,
    focused: bool,
    out: &mut Vec<Want>,
) {
    let computed = look.computed;
    let size = computed.size();
    // Physical pixels per logical one: markup and `Val::Px` are logical.
    let scale = 1.0 / computed.inverse_scale_factor.max(1e-6);
    // Drawn in the element's own outline when it has one, at `at` physical
    // pixels across.
    let shaped = |s: &mut Shape2d, at: Vec2| {
        if let Some(outline) = look.own_shape {
            apply_outline(s, outline, at, scale);
        }
    };

    if let Some(shape) = look.box_shape {
        let mut paint = markup_shape(shape, size, scale);
        shaped(&mut paint, size);
        out.push(Want { texture: shape.image.clone(), ..Want::new(Role::Paint, Some(paint)) });
        if let Some(Want { shape: Some(paint), texture: Some(image), .. }) = out.last_mut() {
            cover_image(paint, size, images.get(image.id()).map(|i| i.size_f32()));
        }
    } else {
        let radius = corner_radius(computed);
        let border = computed.border;
        let widths = [border.min_inset.y, border.max_inset.x, border.max_inset.y, border.min_inset.x];
        let colours = look.border.map(|b| [b.top, b.right, b.bottom, b.left]).unwrap_or([Color::NONE; 4]);
        // A shaped element has no sides to draw apart: its frame follows the
        // outline, in the top side's width and colour.
        let uniform = look.own_shape.is_some()
            || (widths.iter().all(|w| (w - widths[0]).abs() < 0.01) && colours.iter().all(|c| *c == colours[0]));

        let mut paint = box_rect(computed, size);
        paint.color = srgba(look.background.map(|b| b.0).unwrap_or(Color::NONE));
        // Glass is drawn by the paint, so a glass box with no colour of its
        // own still has one.
        let mut draws = paint.color[3] > 0.0 || look.backdrop.is_some() || look.inset.is_some();
        if let Some(gradient) = look.gradient.and_then(|g| g.0.first()) {
            paint.gradient = bevy_gradient(gradient, size, scale);
            draws = true;
        }
        let border_gradient = look.border_gradient.and_then(|g| g.0.first());
        if (uniform || border_gradient.is_some()) && widths[0] > 0.0 {
            let colour = srgba(colours[0]);
            if colour[3] > 0.0 || border_gradient.is_some() {
                paint.stroke = ShapeStroke {
                    enabled: true,
                    width: widths[0],
                    color: colour,
                    align: StrokeAlign::Inside,
                    gradient: border_gradient.map(|g| bevy_gradient(g, size, scale)).unwrap_or_default(),
                    ..default()
                };
                draws = true;
            }
        }
        if let Some(shadow) = look.shadow {
            set_shadows(&mut paint, shadow, size, scale);
            draws |= paint.shadow.enabled;
        }
        if draws {
            shaped(&mut paint, size);
            out.push(Want::new(Role::Paint, Some(paint)));
        }

        let mut widget = Vec::new();
        look.shader_widget.shapes(materials, size, &mut widget);
        for (i, shape) in widget.into_iter().enumerate() {
            out.push(Want::new(Role::Widget(i as u8), Some(shape)));
        }

        // A border whose sides differ, side by side.
        if !uniform && border_gradient.is_none() {
            let half = size * 0.5;
            for (i, (&w, &c)) in widths.iter().zip(colours.iter()).enumerate() {
                let colour = srgba(c);
                if w <= 0.0 || colour[3] <= 0.0 {
                    continue;
                }
                let (side_size, offset) = match i {
                    0 => (Vec2::new(size.x, w), Vec2::new(0.0, -half.y + w * 0.5)),
                    1 => (Vec2::new(w, size.y), Vec2::new(half.x - w * 0.5, 0.0)),
                    2 => (Vec2::new(size.x, w), Vec2::new(0.0, half.y - w * 0.5)),
                    _ => (Vec2::new(w, size.y), Vec2::new(-half.x + w * 0.5, 0.0)),
                };
                let mut side = Shape2d { kind: Shape2dKind::Rectangle, size: side_size, ..default() };
                side.color = colour;
                out.push(Want { offset, ..Want::new(Role::Side(i as u8), Some(side)) });
            }
        }

        if let Some(image) = look.image {
            let tint = srgba(image.color);
            if tint[3] > 0.0 {
                // An element with an outline of its own is filled whole, in
                // that outline: it has no box edges to stand in from.
                let (mut picture, at, offset) = if look.own_shape.is_some() {
                    (box_rect(computed, size), size, Vec2::ZERO)
                } else {
                    let (frame, radii) = image_frame(computed, image, image_source(image, images, layouts));
                    (rect_with_corners(frame.size(), radii), frame.size(), frame.center())
                };
                picture.color = tint;
                // `None` while a picture that needs its size to place is
                // still loading: drawn whole for a frame, a sprite sheet would
                // flash every frame at once.
                let region = if at.cmpgt(Vec2::ZERO).all() {
                    place_image(&mut picture, image, images, layouts, at, scale)
                } else {
                    None
                };
                if let Some(region) = region {
                    shaped(&mut picture, at);
                    out.push(Want {
                        texture: Some(image.image.clone()),
                        region,
                        offset,
                        ..Want::new(Role::Image, Some(picture))
                    });
                }
            }
        }

        if let Some(view) = camera_view {
            // The whole picture, untinted, in the box's corners.
            let mut picture = box_rect(computed, size);
            picture.color = [1.0; 4];
            stretch_image(&mut picture, size);
            shaped(&mut picture, size);
            out.push(Want { texture: Some(view.clone()), ..Want::new(Role::CameraView, Some(picture)) });
        }
    }

    if let Some(outline) = look.outline {
        let colour = srgba(outline.color);
        let width = computed.outline_width;
        if colour[3] > 0.0 && width > 0.0 {
            let grow = computed.outline_offset + width;
            let radius = corner_radius(computed);
            let mut ring = Shape2d {
                kind: Shape2dKind::Rectangle,
                size: size + Vec2::splat(grow * 2.0),
                corner_radius: if radius > 0.0 { radius + grow } else { 0.0 },
                corners: corners(computed, grow),
                ..default()
            };
            ring.color = [0.0; 4];
            ring.stroke = ShapeStroke { enabled: true, width, color: colour, align: StrokeAlign::Inside, ..default() };
            let ring_size = ring.size;
            shaped(&mut ring, ring_size);
            out.push(Want::new(Role::Outline, Some(ring)));
        }
    }

    if let Some(layout) = look.text {
        let in_field = look.field.is_some();
        if let (Some(field), Some(style), Some(mode)) = (look.field, look.cursor_style, look.read_write) {
            let colour = look.text_colour.map_or(Color::WHITE, |c| c.0);
            field_wants(computed, field, layout, style, *mode, colour, focused, out);
        }
        out.push(Want { in_field, ..Want::new(Role::Text, None) });
    }
}

/// What an editable field draws besides its glyphs, as bevy_ui draws it: the
/// selection under the text, the IME's underline and the caret over it. All of
/// it is laid out by bevy_text in the content box's frame, scrolled by the
/// field's viewport.
#[allow(clippy::too_many_arguments)]
fn field_wants(
    computed: &ComputedNode,
    field: &EditableText,
    layout: &TextLayoutInfo,
    style: &TextCursorStyle,
    mode: TextReadWriteMode,
    text_colour: Color,
    focused: bool,
    out: &mut Vec<Want>,
) {
    if mode == TextReadWriteMode::Static {
        return;
    }
    let origin = computed.content_box().min - field.viewport.offset;
    let part = |role: Role, rect: Rect, corner_radius: f32, colour: Color| {
        let mut shape = Shape2d { kind: Shape2dKind::Rectangle, size: rect.size(), corner_radius, ..default() };
        shape.color = srgba(colour);
        Want { offset: origin + rect.center(), in_field: true, ..Want::new(role, Some(shape)) }
    };

    let selection = if focused && mode == TextReadWriteMode::Editable {
        style.selection_color
    } else {
        style.unfocused_selection_color
    };
    if !selection.is_fully_transparent() {
        let rects = &layout.selection_rects;
        for (i, rect) in rects.iter().enumerate().take(u8::MAX as usize) {
            let radius = selection_radius(rects, i, style.selection_radius);
            out.push(part(Role::Selection(i as u8), *rect, radius, selection));
        }
    }

    for (i, rect) in layout.preedit_underline_rects.iter().enumerate().take(u8::MAX as usize) {
        out.push(part(Role::Underline(i as u8), *rect, 0.0, text_colour));
    }

    // Kept while the caret blinks off, in no colour, so a blink is a colour
    // change rather than a part spawned and despawned twice a second.
    if let Some((lit, rect)) = layout.cursor {
        if !rect.is_empty() && !style.color.is_fully_transparent() {
            out.push(part(Role::Caret, rect, 0.0, if lit { style.color } else { Color::NONE }));
        }
    }
}

/// How round one row of a selection is. bevy_ui rounds each corner apart,
/// less where the row meets the rows above and below; a shape has one radius
/// for all four, so a row takes the least of its corners. A one-row selection
/// is therefore exactly as bevy_ui draws it; a taller one loses the rounding
/// on the corners that bevy_ui would have kept.
fn selection_radius(rects: &[Rect], i: usize, radius: f32) -> f32 {
    let row = rects[i];
    let full = row.height() * radius.clamp(0.0, 0.5);
    let mut least = full;
    let mut corner = |gap: f32| least = least.min(gap.clamp(0.0, full));
    if let Some(prev) = i.checked_sub(1).map(|p| rects[p]) {
        if row.min.x <= prev.max.x {
            corner(prev.min.x - row.min.x);
        }
        if prev.min.x <= row.max.x {
            corner(row.max.x - prev.max.x);
        }
    }
    if let Some(next) = rects.get(i + 1) {
        if row.min.x <= next.max.x {
            corner(next.min.x - row.min.x);
        }
        if next.min.x <= row.max.x {
            corner(row.max.x - next.max.x);
        }
    }
    least
}

/// Lay an `<image>`'s picture over its box the way bevy_ui does: which part of
/// the texture it shows (a sprite-sheet frame, a crop, flipped), and whether it
/// is stretched, repeated or nine-sliced. Returns the region to draw, `None`
/// inside when it is the whole picture stretched; `None` outside when the
/// picture is not loaded yet and its size is needed.
///
/// Sizes follow bevy_ui's own: a nine-slice's borders are its texels times
/// `min(box / region, max_corner_scale)` in logical pixels, and a repeated part
/// repeats every texel extent times `stretch_value` logical pixels.
fn place_image(
    shape: &mut Shape2d,
    image: &ImageNode,
    images: &Assets<Image>,
    layouts: &Assets<TextureAtlasLayout>,
    size: Vec2,
    scale: f32,
) -> Option<Option<ShapeTextureRegion>> {
    stretch_image(shape, size);
    let whole = image.texture_atlas.is_none()
        && image.rect.is_none()
        && matches!(image.image_mode, NodeImageMode::Auto | NodeImageMode::Stretch);
    if whole && !image.flip_x && !image.flip_y {
        return Some(None);
    }
    let texture = images.get(image.image.id())?.size_f32();
    if texture.x <= 0.0 || texture.y <= 0.0 {
        return None;
    }
    // As bevy_ui combines them: `rect` is inside the atlas frame when there
    // is one.
    let frame = image.texture_atlas.as_ref().and_then(|a| a.texture_rect(layouts)).map(|r| r.as_rect());
    let texels = match (frame, image.rect) {
        (None, None) => Rect::from_corners(Vec2::ZERO, texture),
        (None, Some(r)) => r,
        (Some(f), None) => f,
        (Some(f), Some(r)) => Rect::from_corners(r.min + f.min, r.max + f.min),
    };
    let extent = texels.size().max(Vec2::splat(1.0));
    let (mut start, mut end) = (texels.min / texture, texels.max / texture);
    if image.flip_x {
        std::mem::swap(&mut start.x, &mut end.x);
    }
    if image.flip_y {
        std::mem::swap(&mut start.y, &mut end.y);
    }
    let mut region = ShapeTextureRegion { uv_start: start, uv_end: end, slice: None };

    match &image.image_mode {
        NodeImageMode::Tiled { tile_x, tile_y, stretch_value } => {
            let every = extent * stretch_value.max(0.001) * scale;
            shape.texture_size = Vec2::new(
                if *tile_x { every.x } else { size.x },
                if *tile_y { every.y } else { size.y },
            )
            .max(Vec2::splat(1.0));
        }
        NodeImageMode::Sliced(slicer) => {
            let logical = size / scale;
            let fit = (logical / extent).min_element().min(slicer.max_corner_scale);
            let b = &slicer.border;
            // Left, top, right, bottom, in the region's own orientation; a
            // flipped image draws its right border on the left.
            let mut insets = Vec4::new(b.min_inset.x, b.min_inset.y, b.max_inset.x, b.max_inset.y);
            if image.flip_x {
                insets = Vec4::new(insets.z, insets.y, insets.x, insets.w);
            }
            if image.flip_y {
                insets = Vec4::new(insets.x, insets.w, insets.z, insets.y);
            }
            let middle = (extent - Vec2::new(insets.x + insets.z, insets.y + insets.w)).max(Vec2::ZERO);
            let repeat = |mode: &bevy::sprite::SliceScaleMode| match mode {
                bevy::sprite::SliceScaleMode::Stretch => Vec2::ZERO,
                bevy::sprite::SliceScaleMode::Tile { stretch_value } => middle * stretch_value.max(0.001) * scale,
            };
            region.slice = Some(ShapeSlice {
                border: insets * fit * scale,
                border_uv: insets / Vec4::new(extent.x, extent.y, extent.x, extent.y),
                sides_repeat: repeat(&slicer.sides_scale_mode),
                center_repeat: repeat(&slicer.center_scale_mode),
            });
        }
        NodeImageMode::Auto | NodeImageMode::Stretch => {}
    }
    Some(Some(region))
}

/// One radius for the box's corners: `Shape2d` rounds all four alike, so the
/// largest is kept, which is what a pill or a card uses anyway.
fn corner_radius(computed: &ComputedNode) -> f32 {
    let r = computed.border_radius;
    r.top_left.x.max(r.top_right.x).max(r.bottom_right.x).max(r.bottom_left.x).max(0.0)
}

/// The box's corners, each its own (`border_radius="12px 12px 0 0"`), as
/// [`Shape2d::corners`] takes them; `None` when all four are the same, which
/// [`corner_radius`] already says.
fn corners(computed: &ComputedNode, grow: f32) -> Option<Vec4> {
    let r = computed.border_radius;
    let each = Vec4::new(r.top_left.x, r.top_right.x, r.bottom_right.x, r.bottom_left.x).max(Vec4::ZERO);
    if each.max_element() - each.min_element() < 0.01 {
        return None;
    }
    // A grown ring keeps a square corner square, as CSS draws an outline.
    Some(Vec4::select(each.cmpgt(Vec4::ZERO), each + Vec4::splat(grow), Vec4::ZERO))
}

/// A rectangle with the box's corners.
fn box_rect(computed: &ComputedNode, size: Vec2) -> Shape2d {
    Shape2d {
        kind: Shape2dKind::Rectangle,
        size,
        corner_radius: corner_radius(computed),
        corners: corners(computed, 0.0),
        ..default()
    }
}

/// Where an `<image>`'s picture goes inside its box, as bevy_ui places it:
/// the rectangle (centred on the box, y down) and its corner radii (TL, TR,
/// BR, BL).
///
/// It fills the image's visual box: inside the border and padding by default
/// for markup, so a border stays visible around the picture and padding is a
/// mat. `Auto` fits the picture inside it without stretching, centred, as an
/// HTML `<img>` or `<video>` is. The corners are the box's, less the inset,
/// so a picture in a rounded box with a thick border has the border's inner
/// curve. Drawn over the whole box, a picture had covered its own border.
/// `source` is the picture's size in texels, `None` while it is loading.
fn image_frame(computed: &ComputedNode, image: &ImageNode, source: Option<Vec2>) -> (Rect, Vec4) {
    let (visual, mut inset) = match image.visual_box {
        bevy::ui::VisualBox::ContentBox => (computed.content_box(), computed.content_inset()),
        bevy::ui::VisualBox::PaddingBox => (computed.padding_box(), computed.border),
        bevy::ui::VisualBox::BorderBox => (computed.border_box(), BorderRect::ZERO),
    };
    let size = match (&image.image_mode, source) {
        (NodeImageMode::Auto, Some(src)) if src.cmpgt(Vec2::ZERO).all() => {
            src * (visual.size() / src).min_element()
        }
        _ => visual.size(),
    };
    let gap = 0.5 * (visual.size() - size);
    inset.min_inset += gap;
    inset.max_inset += gap;
    let frame = Rect::from_center_size(visual.center(), size);
    let r = computed.border_radius;
    let max = 0.5 * size;
    let shrink = |radius: Vec2, by: Vec2| (radius - by).clamp(Vec2::ZERO, max).x;
    let radii = Vec4::new(
        shrink(r.top_left, inset.min_inset),
        shrink(r.top_right, Vec2::new(inset.max_inset.x, inset.min_inset.y)),
        shrink(r.bottom_right, inset.max_inset),
        shrink(r.bottom_left, Vec2::new(inset.min_inset.x, inset.max_inset.y)),
    );
    (frame, radii)
}

/// The picture's own size in texels, as bevy_ui measures it: the atlas frame
/// or `rect` when there is one. `None` while the image is loading.
fn image_source(image: &ImageNode, images: &Assets<Image>, layouts: &Assets<TextureAtlasLayout>) -> Option<Vec2> {
    if let Some(r) = image.rect {
        return Some(r.size());
    }
    if let Some(frame) = image.texture_atlas.as_ref().and_then(|a| a.texture_rect(layouts)) {
        return Some(frame.as_rect().size());
    }
    images.get(image.image.id()).map(|i| i.size_f32())
}

/// A rectangle with corners each its own (TL, TR, BR, BL); one radius when
/// they are alike.
fn rect_with_corners(size: Vec2, radii: Vec4) -> Shape2d {
    let alike = radii.max_element() - radii.min_element() < 0.01;
    Shape2d {
        kind: Shape2dKind::Rectangle,
        size,
        corner_radius: radii.max_element(),
        corners: (!alike).then_some(radii),
        ..default()
    }
}

fn srgba(c: Color) -> [f32; 4] {
    c.to_srgba().to_f32_array()
}

/// An image stretched over the whole shape, as bevy_ui draws an `<image>`.
fn stretch_image(shape: &mut Shape2d, size: Vec2) {
    shape.texture_size = size.max(Vec2::splat(1.0));
    // The shape's texture coordinates start at the offset and run down: this
    // puts the image's top-left corner on the box's.
    shape.texture_offset = Vec2::new(size.x * 0.5, -size.y * 0.5);
}

/// An image filling a shaped box, cropped to cover it, as markup's `shape`
/// draws a picture: scaled until it fills both ways, centred.
fn cover_image(shape: &mut Shape2d, size: Vec2, image: Option<Vec2>) {
    let tile = match image {
        Some(img) if img.x > 0.0 && img.y > 0.0 && size.x > 0.0 && size.y > 0.0 => {
            let (box_aspect, img_aspect) = (size.x / size.y, img.x / img.y);
            if img_aspect > box_aspect {
                Vec2::new(size.y * img_aspect, size.y)
            } else {
                Vec2::new(size.x, size.x / img_aspect)
            }
        }
        _ => size,
    };
    shape.texture_size = tile.max(Vec2::splat(1.0));
    shape.texture_offset = Vec2::new(tile.x * 0.5, -tile.y * 0.5);
    shape.color = [1.0; 4];
}

/// A `Val` from markup or bevy_ui as physical pixels, a percentage taken of
/// `of`.
fn px(v: Val, of: f32, scale: f32) -> f32 {
    match v {
        Val::Px(p) => p * scale,
        Val::Percent(p) => p * 0.01 * of,
        _ => 0.0,
    }
}

/// bevy_ui's box shadows as the shape's. The y offset turns over with the
/// world; spread has no counterpart and is left out.
fn set_shadows(shape: &mut Shape2d, shadows: &BoxShadow, size: Vec2, scale: f32) {
    let mut list = shadows.0.iter().filter(|s| s.color.alpha() > 0.0).map(|s| ShapeShadow {
        enabled: true,
        offset: Vec2::new(px(s.x_offset, size.x, scale), -px(s.y_offset, size.y, scale)),
        blur: px(s.blur_radius, size.x, scale).max(0.0),
        color: srgba(s.color),
        inset: false,
    });
    if let Some(first) = list.next() {
        shape.shadow = first;
    }
    shape.more_shadows = list.take(MAX_SHADOWS - 1).collect();
}

/// A box's `mix_blend_mode` on each of its drawn parts. Against the game, each
/// part reads the canvas's backdrop picture, unblurred unless it is glass
/// already (then it mixes with the frosted picture). A sign has no backdrop
/// picture (`glass_image` is `None`), so there its parts blend by the GPU.
fn set_blend(wants: &mut [Want], blend: &crate::markup::colour_filter::UiBlend, glass_image: Option<&Handle<Image>>) {
    for want in wants.iter_mut() {
        let Some(shape) = want.shape.as_mut() else { continue };
        shape.blend = blend.mode;
        if let (true, Some(image), None) = (blend.game, glass_image, &want.backdrop) {
            want.backdrop = Some(ShapeBackdrop { image: image.clone(), blur: 0.0, filter: ShapeFilter::default() });
        }
    }
}

/// Add a box's inset shadows to its paint, after the shadows behind it, in as
/// many of the shape's [`MAX_SHADOWS`] as are left.
fn add_inset_shadows(shape: &mut Shape2d, insets: &[bevy::ui::ShadowStyle], size: Vec2, scale: f32) {
    for s in insets.iter().filter(|s| s.color.alpha() > 0.0) {
        let inset = ShapeShadow {
            enabled: true,
            offset: Vec2::new(px(s.x_offset, size.x, scale), -px(s.y_offset, size.y, scale)),
            blur: px(s.blur_radius, size.x, scale).max(0.0),
            color: srgba(s.color),
            inset: true,
        };
        if !shape.shadow.enabled {
            shape.shadow = inset;
        } else if shape.more_shadows.len() + 1 < MAX_SHADOWS {
            shape.more_shadows.push(inset);
        }
    }
}

/// A bevy_ui gradient as the shape's. Angles go from CSS's (0 up, clockwise)
/// to the shape's (0 right, counter-clockwise).
fn bevy_gradient(gradient: &Gradient, size: Vec2, scale: f32) -> ShapeGradient {
    match gradient {
        Gradient::Linear(g) => {
            let css = g.angle.to_degrees();
            let rad = g.angle;
            // How long the gradient line is, the way CSS measures it, for
            // stops placed in pixels.
            let length = (size.x * rad.sin()).abs() + (size.y * rad.cos()).abs();
            let points: Vec<Option<f32>> = g
                .stops
                .iter()
                .map(|s| match s.point {
                    Val::Percent(p) => Some(p * 0.01),
                    Val::Px(p) => Some(p * scale / length.max(1e-3)),
                    _ => None,
                })
                .collect();
            ShapeGradient {
                kind: GradientKind::Linear,
                angle: 90.0 - css,
                stops: stops(g.stops.iter().map(|s| s.color), &points),
                ..default()
            }
        }
        Gradient::Radial(g) => {
            let points: Vec<Option<f32>> = g
                .stops
                .iter()
                .map(|s| match s.point {
                    Val::Percent(p) => Some(p * 0.01),
                    Val::Px(p) => Some(p * scale / (size.max_element() * 0.5).max(1e-3)),
                    _ => None,
                })
                .collect();
            ShapeGradient { kind: GradientKind::Radial, stops: stops(g.stops.iter().map(|s| s.color), &points), ..default() }
        }
        Gradient::Conic(g) => {
            let points: Vec<Option<f32>> =
                g.stops.iter().map(|s| s.angle.map(|a| a / std::f32::consts::TAU)).collect();
            ShapeGradient {
                kind: GradientKind::Conic,
                angle: 90.0 - g.start.to_degrees(),
                stops: stops(g.stops.iter().map(|s| s.color), &points),
                ..default()
            }
        }
    }
}

/// Gradient stops from colours and the positions that were given, the rest
/// spread evenly between their neighbours as CSS does.
fn stops(colours: impl Iterator<Item = Color>, points: &[Option<f32>]) -> Vec<GradientStop> {
    let colours: Vec<Color> = colours.collect();
    let n = colours.len();
    let mut at: Vec<Option<f32>> = points.to_vec();
    if let Some(first) = at.first_mut() {
        first.get_or_insert(0.0);
    }
    if let Some(last) = at.last_mut() {
        last.get_or_insert(1.0);
    }
    let mut i = 0;
    while i < n {
        if at[i].is_some() {
            i += 1;
            continue;
        }
        let start = i - 1;
        let mut end = i;
        while at[end].is_none() {
            end += 1;
        }
        let (a, b) = (at[start].unwrap_or(0.0), at[end].unwrap_or(1.0));
        for (k, slot) in at.iter_mut().enumerate().take(end).skip(i) {
            *slot = Some(a + (b - a) * (k - start) as f32 / (end - start) as f32);
        }
        i = end;
    }
    colours
        .into_iter()
        .zip(at)
        .map(|(c, p)| GradientStop::new(srgba(c), p.unwrap_or(0.0)))
        .collect()
}

/// A gradient from markup's `shape` as the shape's: its colours evenly spaced.
fn markup_gradient(g: &crate::markup::shape::ShapeGradient) -> ShapeGradient {
    let n = g.stops.len().max(2) - 1;
    ShapeGradient {
        kind: if g.radial { GradientKind::Radial } else { GradientKind::Linear },
        angle: 90.0 - g.angle_deg,
        stops: g.stops.iter().enumerate().map(|(i, c)| GradientStop::new(srgba(*c), i as f32 / n as f32)).collect(),
        ..default()
    }
}

/// Markup's `shape` box as a `Shape2d` of the box's size.
fn markup_shape(shape: &BoxShape, size: Vec2, scale: f32) -> Shape2d {
    let mut out = Shape2d { size, corner_radius: shape.round.max(0.0) * scale, opacity: shape.opacity, ..default() };
    // A hexagon in markup reaches the box's sides; a regular polygon reaches
    // the ellipse in its size, whose sides at a hexagon's corners are cos 30
    // of the way out, so its size is that much wider (or taller, lying flat).
    const HEX: f32 = 0.866_025_4;
    match shape.kind {
        ShapeKind::Rect => out.kind = Shape2dKind::Rectangle,
        ShapeKind::Ellipse => out.kind = Shape2dKind::Ellipse,
        ShapeKind::Hexagon { flat } => {
            out.kind = Shape2dKind::RegularPolygon;
            out.sides = 6;
            if flat {
                out.size = Vec2::new(size.x, size.y / HEX);
                out.angle = 30.0;
            } else {
                out.size = Vec2::new(size.x / HEX, size.y);
            }
        }
        ShapeKind::Diamond => {
            out.kind = Shape2dKind::RegularPolygon;
            out.sides = 4;
        }
        ShapeKind::Octagon => {
            out.kind = Shape2dKind::Chamfer;
            out.chamfer = Vec4::splat(size.min_element() * 0.5 * 0.29);
        }
        ShapeKind::Chamfer(cuts) => {
            out.kind = Shape2dKind::Chamfer;
            out.chamfer = Vec4::from_array(cuts) * scale;
        }
        ShapeKind::Skew(degrees) => {
            out.kind = Shape2dKind::Skew;
            out.skew = degrees;
        }
        ShapeKind::Polygon(sides) => {
            out.kind = Shape2dKind::RegularPolygon;
            out.sides = sides;
        }
        ShapeKind::Star { points, inner } => {
            out.kind = Shape2dKind::Star;
            out.sides = points;
            out.star_depth = inner;
        }
    }
    match (shape.fill, &shape.gradient) {
        (Some(fill), _) => out.color = srgba(fill),
        (None, Some(gradient)) => {
            out.gradient = markup_gradient(gradient);
            out.color = out.gradient.stops.first().map(|s| s.color).unwrap_or([1.0; 4]);
        }
        (None, None) => out.color = [0.0; 4],
    }
    if shape.stroke_width > 0.0 && (shape.stroke.is_some() || shape.stroke_gradient.is_some()) {
        out.stroke = ShapeStroke {
            enabled: true,
            width: shape.stroke_width * scale,
            color: srgba(shape.stroke.unwrap_or(Color::WHITE)),
            align: StrokeAlign::Inside,
            gradient: shape.stroke_gradient.as_ref().map(markup_gradient).unwrap_or_default(),
            ..default()
        };
    }
    if let Some((reach, colour)) = shape.glow {
        out.glow = ShapeGlow { enabled: true, size: reach * scale, color: srgba(colour) };
    }
    if let Some((offset, blur, colour)) = shape.shadow {
        out.shadow = ShapeShadow {
            enabled: true,
            offset: Vec2::new(offset.x, -offset.y) * scale,
            blur: blur * scale,
            color: srgba(colour),
            inset: false,
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unplaced_stops_spread_between_their_neighbours() {
        let colours = [Color::BLACK, Color::WHITE, Color::BLACK, Color::WHITE];
        let got = stops(colours.into_iter(), &[None, None, Some(0.8), None]);
        let at: Vec<f32> = got.iter().map(|s| s.position).collect();
        assert_eq!(at.len(), 4);
        assert!((at[0] - 0.0).abs() < 1e-5);
        assert!((at[1] - 0.4).abs() < 1e-5);
        assert!((at[2] - 0.8).abs() < 1e-5);
        assert!((at[3] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_box_lands_where_bevy_ui_put_it_with_y_turned_over() {
        // A box centred 100 right and 40 down from the viewport's corner.
        let world = Affine2::from_translation(Vec2::new(100.0, 40.0));
        let t = world_transform(world, Vec2::ZERO, 0.5);
        assert_eq!(t.translation, Vec3::new(100.0, -40.0, 0.5));
        // A part 10 below the centre, in the box's y-down pixels, is lower.
        let t = world_transform(world, Vec2::new(0.0, 10.0), 0.0);
        assert_eq!(t.translation.y, -50.0);
    }

    fn sign_at(at: Vec3) -> Sign {
        let canvas = crate::game_ui::UiCanvas {
            reference_width: 800.0,
            reference_height: 400.0,
            render_space: "world".into(),
            render_mode: "mesh".into(),
            ..default()
        };
        Sign::of((&canvas, &GlobalTransform::from_translation(at)), 99).expect("a finite sign")
    }

    fn layers_of(rects: &[Rect]) -> Vec<u32> {
        let bounds = rects.iter().fold(rects[0], |b, r| b.union(*r));
        let (mut placed, mut cells) = (Vec::new(), Vec::new());
        assign_layers(bounds, rects.iter().copied(), &mut placed, &mut cells).iter().map(|(_, l)| *l).collect()
    }

    /// A grid of cells, each a background with a label on it, stays two
    /// layers deep however many rows it has: only overlap lifts a box.
    #[test]
    fn a_grid_lies_flat_and_only_overlap_lifts_a_box() {
        let mut rects = vec![Rect::new(0.0, -2000.0, 1200.0, 0.0)];
        for row in 0..20 {
            for col in 0..4 {
                let at = Vec2::new(col as f32 * 300.0, -(row as f32 + 1.0) * 100.0);
                let cell = Rect::from_corners(at, at + Vec2::new(300.0, 100.0));
                rects.push(cell);
                rects.push(Rect::from_center_size(cell.center(), Vec2::new(200.0, 30.0)));
            }
        }
        let layers = layers_of(&rects);
        assert_eq!(layers[0], 0, "the backdrop");
        assert!(layers[1..].chunks(2).all(|p| p == [1, 2]), "every cell and label, top row or bottom: {layers:?}");
    }

    /// A box drawn later over another, such as an open dropdown, goes above
    /// everything it covers, however deep.
    #[test]
    fn a_box_drawn_over_a_stack_goes_above_all_of_it() {
        let rects = [
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Rect::new(10.0, 10.0, 90.0, 90.0),
            Rect::new(20.0, 20.0, 80.0, 80.0),
            Rect::new(200.0, 0.0, 300.0, 100.0),
            // A popup across both stacks.
            Rect::new(50.0, 40.0, 250.0, 60.0),
        ];
        assert_eq!(layers_of(&rects), [0, 1, 2, 0, 3]);
    }

    #[test]
    fn a_box_on_a_sign_lies_on_the_sign_centred_and_y_up() {
        let sign = sign_at(Vec3::new(5.0, 2.0, 0.0));
        let per_px = crate::game_ui::world_panel::canvas_size(&crate::game_ui::UiCanvas {
            reference_width: 800.0,
            reference_height: 400.0,
            ..default()
        }) / Vec2::new(800.0, 400.0);
        // The layout's centre is the sign's.
        let (global, _) = sign.place(&world_transform(Affine2::from_translation(Vec2::new(400.0, 200.0)), Vec2::ZERO, 0.0));
        assert!((global.translation() - Vec3::new(5.0, 2.0, 0.0)).length() < 1e-5);
        // The top-left corner is up and to the left.
        let (global, _) = sign.place(&world_transform(Affine2::IDENTITY, Vec2::ZERO, 0.0));
        let expected = Vec3::new(5.0 - 400.0 * per_px.x, 2.0 + 200.0 * per_px.y, 0.0);
        assert!((global.translation() - expected).length() < 1e-5);
    }

    #[test]
    fn every_part_on_a_sign_sorts_from_its_centre_in_stacking_order() {
        let sign = sign_at(Vec3::new(0.0, 1.0, -3.0));
        let low = world_transform(Affine2::from_translation(Vec2::new(30.0, 20.0)), Vec2::ZERO, 0.2);
        // The low box's text, and a box drawn over both.
        let text = world_transform(Affine2::from_translation(Vec2::new(30.0, 20.0)), Vec2::ZERO, 0.2 + Role::Text.depth());
        let high = world_transform(Affine2::from_translation(Vec2::new(700.0, 350.0)), Vec2::ZERO, 0.4);
        let placed = [sign.place(&low), sign.place(&text), sign.place(&high)];
        // All measured from the sign's centre, wherever they are on it.
        for (global, sort) in placed {
            let at = global.transform_point(sort.sort_point);
            assert!((at - Vec3::new(0.0, 1.0, -3.0)).length() < 1e-4, "{at}");
        }
        let [(_, low), (_, text), (_, high)] = placed;
        assert!(low.sort_bias < text.sort_bias, "a box's text sorts after it");
        assert!(text.sort_bias < high.sort_bias, "a box above the text sorts after it, and covers it");
        assert!(high.sort_bias < 0.0, "nothing sorts in front of the sign's centre by its bias alone");
    }

    #[test]
    fn every_part_of_a_lit_sign_is_lit() {
        let canvas = crate::game_ui::UiCanvas {
            render_space: "world".into(),
            render_mode: "mesh".into(),
            lit: true,
            ..default()
        };
        let flat = world_transform(Affine2::IDENTITY, Vec2::ZERO, 0.0);
        let lit = Sign::of((&canvas, &GlobalTransform::IDENTITY), 1).expect("a finite sign");
        assert!(lit.place(&flat).1.lit);
        assert!(!sign_at(Vec3::ZERO).place(&flat).1.lit, "unlit unless asked");
    }

    #[test]
    fn a_clip_on_a_sign_is_in_the_parts_own_frame() {
        let flat = world_transform(Affine2::from_translation(Vec2::new(100.0, 50.0)), Vec2::ZERO, 0.0);
        // A clip given in the layout's y-up pixels, around the box's centre.
        let clip = Sign::clip_in_frame(&flat, Rect::new(90.0, -60.0, 110.0, -40.0));
        assert_eq!(clip, Rect::new(-10.0, -10.0, 10.0, 10.0));
    }

    #[test]
    fn only_the_rounded_boxs_own_clip_is_rounded() {
        let card = ClipMask { rect: Rect::new(0.0, 0.0, 400.0, 300.0), radius: 18.0, outline: None };
        // The card's own rectangle, give or take bevy_ui's pixel rounding.
        assert_eq!(card.cut_for(Rect::new(0.4, -0.3, 400.0, 300.6)).radius, 18.0);
        // A scrolled list inside the card clips tighter, and stays square.
        assert_eq!(card.cut_for(Rect::new(20.0, 20.0, 380.0, 200.0)), ClipCut::default());
    }

    #[test]
    fn a_shaped_box_masks_its_contents_to_its_outline_in_the_world() {
        let hexagon = Shape2d {
            kind: Shape2dKind::RegularPolygon,
            sides: 6,
            size: Vec2::new(100.0, 100.0),
            ..default()
        };
        // A box centred at (300, 200) in the layout, y down.
        let world = Affine2::from_translation(Vec2::new(300.0, 200.0));
        let placed = world_transform(world, Vec2::ZERO, 0.0);
        let outline: Vec<Vec2> =
            hexagon.outline().iter().map(|p| placed.transform_point(p.extend(0.0)).truncate()).collect();
        // Round the box's centre in the 2D world, y up.
        let centre = outline.iter().copied().sum::<Vec2>() / outline.len() as f32;
        assert!((centre - Vec2::new(300.0, -200.0)).length() < 1.0, "centred on the box, got {centre}");
        let mask = ClipMask {
            rect: Rect::new(250.0, -250.0, 350.0, -150.0),
            radius: 0.0,
            outline: Some(std::sync::Arc::new(outline.clone())),
        };
        let cut = mask.cut_for(Rect::new(250.0, -250.0, 350.0, -150.0));
        assert_eq!(cut.outline.as_deref(), Some(&outline));
    }

    #[test]
    fn a_scaled_box_keeps_its_scale() {
        let world = Affine2::from_scale_angle_translation(Vec2::splat(0.5), 0.0, Vec2::new(10.0, 10.0));
        let t = world_transform(world, Vec2::ZERO, 0.0);
        assert!((t.scale.x - 0.5).abs() < 1e-5 && (t.scale.y - 0.5).abs() < 1e-5);
    }

    #[test]
    fn uneven_corners_are_kept_each_and_an_outline_grows_only_the_round_ones() {
        let mut computed = ComputedNode::default();
        computed.border_radius.top_left = Vec2::splat(12.0);
        computed.border_radius.top_right = Vec2::splat(12.0);
        assert_eq!(corners(&computed, 0.0), Some(Vec4::new(12.0, 12.0, 0.0, 0.0)));
        assert_eq!(corners(&computed, 2.0), Some(Vec4::new(14.0, 14.0, 0.0, 0.0)));
        // All four alike is one radius, and no `corners`.
        computed.border_radius.bottom_right = Vec2::splat(12.0);
        computed.border_radius.bottom_left = Vec2::splat(12.0);
        assert_eq!(corners(&computed, 0.0), None);
        assert_eq!(box_rect(&computed, Vec2::splat(50.0)).corner_radius, 12.0);
    }

    #[test]
    fn inset_shadows_follow_the_ones_behind_in_the_room_left() {
        let style = |y: f32| bevy::ui::ShadowStyle {
            color: Color::BLACK,
            x_offset: Val::Px(0.0),
            y_offset: Val::Px(y),
            spread_radius: Val::ZERO,
            blur_radius: Val::Px(8.0),
        };
        let mut shape = Shape2d::default();
        add_inset_shadows(&mut shape, &[style(2.0)], Vec2::splat(100.0), 2.0);
        // Alone, it is the shape's own shadow, in physical pixels, y up.
        assert!(shape.shadow.inset && shape.shadow.enabled);
        assert_eq!((shape.shadow.offset, shape.shadow.blur), (Vec2::new(0.0, -4.0), 16.0));
        // Behind a full list there is no room, and it is left out.
        shape.shadow.inset = false;
        shape.more_shadows = vec![ShapeShadow { enabled: true, ..default() }; MAX_SHADOWS - 1];
        add_inset_shadows(&mut shape, &[style(2.0)], Vec2::splat(100.0), 2.0);
        assert!(shape.shadows().all(|s| !s.inset));
    }

    #[test]
    fn a_stretched_image_starts_at_the_top_left_corner() {
        let mut shape = Shape2d::default();
        stretch_image(&mut shape, Vec2::new(200.0, 100.0));
        // The shape's u at its left edge and v at its top edge are 0.
        let u = (-100.0 + shape.texture_offset.x) / shape.texture_size.x;
        let v = -(50.0 + shape.texture_offset.y) / shape.texture_size.y;
        assert!(u.abs() < 1e-5 && v.abs() < 1e-5);
    }

    /// A 64 by 32 picture, and the assets `place_image` reads.
    fn picture() -> (Assets<Image>, Assets<TextureAtlasLayout>, Handle<Image>) {
        use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
        let mut images = Assets::<Image>::default();
        let size = Extent3d { width: 64, height: 32, depth_or_array_layers: 1 };
        let image = Image::new_fill(
            size,
            TextureDimension::D2,
            &[0, 0, 0, 255],
            TextureFormat::Rgba8Unorm,
            bevy::asset::RenderAssetUsages::default(),
        );
        let handle = images.add(image);
        (images, Assets::default(), handle)
    }

    #[test]
    fn a_whole_picture_needs_no_region_and_no_loaded_image() {
        let mut shape = Shape2d::default();
        let image = ImageNode::new(Handle::default());
        let placed = place_image(&mut shape, &image, &Assets::default(), &Assets::default(), Vec2::splat(10.0), 1.0);
        assert_eq!(placed, Some(None));
    }

    #[test]
    fn a_sprite_sheet_frame_shows_its_cell_and_a_flip_turns_it_round() {
        let (images, mut layouts, handle) = picture();
        let layout = layouts.add(TextureAtlasLayout::from_grid(UVec2::new(16, 16), 4, 2, None, None));
        let mut image = ImageNode::from_atlas_image(handle, TextureAtlas { layout, index: 5 });
        let mut shape = Shape2d::default();
        let region = place_image(&mut shape, &image, &images, &layouts, Vec2::splat(32.0), 1.0).unwrap().unwrap();
        // Cell 5 is the second row's second cell: texels 16..32 across, 16..32 down.
        assert_eq!(region.uv_start, Vec2::new(0.25, 0.5));
        assert_eq!(region.uv_end, Vec2::new(0.5, 1.0));

        image.flip_x = true;
        let region = place_image(&mut shape, &image, &images, &layouts, Vec2::splat(32.0), 1.0).unwrap().unwrap();
        assert_eq!(region.uv_start, Vec2::new(0.5, 0.5));
        assert_eq!(region.uv_end, Vec2::new(0.25, 1.0));
    }

    #[test]
    fn a_picture_still_loading_is_not_drawn_when_its_size_is_needed() {
        let mut image = ImageNode::new(Handle::default());
        image.rect = Some(Rect::new(0.0, 0.0, 8.0, 8.0));
        let placed = place_image(&mut Shape2d::default(), &image, &Assets::default(), &Assets::default(), Vec2::ONE, 1.0);
        assert_eq!(placed, None);
    }

    #[test]
    fn slice_borders_scale_as_bevy_ui_draws_them() {
        let (images, layouts, handle) = picture();
        let slicer = bevy::sprite::TextureSlicer {
            border: bevy::sprite::BorderRect::all(8.0),
            center_scale_mode: bevy::sprite::SliceScaleMode::Tile { stretch_value: 1.0 },
            ..default()
        };
        let image = ImageNode::new(handle).with_mode(NodeImageMode::Sliced(slicer));
        let mut shape = Shape2d::default();
        // A box larger than the picture both ways: corners at full size,
        // doubled for a scale factor of 2.
        let region = place_image(&mut shape, &image, &images, &layouts, Vec2::new(400.0, 200.0), 2.0).unwrap().unwrap();
        let slice = region.slice.unwrap();
        assert_eq!(slice.border, Vec4::splat(16.0));
        assert_eq!(slice.border_uv, Vec4::new(8.0 / 64.0, 8.0 / 32.0, 8.0 / 64.0, 8.0 / 32.0));
        assert_eq!(slice.sides_repeat, Vec2::ZERO, "the sides stretch");
        // The middle is 48 by 16 texels, repeated at that size in logical pixels.
        assert_eq!(slice.center_repeat, Vec2::new(96.0, 32.0));

        // A box half the picture's width shrinks the corners with it.
        let region = place_image(&mut shape, &image, &images, &layouts, Vec2::new(32.0, 64.0), 1.0).unwrap().unwrap();
        assert_eq!(region.slice.unwrap().border, Vec4::splat(4.0));
    }

    #[test]
    fn a_tiled_picture_repeats_at_its_own_size_along_the_tiled_axis() {
        let (images, layouts, handle) = picture();
        let image = ImageNode::new(handle).with_mode(NodeImageMode::Tiled { tile_x: true, tile_y: false, stretch_value: 0.5 });
        let mut shape = Shape2d::default();
        place_image(&mut shape, &image, &images, &layouts, Vec2::new(300.0, 90.0), 2.0).unwrap();
        assert_eq!(shape.texture_size, Vec2::new(64.0, 90.0));
    }

    #[test]
    fn a_one_row_selection_is_fully_round_and_stacked_rows_meet_square() {
        let row = Rect::new(10.0, 0.0, 90.0, 20.0);
        assert_eq!(selection_radius(&[row], 0, 0.25), 5.0);
        // Two rows sharing their left edge: those corners are square.
        let below = Rect::new(10.0, 20.0, 50.0, 40.0);
        assert_eq!(selection_radius(&[row, below], 0, 0.25), 0.0);
        // A radius past half the height is held at half.
        assert_eq!(selection_radius(&[row], 0, 2.0), 10.0);
    }

    /// A picture stands inside its box's border and padding, keeps its
    /// proportions in `Auto`, and takes the border's inner curve.
    #[test]
    fn a_picture_fits_inside_the_border_and_keeps_its_shape() {
        let computed = ComputedNode {
            size: Vec2::new(200.0, 120.0),
            border: BorderRect::all(4.0),
            padding: BorderRect { min_inset: Vec2::new(6.0, 0.0), max_inset: Vec2::ZERO },
            border_radius: ResolvedBorderRadius {
                top_left: Vec2::splat(20.0),
                top_right: Vec2::splat(20.0),
                bottom_right: Vec2::splat(20.0),
                bottom_left: Vec2::splat(20.0),
            },
            ..default()
        };
        let image = ImageNode { visual_box: bevy::ui::VisualBox::ContentBox, ..default() };
        // A 16:9 picture in a content box 186 by 112: as wide as it can be.
        let (frame, radii) = image_frame(&computed, &image, Some(Vec2::new(1600.0, 900.0)));
        assert!((frame.width() - 186.0).abs() < 1e-3 && (frame.height() - 186.0 * 9.0 / 16.0).abs() < 1e-3);
        // Shifted right by the left padding, centred top to bottom.
        assert!((frame.center() - Vec2::new(3.0, 0.0)).length() < 1e-3);
        // 20 less the 10 the left edge stands in at the left corners; the
        // right ones stand in 4 across and more down, by the letterbox gap.
        assert!((radii.x - 10.0).abs() < 1e-3 && radii.y < 16.0 + 1e-3);
        // Stretched, it fills the content box.
        let stretch = ImageNode { image_mode: NodeImageMode::Stretch, ..image.clone() };
        let (frame, _) = image_frame(&computed, &stretch, Some(Vec2::new(1600.0, 900.0)));
        assert_eq!(frame.size(), Vec2::new(186.0, 112.0));
        // The border box ignores both.
        let whole = ImageNode { visual_box: bevy::ui::VisualBox::BorderBox, ..stretch };
        assert_eq!(image_frame(&computed, &whole, None).0.size(), Vec2::new(200.0, 120.0));
    }

    /// A field 200 by 40 with nothing inset: its content box's top-left is
    /// (-100, -20) from its centre.
    fn field_parts(layout: &TextLayoutInfo, focused: bool, scroll: Vec2) -> Vec<Want> {
        let computed = ComputedNode { size: Vec2::new(200.0, 40.0), ..default() };
        let mut field = EditableText::default();
        field.viewport.offset = scroll;
        let style = TextCursorStyle::default();
        let mut out = Vec::new();
        field_wants(&computed, &field, layout, &style, TextReadWriteMode::Editable, Color::WHITE, focused, &mut out);
        out
    }

    #[test]
    fn a_field_draws_its_selection_and_caret_where_bevy_text_laid_them_scrolled() {
        let layout = TextLayoutInfo {
            selection_rects: vec![Rect::new(0.0, 0.0, 40.0, 20.0)],
            cursor: Some((true, Rect::new(40.0, 0.0, 42.0, 20.0))),
            ..default()
        };
        let parts = field_parts(&layout, true, Vec2::new(10.0, 0.0));
        let roles: Vec<Role> = parts.iter().map(|p| p.role).collect();
        assert_eq!(roles, vec![Role::Selection(0), Role::Caret]);
        assert!(parts.iter().all(|p| p.in_field));
        // (-100, -20) to the content box, back 10 for the scroll, then the
        // selection's centre (20, 10).
        assert_eq!(parts[0].offset, Vec2::new(-90.0, -10.0));
        assert_eq!(parts[0].shape.as_ref().unwrap().size, Vec2::new(40.0, 20.0));
        assert_eq!(parts[1].offset, Vec2::new(-69.0, -10.0));
        // Focused, the selection takes the focused colour.
        assert_eq!(parts[0].shape.as_ref().unwrap().color, srgba(TextCursorStyle::default().selection_color));
    }

    #[test]
    fn a_blinked_off_caret_keeps_its_part_in_no_colour() {
        let layout = TextLayoutInfo { cursor: Some((false, Rect::new(0.0, 0.0, 2.0, 20.0))), ..default() };
        let parts = field_parts(&layout, false, Vec2::ZERO);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].shape.as_ref().unwrap().color[3], 0.0);
    }
}

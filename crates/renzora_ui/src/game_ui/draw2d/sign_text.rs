//! A box's text on a world canvas in mesh mode: bevy_ui's own laid-out
//! glyphs, as a mesh lying on the sign in the 3D scene.
//!
//! On a sign, `paint` places each box's hidden text entity exactly as it
//! places the box's shapes: at the text's depth in the box's gap in the
//! stacking order, marked [`ShapeIn3d`] with the sign's centre to sort from
//! and a bias in that order. This gives it a mesh: one quad per glyph, cut
//! from the very font atlas bevy_ui rasterised the glyph into, where bevy_ui
//! placed it, in the colour [`glyph_passes`] picks for it (the same walk the 2D
//! sprites take). Weight, letter spacing, wrapping, alignment, a shadow and
//! a field's placeholder all carry over because nothing is laid out twice.
//!
//! Text sorts and hides like the box parts around it: over its own box, under
//! a box stacked above it.
//!
//! A text set in several sizes or fonts spans several atlas pages, and a mesh
//! samples one texture: the first page is the text entity's own mesh, and each
//! further page a child mesh of it.
//!
//! The mesh is rebuilt only when something it is made from changes (see
//! [`SignTextBuilt`]), and rewritten in place: a new mesh asset is not on the
//! GPU yet the frame it is made, so swapping one in blinked the text out.

use std::hash::{Hash, Hasher};

use bevy::asset::{AssetId, RenderAssetUsages};
use bevy::camera::visibility::{NoFrustumCulling, RenderLayers};
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::text::{PositionedGlyph, TextColor};

use renzora_scene_api::HideInHierarchy;
use renzora_ui_api::shape::{centre_mesh_on, ShapeClip, ShapeIn3d};

use super::paint::{PaintSet, UiDrawProxyOf};
use super::text::{glyph_passes, TextBoxes, UiTextProxy};
use super::{DrawnIn3d, GameUiDrawSet};

/// On a sign's text entity: a hash of everything its glyph meshes were last
/// built from. A frame that hashes the same touches nothing.
#[derive(Component)]
pub(crate) struct SignTextBuilt(u64);

/// A child of a sign's text entity holding the glyphs from one further atlas
/// page (see the module docs).
#[derive(Component)]
struct SignTextPage;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        PostUpdate,
        build_sign_text.in_set(GameUiDrawSet).after(PaintSet).run_if(any_with_component::<DrawnIn3d>),
    )
    .add_observer(on_left_sign);
}

/// The glyphs from one atlas page, as a mesh's attributes.
struct Page {
    atlas: AssetId<Image>,
    positions: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colours: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Page {
    fn into_mesh(self, sort_point: Vec3) -> Mesh {
        let normals = vec![[0.0, 0.0, 1.0]; self.positions.len()];
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colours);
        mesh.insert_indices(Indices::U32(self.indices));
        centre_mesh_on(&mut mesh, sort_point);
        mesh
    }
}

/// The material every glyph page is drawn with: the atlas, tinted per glyph
/// by its vertex colour, blended like the sign's shapes, and lit as they are
/// (a matte card) or not at all.
fn glyph_material(atlas: Handle<Image>, in_3d: &ShapeIn3d) -> StandardMaterial {
    StandardMaterial {
        base_color_texture: Some(atlas),
        unlit: !in_3d.lit,
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.0,
        alpha_mode: AlphaMode::Blend,
        double_sided: true,
        cull_mode: None,
        fog_enabled: false,
        // Sorting only: bevy takes a whole number of this for the depth
        // test's bias, and every bias on a sign is a fraction below zero.
        depth_bias: in_3d.sort_bias,
        ..default()
    }
}

type SignTexts<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static UiDrawProxyOf,
        &'static ShapeIn3d,
        Option<&'static ShapeClip>,
        Option<&'static SignTextBuilt>,
        Option<&'static Mesh3d>,
        Option<&'static MeshMaterial3d<StandardMaterial>>,
        Option<&'static Children>,
        &'static RenderLayers,
    ),
    With<UiTextProxy>,
>;

#[allow(clippy::too_many_arguments)]
fn build_sign_text(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    texts: SignTexts,
    boxes: TextBoxes,
    colours: Query<&TextColor>,
    pages: Query<(), With<SignTextPage>>,
    mut built: Local<Vec<Page>>,
) {
    for (proxy, of, in_3d, clip, last, mesh, material, children, layers) in &texts {
        let Ok(item) = boxes.get(of.0) else { continue };
        // A box with no size draws no text, as on a screen canvas (`text`). A
        // box hidden by `display: none` is laid out at zero size in its
        // parent's corner but keeps its glyphs, and the proxy's visibility
        // only catches up a frame later, so its text flashed in that corner
        // on the frame it hid. The record goes too, so it is built afresh
        // when the box shows again.
        if item.0.is_empty() {
            if last.is_some() {
                commands.entity(proxy).remove::<(Mesh3d, SignTextBuilt)>();
                for child in children.into_iter().flatten() {
                    if pages.contains(*child) {
                        commands.entity(*child).despawn();
                    }
                }
            }
            continue;
        }
        let own_colour = colours.get(of.0).map_or(Color::WHITE, |c| c.0);
        let clip = clip.map(|c| c.0);

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        in_3d.sort_point.to_array().map(f32::to_bits).hash(&mut hasher);
        in_3d.sort_bias.to_bits().hash(&mut hasher);
        in_3d.lit.hash(&mut hasher);
        clip.map(|c| [c.min, c.max].map(|v| v.to_array().map(f32::to_bits))).hash(&mut hasher);
        // Hashed in a pass of its own, before any geometry is made. Building
        // the glyph quads alongside the hash made every text on every sign
        // rebuild its vertex lists each frame only to throw them away when
        // the hash matched, which was nearly always: 1,400 allocations a
        // frame for one sign of widgets.
        glyph_passes(item, own_colour, |e| colours.get(e).ok().map(|c| c.0), |pass, colour_of| {
            pass.shift.to_array().map(f32::to_bits).hash(&mut hasher);
            for glyph in pass.glyphs {
                hash_glyph(&mut hasher, glyph, colour_of(glyph));
            }
        });
        let hash = hasher.finish();
        if last.is_some_and(|l| l.0 == hash) {
            continue;
        }
        built.clear();
        let mut ready = true;
        glyph_passes(item, own_colour, |e| colours.get(e).ok().map(|c| c.0), |pass, colour_of| {
            for glyph in pass.glyphs {
                let colour = colour_of(glyph);
                ready &= add_glyph(&mut built, &images, pass.shift, pass.nudge, glyph, colour, clip);
            }
        });
        if !ready {
            // An atlas not loaded yet: tried again next frame.
            continue;
        }

        let mut drained = built.drain(..);
        let first = drained.next();
        // The text's own page, rewritten in place when it already has one.
        match first {
            Some(page) => {
                let atlas = images.get_strong_handle(page.atlas);
                let new_mesh = page.into_mesh(in_3d.sort_point);
                let mut ec = commands.entity(proxy);
                match mesh.filter(|m| meshes.contains(&m.0)) {
                    Some(m) => {
                        if let Some(mut m) = meshes.get_mut(&m.0) {
                            *m = new_mesh;
                        }
                    }
                    None => {
                        ec.insert(Mesh3d(meshes.add(new_mesh)));
                    }
                }
                if let Some(wanted) = atlas.map(|a| glyph_material(a, in_3d)) {
                    match material.filter(|m| materials.contains(&m.0)) {
                        Some(m) => {
                            if let Some(mut m) = materials.get_mut(&m.0) {
                                *m = wanted;
                            }
                        }
                        None => {
                            ec.insert(MeshMaterial3d(materials.add(wanted)));
                        }
                    }
                }
            }
            None => {
                commands.entity(proxy).remove::<(Mesh3d, MeshMaterial3d<StandardMaterial>)>();
            }
        }
        // Further pages: rare, so rebuilt whole.
        for child in children.into_iter().flatten() {
            if pages.contains(*child) {
                commands.entity(*child).despawn();
            }
        }
        for page in drained {
            let Some(atlas) = images.get_strong_handle(page.atlas) else { continue };
            let new_mesh = page.into_mesh(in_3d.sort_point);
            commands.spawn((
                Mesh3d(meshes.add(new_mesh)),
                MeshMaterial3d(materials.add(glyph_material(atlas, in_3d))),
                Transform::IDENTITY,
                Visibility::Inherited,
                layers.clone(),
                NoFrustumCulling,
                HideInHierarchy,
                SignTextPage,
                ChildOf(proxy),
            ));
        }
        commands.entity(proxy).insert(SignTextBuilt(hash));
    }
}

fn hash_glyph(hasher: &mut impl Hasher, glyph: &PositionedGlyph, colour: LinearRgba) {
    glyph.position.to_array().map(f32::to_bits).hash(hasher);
    let rect = glyph.atlas_info.rect;
    [rect.min, rect.max].map(|v| v.to_array().map(f32::to_bits)).hash(hasher);
    glyph.atlas_info.texture.hash(hasher);
    colour.to_f32_array().map(f32::to_bits).hash(hasher);
}

/// Add one glyph's quad to the page of its atlas, in the text entity's frame
/// (the box's centre, y up, in the box's pixels). `false` when its atlas is
/// not loaded yet.
fn add_glyph(
    pages: &mut Vec<Page>,
    images: &Assets<Image>,
    shift: Vec2,
    nudge: f32,
    glyph: &PositionedGlyph,
    colour: LinearRgba,
    clip: Option<Rect>,
) -> bool {
    let info = &glyph.atlas_info;
    let Some(atlas) = images.get(info.texture) else {
        return false;
    };
    let size = info.rect.size();
    if size.x <= 0.0 || size.y <= 0.0 || colour.alpha <= 0.0 {
        return true;
    }
    // From the glyphs' frame (y down from the box's top-left) to the text
    // entity's (y up from the box's top-left, as `paint` places it).
    let centre = Vec2::new(shift.x + glyph.position.x, -(shift.y + glyph.position.y));
    let half = size * 0.5;
    // A glyph wholly outside the box's clip is left out; one straddling the
    // edge is drawn whole, as the 2D sprites do.
    if clip.is_some_and(|c| c.intersect(Rect::from_center_half_size(centre, half)).is_empty()) {
        return true;
    }
    let page = match pages.iter().position(|p| p.atlas == info.texture) {
        Some(i) => &mut pages[i],
        None => {
            pages.push(Page {
                atlas: info.texture,
                positions: Vec::new(),
                uvs: Vec::new(),
                colours: Vec::new(),
                indices: Vec::new(),
            });
            pages.last_mut().expect("just pushed")
        }
    };
    let atlas_size = atlas.size_f32();
    let uv_min = info.rect.min / atlas_size;
    let uv_max = info.rect.max / atlas_size;
    let base = page.positions.len() as u32;
    let (lo, hi) = (centre - half, centre + half);
    page.positions.extend([[lo.x, lo.y, nudge], [hi.x, lo.y, nudge], [hi.x, hi.y, nudge], [lo.x, hi.y, nudge]]);
    // The atlas is y down: the quad's bottom samples the rect's bottom.
    page.uvs.extend([[uv_min.x, uv_max.y], [uv_max.x, uv_max.y], [uv_max.x, uv_min.y], [uv_min.x, uv_min.y]]);
    page.colours.extend([colour.to_f32_array(); 4]);
    page.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    true
}

/// A text entity no longer on a sign (its canvas back to texture mode, or to
/// the screen) drops its meshes, or they would stay in the 3D scene.
fn on_left_sign(
    left: On<Remove<ShapeIn3d>>,
    texts: Query<Option<&Children>, With<UiTextProxy>>,
    pages: Query<(), With<SignTextPage>>,
    mut commands: Commands,
) {
    let Ok(children) = texts.get(left.entity) else { return };
    for child in children.into_iter().flatten() {
        if pages.contains(*child) {
            commands.entity(*child).try_despawn();
        }
    }
    if let Ok(mut ec) = commands.get_entity(left.entity) {
        ec.try_remove::<(Mesh3d, MeshMaterial3d<StandardMaterial>, SignTextBuilt)>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    use bevy::text::GlyphAtlasInfo;

    fn atlas(images: &mut Assets<Image>) -> AssetId<Image> {
        let image = Image::new_fill(
            Extent3d { width: 100, height: 50, depth_or_array_layers: 1 },
            TextureDimension::D2,
            &[255, 255, 255, 255],
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        images.add(image).id()
    }

    fn glyph(texture: AssetId<Image>, position: Vec2, rect: Rect) -> PositionedGlyph {
        PositionedGlyph {
            position,
            atlas_info: GlyphAtlasInfo { texture, rect, offset: Vec2::ZERO, is_alpha_mask: true },
            section_index: 0,
            line_index: 0,
        }
    }

    #[test]
    fn a_glyph_lies_where_bevy_ui_placed_it_y_up_and_samples_its_own_atlas_rect() {
        let mut images = Assets::<Image>::default();
        let texture = atlas(&mut images);
        let mut pages = Vec::new();
        // 10 by 20 pixels, its centre 15 across and 10 down the content box,
        // which starts 5 in from the box's top-left.
        let g = glyph(texture, Vec2::new(15.0, 10.0), Rect::new(20.0, 10.0, 30.0, 30.0));
        assert!(add_glyph(&mut pages, &images, Vec2::splat(5.0), 0.0, &g, LinearRgba::RED, None));
        let page = &pages[0];
        assert_eq!(page.positions[0], [15.0, -25.0, 0.0], "bottom-left");
        assert_eq!(page.positions[2], [25.0, -5.0, 0.0], "top-right");
        assert_eq!(page.uvs[0], [0.2, 0.6], "the bottom-left samples the rect's bottom-left");
        assert_eq!(page.uvs[2], [0.3, 0.2]);
        assert_eq!(page.colours[0], LinearRgba::RED.to_f32_array());
    }

    #[test]
    fn glyphs_from_two_atlas_pages_make_two_meshes_and_a_clipped_one_none() {
        let mut images = Assets::<Image>::default();
        let (a, b) = (atlas(&mut images), atlas(&mut images));
        let rect = Rect::new(0.0, 0.0, 4.0, 4.0);
        let mut pages = Vec::new();
        for g in [glyph(a, Vec2::new(2.0, 2.0), rect), glyph(b, Vec2::new(8.0, 2.0), rect), glyph(a, Vec2::new(14.0, 2.0), rect)] {
            assert!(add_glyph(&mut pages, &images, Vec2::ZERO, 0.0, &g, LinearRgba::WHITE, None));
        }
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].positions.len(), 8, "both glyphs from the first page in one mesh");
        // Wholly outside a clip around the first glyph.
        let clip = Some(Rect::new(0.0, -4.0, 4.0, 0.0));
        let mut clipped = Vec::new();
        assert!(add_glyph(&mut clipped, &images, Vec2::ZERO, 0.0, &glyph(a, Vec2::new(14.0, 2.0), rect), LinearRgba::WHITE, clip));
        assert!(clipped.is_empty());
    }

    #[test]
    fn a_glyph_whose_atlas_is_not_loaded_asks_to_be_tried_again() {
        let images = Assets::<Image>::default();
        let g = glyph(AssetId::default(), Vec2::ZERO, Rect::new(0.0, 0.0, 4.0, 4.0));
        assert!(!add_glyph(&mut Vec::new(), &images, Vec2::ZERO, 0.0, &g, LinearRgba::WHITE, None));
    }
}

//! Frosted glass: a camera keeps a blurred copy of what another camera drew
//! (a [`BackdropCapture`]), and its [`ShapeBackdrop`] shapes lay their fill
//! over it.
//!
//! The copy is taken from the source camera's own main texture, not from the
//! window: a window's texture can only be drawn into, while a camera's main
//! texture can be read, and when the capturing camera runs (after its source,
//! one schedule after another) it holds the source's finished picture,
//! tonemapped and post-processed. That is the picture the window shows,
//! before the final copy onto it.
//!
//! Mip 0 is a plain copy, the camera's own size: what a shape with a blend mode
//! against the game (`mix_blend_mode="multiply game"`) reads, sharp. The blur
//! is a chain of halvings below it, each through a 13-tap filter
//! (`backdrop.wesl`): mip 1 half the camera's size, each mip after it half
//! again and a wider blur. A shape samples the mip its blur asks for, so shapes
//! with different blurs share one chain, and the halvings cost about a third
//! of the copy however wide the blur.
//!
//! The capture runs on the capturing camera before its main pass, and only on
//! a camera that has a [`BackdropCapture`]: game UI gives one to a draw
//! camera only while one of its shapes reads a backdrop.

use bevy::core_pipeline::schedule::{Core2d, Core2dSystems};
use bevy::core_pipeline::FullscreenShader;
use bevy::image::{ImageSampler, ImageSamplerDescriptor};
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState,
    ColorWrites, Extent3d, FilterMode, FragmentState, LoadOp, Operations, PipelineCache, RenderPassColorAttachment,
    RenderPassDescriptor, RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, StoreOp,
    TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::sync_world::{MainEntity, RenderEntity};
use bevy::render::texture::GpuImage;
use bevy::render::view::ViewTarget;
use bevy::render::{Extract, ExtractSchedule, RenderApp, RenderStartup};
use bevy::shader::Shader;

use renzora_ui_api::shape::{BackdropCapture, ShapeBackdrop};

const SHADER: &str = "embedded://renzora_shape_2d/backdrop.wesl";

/// How many mips the chain holds at most: the copy, then halvings to mip 7, a
/// 128th of the camera's size, a blur of about 128 pixels, wider than any
/// glass wants.
const MAX_LEVELS: u32 = 8;

/// The blurred copy is kept in a float format, so a source drawn in HDR loses
/// nothing and the chain's averaging does not band.
const FORMAT: TextureFormat = TextureFormat::Rgba16Float;

pub(crate) fn register(app: &mut App) {
    bevy::asset::embedded_asset!(app, "backdrop.wesl");
    schedule_main(app);
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .add_systems(RenderStartup, init_pipeline)
        .add_systems(ExtractSchedule, extract_captures)
        .add_systems(Core2d, capture.in_set(Core2dSystems::Prepass));
}

/// The main-world half. In `Last`, ordered against nothing: it reads cameras'
/// sizes, which the camera update has worked out by then, and a glass shape
/// it marks changed is rebuilt by the next frame's shape pass, a frame's wait
/// that only a resize pays. Ordering it in `PostUpdate` after the camera
/// update and before the shape build was a cycle in the full engine, where
/// transform propagation runs ahead of the camera update and the shape build
/// ahead of propagation: the schedule could not be built, and the app showed
/// a grey window.
fn schedule_main(app: &mut App) {
    app.add_systems(Last, size_backdrops);
}

/// How big the chain is for a camera `viewport` physical pixels across, and
/// how many mips it has.
pub fn chain_size(viewport: UVec2) -> (UVec2, u32) {
    let size = viewport.max(UVec2::ONE);
    let levels = (32 - size.min_element().leading_zeros()).clamp(1, MAX_LEVELS);
    (size, levels)
}

/// The image a capture writes into, for a camera `size` and `levels` deep:
/// drawn into and read on the GPU only.
fn chain_image(size: UVec2, levels: u32) -> Image {
    let mut image = Image {
        data: None,
        texture_descriptor: TextureDescriptor {
            label: Some("ui_backdrop"),
            size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
            mip_level_count: levels,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: FORMAT,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        asset_usage: bevy::asset::RenderAssetUsages::RENDER_WORLD,
        ..default()
    };
    // Blended between mips as well as within one, so a blur between two
    // mips' is a blend of both.
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
    image
}

/// Make each capture's image, and remake it when its camera changes size.
/// A remade image is a new texture, so the glass drawing from it is rebuilt to
/// bind the new one.
fn size_backdrops(
    cameras: Query<(&Camera, &BackdropCapture)>,
    mut images: ResMut<Assets<Image>>,
    mut glass: Query<&mut ShapeBackdrop>,
) {
    for (camera, capture) in &cameras {
        let Some(viewport) = camera.physical_viewport_size() else { continue };
        let (size, levels) = chain_size(viewport);
        let current = images.get(capture.image.id()).map(|i| (i.size(), i.texture_descriptor.mip_level_count));
        if current == Some((size, levels)) {
            continue;
        }
        let _ = images.insert(capture.image.id(), chain_image(size, levels));
        for mut shape in &mut glass {
            if shape.image == capture.image {
                shape.set_changed();
            }
        }
    }
}

/// On a camera's render-world entity: capture `source` (a main-world camera)
/// into `image` before drawing.
#[derive(Component, Clone)]
struct ExtractedCapture {
    source: Entity,
    image: AssetId<Image>,
}

fn extract_captures(mut commands: Commands, cameras: Extract<Query<(RenderEntity, Option<&BackdropCapture>), With<Camera>>>) {
    for (entity, capture) in &cameras {
        let Ok(mut ec) = commands.get_entity(entity) else { continue };
        match capture {
            Some(c) => {
                ec.insert(ExtractedCapture { source: c.source, image: c.image.id() });
            }
            None => {
                ec.remove::<ExtractedCapture>();
            }
        }
    }
}

#[derive(Resource)]
struct BackdropPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    /// Mip 0: the source as it is.
    copy: CachedRenderPipelineId,
    /// Every mip after: a filtered halving of the one before.
    pipeline: CachedRenderPipelineId,
}

fn init_pipeline(
    mut commands: Commands,
    device: Res<RenderDevice>,
    fullscreen: Res<FullscreenShader>,
    assets: Res<AssetServer>,
    cache: Res<PipelineCache>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "ui_backdrop_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (texture_2d(TextureSampleType::Float { filterable: true }), sampler(SamplerBindingType::Filtering)),
        ),
    );
    let sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("ui_backdrop_sampler"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    let shader: Handle<Shader> = assets.load(SHADER);
    let step = |entry: &'static str| {
        cache.queue_render_pipeline(RenderPipelineDescriptor {
            label: Some("ui_backdrop".into()),
            layout: vec![layout.clone()],
            vertex: fullscreen.to_vertex_state(),
            fragment: Some(FragmentState {
                shader: shader.clone(),
                entry_point: Some(entry.into()),
                targets: vec![Some(ColorTargetState { format: FORMAT, blend: None, write_mask: ColorWrites::ALL })],
                ..default()
            }),
            ..default()
        })
    };
    let (copy, pipeline) = (step("copy"), step("fragment"));
    commands.insert_resource(BackdropPipeline { layout, sampler, copy, pipeline });
}

/// Build the chain from the source's picture, before this camera draws.
fn capture(
    view: ViewQuery<&ExtractedCapture>,
    sources: Query<(&MainEntity, &ViewTarget)>,
    images: Res<RenderAssets<GpuImage>>,
    backdrop: Option<Res<BackdropPipeline>>,
    cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let capture = view.into_inner();
    let Some(backdrop) = backdrop else { return };
    let (Some(copy), Some(halve)) =
        (cache.get_render_pipeline(backdrop.copy), cache.get_render_pipeline(backdrop.pipeline))
    else {
        return;
    };
    let Some(chain) = images.get(capture.image) else { return };
    // A source that drew nothing this frame (switched off, or gone) has no
    // picture: the glass keeps the last one.
    let Some((_, source)) = sources.iter().find(|(main, _)| main.id() == capture.source) else { return };
    let layout = cache.get_bind_group_layout(&backdrop.layout);

    let mut input = source.main_texture_view().clone();
    for level in 0..chain.texture_descriptor.mip_level_count {
        let output = chain.texture.create_view(&TextureViewDescriptor {
            label: Some("ui_backdrop_mip"),
            base_mip_level: level,
            mip_level_count: Some(1),
            ..default()
        });
        let bind_group =
            ctx.render_device().create_bind_group(None, &layout, &BindGroupEntries::sequential((&input, &backdrop.sampler)));
        {
            let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
                label: Some("ui_backdrop"),
                color_attachments: &[Some(RenderPassColorAttachment {
                    view: &output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(if level == 0 { copy } else { halve });
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        input = output;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With the order the full engine has (the shape build before transform
    /// propagation, propagation before the camera update), the schedules
    /// still build. They once did not, and the app opened to a grey window.
    #[test]
    fn the_backdrop_systems_make_no_cycle_with_the_engines_order() {
        use bevy::ecs::schedule::ScheduleLabel;
        use bevy::transform::TransformSystems;
        let mut app = App::new();
        app.configure_sets(PostUpdate, crate::ShapeBuildSet.before(TransformSystems::Propagate))
            .configure_sets(PostUpdate, TransformSystems::Propagate.before(bevy::camera::CameraUpdateSystems))
            .add_systems(PostUpdate, (|| {}).in_set(TransformSystems::Propagate))
            .add_systems(PostUpdate, (|| {}).in_set(bevy::camera::CameraUpdateSystems));
        crate::systems::register(&mut app);
        schedule_main(&mut app);
        // `schedule_scope`, not `resource_scope` over `Schedules`: initializing
        // a schedule inserts `Schedules` again, which Bevy refuses (a panic in
        // debug) while the resource is scoped out.
        let world = app.world_mut();
        for label in [PostUpdate.intern(), Last.intern()] {
            world.schedule_scope(label, |world, schedule| {
                schedule.initialize(world).unwrap_or_else(|e| panic!("{label:?} does not build: {e:?}"));
            });
        }
    }

    #[test]
    fn the_chain_is_the_cameras_size_and_stops_before_a_mip_would_vanish() {
        assert_eq!(chain_size(UVec2::new(1920, 1080)), (UVec2::new(1920, 1080), MAX_LEVELS));
        // 40 x 30: 30, 15, 7, 3, 1 is five mips.
        assert_eq!(chain_size(UVec2::new(40, 30)), (UVec2::new(40, 30), 5));
        assert_eq!(chain_size(UVec2::ZERO), (UVec2::ONE, 1));
    }
}

//! NV12 frames turned into colour on the GPU.
//!
//! A decoder's own format is NV12: a byte of brightness per pixel, then a
//! pair of colour bytes for each 2 by 2 block. Uploading that and converting
//! it here sends 1.5 bytes a pixel to the GPU where BGRA sends 4 (3 MB a 1080p
//! frame against 8), and spares the decoder the conversion before it hands a
//! frame over.
//!
//! The frame's image is drawn into, not written: it is made once per size
//! with no pixels (`converted_image`), each new frame's two planes are
//! uploaded into textures kept beside it, and a fullscreen pass converts them
//! into the image. So the image never changes in the main world, nothing is
//! extracted per frame, and everything that shows a video (a sprite, a UI
//! box, a mesh's material) reads it exactly as before.
//!
//! The pass runs at the start of the frame's rendering
//! (`RenderGraphSystems::Begin`), before any camera draws, so a frame is
//! shown the frame it arrives.

use std::num::NonZero;

use bevy::asset::RenderAssetUsages;
use bevy::core_pipeline::FullscreenShader;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer_sized};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferInitDescriptor, BufferUsages,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, Extent3d, FilterMode, FragmentState, LoadOp, Operations,
    Origin3d, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler,
    SamplerBindingType, SamplerDescriptor, ShaderStages, StoreOp, TexelCopyBufferLayout, TexelCopyTextureInfo,
    Texture, TextureAspect, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureView, TextureViewDescriptor,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue};
use bevy::render::texture::GpuImage;
use bevy::render::{ExtractSchedule, MainWorld, RenderApp, RenderStartup};
use bevy::shader::Shader;

use crate::decode::Yuv;

const SHADER: &str = "embedded://renzora_video/convert.wesl";

/// The format a converted frame is drawn in, the same as a BGRA frame's.
const FORMAT: TextureFormat = TextureFormat::Bgra8UnormSrgb;

/// How many frames an upload may wait for its image to reach the GPU before
/// it is let go: an image replaced before it got there never will.
const PATIENCE: u8 = 8;

/// One frame's planes, waiting to be converted into `image`.
pub(crate) struct Upload {
    pub image: AssetId<Image>,
    pub size: UVec2,
    /// `size.x * size.y` brightness bytes, then half as many colour bytes.
    pub bytes: Vec<u8>,
    pub colour: Yuv,
}

/// The frames decoded this frame, handed to the render world at extract.
#[derive(Resource, Default)]
pub(crate) struct Uploads(pub Vec<Upload>);

impl Uploads {
    /// Queue `upload`, replacing one for the same image that has not gone
    /// yet: only the newest frame is worth converting.
    pub fn push(&mut self, upload: Upload) {
        self.0.retain(|u| u.image != upload.image);
        self.0.push(upload);
    }
}

/// An image for NV12 frames of `size`: no pixels of its own, drawn into on
/// the GPU each frame. For the render world only, like a BGRA frame's.
pub(crate) fn converted_image(size: UVec2) -> Image {
    let mut image = Image::new_uninit(
        Extent3d { width: size.x.max(1), height: size.y.max(1), depth_or_array_layers: 1 },
        TextureDimension::D2,
        FORMAT,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage |= TextureUsages::RENDER_ATTACHMENT;
    image
}

/// Whether `image` is one made by [`converted_image`], drawn into rather than
/// written.
pub(crate) fn is_converted(image: &Image) -> bool {
    image.texture_descriptor.usage.contains(TextureUsages::RENDER_ATTACHMENT)
}

pub(crate) fn register(app: &mut App) {
    app.init_resource::<Uploads>();
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    bevy::asset::embedded_asset!(app, "convert.wesl");
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
    render_app
        .init_resource::<Pending>()
        .init_resource::<Planes>()
        .add_systems(RenderStartup, init_pipeline)
        .add_systems(ExtractSchedule, take_uploads)
        .add_systems(RenderGraph, convert.in_set(RenderGraphSystems::Begin));
}

/// Uploads in the render world, each with how many frames it has waited.
#[derive(Resource, Default)]
struct Pending(Vec<(Upload, u8)>);

/// Move this frame's uploads out of the main world: moved, not copied.
fn take_uploads(mut main: ResMut<MainWorld>, mut pending: ResMut<Pending>) {
    let Some(mut uploads) = main.get_resource_mut::<Uploads>() else { return };
    for upload in uploads.0.drain(..) {
        pending.0.retain(|(p, _)| p.image != upload.image);
        pending.0.push((upload, 0));
    }
}

/// The two planes' textures for one video image, kept while it lives.
struct PlaneTextures {
    size: UVec2,
    luma: Texture,
    chroma: Texture,
    luma_view: TextureView,
    chroma_view: TextureView,
}

impl PlaneTextures {
    fn new(device: &RenderDevice, size: UVec2) -> Self {
        let plane = |label: &'static str, format: TextureFormat, size: UVec2| {
            device.create_texture(&TextureDescriptor {
                label: Some(label),
                size: Extent3d { width: size.x, height: size.y, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let luma = plane("video_luma", TextureFormat::R8Unorm, size);
        let chroma = plane("video_chroma", TextureFormat::Rg8Unorm, size / 2);
        let luma_view = luma.create_view(&TextureViewDescriptor::default());
        let chroma_view = chroma.create_view(&TextureViewDescriptor::default());
        Self { size, luma, chroma, luma_view, chroma_view }
    }
}

#[derive(Resource, Default)]
struct Planes(HashMap<AssetId<Image>, PlaneTextures>);

#[derive(Resource)]
struct ConvertPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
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
        "video_convert_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer_sized(false, NonZero::new(16)),
            ),
        ),
    );
    // Linear, so the half-size colour plane is blended between its blocks
    // rather than drawn in 2 by 2 steps.
    let sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("video_convert_sampler"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });
    let shader: Handle<Shader> = assets.load(SHADER);
    let pipeline = cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("video_convert".into()),
        layout: vec![layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        fragment: Some(FragmentState {
            shader,
            targets: vec![Some(ColorTargetState { format: FORMAT, blend: None, write_mask: ColorWrites::ALL })],
            ..default()
        }),
        ..default()
    });
    commands.insert_resource(ConvertPipeline { layout, sampler, pipeline });
}

/// The shader's settings: `x` 1 for HD's matrix, `y` 1 for full range.
fn settings(colour: Yuv) -> [u8; 16] {
    let values = [f32::from(u8::from(colour.hd)), f32::from(u8::from(colour.full_range)), 0.0, 0.0];
    let mut bytes = [0u8; 16];
    for (i, v) in values.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_ne_bytes());
    }
    bytes
}

/// Upload each waiting frame's planes and convert them into its image.
fn convert(
    mut pending: ResMut<Pending>,
    mut planes: ResMut<Planes>,
    images: Res<RenderAssets<GpuImage>>,
    pipeline: Option<Res<ConvertPipeline>>,
    cache: Res<PipelineCache>,
    queue: Res<RenderQueue>,
    mut ctx: RenderContext,
) {
    // Planes for an image that has gone with it.
    planes.0.retain(|id, _| images.get(*id).is_some());
    if pending.0.is_empty() {
        return;
    }
    let Some(pipeline) = pipeline else { return };
    let Some(render_pipeline) = cache.get_render_pipeline(pipeline.pipeline) else { return };
    let layout = cache.get_bind_group_layout(&pipeline.layout);
    let waiting = std::mem::take(&mut pending.0);
    for (upload, age) in waiting {
        let size = upload.size;
        let fits = upload.bytes.len() == (size.x * size.y * 3 / 2) as usize && size.x >= 2 && size.y >= 2;
        let Some(target) = images.get(upload.image).filter(|_| fits) else {
            if fits && age < PATIENCE {
                pending.0.push((upload, age + 1));
            }
            continue;
        };
        let made = target.texture_descriptor.size;
        if UVec2::new(made.width, made.height) != size {
            // The image was remade at another size; this frame was for the
            // old one.
            continue;
        }
        let device = ctx.render_device().clone();
        let textures = planes.0.entry(upload.image).or_insert_with(|| PlaneTextures::new(&device, size));
        if textures.size != size {
            *textures = PlaneTextures::new(&device, size);
        }
        let luma_bytes = (size.x * size.y) as usize;
        let write = |texture: &Texture, bytes: &[u8], extent: UVec2, row_bytes: u32| {
            queue.write_texture(
                TexelCopyTextureInfo { texture, mip_level: 0, origin: Origin3d::ZERO, aspect: TextureAspect::All },
                bytes,
                TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row_bytes), rows_per_image: Some(extent.y) },
                Extent3d { width: extent.x, height: extent.y, depth_or_array_layers: 1 },
            );
        };
        // Brightness: a byte a pixel. Colour: two bytes per 2 by 2 block, so
        // a row of the colour plane is as many bytes as a row of pixels.
        write(&textures.luma, &upload.bytes[..luma_bytes], size, size.x);
        write(&textures.chroma, &upload.bytes[luma_bytes..], size / 2, size.x);
        let settings = device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("video_convert_settings"),
            contents: &settings(upload.colour),
            usage: BufferUsages::UNIFORM,
        });
        let bind_group = device.create_bind_group(
            None,
            &layout,
            &BindGroupEntries::sequential((
                &textures.luma_view,
                &textures.chroma_view,
                &pipeline.sampler,
                settings.as_entire_binding(),
            )),
        );
        let mut pass = ctx.command_encoder().begin_render_pass(&RenderPassDescriptor {
            label: Some("video_convert"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &target.texture_view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations { load: LoadOp::Clear(Default::default()), store: StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(render_pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_frame_for_an_image_waits() {
        let mut uploads = Uploads::default();
        let colour = Yuv { hd: true, full_range: false };
        let id = AssetId::<Image>::default();
        for n in 0..3u8 {
            uploads.push(Upload { image: id, size: UVec2::splat(2), bytes: vec![n; 6], colour });
        }
        assert_eq!(uploads.0.len(), 1);
        assert_eq!(uploads.0[0].bytes[0], 2);
    }

    #[test]
    fn a_converted_image_is_drawn_into_and_has_no_pixels() {
        let image = converted_image(UVec2::new(1920, 1080));
        assert!(is_converted(&image) && image.data.is_none());
        assert!(image.texture_descriptor.usage.contains(TextureUsages::TEXTURE_BINDING));
        assert!(!is_converted(&Image::default()));
    }

    #[test]
    fn the_settings_say_which_matrix_and_range() {
        let s = settings(Yuv { hd: true, full_range: false });
        assert_eq!(f32::from_ne_bytes(s[0..4].try_into().unwrap()), 1.0);
        assert_eq!(f32::from_ne_bytes(s[4..8].try_into().unwrap()), 0.0);
    }
}

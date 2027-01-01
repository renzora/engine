//! Per-view state: the visibility buffer, the material-depth buffer, the list
//! of clusters that survived culling and the two indirect draws that raster
//! them.

use std::collections::HashMap;

use bevy::camera::primitives::Frustum;
use bevy::camera::{Camera3d, MainPassResolutionOverride};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_resource::*;
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::texture::{CachedTexture, TextureCache};
use bevy::render::view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewUniforms};

use super::counts::{self, CountWanted};
use super::occlusion::{self, Occlusion, Pyramid, SeenFrom};
use super::pipelines::{CullParams, VgPipelines, TRANSPARENT_VG_BASE};
use super::scene::{layer_words, GpuScene, InView};
use super::tiles::Tiles;
use bevy::camera::visibility::RenderLayers;
use crate::attach::VirtualGeometrySettings;

/// The vertex count of one cluster draw: 128 triangles, whether or not the
/// cluster has that many.
const CLUSTER_VERTICES: u32 = 128 * 3;

/// Spacing of the per-bucket uniforms: the alignment every device accepts
/// for a dynamic uniform offset.
pub(crate) const BUCKET_STRIDE: u32 = 256;

#[derive(Component)]
pub(crate) struct VgView {
    pub visibility: CachedTexture,
    pub material_depth: CachedTexture,
    /// Where each material is on screen, and the draws that shade it there.
    pub tiles: Tiles,
    pub draws: Buffer,
    /// Indirect draws for the masked buckets, 16 bytes each.
    pub masked_draws: Buffer,
    /// The second draw, of what occlusion culling's first test hid wrongly.
    /// `None` while it is off.
    pub late: Option<Late>,
    /// Each bucket's first slot, at [`BUCKET_STRIDE`] intervals, bound with
    /// a dynamic offset per draw.
    pub buckets: Buffer,
    /// Workgroups for the cull dispatch, split over two dimensions once a
    /// scene has more than 65535 × 64 cluster pairs.
    pub dispatch: (u32, u32),
    /// How many masked buckets, and buckets in all, `masked_draws` and
    /// `buckets` hold. A draw past them is skipped rather than sent: a
    /// dynamic offset past the end of a buffer loses the GPU device.
    pub masked_count: u32,
    pub bucket_count: u32,
    /// Which materials and buckets have anything in this view to draw.
    pub in_view: InView,
}

/// Occlusion culling's half of a [`VgView`].
pub(crate) struct Late {
    pub draws: Buffer,
    pub masked_draws: Buffer,
    /// The list to test again, which starts with how many workgroups that is.
    pub retest: Buffer,
}

/// Occlusion culling's half of a [`VgViewBindGroups`].
pub(crate) struct LateGroups {
    pub cull: BindGroup,
    pub from_depth: BindGroup,
}

#[derive(Component)]
pub(crate) struct VgViewBindGroups {
    pub cull: BindGroup,
    pub late: Option<LateGroups>,
    pub raster_view: BindGroup,
    pub raster_scene: BindGroup,
    pub material_depth: BindGroup,
    pub shade: BindGroup,
    pub tiles: BindGroup,
    pub masked_scene: BindGroup,
    pub buckets: BindGroup,
    /// Group 2 of the transparent draws: Bevy's `Mesh` uniforms, the scene,
    /// and the bucket (with a dynamic offset per draw).
    pub transparent: BindGroup,
}

/// The buffers a view keeps from frame to frame, so the visible list is not
/// reallocated every frame.
struct ViewBuffers {
    visible: Buffer,
    capacity: u32,
    masked_room: u32,
    draws: Buffer,
    params: Buffer,
    tiles: Option<Tiles>,
    occlusion: Option<Occlusion>,
    counts: Buffer,
    /// How many instances `counts` has a bit for.
    counted: u32,
    /// How many pixels the view draws.
    area: u64,
}

#[derive(Resource, Default)]
pub(crate) struct VgViewBuffers(HashMap<Entity, ViewBuffers>);

impl VgViewBuffers {
    /// Every view's counts.
    pub fn counts(&self) -> impl Iterator<Item = &Buffer> {
        self.0.values().map(|v| &v.counts)
    }

    /// Those of the view drawing the most pixels: the game's, or the editor's
    /// viewport, rather than a preview's.
    pub fn largest_counts(&self) -> Option<&Buffer> {
        self.0.values().max_by_key(|v| v.area).map(|v| &v.counts)
    }

    /// The pyramid the view's materials are culled against.
    pub fn pyramid(&self, view: Entity) -> Option<&Pyramid> {
        self.0.get(&view)?.occlusion.as_ref().map(|o| &o.pyramid)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare(
    mut commands: Commands,
    gpu: Res<GpuScene>,
    settings: Option<Res<VirtualGeometrySettingsRender>>,
    mut buffers: ResMut<VgViewBuffers>,
    mut textures: ResMut<TextureCache>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    counting: Res<CountWanted>,
    mut views: Query<
        (
            Entity,
            &ExtractedCamera,
            &ExtractedView,
            &mut Camera3d,
            &Msaa,
            Option<&RenderLayers>,
            Option<&MainPassResolutionOverride>,
            // The one Bevy writes into the view uniform the cull pass reads.
            Option<&Frustum>,
        ),
        With<Camera3d>,
    >,
) {
    let lod_threshold = settings.as_ref().map_or(1.0, |s| s.lod_error_pixels);
    let occlude = settings.is_none_or(|s| s.occlusion) && !occlusion::switched_off() && occlusion::supported(&device);
    let mut seen = Vec::new();
    for (entity, camera, extracted, mut camera_3d, msaa, layers, resolution_override, frustum) in &mut views {
        // The visibility buffer holds one sample per pixel. Every editor and
        // game camera runs without MSAA; one that does not gets ordinary
        // rendering only, and converted meshes are not drawn in it.
        let size = camera.physical_target_size.filter(|s| s.x > 0 && s.y > 0);
        // A view on no layer any converted mesh is on (a thumbnail or preview
        // camera with a render layer of its own) has nothing to draw here; see
        // `InstanceList::layers`.
        let view_layers = layer_words(layers);
        let sees_any = (view_layers[0] & gpu.list.layers[0]) | (view_layers[1] & gpu.list.layers[1]) != 0;
        let (true, Some(size)) = (gpu.ready() && *msaa == Msaa::Off && sees_any, size) else {
            // The material lists go too. Each entry holds a material's bind
            // group, and a bind group keeps every texture it binds alive on
            // the GPU: they are rebuilt only for views that keep `VgView`, so
            // left here, the last scene's would stay on the camera with all
            // its textures after the scene closed.
            commands.entity(entity).remove::<(
                VgView,
                VgViewBindGroups,
                super::materials::VgViewMaterials,
                super::transparent::VgTransparentDraws,
            )>();
            continue;
        };
        seen.push(entity);
        // The pyramid is made from the view's depth. Bevy creates that after
        // this, with the uses asked for here.
        if occlude {
            camera_3d.depth_texture_usages.0 |= TextureUsages::TEXTURE_BINDING.bits();
        }

        let extent = Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        };
        let mut texture = |label: &'static str, format: TextureFormat, usage: TextureUsages| {
            textures.get(
                &device,
                TextureDescriptor {
                    label: Some(label),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
            )
        };
        let visibility = texture(
            "vg_visibility",
            TextureFormat::R32Uint,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING,
        );
        let material_depth = texture(
            "vg_material_depth",
            TextureFormat::Depth16Unorm,
            TextureUsages::RENDER_ATTACHMENT,
        );

        // Every pair could survive, so the list holds them all, then a region
        // for the masked buckets past it. Rounded up so a few models streaming
        // in do not reallocate it each frame.
        let list = &gpu.list;
        let capacity = list.pair_count.next_power_of_two().max(1024);
        let masked_room = if list.masked_total == 0 { 0 } else { list.masked_total.next_power_of_two() };
        let visible_size = (capacity as u64 + masked_room as u64) * 8;
        let entry = buffers.0.entry(entity).or_insert_with(|| ViewBuffers {
            visible: device.create_buffer(&BufferDescriptor {
                label: Some("vg_visible"),
                size: visible_size,
                usage: BufferUsages::STORAGE,
                mapped_at_creation: false,
            }),
            capacity,
            masked_room,
            draws: device.create_buffer(&BufferDescriptor {
                label: Some("vg_draws"),
                size: 32,
                usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            params: device.create_buffer(&BufferDescriptor {
                label: Some("vg_cull_params"),
                size: std::mem::size_of::<CullParams>() as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            tiles: None,
            occlusion: None,
            counts: counts::buffer(&device, list.instance_count()),
            counted: list.instance_count(),
            area: 0,
        });
        if entry.counted < list.instance_count() {
            entry.counted = list.instance_count().next_power_of_two();
            entry.counts = counts::buffer(&device, entry.counted);
        }
        if entry.capacity < capacity || entry.masked_room < masked_room {
            entry.capacity = entry.capacity.max(capacity);
            entry.masked_room = entry.masked_room.max(masked_room);
            entry.visible = device.create_buffer(&BufferDescriptor {
                label: Some("vg_visible"),
                size: (entry.capacity as u64 + entry.masked_room as u64) * 8,
                usage: BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
        }

        // One indirect draw per masked bucket, and where its slots start.
        // Rebuilt each frame: a handful of buckets, and their number changes
        // whenever a model with a new masked material appears.
        let buckets = list.bucket_count();
        let masked_init: Vec<u32> = std::iter::repeat_n([CLUSTER_VERTICES, 0, 0, 0], buckets)
            .flatten()
            .chain(std::iter::repeat_n(0, if buckets == 0 { 4 } else { 0 }))
            .collect();
        let masked_buffer = |label: &'static str| {
            device.create_buffer_with_data(&BufferInitDescriptor {
                label: Some(label),
                contents: bytemuck::cast_slice(&masked_init),
                usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
            })
        };
        let masked_draws = masked_buffer("vg_masked_draws");
        // Per bucket: its first absolute slot, then (transparent ones only)
        // its entry in the mesh uniforms.
        let mut bucket_bases = vec![0u8; buckets.max(1) * BUCKET_STRIDE as usize];
        let mesh_indices = std::iter::repeat_n(0, list.masked.len()).chain(list.transparent.iter().map(|t| t.mesh_index));
        for (i, (base, mesh_index)) in list.bucket_bases().zip(mesh_indices).enumerate() {
            let at = i * BUCKET_STRIDE as usize;
            bucket_bases[at..at + 4].copy_from_slice(&(entry.capacity + base).to_le_bytes());
            bucket_bases[at + 4..at + 8].copy_from_slice(&mesh_index.to_le_bytes());
        }
        let buckets = device.create_buffer_with_data(&BufferInitDescriptor {
            label: Some("vg_masked_buckets"),
            contents: &bucket_bases,
            usage: BufferUsages::UNIFORM,
        });
        // Written before the frame's commands run, so each frame's cull starts
        // from empty draws.
        let draws: [u32; 8] = [CLUSTER_VERTICES, 0, 0, 0, CLUSTER_VERTICES, 0, 0, 0];
        queue.write_buffer(&entry.draws, 0, bytemuck::cast_slice(&draws));
        // Kept up to date while it is off as well: `cull` binds the pyramid
        // and the list whether or not it uses them.
        let viewport = extracted.main_pass_viewport(resolution_override).as_vec4();
        entry.area = (viewport.z * viewport.w) as u64;
        let now = SeenFrom {
            view_from_world: extracted.world_from_view.to_matrix().inverse(),
            clip_from_view: extracted.clip_from_view,
            viewport,
        };
        let (kept, before) = Occlusion::prepare(entry.occlusion.take(), now, entry.capacity, &draws, &device, &queue);
        let late = occlude.then(|| Late {
            draws: kept.draws.clone(),
            masked_draws: masked_buffer("vg_late_masked_draws"),
            retest: kept.retest.clone(),
        });
        entry.occlusion = Some(kept);
        let mut flags = 0;
        if occlude && before.is_some() {
            flags |= occlusion::OCCLUSION;
        }
        if counting.0 {
            flags |= occlusion::COUNT;
        }
        let before = before.unwrap_or(now);
        let params = CullParams {
            pair_count: list.pair_count,
            instance_count: list.instance_count(),
            visible_capacity: entry.capacity,
            lod_threshold,
            view_layers,
            masked_offset: entry.capacity,
            flags,
            previous_view_from_world: before.view_from_world.to_cols_array_2d(),
            previous_clip_from_view: before.clip_from_view.to_cols_array_2d(),
            previous_viewport: before.viewport.to_array(),
            drawn: (viewport.xy() + viewport.zw()).as_uvec2().to_array(),
            _pad: [0; 2],
        };
        queue.write_buffer(&entry.params, 0, bytemuck::bytes_of(&params));

        let tiles = Tiles::prepare(entry.tiles.take(), camera, size, resolution_override, &gpu, &device, &queue);
        entry.tiles = Some(tiles.clone());

        let groups = list.pair_count.div_ceil(64);
        let x = groups.min(65535);
        let y = groups.div_ceil(x.max(1));
        commands.entity(entity).insert(VgView {
            visibility,
            material_depth,
            tiles,
            draws: entry.draws.clone(),
            masked_draws,
            late,
            buckets,
            dispatch: (x, y),
            masked_count: list.masked.len() as u32,
            bucket_count: list.bucket_count() as u32,
            in_view: list.in_view(view_layers, frustum),
        });
    }
    buffers.0.retain(|entity, _| seen.contains(entity));
}

pub(crate) fn prepare_bind_groups(
    mut commands: Commands,
    gpu: Res<GpuScene>,
    pipelines: Option<Res<VgPipelines>>,
    pipeline_cache: Res<PipelineCache>,
    mut buffers: ResMut<VgViewBuffers>,
    view_uniforms: Res<ViewUniforms>,
    device: Res<RenderDevice>,
    views: Query<(Entity, &VgView, Option<&ViewDepthStencilTexture>)>,
) {
    let (Some(pipelines), Some(view_binding)) = (pipelines, view_uniforms.uniforms.binding()) else {
        return;
    };
    let (
        Some(clusters),
        Some(indices),
        Some(positions),
        Some(attributes),
        Some(instances),
        Some(masked_bases),
        Some(skinned),
        Some(mesh_uniforms),
        Some(residency),
        Some(requests),
        Some(drawn),
    ) = (
        gpu.clusters.as_ref(),
        gpu.indices.as_ref(),
        gpu.positions.as_ref(),
        gpu.attributes.as_ref(),
        gpu.instances.as_ref(),
        gpu.masked_bases.as_ref(),
        gpu.skinned.as_ref(),
        gpu.mesh_uniforms.as_ref(),
        gpu.streaming.residency.as_ref(),
        gpu.streaming.requests.as_ref(),
        gpu.streaming.drawn.as_ref(),
    )
    else {
        return;
    };
    for (entity, view, depth) in &views {
        let Some(own) = buffers.0.get_mut(&entity) else {
            continue;
        };
        let layout = |d: &BindGroupLayoutDescriptor| pipeline_cache.get_bind_group_layout(d);
        let Some(occlusion) = own.occlusion.as_mut() else {
            continue;
        };
        let pyramid = &mut occlusion.pyramid;
        if pyramid.steps.is_empty() {
            pyramid.steps = pyramid
                .levels
                .windows(2)
                .map(|pair| {
                    device.create_bind_group(
                        "vg_pyramid_next",
                        &layout(&pipelines.pyramid_next_layout),
                        &BindGroupEntries::with_indices(((2, &pair[0].0), (3, &pair[1].0))),
                    )
                })
                .collect();
        }
        let late = view.late.as_ref().zip(depth).and_then(|(late, depth)| {
            // Without the use asked for in `prepare`, there is nothing to read.
            if !depth.texture().usage().contains(TextureUsages::TEXTURE_BINDING) {
                return None;
            }
            Some(LateGroups {
                cull: device.create_bind_group(
                    "vg_cull_late",
                    &layout(&pipelines.cull_late_layout),
                    &BindGroupEntries::with_indices((
                        (0, view_binding.clone()),
                        (1, own.params.as_entire_binding()),
                        (2, instances.as_entire_binding()),
                        (3, clusters.as_entire_binding()),
                        (4, own.visible.as_entire_binding()),
                        (5, late.draws.as_entire_binding()),
                        (6, masked_bases.as_entire_binding()),
                        (7, late.masked_draws.as_entire_binding()),
                        (11, &pyramid.sampled),
                        (13, late.retest.as_entire_binding()),
                        (14, own.counts.as_entire_binding()),
                    )),
                ),
                from_depth: device.create_bind_group(
                    "vg_pyramid_first",
                    &layout(&pipelines.pyramid_first_layout),
                    &BindGroupEntries::with_indices((
                        (0, own.params.as_entire_binding()),
                        (1, &depth.texture().create_view(&TextureViewDescriptor::default())),
                        (3, &pyramid.levels[0].0),
                    )),
                ),
            })
        });
        let cull = device.create_bind_group(
            "vg_cull",
            &layout(&pipelines.cull_layout),
            &BindGroupEntries::with_indices((
                (0, view_binding.clone()),
                (1, own.params.as_entire_binding()),
                (2, instances.as_entire_binding()),
                (3, clusters.as_entire_binding()),
                (4, own.visible.as_entire_binding()),
                (5, own.draws.as_entire_binding()),
                (6, masked_bases.as_entire_binding()),
                (7, view.masked_draws.as_entire_binding()),
                (8, residency.as_entire_binding()),
                (9, requests.as_entire_binding()),
                (10, drawn.as_entire_binding()),
                (11, &occlusion.pyramid.sampled),
                (12, occlusion.retest.as_entire_binding()),
                (14, own.counts.as_entire_binding()),
            )),
        );
        let masked_scene = device.create_bind_group(
            "vg_masked_scene",
            &layout(&pipelines.masked_scene_layout),
            &BindGroupEntries::with_indices((
                (1, own.visible.as_entire_binding()),
                (2, instances.as_entire_binding()),
                (3, clusters.as_entire_binding()),
                (4, indices.as_entire_binding()),
                (5, positions.as_entire_binding()),
                (6, attributes.as_entire_binding()),
                (7, skinned.as_entire_binding()),
            )),
        );
        let buckets = device.create_bind_group(
            "vg_masked_buckets",
            &layout(&pipelines.bucket_layout),
            &BindGroupEntries::single(BufferBinding {
                buffer: &view.buckets,
                offset: 0,
                size: std::num::NonZeroU64::new(4),
            }),
        );
        let raster_view = device.create_bind_group(
            "vg_raster_view",
            &layout(&pipelines.raster_view_layout),
            &BindGroupEntries::sequential((view_binding.clone(), own.params.as_entire_binding())),
        );
        let raster_scene = device.create_bind_group(
            "vg_raster_scene",
            &layout(&pipelines.raster_scene_layout),
            &BindGroupEntries::with_indices((
                (1, own.visible.as_entire_binding()),
                (2, instances.as_entire_binding()),
                (3, clusters.as_entire_binding()),
                (4, indices.as_entire_binding()),
                (5, positions.as_entire_binding()),
                (7, skinned.as_entire_binding()),
            )),
        );
        let material_depth = device.create_bind_group(
            "vg_material_depth",
            &layout(&pipelines.material_depth_layout),
            &BindGroupEntries::sequential((
                &view.visibility.default_view,
                own.visible.as_entire_binding(),
                instances.as_entire_binding(),
            )),
        );
        let shade = device.create_bind_group(
            "vg_shade",
            &layout(&pipelines.shade_layout),
            &BindGroupEntries::sequential((
                &view.visibility.default_view,
                own.visible.as_entire_binding(),
                instances.as_entire_binding(),
                clusters.as_entire_binding(),
                indices.as_entire_binding(),
                positions.as_entire_binding(),
                attributes.as_entire_binding(),
                skinned.as_entire_binding(),
                view.tiles.uniform.as_entire_binding(),
                view.tiles.listed.as_entire_binding(),
            )),
        );
        let tiles = device.create_bind_group(
            "vg_tiles",
            &layout(&pipelines.tiles_layout),
            &BindGroupEntries::sequential((
                view.tiles.uniform.as_entire_binding(),
                &view.visibility.default_view,
                own.visible.as_entire_binding(),
                instances.as_entire_binding(),
                view.tiles.marks.as_entire_binding(),
                view.tiles.listed.as_entire_binding(),
                view.tiles.draws.as_entire_binding(),
            )),
        );
        let base = TRANSPARENT_VG_BASE;
        let transparent = device.create_bind_group(
            "vg_transparent",
            &layout(&pipelines.transparent_layout),
            &BindGroupEntries::with_indices((
                (0, mesh_uniforms.as_entire_binding()),
                (base + 1, own.visible.as_entire_binding()),
                (base + 2, instances.as_entire_binding()),
                (base + 3, clusters.as_entire_binding()),
                (base + 4, indices.as_entire_binding()),
                (base + 5, positions.as_entire_binding()),
                (base + 6, attributes.as_entire_binding()),
                (base + 7, skinned.as_entire_binding()),
                (
                    base + 8,
                    BufferBinding {
                        buffer: &view.buckets,
                        offset: 0,
                        size: std::num::NonZeroU64::new(8),
                    },
                ),
            )),
        );
        commands.entity(entity).insert(VgViewBindGroups {
            transparent,
            cull,
            late,
            raster_view,
            raster_scene,
            material_depth,
            shade,
            tiles,
            masked_scene,
            buckets,
        });
    }
}

/// The parts of [`VirtualGeometrySettings`] the render world reads.
#[derive(Resource, Clone)]
pub(crate) struct VirtualGeometrySettingsRender {
    pub lod_error_pixels: f32,
    pub budget_bytes: u64,
    pub occlusion: bool,
}

/// While a ray tracer traces the full detail ([`renzora_render_api::TracedGeometryWanted`]),
/// virtual geometry draws its finest clusters too, whatever the project's LOD
/// threshold. A simplified level stays within a pixel of the full detail, but
/// that is not close enough for light: the tracer starts its rays from the
/// drawn surface and meets the traced one, and where the two parted by a
/// fraction of a pixel, curtain folds and grazing cabinet edges went black in
/// patches or let light through gaps. The finest clusters are the very
/// triangles `full_detail_mesh` builds the traced surface from, so the two
/// agree exactly. Clusters still stream and cull per view, so this costs
/// triangles drawn, never memory beyond what tracing already holds.
pub(crate) fn extract_settings(
    mut commands: Commands,
    settings: bevy::render::Extract<Option<Res<VirtualGeometrySettings>>>,
    traced: bevy::render::Extract<Option<Res<renzora_render_api::TracedGeometryWanted>>>,
) {
    if let Some(settings) = settings.as_ref() {
        commands.insert_resource(VirtualGeometrySettingsRender {
            lod_error_pixels: if traced.is_some() { 0.0 } else { settings.lod_error_pixels },
            budget_bytes: u64::from(settings.budget_mb) << 20,
            occlusion: settings.occlusion,
        });
    }
}

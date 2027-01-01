//! The pipelines that do not depend on a material: cull, raster and the
//! material-depth pass, plus every bind group layout the crate uses.

use bevy::core_pipeline::core_3d::CORE_3D_DEPTH_FORMAT;
use bevy::core_pipeline::FullscreenShader;
use bevy::prelude::*;
use bevy::render::render_resource::binding_types::{
    storage_buffer_read_only_sized, storage_buffer_sized, texture_2d, texture_depth_2d, texture_storage_2d,
    uniform_buffer, uniform_buffer_sized,
};
use bevy::render::render_resource::*;
use bevy::render::view::ViewUniform;
use bevy::shader::ShaderDefVal;

use super::tiles::TileParams;

#[derive(Resource)]
pub(crate) struct VgPipelines {
    pub cull: CachedComputePipelineId,
    /// Occlusion culling's second test, and the pyramid it reads.
    pub cull_late: CachedComputePipelineId,
    pub pyramid_first: CachedComputePipelineId,
    pub pyramid_next: CachedComputePipelineId,
    pub cull_late_layout: BindGroupLayoutDescriptor,
    pub pyramid_first_layout: BindGroupLayoutDescriptor,
    pub pyramid_next_layout: BindGroupLayoutDescriptor,
    pub skin: CachedComputePipelineId,
    pub skin_layout: BindGroupLayoutDescriptor,
    pub raster_single: CachedRenderPipelineId,
    pub raster_double: CachedRenderPipelineId,
    pub material_depth: CachedRenderPipelineId,
    /// The two halves of the material tiles (`tiles.rs`).
    pub mark_tiles: CachedComputePipelineId,
    pub list_tiles: CachedComputePipelineId,
    pub tiles_layout: BindGroupLayoutDescriptor,
    pub material_vertex: Handle<Shader>,
    pub standard_prepass: Handle<Shader>,
    pub raster_masked: Handle<Shader>,
    pub masked_scene_layout: BindGroupLayoutDescriptor,
    pub bucket_layout: BindGroupLayoutDescriptor,
    pub cull_layout: BindGroupLayoutDescriptor,
    pub raster_view_layout: BindGroupLayoutDescriptor,
    pub raster_scene_layout: BindGroupLayoutDescriptor,
    pub material_depth_layout: BindGroupLayoutDescriptor,
    /// Group 2 of every material pass: what `resolve.wesl` reads, then the
    /// tiles `material.wesl` draws.
    pub shade_layout: BindGroupLayoutDescriptor,
    /// Group 2 of the transparent draws (see `transparent.wesl`).
    pub transparent_layout: BindGroupLayoutDescriptor,
    pub transparent_vertex: Handle<Shader>,
}

/// The cull parameters, matching `VgCullParams`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct CullParams {
    pub pair_count: u32,
    pub instance_count: u32,
    pub visible_capacity: u32,
    pub lod_threshold: f32,
    pub view_layers: [u32; 2],
    pub masked_offset: u32,
    /// `occlusion::OCCLUSION` and `occlusion::COUNT`.
    pub flags: u32,
    pub previous_view_from_world: [[f32; 4]; 4],
    pub previous_clip_from_view: [[f32; 4]; 4],
    pub previous_viewport: [f32; 4],
    pub drawn: [u32; 2],
    pub _pad: [u32; 2],
}

/// Where the transparent pass starts the scene's bindings in group 2, past
/// Bevy's mesh bindings (0 for the `Mesh` uniforms, 9 for metadata), which
/// its material's fragment shader declares there.
pub(crate) const TRANSPARENT_VG_BASE: u32 = 100;

/// The shader defs that place `bindings.wesl` in bind group `group`, with its
/// bindings starting at `base`.
pub(crate) fn vg_bindings(group: u32, base: u32) -> [ShaderDefVal; 2] {
    [
        ShaderDefVal::UInt("VG_GROUP".into(), group),
        ShaderDefVal::UInt("VG_BASE".into(), base),
    ]
}

pub(crate) fn init(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    pipeline_cache: Res<PipelineCache>,
    fullscreen: Res<FullscreenShader>,
) {
    let read = || storage_buffer_read_only_sized(false, None);
    let params = || {
        uniform_buffer_sized(
            false,
            std::num::NonZeroU64::new(std::mem::size_of::<CullParams>() as u64),
        )
    };
    // Read with `textureLoad` only; `R32Float` cannot be filtered everywhere.
    let pyramid = || texture_2d(TextureSampleType::Float { filterable: false });
    let tile_params = || uniform_buffer_sized(false, std::num::NonZeroU64::new(size_of::<TileParams>() as u64));
    let written = || storage_buffer_sized(false, None);
    let cull_layout = BindGroupLayoutDescriptor::new(
        "vg_cull_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, uniform_buffer::<ViewUniform>(true)),
                (1, params()),
                (2, read()),
                (3, read()),
                (4, written()),
                (5, written()),
                (6, read()),
                (7, written()),
                // Residency, then the requested and drawn bits.
                (8, read()),
                (9, written()),
                (10, written()),
                // Last frame's depth pyramid, what it hides, and the counts.
                (11, pyramid()),
                (12, written()),
                (14, written()),
            ),
        ),
    );
    let cull_late_layout = BindGroupLayoutDescriptor::new(
        "vg_cull_late_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, uniform_buffer::<ViewUniform>(true)),
                (1, params()),
                (2, read()),
                (3, read()),
                (4, written()),
                (5, written()),
                (6, read()),
                (7, written()),
                (11, pyramid()),
                (13, read()),
                (14, written()),
            ),
        ),
    );
    let level = || texture_storage_2d(TextureFormat::R32Float, StorageTextureAccess::WriteOnly);
    let pyramid_first_layout = BindGroupLayoutDescriptor::new(
        "vg_pyramid_first_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            ((0, params()), (1, texture_depth_2d()), (3, level())),
        ),
    );
    let pyramid_next_layout = BindGroupLayoutDescriptor::new(
        "vg_pyramid_next_layout",
        &BindGroupLayoutEntries::with_indices(ShaderStages::COMPUTE, ((2, pyramid()), (3, level()))),
    );
    let skin_layout = BindGroupLayoutDescriptor::new(
        "vg_skin_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                uniform_buffer_sized(false, std::num::NonZeroU64::new(16)),
                read(),
                read(),
                read(),
                read(),
                read(),
                read(),
                storage_buffer_sized(false, None),
            ),
        ),
    );
    let masked_scene_layout = BindGroupLayoutDescriptor::new(
        "vg_masked_scene_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::VERTEX_FRAGMENT,
            (
                (1, read()),
                (2, read()),
                (3, read()),
                (4, read()),
                (5, read()),
                (6, read()),
                (7, read()),
            ),
        ),
    );
    let bucket_layout = BindGroupLayoutDescriptor::new(
        "vg_masked_bucket_layout",
        &BindGroupLayoutEntries::single(
            ShaderStages::VERTEX,
            uniform_buffer_sized(true, std::num::NonZeroU64::new(4)),
        ),
    );
    let raster_view_layout = BindGroupLayoutDescriptor::new(
        "vg_raster_view_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::VERTEX,
            (uniform_buffer::<ViewUniform>(true), params()),
        ),
    );
    let raster_scene_layout = BindGroupLayoutDescriptor::new(
        "vg_raster_scene_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::VERTEX,
            (
                (1, read()),
                (2, read()),
                (3, read()),
                (4, read()),
                (5, read()),
                (7, read()),
            ),
        ),
    );
    let material_depth_layout = BindGroupLayoutDescriptor::new(
        "vg_material_depth_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (texture_2d(TextureSampleType::Uint), read(), read()),
        ),
    );
    let shade_layout = BindGroupLayoutDescriptor::new(
        "vg_shade_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Uint),
                read(),
                read(),
                read(),
                read(),
                read(),
                read(),
                read(),
                tile_params().visibility(ShaderStages::VERTEX),
                read().visibility(ShaderStages::VERTEX),
            ),
        ),
    );
    let tiles_layout = BindGroupLayoutDescriptor::new(
        "vg_tiles_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                tile_params(),
                texture_2d(TextureSampleType::Uint),
                read(),
                read(),
                storage_buffer_sized(false, None),
                storage_buffer_sized(false, None),
                storage_buffer_sized(false, None),
            ),
        ),
    );

    let base = TRANSPARENT_VG_BASE;
    let transparent_layout = BindGroupLayoutDescriptor::new(
        "vg_transparent_layout",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::VERTEX_FRAGMENT,
            (
                (0, read()),
                (base + 1, read()),
                (base + 2, read()),
                (base + 3, read()),
                (base + 4, read()),
                (base + 5, read()),
                (base + 6, read()),
                (base + 7, read()),
                (base + 8, uniform_buffer_sized(true, std::num::NonZeroU64::new(8))),
            ),
        ),
    );

    // Embedded by the plugin (`lib.rs`), so the paths are the crate's.
    let shader = |name: &str| -> Handle<Shader> {
        asset_server.load(format!("embedded://renzora_virtual_geometry/shaders/{name}.wesl"))
    };
    let cull_shader = shader("cull");
    let raster_shader = shader("raster");
    let depth_shader = shader("material_depth");
    let material_vertex = shader("material");
    let standard_prepass = shader("standard_prepass");
    let raster_masked = shader("raster_masked");
    let transparent_vertex = shader("transparent");

    let cull = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("vg_cull".into()),
        layout: vec![cull_layout.clone()],
        shader: cull_shader.clone(),
        entry_point: Some("cull".into()),
        ..default()
    });
    let compute = |label: &'static str, layout: &BindGroupLayoutDescriptor, shader: &Handle<Shader>, entry: &'static str| {
        pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(label.into()),
            layout: vec![layout.clone()],
            shader: shader.clone(),
            entry_point: Some(entry.into()),
            ..default()
        })
    };
    let cull_late = compute("vg_cull_late", &cull_late_layout, &cull_shader, "cull_late");
    let pyramid_shader = shader("pyramid");
    let pyramid_first = compute("vg_pyramid_first", &pyramid_first_layout, &pyramid_shader, "from_depth");
    let pyramid_next = compute("vg_pyramid_next", &pyramid_next_layout, &pyramid_shader, "from_finer");
    let skin = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("vg_skin".into()),
        layout: vec![skin_layout.clone()],
        shader: shader("skin"),
        entry_point: Some("skin_vertices".into()),
        ..default()
    });

    let tiles_shader = shader("tiles");
    let [mark_tiles, list_tiles] = [("vg_mark_tiles", "mark"), ("vg_list_tiles", "list")].map(|(label, entry)| {
        pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(label.into()),
            layout: vec![tiles_layout.clone()],
            shader: tiles_shader.clone(),
            entry_point: Some(entry.into()),
            ..default()
        })
    });

    let raster = |double_sided: bool| {
        let mut defs = vg_bindings(1, 0).to_vec();
        if double_sided {
            defs.push("DOUBLE_SIDED".into());
        }
        RenderPipelineDescriptor {
            label: Some(if double_sided { "vg_raster_double" } else { "vg_raster_single" }.into()),
            layout: vec![raster_view_layout.clone(), raster_scene_layout.clone()],
            vertex: VertexState {
                shader: raster_shader.clone(),
                shader_defs: defs.clone(),
                ..default()
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                front_face: FrontFace::Ccw,
                cull_mode: if double_sided { None } else { Some(Face::Back) },
                ..default()
            },
            // The view's own depth buffer, written exactly as Bevy's prepass
            // would: reversed-z, nearest wins. Ordinary meshes drawn after
            // this test against it, so the two kinds of geometry occlude each
            // other correctly.
            depth_stencil: Some(DepthStencilState {
                format: CORE_3D_DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: default(),
                bias: default(),
            }),
            fragment: Some(FragmentState {
                shader: raster_shader.clone(),
                shader_defs: defs,
                targets: vec![Some(ColorTargetState {
                    format: TextureFormat::R32Uint,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
                ..default()
            }),
            ..default()
        }
    };
    let raster_single = pipeline_cache.queue_render_pipeline(raster(false));
    let raster_double = pipeline_cache.queue_render_pipeline(raster(true));

    let material_depth = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("vg_material_depth".into()),
        layout: vec![material_depth_layout.clone()],
        vertex: fullscreen.to_vertex_state(),
        depth_stencil: Some(DepthStencilState {
            format: TextureFormat::Depth16Unorm,
            depth_write_enabled: Some(true),
            depth_compare: Some(CompareFunction::Always),
            stencil: default(),
            bias: default(),
        }),
        fragment: Some(FragmentState {
            shader: depth_shader,
            shader_defs: vg_bindings(0, 0).to_vec(),
            targets: vec![],
            ..default()
        }),
        ..default()
    });

    commands.insert_resource(VgPipelines {
        cull,
        cull_late,
        pyramid_first,
        pyramid_next,
        cull_late_layout,
        pyramid_first_layout,
        pyramid_next_layout,
        skin,
        skin_layout,
        raster_single,
        raster_double,
        material_depth,
        mark_tiles,
        list_tiles,
        tiles_layout,
        material_vertex,
        standard_prepass,
        raster_masked,
        masked_scene_layout,
        bucket_layout,
        cull_layout,
        raster_view_layout,
        raster_scene_layout,
        material_depth_layout,
        shade_layout,
        transparent_layout,
        transparent_vertex,
    });
}

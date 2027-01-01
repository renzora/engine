//! Counting what the cull pass drew, for [`DrawnMeshes`].
//!
//! Only the GPU knows, so while someone asks, the cull pass counts into a small
//! buffer per view (`VgCounts` in `cull.wesl`). [`read_back`] copies the largest
//! view's out once the frame is submitted, and [`publish`] adds the ordinary
//! meshes, which are tested against the camera on the CPU.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use bevy::camera::primitives::{Aabb, Frustum};
use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use bevy::render::render_resource::{Buffer, BufferDescriptor, BufferUsages, CommandEncoderDescriptor, MapMode};
use bevy::render::renderer::{RenderDevice, RenderQueue};
use bevy::render::Extract;
use bevy::time::common_conditions::on_timer;
use renzora_render_api::DrawnMeshes;

use super::view::VgViewBuffers;
use crate::attach::VirtualGeometry;

/// Meshes, clusters drawn, clusters hidden and one unused, ahead of one bit per
/// instance that says it was counted.
const HEADER_WORDS: u64 = 4;

/// The buffer a view counts into, with room for `instances`.
pub(crate) fn buffer(device: &RenderDevice, instances: u32) -> Buffer {
    device.create_buffer(&BufferDescriptor {
        label: Some("vg_counts"),
        size: (HEADER_WORDS + u64::from(instances.div_ceil(32)).max(1)) * 4,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// The last counts read back, shared by the two worlds.
#[derive(Resource, Clone, Default)]
pub(crate) struct Latest(Arc<Mutex<Option<[u32; 4]>>>);

/// In the render world: whether to count.
#[derive(Resource, Default)]
pub(crate) struct CountWanted(pub bool);

/// The buffer a count is copied to, and whether it is still being read.
#[derive(Resource, Default)]
pub(crate) struct Staging {
    buffer: Option<Buffer>,
    busy: Arc<std::sync::atomic::AtomicBool>,
}

pub(crate) fn install(app: &mut App) {
    let latest = Latest::default();
    app.insert_resource(latest.clone())
        .init_resource::<DrawnMeshes>()
        .add_systems(
            Last,
            publish
                .run_if(|counts: Res<DrawnMeshes>| counts.wanted)
                .run_if(on_timer(Duration::from_millis(200))),
        );
    if let Some(render_app) = app.get_sub_app_mut(bevy::render::RenderApp) {
        render_app
            .insert_resource(latest)
            .init_resource::<CountWanted>()
            .init_resource::<Staging>();
    }
}

pub(crate) fn extract(mut wanted: ResMut<CountWanted>, counts: Extract<Option<Res<DrawnMeshes>>>) {
    wanted.0 = counts.as_ref().is_some_and(|c| c.wanted);
}

/// Between two frames, like the streaming feedback (`scene::read_back`): copy
/// the finished frame's counts out and start the next frame's from nothing.
pub(crate) fn read_back(
    wanted: Res<CountWanted>,
    views: Res<VgViewBuffers>,
    latest: Res<Latest>,
    mut staging: ResMut<Staging>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
) {
    use std::sync::atomic::Ordering;
    if !wanted.0 {
        return;
    }
    let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor {
        label: Some("vg_counts"),
    });
    let copy = views.largest_counts().filter(|_| !staging.busy.load(Ordering::Acquire));
    let target = staging
        .buffer
        .get_or_insert_with(|| {
            device.create_buffer(&BufferDescriptor {
                label: Some("vg_counts_staging"),
                size: HEADER_WORDS * 4,
                usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        })
        .clone();
    if let Some(counts) = copy {
        encoder.copy_buffer_to_buffer(counts, 0, &target, 0, HEADER_WORDS * 4);
    }
    for counts in views.counts() {
        encoder.clear_buffer(counts, 0, None);
    }
    queue.submit([encoder.finish()]);
    if copy.is_none() {
        return;
    }
    staging.busy.store(true, Ordering::Release);
    let (busy, latest, buffer) = (staging.busy.clone(), latest.0.clone(), target.clone());
    target.slice(..).map_async(MapMode::Read, move |mapped| {
        if mapped.is_ok() {
            if let Ok(data) = buffer.slice(..).get_mapped_range() {
                let words = bytemuck::cast_slice::<u8, u32>(&data);
                if let (Ok(mut latest), Ok(words)) = (latest.lock(), <[u32; 4]>::try_from(words)) {
                    *latest = Some(words);
                }
            }
            buffer.unmap();
        }
        busy.store(false, Ordering::Release);
    });
}

type Ordinary<'a> = (
    &'a InheritedVisibility,
    &'a GlobalTransform,
    Option<&'a Aabb>,
    Option<&'a RenderLayers>,
    Has<VirtualGeometry>,
);

fn publish(
    mut counts: ResMut<DrawnMeshes>,
    latest: Res<Latest>,
    cameras: Query<(&Camera, &Frustum, Option<&RenderLayers>), With<Camera3d>>,
    meshes: Query<Ordinary, With<Mesh3d>>,
) {
    let area = |camera: &Camera| camera.physical_viewport_size().map_or(0, |s| u64::from(s.x) * u64::from(s.y));
    let Some((_, frustum, camera_layers)) =
        cameras.iter().filter(|(c, ..)| c.is_active).max_by_key(|(c, ..)| area(c))
    else {
        return;
    };
    let camera_layers = camera_layers.unwrap_or_default();
    let (mut total, mut ordinary) = (0, 0);
    for (visible, transform, aabb, layers, virtual_geometry) in &meshes {
        total += 1;
        if virtual_geometry || !visible.get() || !camera_layers.intersects(layers.unwrap_or_default()) {
            continue;
        }
        // No bounds, no test: Bevy draws those wherever the camera looks.
        ordinary += u32::from(aabb.is_none_or(|aabb| frustum.intersects_obb(aabb, &transform.affine(), true, false)));
    }
    let [meshes, clusters_drawn, clusters_hidden, _] =
        latest.0.lock().ok().and_then(|l| *l).unwrap_or_default();
    counts.set_if_neq(DrawnMeshes {
        wanted: true,
        total,
        drawn: ordinary + meshes,
        clusters_drawn,
        clusters_hidden,
    });
}

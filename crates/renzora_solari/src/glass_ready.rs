//! Whether the pass that ray traces glass can run yet.
//!
//! A mesh handed to that pass is no longer drawn the ordinary way, and the
//! pass's shader takes many seconds to compile the first time a machine runs
//! it. Handed over at once, every window was missing until it had.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use bevy::prelude::*;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor};
use bevy::render::{Render, RenderApp, RenderSystems};

/// Shared by the two worlds. It stays set once it is: Solari queues these
/// pipelines once, and a shader edited while it runs keeps the old one in use.
#[derive(Resource, Clone, Default)]
pub(crate) struct GlassReady(Arc<AtomicBool>);

impl GlassReady {
    pub(crate) fn get(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

pub(crate) fn register(app: &mut App) {
    let ready = GlassReady::default();
    app.insert_resource(ready.clone());
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app
            .insert_resource(ready)
            .add_systems(Render, watch.in_set(RenderSystems::Cleanup).run_if(|ready: Res<GlassReady>| !ready.get()));
    }
}

/// Looked for by their labels (`init_solari_lighting_pipelines` in
/// `bevy_solari`), since their ids are private to it.
fn watch(ready: Res<GlassReady>, cache: Res<PipelineCache>) {
    let mut found = false;
    for pipeline in cache.pipelines() {
        let PipelineDescriptor::ComputePipelineDescriptor(descriptor) = &pipeline.descriptor else { continue };
        if !descriptor.label.as_ref().is_some_and(|label| label.starts_with("solari_see_through")) {
            continue;
        }
        if !matches!(pipeline.state, CachedPipelineState::Ok(_)) {
            return;
        }
        found = true;
    }
    if found {
        ready.0.store(true, Ordering::Relaxed);
    }
}

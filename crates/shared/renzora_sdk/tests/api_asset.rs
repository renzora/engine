//! Every path and example on docs/r1-alpha8/api/asset.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;
use renzora::bevy;

use renzora::assets::{
    AssetKindHandler, AssetKindHandlers, AssetLoads, HandlerLoad, LoadCommand, LoadProgress,
    LoadReadState, LoadState, LoadZone, LoadZoneTarget, SceneActivation,
};

mod loading_screen {
    use super::renzora;
    use renzora::bevy::prelude::*;
    use renzora::assets::{AssetLoads, SceneActivation};
    use renzora::ScriptCtx;

    fn update(ctx: &mut ScriptCtx) {
        let Some(mut loads) = ctx.get_resource_mut::<AssetLoads>() else { return };

        // First frame: ask for the next level, but do not switch to it yet.
        if loads.progress("level2").is_none() {
            loads.load_scene("level2", "scenes/level2.bsn", SceneActivation::Manual);
            loads.preload("ui_sounds", &["audio/ui/"]);
            return;
        }

        let percent = loads.fraction("level2") * 100.0;
        info!("loading level 2: {percent:.0}%");
        if loads.is_ready("level2") {
            loads.activate("level2");
        }
    }
}

mod zones {
    use super::renzora;
    use renzora::bevy::prelude::*;
    use renzora::assets::{LoadZone, LoadZoneTarget};

    fn setup(mut commands: Commands) {
        commands.spawn((Name::new("Player"), LoadZoneTarget, Transform::default()));
        commands.spawn((
            Name::new("CaveDoor"),
            Transform::from_xyz(40.0, 0.0, 0.0),
            LoadZone {
                paths: "scenes/cave.bsn, audio/cave/".into(),
                radius: 30.0,
                unload_radius: 45.0,
                ..default()
            },
        ));
    }
}

mod handlers {
    use super::renzora;
    use renzora::bevy::prelude::*;
    use renzora::assets::{AssetKindHandler, AssetKindHandlers, HandlerLoad};

    struct VoxelHandler;

    impl AssetKindHandler for VoxelHandler {
        fn handles(&self, ext: &str) -> bool { ext == "vox" }
        fn load(&self, _world: &mut World, path: &str) -> HandlerLoad {
            if path.is_empty() { HandlerLoad::Failed("no path".into()) } else { HandlerLoad::Loaded }
        }
        fn unload(&self, _world: &mut World, _path: &str) {}
    }

    fn register(app: &mut App) {
        app.world_mut()
            .get_resource_or_insert_with(AssetKindHandlers::default)
            .register(VoxelHandler);
    }
}

fn examples() {
    let mut loads = AssetLoads::default();
    loads.create("g");
    loads.append("g", &["a.png"]);
    loads.start("g");
    loads.pause("g");
    loads.resume("g");
    loads.stop("g");
    loads.unload("g");
    let _: Option<&LoadProgress> = loads.progress("g");
    let _: Vec<&str> = loads.groups().collect();
    let _: &Vec<(String, LoadCommand)> = &loads.commands;
    let _ = &loads.progress;
    let p = LoadProgress::default();
    let _ = (p.state, p.total, p.loaded, p.failed, p.total_bytes, p.loaded_bytes);
    let _ = (&p.current, &p.failures, p.elapsed, p.fraction(), p.is_ready());
    let _: &str = LoadState::Loading.name();
    let _ = [LoadState::Idle, LoadState::Loading, LoadState::Paused, LoadState::Stopped, LoadState::Ready, LoadState::Activated];
    let _ = [SceneActivation::WhenReady, SceneActivation::Manual];
    let _ = [
        LoadCommand::Create,
        LoadCommand::Append(vec![]),
        LoadCommand::Start,
        LoadCommand::Pause,
        LoadCommand::Resume,
        LoadCommand::Stop,
        LoadCommand::Unload,
        LoadCommand::Scene { path: String::new(), activation: SceneActivation::Manual },
        LoadCommand::Activate,
    ];
    let zone = LoadZone::default();
    let _ = (&zone.group, &zone.paths, zone.radius, zone.unload_radius);
    let _: Vec<String> = zone.path_list();
    let _: f32 = zone.effective_unload_radius();
    let handlers = AssetKindHandlers::default();
    let _: Option<usize> = handlers.for_extension("ogg");
    let _ = handlers.0.len();
    let read = LoadReadState::from_loads(&loads);
    let _ = (&read.fraction, &read.ready, &read.state, &read.loaded, &read.total, &read.failed);
}

#[test]
fn every_documented_path_resolves() {}

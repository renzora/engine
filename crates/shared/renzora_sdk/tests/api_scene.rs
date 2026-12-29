//! Every path and example on docs/r1-alpha9/api/scene.md, compiled. A failure here means the page needs the same change.
#![allow(unused_imports, dead_code, unused_variables)]
use renzora_sdk as renzora;

use renzora::bevy::prelude::*;

// Entity identity and names.
use renzora::{sanitize_id, unique_entity_name, unique_id, EntityGroup, SceneEntityId};

// Saving, the hierarchy and the editor.
use renzora::{
    BindName, EditorHidden, EditorLocked, EntityIcon, EntityLabelColor, HideInHierarchy, HierarchyOrder,
    Persistent, PickAsUnit, PickProxy, SelectionStop, SiblingIndex, NoSelectionBounds, AudioEmitting,
};

// Prefabs, scene instances and streaming.
use renzora::prefab::{prefab_bundle, spawn_prefab};
use renzora::{
    PartitionCell, PartitionCellPinned, SceneArrivalSet, SceneArriving, SceneInstance, StreamedContent, WorldPartition,
};

// Cameras.
use renzora::{
    CameraEffectsSeeded, CameraExposureState, CameraPreset, CameraPresets, CameraRenderResolution,
    DefaultCamera, EffectRouting, FollowNode, IsolatedCamera, ReflectionCamera, SceneCamera, SceneCameraOrbit, UiViewCamera,
    IMPORTED_CAMERA_EXTRAS_KEY,
};
use renzora::viewport_types::RenderResolution;

// Editor viewport cameras and redraw.
use renzora::{
    EditorCamera, EditorCamera2d, FallbackCameraLook, PrimaryViewportCamera, ViewportCamera, ViewportCamera2d,
    ViewportOverlayCamera, ViewportRedrawDemand, ViewportRedrawExempt, ViewportRedrawIdle,
};

// 2D.
use renzora::{
    DrawOrder2d, Node2d, PaintedTile, PickBounds2d, PickOutline2d, SpriteAtlasRegion, SpriteCustomSize, SpriteDrawMode,
    SpriteImagePath, SpriteLook, SpriteSheet, YSort,
};
use renzora::grid::{GridShape, TileGrid};

// Meshes, shapes and models.
use renzora::{
    EditedMesh, EditedMeshApplied, MakeBendable, MeshColor, MeshInstanceData, MeshLod, MeshPrimitive, ShapeEntry,
    ShapeRegistry, StandardGeometry, GaussianSplat,
};

// Materials coming in from imports, and shader recompiles.
use renzora::{AssetPathChanged, PbrAdvanced, PbrAlphaMode, PbrMaterialExtracted, ShaderCompileRequested};

// Rendering order, reflection probes, VR and world-space UI pointers.
use renzora::{ReflectionProbeSource, RenderPhase, VrPlayState, WorldUiPointerRay, WorldUiPointerSet, WorldUiPointers};

// Project bytes.
use renzora::{load_asset_bytes, set_asset_byte_loader};

// The older `core` paths.
use renzora::core::{components, entity_id, shapes, asset_bytes};
use renzora::core::SceneCamera as CoreSceneCamera;

fn spawn_named(world: &mut World) {
    let e = world.spawn(Transform::default()).id();
    let name = unique_entity_name(world, "Treasure Chest", e);
    world.entity_mut(e).insert(Name::new(name));
}

fn ids() {
    assert_eq!(sanitize_id("Player #2!"), "player_2");
    let taken = ["coin", "coin_1"];
    let id = unique_id("coin", |s| taken.contains(&s));
    assert_eq!(id, "coin_2");
}

fn prefabs(world: &mut World) {
    let coin = spawn_prefab(world, "prefabs/coin.bsn", Transform::from_xyz(0.0, 1.0, 0.0));
}

fn prefabs_in_commands(mut commands: Commands) {
    commands.spawn(prefab_bundle("prefabs/coin.bsn", Transform::default()));
}

fn camera_presets(mut cameras: Query<(&CameraPresets, &mut Transform), (With<SceneCamera>, Without<UiViewCamera>)>) {
    for (presets, mut transform) in &mut cameras {
        if let Some(p) = presets.get("overview") {
            *transform = p.to_transform();
        }
    }
}

fn mouse_to_tile(cursor_world: Vec2) -> IVec2 {
    let grid = TileGrid::isometric(32.0, 16.0);
    let cell = grid.cell_at(cursor_world);
    let centre = grid.cell_center(cell);
    cell
}

fn shapes_example(registry: Res<ShapeRegistry>, mut meshes: ResMut<Assets<Mesh>>) {
    if let Some(handle) = registry.create_mesh("cube", &mut meshes) {}
}

fn follow_renames(event: On<AssetPathChanged>, mut sprites: Query<&mut SpriteImagePath>) {
    for mut path in &mut sprites {
        if let Some(new) = event.rewrite(&path.0) {
            path.0 = new;
        }
    }
}

fn read_bytes() {
    if let Some(bytes) = load_asset_bytes("data/levels.json") {}
}

#[test]
fn every_documented_path_resolves() {}

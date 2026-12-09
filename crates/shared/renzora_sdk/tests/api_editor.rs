//! Every path and example on docs/r1-alpha8/api/editor.md, compiled. A failure here means the page needs the same change.
//!
//! The editor contract is only in `renzora` under its `editor` feature, so run
//! this with it on:
//!
//! ```sh
//! cargo test --profile dist -p renzora_sdk --features editor --test api_editor
//! ```
//!
//! The `#[derive(Inspectable)]` example is the one thing on the page not
//! expanded here. The derive names the contract `::renzora_editor_api` inside a
//! package called `renzora_*` (this test's package is `renzora_sdk`) and
//! `::renzora` everywhere else, and this package has neither name available in
//! that form. `manual_inspectable` below checks the trait and types it writes
//! instead.

#![cfg(feature = "editor")]
#![allow(unused_imports, dead_code, unused_variables)]

use renzora_sdk as renzora;

use renzora::bevy;
use renzora::bevy::prelude::*;
// Bevy's derives name `bevy_ecs` / `bevy_reflect` in a package with no `bevy`
// dependency of its own, which this one is. A plugin depends on `bevy` and
// needs neither line.
use renzora::bevy::ecs as bevy_ecs;
use renzora::bevy::reflect as bevy_reflect;

// Selection.
use renzora::EditorSelection;

// Inspector.
use renzora::{
    AppEditorExt, FieldDef, FieldType, FieldValue, InspectableComponent, InspectorEntry, InspectorRegistry,
    NativeInspectorDrawer, NativeInspectorRegistry,
};
use renzora::{
    bool_field, color_rgba_field, enum_u32_field, float_field, int_field, string_field, tuple_color_field,
    vec3_color_field,
};
use renzora::Inspectable;

// Spawning, starters, icons.
use renzora::{
    ComponentIconEntry, ComponentIconRegistry, EntityPreset, SceneStarter, SceneStarterRegistry, SpawnCategoryScope,
    SpawnRegistry,
};
use renzora::{place_shape_2d, Shape2dCatalogue, Shape2dDrag, Shape2dEntry};

// Viewport tools.
use renzora::{
    ActiveTool, EditorCommands, GizmoMode, ToolActivator, ToolActiveStyle, ToolEntry, ToolPredicate, ToolSection,
    ToolbarRegistry,
};

// Gizmo borrowing.
use renzora::GizmoTarget;

// Hierarchy.
use renzora::{
    place_above, place_above_selection, place_first_in, HierarchyExpandRequests, HierarchyFooterActivator,
    HierarchyFooterButton, HierarchyFooterPredicate, HierarchyFooterRegistry, HierarchyRenameRequest,
};

// Shortcuts.
use renzora::{shortcut_dispatch_system, ShortcutEntry, ShortcutHandler, ShortcutRegistry};
use renzora::keybindings::KeyBinding;

// Drag and drop.
use renzora::AssetDragPayload;

// Timeline bridge.
use renzora::{norm, ActiveTimeline, KeyframeRequest, KeyframeRequests};

// GPU passes.
use renzora::{GpuPassSource, GpuPassSourceRegistry};

// ── Examples, in page order ─────────────────────────────────────────────────

fn print_selection(selection: Res<EditorSelection>, names: Query<&Name>) {
    for entity in selection.get_all() {
        if let Ok(name) = names.get(entity) {
            info!("selected: {name}");
        }
    }
    if let Some(primary) = selection.get() {
        // The inspector shows this one.
    }
}

#[derive(Component, Default, Reflect)]
struct Hover {
    height: f32,
    enabled: bool,
    label: String,
    tint: Color,
    glow: Vec3,
    mode: u32,
    count: i32,
}

fn hover_inspector(app: &mut App) {
    app.register_inspector(InspectorEntry {
        type_id: "hover",
        display_name: "Hover",
        icon: "arrow-up",
        category: "physics",
        has_fn: |world, entity| world.get::<Hover>(entity).is_some(),
        add_fn: Some(|world, entity| {
            world.entity_mut(entity).insert(Hover::default());
        }),
        remove_fn: Some(|world, entity| {
            world.entity_mut(entity).remove::<Hover>();
        }),
        is_enabled_fn: None,
        set_enabled_fn: None,
        fields: vec![
            float_field!("Height", Hover, height, 0.05, 0.0, 20.0),
            bool_field!("Enabled", Hover, enabled),
            string_field!("Label", Hover, label),
            color_rgba_field!("Tint", Hover, tint),
            vec3_color_field!("Glow", Hover, glow),
            enum_u32_field!("Mode", Hover, mode, ["Bob", "Spin"]),
            int_field!("Count", Hover, count, i32, 1.0, 0.0, 100.0),
        ],
    })
    .inspector_reads::<Hover>("hover");
}

fn grouped_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::toggle_group(
            bool_field!("Enabled", Hover, enabled),
            vec![float_field!("Height", Hover, height, 0.05, 0.0, 20.0)],
        ),
        FieldDef {
            name: "Reset",
            field_type: FieldType::Button { icon: "arrow-counter-clockwise" },
            get_fn: |_, _| None,
            set_fn: |world, entity, _| {
                if let Some(mut hover) = world.get_mut::<Hover>(entity) {
                    hover.height = 0.0;
                }
            },
        },
    ]
}

fn extend_camera(app: &mut App) {
    app.extend_inspector("camera", vec![float_field!("Hover Height", Hover, height, 0.05, 0.0, 20.0)]);
}

// What `#[derive(Inspectable)]` writes, by hand: see the file's doc comment.
#[derive(Component, Default, Reflect)]
struct Health {
    current: f32,
}

impl InspectableComponent for Health {
    fn inspector_entry() -> InspectorEntry {
        InspectorEntry {
            type_id: "health",
            display_name: "Health",
            icon: "heart",
            category: "scripting",
            has_fn: |world, entity| world.get::<Health>(entity).is_some(),
            add_fn: None,
            remove_fn: None,
            is_enabled_fn: None,
            set_enabled_fn: None,
            fields: vec![float_field!("Current", Health, current, 1.0, 0.0, 100.0)],
        }
    }
}

fn manual_inspectable(app: &mut App) {
    app.register_inspectable::<Health>();
}

fn native_drawer(world: &mut World, entity: Entity) -> Entity {
    world.spawn(Node::default()).id()
}

fn register_drawer(app: &mut App) {
    app.register_native_inspector_ui("hover", native_drawer);
}

fn spawn_hover_pad(world: &mut World) -> Entity {
    world.spawn((Name::new("Hover Pad"), Hover::default())).id()
}

fn spawn_arena(world: &mut World) {
    world.spawn(Name::new("Arena Floor"));
}

fn shapes_2d(app: &mut App) {
    app.world_mut()
        .get_resource_or_insert_with(Shape2dCatalogue::default)
        .entries
        .push(Shape2dEntry { id: "pad", name: "Pad", icon: "square", spawn: spawn_hover_pad });
    let _: Option<Entity> = place_shape_2d(app.world_mut(), "pad", Vec2::ZERO);
    let _ = Shape2dDrag::default().dragging;
}

fn spawning(app: &mut App) {
    app.register_entity_preset(EntityPreset {
        id: "hover_pad",
        display_name: "Hover Pad",
        icon: "arrow-up",
        category: "Physics",
        spawn_fn: spawn_hover_pad,
    })
    .register_scene_starter(SceneStarter {
        id: "hover_arena",
        title: "Hover Arena",
        description: "A floor and three hover pads.",
        icon: "cube",
        produces: &[],
        spawn_fn: spawn_arena,
    })
    .register_component_icon(ComponentIconEntry {
        type_id: std::any::TypeId::of::<Hover>(),
        name: "Hover",
        icon: "arrow-up",
        color: [120, 200, 255],
        priority: 10,
        dynamic_icon_fn: None,
    });
}

#[derive(Resource, Default)]
struct PaintMode(bool);

fn paint_tool(app: &mut App) {
    app.register_tool(
        ToolEntry::new("my_plugin.paint", "paint-brush", "Paint (B)", ToolSection::Shelf("my_plugin"))
            .order(10)
            .active_if(|world| world.get_resource::<PaintMode>().is_some_and(|m| m.0))
            .on_activate(|world| {
                world.insert_resource(PaintMode(true));
                world.insert_resource(ActiveTool::None);
            }),
    );
}

fn from_a_panel(commands: Res<EditorCommands>) {
    commands.push(|world: &mut World| {
        world.insert_resource(PaintMode(false));
    });
}

#[derive(Resource, Default)]
struct VertexEdit {
    pivot: Vec3,
    snapshot: Vec<Vec3>,
    points: Vec<Vec3>,
}

fn drive_gizmo(mut gizmo: ResMut<GizmoTarget>, mut edit: ResMut<VertexEdit>) {
    let pivot = edit.pivot;
    gizmo.engage(GizmoMode::Translate, pivot, Quat::IDENTITY);
    if gizmo.drag_started {
        edit.snapshot = edit.points.clone();
    }
    if gizmo.dragging {
        let offset = gizmo.translation;
        edit.points = edit.snapshot.iter().map(|p| *p + offset).collect();
    }
}

fn footer_button(app: &mut App) {
    app.register_hierarchy_footer_button(
        HierarchyFooterButton::new("my_plugin.new_pad", "plus-square", "New Hover Pad")
            .order(50)
            .on_activate(|world| {
                let pad = spawn_hover_pad(world);
                place_above_selection(world, pad);
                HierarchyRenameRequest::request(world, pad);
            }),
    );
}

fn shortcut(app: &mut App) {
    app.register_shortcut(ShortcutEntry::new(
        "my_plugin.toggle_paint",
        "Toggle Paint",
        "Tools",
        KeyBinding::new(KeyCode::KeyB).ctrl(),
        |world| {
            let mut mode = world.get_resource_or_insert_with(PaintMode::default);
            mode.0 = !mode.0;
        },
    ));
}

#[derive(Component)]
struct DropZone;

fn accept_drop(
    payload: Option<Res<AssetDragPayload>>,
    mouse: Res<ButtonInput<MouseButton>>,
    zones: Query<&bevy::picking::hover::Hovered, With<DropZone>>,
) {
    let Some(payload) = payload else { return };
    if !mouse.just_released(MouseButton::Left) || !payload.is_detached {
        return;
    }
    if payload.matches_extensions(&["png", "jpg"]) && zones.iter().any(|hovered| hovered.get()) {
        for path in &payload.paths {
            info!("dropped {}", path.display());
        }
    }
}

fn key_this_field(timeline: Res<ActiveTimeline>, mut requests: ResMut<KeyframeRequests>, selection: Res<EditorSelection>) {
    if let Some(entity) = selection.get().filter(|e| timeline.animates(*e)) {
        requests.push(entity, "Hover", "height");
    }
}

#[derive(Component)]
struct MyVolume;

fn gpu_pass(app: &mut App) {
    app.register_gpu_pass_source::<MyVolume>("my_volume_", "volume");
}

#[test]
fn every_documented_path_resolves() {}

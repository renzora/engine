//! Every path and example on docs/r1-alpha8/api/shell.md, compiled. A failure here means the page needs the same change.
//!
//! Default features only, the set a plugin gets:
//!
//! ```sh
//! cargo test --profile dist -p renzora_sdk --test api_shell
//! ```

#![allow(unused_imports, dead_code, unused_variables)]

use renzora_sdk as renzora;

use renzora::bevy::prelude::*;
// Bevy's derives name `bevy_ecs` in a package with no `bevy` dependency of its
// own, which this one is. A plugin depends on `bevy` and needs no such line.
use renzora::bevy::ecs as bevy_ecs;

// Shell: panels, status bar, top bar.
use renzora::{
    NativePanelExt, NativePanelIds, RenzoraShellExt, ShellActionInvoked, ShellActionItem, ShellActionRegistry,
    ShellPanelInfo, ShellPanelRegistry, ShellReadyStatus, ShellStatusAlign, ShellStatusBar, ShellStatusItem,
    ShellStatusRegistry, ShellStatusSegment, ACTION_MARKETPLACE, EDITOR_OS_FRAME,
};
use renzora::core::RenzoraShellExt as _;
use renzora::shell;
#[cfg(not(target_arch = "wasm32"))]
use renzora::{exit_now, restart_process, set_restart_project};

// Editor events.
use renzora::{
    HotLoadOutcome, HotPluginNotice, LoadAutoloadScenes, PausePhysics, ResetScriptStates, RestoreSimulateSnapshot,
    SaveCurrentScene, ScriptsReloaded, SeparateModelParts, SnapshotSceneForSimulate, TabClosed, UnloadAutoloadScenes,
    UnpausePhysics,
};
use renzora::editor_events;

// Keybindings.
use renzora::keybindings::{
    bindable_keys, clear_dispatched_actions, key_name, EditorAction, KeyBinding, KeyBindings, PersistedBinding,
};
use renzora::core::keybindings;

// Inspector pages.
use renzora::inspector_pages::InspectorPage;

// Undo.
use renzora::undo::{self, UndoCommand, UndoContext, UndoStacks, MAX_DEPTH};

// Create menu, asset actions, entity actions.
use renzora::{CreateMenuItem, CreateMenuRegistry, RegisterCreateMenuItem};
use renzora::create_menu::CreateStarter;
use renzora::{AssetAction, AssetActionRegistry, AssetActionScope, RegisterAssetAction};
use renzora::{EntityAction, EntityActionRegistry, RegisterEntityAction};

// ── Examples, in page order ─────────────────────────────────────────────────

fn panels(app: &mut App) {
    app.register_shell_panel("my_plugin.stats", "Stats", "chart-bar", "Debug")
        .register_native_panel("my_plugin.stats");
}

#[derive(Resource, Default)]
struct Enemies(usize);

fn enemy_status(world: &World) -> Vec<ShellStatusSegment> {
    let count = world.get_resource::<Enemies>().map_or(0, |e| e.0);
    vec![ShellStatusSegment::new("skull", format!("{count} enemies"), [220, 220, 220]).action("my_plugin.open").priority(1)]
}

fn status_and_actions(app: &mut App) {
    app.register_shell_status_item(ShellStatusItem {
        id: "my_plugin.enemies",
        align: ShellStatusAlign::Right,
        order: 0,
        render: enemy_status,
    })
    .register_shell_action(ShellActionItem {
        id: "my_plugin.open",
        icon: "skull",
        label: Some(|| "Enemies".to_string()),
        color: None,
        tooltip: || "Open the enemy list".to_string(),
        order: 0,
    })
    .add_systems(Update, open_on_action);
}

fn open_on_action(mut invoked: MessageReader<ShellActionInvoked>) {
    for ShellActionInvoked(id) in invoked.read() {
        if *id == "my_plugin.open" {
            // Open the panel.
        }
    }
}

fn open_marketplace(world: &mut World) {
    ShellActionInvoked::invoke(world, ACTION_MARKETPLACE);
}

fn countdown(mut ready: ResMut<ShellReadyStatus>) {
    ready.label = Some("Baking lights...".to_string());
    ready.color = None;
}

fn pause_from_a_tool(mut commands: Commands) {
    commands.trigger(PausePhysics);
}

fn events(app: &mut App) {
    app.add_observer(|tab: On<TabClosed>| {
        let closed = tab.tab_id;
    });
    app.add_observer(|notice: On<HotPluginNotice>| {
        if notice.outcome == HotLoadOutcome::NeedsReload {
            info!("{}", notice.message);
        }
    });
}

fn shortcut_check(bindings: Res<KeyBindings>, keys: Res<ButtonInput<KeyCode>>) {
    if bindings.just_pressed(EditorAction::FocusSelected, &keys) {
        // Frame the selection.
    }
    if let Some(binding) = bindings.get(EditorAction::SaveScene) {
        let shown = binding.display(); // "Ctrl + S"
    }
}

fn press_from_code(bindings: Res<KeyBindings>) {
    bindings.dispatch(EditorAction::ToggleGrid);
}

fn chord() {
    let chord = KeyBinding::new(KeyCode::KeyD).ctrl().shift();
}

fn page_of() {
    let page = InspectorPage::for_entry("physics", "hover");
    let (id, name, icon) = (page.id(), page.display_name(), page.icon());
}

#[derive(Component, Clone, Copy)]
struct Height(f32);

struct SetHeight {
    entity: Entity,
    old: f32,
    new: f32,
}

impl UndoCommand for SetHeight {
    fn label(&self) -> &str {
        "Set height"
    }
    fn execute(&mut self, world: &mut World) {
        if let Some(mut h) = world.get_mut::<Height>(self.entity) {
            h.0 = self.new;
        }
    }
    fn undo(&mut self, world: &mut World) {
        if let Some(mut h) = world.get_mut::<Height>(self.entity) {
            h.0 = self.old;
        }
    }
}

fn set_height(world: &mut World, entity: Entity, new: f32) {
    let old = world.get::<Height>(entity).map_or(0.0, |h| h.0);
    let context = undo::active_context(world);
    undo::execute(world, context, Box::new(SetHeight { entity, old, new }));
}

fn end_of_drag(world: &mut World) {
    let context = undo::active_context(world);
    undo::seal(world, &context);
}

fn starter_toml(boilerplate: bool) -> String {
    if boilerplate { "# Enemy wave\n[wave]\ncount = 10\n".into() } else { String::new() }
}

fn convert(world: &mut World, path: &std::path::Path) {
    info!("converting {}", path.display());
}

fn freeze(world: &mut World, entity: Entity) {
    world.entity_mut(entity).remove::<Height>();
}

fn menus(app: &mut App) {
    app.register_create_menu_item(
        CreateMenuItem::new("wave", "new_wave", "wave", starter_toml)
            .label("assets.new.wave", "Enemy Wave")
            .icon("waves")
            .folder("waves"),
    )
    .register_asset_action(
        AssetAction::new("my_plugin.convert", AssetActionScope::File, &["wave"], convert)
            .label("assets.action.convert_wave", "Convert to New Format")
            .icon("arrows-clockwise"),
    )
    .register_entity_action(
        EntityAction::new("my_plugin.freeze", freeze)
            .label("hierarchy.action.freeze", "Freeze Height")
            .applies_to(|world, entity| world.get::<Height>(entity).is_some()),
    );
}

#[test]
fn every_documented_path_resolves() {}

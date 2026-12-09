//! Command-based undo/redo.
//!
//! Every user action is represented as an `UndoCommand`. Call sites do NOT
//! mutate directly — they build a command and pass it to
//! `UndoStacks::execute`, which applies it and stores it on the stack.
//! Redo replays `execute`; undo runs the command's `undo`.
//!
//! Shortcuts Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z operate on `UndoStacks::active`.

use std::any::Any;

use bevy::prelude::*;
use renzora_scene_api::{EditorHidden, MeshColor, MeshPrimitive, ShapeRegistry};
use renzora_editor_framework::{EditorLocked, EditorSelection, FieldValue, InspectorRegistry, SpawnRegistry};

// ── Public API ─────────────────────────────────────────────────────────────

/// The trait, the context, the stacks and the four entry points live in the
/// **contract crate** so a plugin can implement `UndoCommand` for its own edits
/// and push them onto the history the editor shows.
///
/// They had to move together: a plugin holding a private copy of the trait and
/// the `UndoStacks` resource would push onto a stack Ctrl+Z never reads, which
/// is worse than not recording — the edit looks undoable and silently is not.
///
/// What stayed here is everything with a dependency: the concrete commands, the
/// shortcut wiring, and the document-tab bookkeeping. Re-exported so every
/// existing `renzora_undo::execute` path still resolves.
pub use renzora_shell_api::undo::{
    active_context, execute, record, seal, UndoCommand, UndoContext, UndoStacks,
};

/// Create Prefab, Apply to Prefab and Revert to Prefab.
pub mod prefab;
pub use prefab::{apply_prefab, create_prefab_with_undo, revert_prefab_with_undo};

/// Duplicate the selection, the Ctrl+D way.
pub mod duplicate;
pub use duplicate::duplicate_entities_with_undo;

/// Flip the active document tab's `is_modified` flag so the Save button
/// enables. The save handlers in `renzora_scene` clear it back to false.
fn mark_active_scene_tab_modified(world: &mut World) {
    if let Some(mut tabs) = world.get_resource_mut::<renzora_ui::DocumentTabState>() {
        let active = tabs.active_tab;
        if let Some(tab) = tabs.tabs.get_mut(active) {
            if !tab.is_modified {
                tab.is_modified = true;
            }
        }
    }
}

// ── Messages ───────────────────────────────────────────────────────────────

#[derive(Message)]
pub struct RequestUndo;

#[derive(Message)]
pub struct RequestRedo;

#[derive(Message)]
pub struct UndoExhausted;

// ── Plugin ─────────────────────────────────────────────────────────────────

#[derive(Default)]
pub struct UndoPlugin;

impl Plugin for UndoPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<UndoStacks>()
            .add_message::<RequestUndo>()
            .add_message::<RequestRedo>()
            .add_message::<UndoExhausted>()
            // Ensure the hooks resource exists regardless of plugin order —
            // RenzoraEditorPlugin also initialises it, but we can't rely on
            // that running first.
            .init_resource::<renzora_editor_framework::EditorActionHooks>()
            // The routed context follows the document context and the focused
            // panel, nothing else; a stack written or replaced is re-checked too.
            .add_systems(
                Update,
                route_undo_context.run_if(
                    resource_changed_or_removed::<renzora_ui::EditorContext>
                        .or_eager(resource_changed_or_removed::<renzora_ember::dock::FocusedPanel>)
                        .or_eager(resource_changed::<UndoStacks>),
                ),
            )
            // The four exclusive systems below are each a sync point for their
            // whole schedule even on a frame they return at once, which is
            // nearly every frame. Each condition is the system's own opening
            // check, so they start only on a frame they would act.
            .add_systems(
                Update,
                (
                    shortcut_input,
                    handle_undo.run_if(|m: Option<Res<Messages<RequestUndo>>>| {
                        m.is_some_and(|m| m.iter_current_update_messages().next().is_some())
                    }),
                    handle_redo.run_if(|m: Option<Res<Messages<RequestRedo>>>| {
                        m.is_some_and(|m| m.iter_current_update_messages().next().is_some())
                    }),
                )
                    .chain(),
            )
            // Seal after all recording systems (which run in Update) so the
            // gesture that just ended can't merge with the next one.
            .add_systems(PostUpdate, seal_gesture.run_if(gesture_ended))
            // Turn the flag a `Scene` record leaves into the document tab's
            // modified state — including one a plugin left, which is the point.
            .add_systems(
                PostUpdate,
                drain_scene_edited.run_if(|s: Option<Res<UndoStacks>>| s.is_some_and(|s| s.scene_edited)),
            );

        // Register undo/redo as late-bound hooks so the editor framework's
        // title bar / menu handlers can invoke them without taking a
        // dependency on this crate (which would create a cycle).
        let mut hooks = app
            .world_mut()
            .resource_mut::<renzora_editor_framework::EditorActionHooks>();
        hooks.undo = Some(undo_once);
        hooks.redo = Some(redo_once);
        hooks.can_undo = Some(can_undo_active);
        hooks.can_redo = Some(can_redo_active);
    }
}

fn can_undo_active(world: &World) -> bool {
    world
        .get_resource::<UndoStacks>()
        .map(|s| s.can_undo(&s.active))
        .unwrap_or(false)
}

fn can_redo_active(world: &World) -> bool {
    world
        .get_resource::<UndoStacks>()
        .map(|s| s.can_redo(&s.active))
        .unwrap_or(false)
}

/// Run condition for [`seal_gesture`]: a gesture ended this frame. A left-mouse
/// release ends a scrub, slider or paint gesture; Enter or Escape commits or
/// cancels a field edit. Kept out of the system so the exclusive seal is not a
/// sync point on the frames (nearly all of them) where nothing ended.
fn gesture_ended(mouse: Option<Res<ButtonInput<MouseButton>>>, keys: Option<Res<ButtonInput<KeyCode>>>) -> bool {
    mouse.is_some_and(|m| m.just_released(MouseButton::Left))
        || keys.is_some_and(|k| {
            k.just_pressed(KeyCode::Enter) || k.just_pressed(KeyCode::NumpadEnter) || k.just_pressed(KeyCode::Escape)
        })
}

/// Seal the active undo stack at gesture boundaries so consecutive edits become
/// distinct undo steps. A left-mouse release ends a scrub/slider/paint gesture;
/// Enter/Escape commits or cancels a text or numeric field edit. Recording
/// systems run in `Update`, so this runs in `PostUpdate` — after the frame's
/// final edit is recorded — and seals whatever stack that edit landed on. This
/// is why scrubbing a value, releasing, then scrubbing it again yields two undo
/// steps instead of one merged step. Harmless when there's nothing to seal.
fn seal_gesture(world: &mut World) {
    let ctx = world.resource::<UndoStacks>().active.clone();
    seal(world, &ctx);
}

/// Keep `UndoStacks::active` pointed at the focused document's stack so Ctrl+Z
/// (and any panel recording into [`active_context`]) targets the right history.
///
/// The active document tab ([`EditorContext`]) is the authoritative source: an
/// asset tab (material, particle, …) edits its own file and gets its own
/// per-path stack; a scene tab shares the single `Scene` stack. [`FocusedPanel`]
/// refines this — a focused viewport is unambiguously scene editing, so it pins
/// `Scene` even if an asset tab is technically active. Because the routing keys
/// off `EditorContext`, a stale focus id can never send edits to the wrong
/// stack.
fn route_undo_context(
    editor_ctx: Option<Res<renzora_ui::EditorContext>>,
    focused: Option<Res<renzora_ember::dock::FocusedPanel>>,
    mut stacks: ResMut<UndoStacks>,
) {
    use renzora_ui::{DocTabKind, EditorContext};
    let from_ctx = match editor_ctx.as_deref() {
        Some(EditorContext::Asset { path, kind }) => match kind {
            DocTabKind::Material => UndoContext::MaterialGraph(path.clone()),
            // Particle/script/shader asset tabs still get an isolated stack so
            // their edits never mix into the scene history.
            _ => UndoContext::Other(path.clone()),
        },
        _ => UndoContext::Scene,
    };
    let desired = match focused.as_ref().and_then(|f| f.0.as_deref()) {
        Some(p) if p.starts_with("viewport") => UndoContext::Scene,
        _ => from_ctx,
    };
    if stacks.active != desired {
        stacks.active = desired;
    }
}

fn shortcut_input(
    keys: Res<ButtonInput<KeyCode>>,
    bindings: Option<Res<renzora_shell_api::keybindings::KeyBindings>>,
    input_focus: Option<Res<renzora_project_api::InputFocusState>>,
    mut undo_w: MessageWriter<RequestUndo>,
    mut redo_w: MessageWriter<RequestRedo>,
) {
    // Don't fire Undo/Redo while the user is typing in a UI text field (e.g.
    // Ctrl+Z mid-rename should undo the text edit, not a scene action).
    if input_focus.is_some_and(|f| f.ui_wants_keyboard) {
        return;
    }
    // Route through KeyBindings so:
    //   - User-rebound Undo/Redo keys are respected
    //   - Command palette dispatches (KeyBindings::dispatch) fire the messages
    let Some(bindings) = bindings else { return };
    use renzora_shell_api::keybindings::EditorAction;
    if bindings.just_pressed(EditorAction::Undo, &keys) {
        undo_w.write(RequestUndo);
    }
    if bindings.just_pressed(EditorAction::Redo, &keys) {
        redo_w.write(RequestRedo);
    }
}

/// Undo the most recent action on the active stack. Callable from anywhere
/// with `&mut World` — bypasses the message bus so it works from deferred
/// callers (toolbar clicks, menu items, command palette) without frame-timing
/// concerns.
/// The pop-run-push half moved to `renzora::undo` so a native plugin can reach
/// it; this wrapper adds the two things that cannot live there.
///
/// [`UndoExhausted`] is a message defined in this crate and read by the editor,
/// and the document-tab write needs `renzora_ui`. The contract-crate half
/// instead sets `UndoStacks::scene_edited`, which [`drain_scene_edited`] turns
/// into the same tab write one frame later — the arrangement `record` has used
/// since it started being called from plugins.
pub fn undo_once(world: &mut World) {
    if !renzora_shell_api::undo::undo_once(world) {
        world.write_message(UndoExhausted);
        return;
    }
    if matches!(renzora_shell_api::undo::active_context(world), UndoContext::Scene) {
        mark_active_scene_tab_modified(world);
    }
}

/// Redo the most recently undone action on the active stack.
pub fn redo_once(world: &mut World) {
    if !renzora_shell_api::undo::redo_once(world) {
        world.write_message(UndoExhausted);
        return;
    }
    if matches!(renzora_shell_api::undo::active_context(world), UndoContext::Scene) {
        mark_active_scene_tab_modified(world);
    }
}

/// Drain the flag [`renzora_shell_api::undo::record`] sets on a `Scene` edit into the
/// active document tab.
///
/// The contract crate cannot reach `renzora_ui::DocumentTabState`, and a plugin
/// recording an edit should not have to know a document tab exists — so `record`
/// leaves a bool and this runs one frame later to act on it. The only visible
/// difference from doing it inline is that the Save button enables on the next
/// frame rather than the same one.
fn drain_scene_edited(world: &mut World) {
    let dirty = world
        .get_resource::<UndoStacks>()
        .is_some_and(|s| s.scene_edited);
    if !dirty {
        return;
    }
    if let Some(mut stacks) = world.get_resource_mut::<UndoStacks>() {
        stacks.scene_edited = false;
    }
    mark_active_scene_tab_modified(world);
}

fn handle_undo(world: &mut World) {
    let count = world
        .get_resource::<Messages<RequestUndo>>()
        .map(|m| m.iter_current_update_messages().count())
        .unwrap_or(0);
    if count == 0 {
        return;
    }
    undo_once(world);
}

fn handle_redo(world: &mut World) {
    let count = world
        .get_resource::<Messages<RequestRedo>>()
        .map(|m| m.iter_current_update_messages().count())
        .unwrap_or(0);
    if count == 0 {
        return;
    }
    redo_once(world);
}

// ──────────────────────────────────────────────────────────────────────────
// Built-in commands for common scene operations.
// Plugins may use these or define their own.
// ──────────────────────────────────────────────────────────────────────────

pub struct SpawnShapeCmd {
    pub entity: Entity,
    pub shape_id: String,
    pub name: String,
    pub position: Vec3,
    pub color: Color,
}

impl UndoCommand for SpawnShapeCmd {
    fn label(&self) -> &str {
        "Spawn shape"
    }
    fn execute(&mut self, world: &mut World) {
        let Some(create_mesh) = world
            .resource::<ShapeRegistry>()
            .get(&self.shape_id)
            .map(|e| e.create_mesh)
        else {
            return;
        };
        let mesh = create_mesh(&mut world.resource_mut::<Assets<Mesh>>());
        // Fresh shapes wear the engine blockout grid as their "no texture yet"
        // look, tinted by the preset color.
        let grid = world.get_resource::<renzora_render_api::GridTexture>().cloned();
        let material = world
            .resource_mut::<Assets<StandardMaterial>>()
            .add(renzora_engine::blockout::blockout_material(
                self.color,
                grid.as_ref(),
            ));
        self.entity = world
            .spawn((
                Name::new(self.name.clone()),
                Transform::from_translation(self.position),
                Mesh3d(mesh),
                MeshMaterial3d(material),
                MeshPrimitive(self.shape_id.clone()),
                MeshColor(self.color),
            ))
            .id();
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            sel.set(Some(self.entity));
        }
    }
    fn undo(&mut self, world: &mut World) {
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            if sel.get() == Some(self.entity) {
                sel.clear();
            }
        }
        if let Ok(e) = world.get_entity_mut(self.entity) {
            e.despawn();
        }
    }
}

pub struct DeleteShapesCmd {
    pub items: Vec<DeletedShape>,
}

pub struct DeletedShape {
    pub entity: Entity,
    pub shape_id: String,
    pub name: String,
    pub transform: Transform,
    pub color: Color,
}

impl UndoCommand for DeleteShapesCmd {
    fn label(&self) -> &str {
        "Delete"
    }
    fn execute(&mut self, world: &mut World) {
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            let selected = sel.get_all();
            if self.items.iter().any(|i| selected.contains(&i.entity)) {
                sel.clear();
            }
        }
        for item in &self.items {
            if let Ok(e) = world.get_entity_mut(item.entity) {
                e.despawn();
            }
        }
    }
    fn undo(&mut self, world: &mut World) {
        for item in self.items.iter_mut() {
            let Some(create_mesh) = world
                .resource::<ShapeRegistry>()
                .get(&item.shape_id)
                .map(|e| e.create_mesh)
            else {
                continue;
            };
            let mesh = create_mesh(&mut world.resource_mut::<Assets<Mesh>>());
            // Same default material as SpawnShapeCmd, grid included, so
            // undoing a delete doesn't bring the shape back flat.
            let grid = world.get_resource::<renzora_render_api::GridTexture>().cloned();
            let material = world
                .resource_mut::<Assets<StandardMaterial>>()
                .add(renzora_engine::blockout::blockout_material(
                    item.color,
                    grid.as_ref(),
                ));
            item.entity = world
                .spawn((
                    Name::new(item.name.clone()),
                    item.transform,
                    Mesh3d(mesh),
                    MeshMaterial3d(material),
                    MeshPrimitive(item.shape_id.clone()),
                    MeshColor(item.color),
                ))
                .id();
        }
    }
}

pub struct TransformCmd {
    pub entity: Entity,
    pub old: Transform,
    pub new: Transform,
}

impl UndoCommand for TransformCmd {
    fn label(&self) -> &str {
        "Transform"
    }
    fn execute(&mut self, world: &mut World) {
        if let Ok(mut e) = world.get_entity_mut(self.entity) {
            if let Some(mut t) = e.get_mut::<Transform>() {
                *t = self.new;
            }
        }
    }
    fn undo(&mut self, world: &mut World) {
        if let Ok(mut e) = world.get_entity_mut(self.entity) {
            if let Some(mut t) = e.get_mut::<Transform>() {
                *t = self.old;
            }
        }
    }
}

pub struct RenameCmd {
    pub entity: Entity,
    pub old: String,
    pub new: String,
}

impl UndoCommand for RenameCmd {
    fn label(&self) -> &str {
        "Rename"
    }
    fn execute(&mut self, world: &mut World) {
        if let Some(mut n) = world.get_mut::<Name>(self.entity) {
            *n = Name::new(self.new.clone());
        }
    }
    fn undo(&mut self, world: &mut World) {
        if let Some(mut n) = world.get_mut::<Name>(self.entity) {
            *n = Name::new(self.old.clone());
        }
    }
}

pub struct SetHierarchyOrderCmd {
    pub entity: Entity,
    pub old: Option<u32>,
    pub new: Option<u32>,
}

impl UndoCommand for SetHierarchyOrderCmd {
    fn label(&self) -> &str {
        "Reorder"
    }
    fn execute(&mut self, world: &mut World) {
        apply_order(world, self.entity, self.new);
    }
    fn undo(&mut self, world: &mut World) {
        apply_order(world, self.entity, self.old);
    }
}

fn apply_order(world: &mut World, entity: Entity, order: Option<u32>) {
    let Ok(mut e) = world.get_entity_mut(entity) else {
        return;
    };
    match order {
        Some(o) => {
            e.insert(renzora_editor_framework::HierarchyOrder(o));
        }
        None => {
            e.remove::<renzora_editor_framework::HierarchyOrder>();
        }
    }
}

pub struct ReparentCmd {
    pub entity: Entity,
    pub old_parent: Option<Entity>,
    pub new_parent: Option<Entity>,
}

impl UndoCommand for ReparentCmd {
    fn label(&self) -> &str {
        "Reparent"
    }
    fn execute(&mut self, world: &mut World) {
        apply_parent(world, self.entity, self.new_parent);
    }
    fn undo(&mut self, world: &mut World) {
        apply_parent(world, self.entity, self.old_parent);
    }
}

fn apply_parent(world: &mut World, entity: Entity, parent: Option<Entity>) {
    let Ok(mut e) = world.get_entity_mut(entity) else {
        return;
    };
    match parent {
        Some(p) => {
            e.set_parent_in_place(p);
        }
        None => {
            e.remove_parent_in_place();
        }
    }
}

pub struct LockToggleCmd {
    pub entity: Entity,
    pub was_locked: bool,
}

impl UndoCommand for LockToggleCmd {
    fn label(&self) -> &str {
        "Toggle lock"
    }
    fn execute(&mut self, world: &mut World) {
        set_locked(world, self.entity, !self.was_locked);
    }
    fn undo(&mut self, world: &mut World) {
        set_locked(world, self.entity, self.was_locked);
    }
}

fn set_locked(world: &mut World, entity: Entity, locked: bool) {
    let Ok(mut e) = world.get_entity_mut(entity) else {
        return;
    };
    if locked {
        e.insert(EditorLocked);
    } else {
        e.remove::<EditorLocked>();
    }
}

/// The hierarchy's eye. Hiding adds `EditorHidden`; it never writes
/// `Visibility`, which is the game's (see `renzora_runtime::editor_hidden`).
///
/// Showing also clears a `Visibility::Hidden`, because the eye reads an entity
/// as hidden when either is set: scenes saved before the marker existed carry
/// the old eye's `Hidden`, and clicking a closed eye has to open it.
pub struct VisibilityToggleCmd {
    pub entity: Entity,
    pub was_visible: bool,
    /// The marker and `Visibility` before the first execute, so undo puts back
    /// exactly that rather than a guess at it.
    before: Option<(bool, Option<Visibility>)>,
}

impl VisibilityToggleCmd {
    pub fn new(entity: Entity, was_visible: bool) -> Self {
        Self {
            entity,
            was_visible,
            before: None,
        }
    }
}

impl UndoCommand for VisibilityToggleCmd {
    fn label(&self) -> &str {
        "Toggle visibility"
    }
    fn execute(&mut self, world: &mut World) {
        let Ok(mut e) = world.get_entity_mut(self.entity) else {
            return;
        };
        if self.before.is_none() {
            self.before = Some((e.contains::<EditorHidden>(), e.get::<Visibility>().copied()));
        }
        if self.was_visible {
            e.insert(EditorHidden);
        } else {
            e.remove::<EditorHidden>();
            if let Some(mut v) = e.get_mut::<Visibility>() {
                if *v == Visibility::Hidden {
                    *v = Visibility::Inherited;
                }
            }
        }
    }
    fn undo(&mut self, world: &mut World) {
        let Some((had_marker, visibility)) = self.before else {
            return;
        };
        let Ok(mut e) = world.get_entity_mut(self.entity) else {
            return;
        };
        if had_marker {
            e.insert(EditorHidden);
        } else {
            e.remove::<EditorHidden>();
        }
        if let Some(prev) = visibility {
            if let Some(mut v) = e.get_mut::<Visibility>() {
                if *v != prev {
                    *v = prev;
                }
            }
        }
    }
}

pub struct FieldChangeCmd {
    pub entity: Entity,
    pub field_name: &'static str,
    pub old: FieldValue,
    pub new: FieldValue,
    pub set_fn: FieldWriter,
}

/// Writes a `FieldValue` back onto a component.
///
/// Boxed rather than a bare `fn` pointer so the writer can capture state. A
/// hand-written inspector field names its component statically and needs no
/// capture, but a reflection-generated field is parameterised by a type path +
/// field path known only at runtime, which no `fn` pointer can carry. Plain
/// `fn`s still coerce in via `Arc::new`.
pub type FieldWriter = std::sync::Arc<dyn Fn(&mut World, Entity, FieldValue) + Send + Sync>;

impl UndoCommand for FieldChangeCmd {
    fn label(&self) -> &str {
        self.field_name
    }
    fn execute(&mut self, world: &mut World) {
        (self.set_fn)(world, self.entity, self.new.clone());
    }
    fn undo(&mut self, world: &mut World) {
        (self.set_fn)(world, self.entity, self.old.clone());
    }
    fn merge(&mut self, other: &dyn UndoCommand) -> bool {
        let any: &dyn Any = other;
        let Some(o) = any.downcast_ref::<FieldChangeCmd>() else {
            return false;
        };
        if o.entity != self.entity || o.field_name != self.field_name {
            return false;
        }
        self.new = o.new.clone();
        true
    }
}

/// Bundles multiple commands into a single undo entry. `execute` runs each
/// in order; `undo` runs them in reverse. Use for anything that's logically
/// one user action but expands into N mutations (multi-reparent, duplicate,
/// paste, etc.).
pub struct CompoundCmd {
    pub label: String,
    pub cmds: Vec<Box<dyn UndoCommand>>,
}

impl UndoCommand for CompoundCmd {
    fn label(&self) -> &str {
        &self.label
    }
    fn execute(&mut self, world: &mut World) {
        for c in self.cmds.iter_mut() {
            c.execute(world);
        }
    }
    fn undo(&mut self, world: &mut World) {
        for c in self.cmds.iter_mut().rev() {
            c.undo(world);
        }
    }
}

/// Snapshot-based undo for editors where expressing an edit as a fine-grained
/// command is impractical — heightmap sculpting, tilemap painting, particle or
/// animation asset edits. Capture a `before` blob when the gesture starts and
/// an `after` blob when it ends, then `record` this (the mutation already
/// happened live during the gesture). `restore` writes a blob back into the
/// world; `undo` restores `before`, redo (`execute`) restores `after`.
///
/// `S` is whatever cheaply-cloned payload the editor needs (e.g. a `Vec` of
/// per-chunk heightmaps). Keep it as small as the edit requires.
pub struct SnapshotCmd<S: Clone + Send + Sync + 'static> {
    pub label: String,
    pub before: S,
    pub after: S,
    pub restore: fn(&mut World, &S),
    /// When two consecutive snapshots share a `Some` key — and no seal separates
    /// them — they coalesce into one undo step: the earlier `before` is kept and
    /// the later `after` replaces this one's. This is how a change-observer that
    /// snapshots every frame during a scrub collapses into a single step (the
    /// gesture seal then splits separate scrubs). `None` never merges.
    pub merge_key: Option<String>,
}

impl<S: Clone + Send + Sync + 'static> UndoCommand for SnapshotCmd<S> {
    fn label(&self) -> &str {
        &self.label
    }
    fn execute(&mut self, world: &mut World) {
        (self.restore)(world, &self.after);
    }
    fn undo(&mut self, world: &mut World) {
        (self.restore)(world, &self.before);
    }
    fn merge(&mut self, other: &dyn UndoCommand) -> bool {
        let Some(key) = self.merge_key.as_deref() else {
            return false;
        };
        let any: &dyn Any = other;
        let Some(o) = any.downcast_ref::<SnapshotCmd<S>>() else {
            return false;
        };
        if o.merge_key.as_deref() != Some(key) {
            return false;
        }
        self.after = o.after.clone();
        true
    }
}

pub struct GroupAsChildrenCmd {
    pub parent: Entity,
    pub group_name: String,
    /// Members + their parent before grouping.
    pub members: Vec<(Entity, Option<Entity>)>,
}

impl UndoCommand for GroupAsChildrenCmd {
    fn label(&self) -> &str {
        "Group"
    }
    fn execute(&mut self, world: &mut World) {
        self.parent = world
            .spawn((
                Name::new(self.group_name.clone()),
                Transform::default(),
                Visibility::default(),
            ))
            .id();
        for (entity, _) in &self.members {
            if let Ok(mut e) = world.get_entity_mut(*entity) {
                e.set_parent_in_place(self.parent);
            }
        }
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            sel.set(Some(self.parent));
        }
    }
    fn undo(&mut self, world: &mut World) {
        for (entity, old_parent) in &self.members {
            if let Ok(mut e) = world.get_entity_mut(*entity) {
                match old_parent {
                    Some(p) => {
                        e.set_parent_in_place(*p);
                    }
                    None => {
                        e.remove_parent_in_place();
                    }
                }
            }
        }
        if let Ok(e) = world.get_entity_mut(self.parent) {
            e.despawn();
        }
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            if sel.get() == Some(self.parent) {
                sel.clear();
            }
        }
    }
}

/// Faithful "delete these entities" with undo. Snapshots each entity's whole
/// subtree (all components + children) to a BSN string before despawning, so
/// Ctrl+Z restores lights, cameras, imported models, 2D nodes and
/// parents-with-children — not just the default-mesh primitives the older
/// [`DeleteShapesCmd`] handled. Prefer this over a bare `despawn` anywhere the
/// editor deletes scene entities. Falls back to a plain despawn (no undo entry)
/// only if the snapshot can't be built.
pub fn delete_entities_with_undo(world: &mut World, entities: &[Entity]) {
    let entities: Vec<Entity> = entities
        .iter()
        .copied()
        .filter(|e| world.get_entity(*e).is_ok())
        .collect();
    if entities.is_empty() {
        return;
    }
    let Some(snapshot) = renzora_engine::scene_io::snapshot_entity_subtrees(world, &entities) else {
        for e in &entities {
            if let Ok(ent) = world.get_entity_mut(*e) {
                ent.despawn();
            }
        }
        return;
    };
    let ctx = active_context(world);
    execute(
        world,
        ctx.clone(),
        Box::new(DeleteEntitiesCmd {
            snapshot,
            orig_roots: entities.clone(),
            live_roots: entities,
        }),
    );
    seal(world, &ctx);
}

/// Like [`delete_entities_with_undo`], but afterwards moves the editor selection
/// to the nearest surviving hierarchy neighbour. Without this, deleting the
/// selected entity leaves the selection pointing at a despawned id, so the
/// viewport gizmo and the inspector go blank. Prefer this from user-facing delete
/// actions (Delete key, hierarchy context menu).
pub fn delete_entities_with_undo_reselect(world: &mut World, entities: &[Entity]) {
    use renzora_editor_framework::HierarchyOrder;

    // Markup nodes are deleted from the `.html`, not from the world. Despawning
    // one only removes it until the next rebuild — and a rebuild is exactly what
    // the next insert or move triggers, so deleting and then editing brought
    // every deleted node back. Handled here rather than at each Delete call site
    // so the keypress, the context menu and anything else all agree.
    //
    // Not undoable: the file is the record, the same as for a move or an insert.
    //
    // One markup node per delete. Each removal rewrites the file, but the parsed
    // template in memory is only replaced when the reload lands — so a second
    // cut in the same call would be computed against spans that have already
    // moved, and would take out the wrong bytes. Better to remove one and say so
    // than to corrupt the template.
    let is_markup = |w: &World, e: Entity| {
        w.get::<renzora_ember::markup::provenance::MarkupSource>(e)
            .is_some()
    };
    let markup: Vec<Entity> = entities.iter().copied().filter(|e| is_markup(world, *e)).collect();
    let entities: Vec<Entity> = entities
        .iter()
        .copied()
        .filter(|e| !is_markup(world, *e))
        .collect();
    if let Some(first) = markup.first() {
        renzora_ember::markup::writeback::remove_node_in_markup(world, *first);
        if markup.len() > 1 {
            warn!(
                "ui delete: removed one node; {} more were skipped — delete them one at a time so each edit sees the current file",
                markup.len() - 1
            );
        }
    }
    if entities.is_empty() {
        return;
    }
    let entities = &entities[..];

    // Snapshot the flat hierarchy order *before* deleting, plus where the deleted
    // block sits in it.
    let mut order: Vec<(u32, Entity)> = {
        let mut q = world.query::<(Entity, &HierarchyOrder)>();
        q.iter(world).map(|(e, o)| (o.0, e)).collect()
    };
    order.sort_by_key(|(o, _)| *o);
    let deleted: std::collections::HashSet<Entity> = entities.iter().copied().collect();
    let last_pos = order.iter().rposition(|(_, e)| deleted.contains(e));

    delete_entities_with_undo(world, entities);

    // Reselect the nearest survivor: scan forward from just past the deleted
    // block, then fall back to backward. `get_entity` fails for anything
    // despawned (including the deleted entities' children), so survivors filter
    // themselves out.
    if let Some(pos) = last_pos {
        let alive = |world: &World, e: Entity| !deleted.contains(&e) && world.get_entity(e).is_ok();
        let next = order[pos + 1..]
            .iter()
            .map(|(_, e)| *e)
            .find(|&e| alive(world, e))
            .or_else(|| {
                order[..=pos]
                    .iter()
                    .rev()
                    .map(|(_, e)| *e)
                    .find(|&e| alive(world, e))
            });
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            sel.set(next);
        }
    }
}

/// Undo command for [`delete_entities_with_undo`]. `execute` (initial + redo)
/// despawns the live roots; `undo` respawns them from the snapshot and tracks the
/// new ids for the next redo (write-to-world assigns fresh ids each restore).
pub struct DeleteEntitiesCmd {
    snapshot: String,
    /// Serialized (pre-delete) root ids — constant; they key the restore map.
    orig_roots: Vec<Entity>,
    /// Current live roots to despawn on execute (refreshed on each restore).
    live_roots: Vec<Entity>,
}

impl UndoCommand for DeleteEntitiesCmd {
    fn label(&self) -> &str {
        "Delete"
    }
    fn execute(&mut self, world: &mut World) {
        for e in &self.live_roots {
            if let Ok(ent) = world.get_entity_mut(*e) {
                ent.despawn();
            }
        }
        // Drop any now-dead entries from the selection.
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            let live: Vec<Entity> = sel
                .get_all()
                .into_iter()
                .filter(|e| world.get_entity(*e).is_ok())
                .collect();
            sel.set_multiple(live);
        }
    }
    fn undo(&mut self, world: &mut World) {
        let map = renzora_engine::scene_io::spawn_entities_from_snapshot(world, &self.snapshot);
        let new_roots: Vec<Entity> = self
            .orig_roots
            .iter()
            .filter_map(|r| map.get(r).copied())
            .collect();
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            sel.set_multiple(new_roots.clone());
        }
        self.live_roots = new_roots;
    }
}

/// Record a change to one component already made in the world: `before` is the
/// component as it was (`None` if it was absent), and the current state is read
/// now. Undo puts `before` back (inserting or removing), redo the current state.
/// Components need not be comparable, so the caller records only after an
/// actual edit; absent before and after is the one case skipped here.
///
/// The general way for an editor action that edits a component directly (a
/// panel button, a drop, a context-menu item) to be undoable without a command
/// type of its own. `after_restore` runs after each undo and redo, for actions
/// whose component needs something nudged to take effect (a material that must
/// re-resolve).
pub fn record_component_change<C: Component + Clone>(
    world: &mut World,
    entity: Entity,
    before: Option<C>,
    label: &str,
    after_restore: Option<fn(&mut World, Entity)>,
) {
    let after = world.get::<C>(entity).cloned();
    if before.is_none() && after.is_none() {
        return;
    }
    let ctx = active_context(world);
    record(
        world,
        ctx.clone(),
        Box::new(ComponentChangeCmd { entity, before, after, label: label.to_string(), after_restore }),
    );
    seal(world, &ctx);
}

/// [`record_component_change`] for a value that is dragged or swept, where the
/// editor writes every frame: consecutive writes to the same component of the
/// same entity merge into one step (the first `before`, the last state), and the
/// inspector's gesture seal splits one drag from the next. Not sealed here, so
/// call it on every write of the gesture.
pub fn record_component_scrub<C: Component + Clone>(world: &mut World, entity: Entity, before: Option<C>, label: &str) {
    fn restore<C: Component + Clone>(w: &mut World, snap: &(Entity, Option<C>)) {
        let Ok(mut e) = w.get_entity_mut(snap.0) else { return };
        match &snap.1 {
            Some(v) => {
                e.insert(v.clone());
            }
            None => {
                e.remove::<C>();
            }
        }
    }
    let after = world.get::<C>(entity).cloned();
    if before.is_none() && after.is_none() {
        return;
    }
    let ctx = active_context(world);
    record(
        world,
        ctx,
        Box::new(SnapshotCmd {
            label: label.to_string(),
            before: (entity, before),
            after: (entity, after),
            restore: restore::<C>,
            merge_key: Some(format!("{}-{entity}", std::any::type_name::<C>())),
        }),
    );
}

/// Undo command for [`record_component_change`].
pub struct ComponentChangeCmd<C: Component + Clone> {
    pub entity: Entity,
    pub before: Option<C>,
    pub after: Option<C>,
    pub label: String,
    pub after_restore: Option<fn(&mut World, Entity)>,
}

impl<C: Component + Clone> ComponentChangeCmd<C> {
    fn apply(&self, world: &mut World, value: &Option<C>) {
        let Ok(mut e) = world.get_entity_mut(self.entity) else { return };
        match value {
            Some(v) => {
                e.insert(v.clone());
            }
            None => {
                e.remove::<C>();
            }
        }
        if let Some(f) = self.after_restore {
            f(world, self.entity);
        }
    }
}

impl<C: Component + Clone> UndoCommand for ComponentChangeCmd<C> {
    fn label(&self) -> &str {
        &self.label
    }
    fn execute(&mut self, world: &mut World) {
        self.apply(world, &self.after.clone());
    }
    fn undo(&mut self, world: &mut World) {
        self.apply(world, &self.before.clone());
    }
}

/// Record that `roots` (and everything under them) were just created by an
/// editor action, a drop, a duplicate, an "add child": undo removes them and
/// redo brings them back from a snapshot taken now. The mirror of
/// [`delete_entities_with_undo`]. Selection follows, as it does for delete.
pub fn record_spawned(world: &mut World, roots: &[Entity], label: &str) {
    let Some(cmd) = spawned_cmd(world, roots, label) else { return };
    let ctx = active_context(world);
    record(world, ctx.clone(), Box::new(cmd));
    seal(world, &ctx);
}

/// The command [`record_spawned`] records, for an action that creates entities
/// as one part of a larger step and records a [`CompoundCmd`] of its own.
/// `None` when none of `roots` is alive.
pub fn spawned_cmd(world: &mut World, roots: &[Entity], label: &str) -> Option<SpawnedEntitiesCmd> {
    let roots: Vec<Entity> = roots.iter().copied().filter(|e| world.get_entity(*e).is_ok()).collect();
    if roots.is_empty() {
        return None;
    }
    let snapshot = renzora_engine::scene_io::snapshot_entity_subtrees(world, &roots)?;
    Some(SpawnedEntitiesCmd { label: label.to_string(), snapshot, orig_roots: roots.clone(), live_roots: roots })
}

/// Undo command for [`record_spawned`]: a [`DeleteEntitiesCmd`] run backwards.
pub struct SpawnedEntitiesCmd {
    label: String,
    snapshot: String,
    orig_roots: Vec<Entity>,
    live_roots: Vec<Entity>,
}

impl UndoCommand for SpawnedEntitiesCmd {
    fn label(&self) -> &str {
        &self.label
    }
    fn execute(&mut self, world: &mut World) {
        let map = renzora_engine::scene_io::spawn_entities_from_snapshot(world, &self.snapshot);
        let new_roots: Vec<Entity> = self.orig_roots.iter().filter_map(|r| map.get(r).copied()).collect();
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            sel.set_multiple(new_roots.clone());
        }
        self.live_roots = new_roots;
    }
    fn undo(&mut self, world: &mut World) {
        for e in &self.live_roots {
            if let Ok(ent) = world.get_entity_mut(*e) {
                ent.despawn();
            }
        }
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            let live: Vec<Entity> = sel.get_all().into_iter().filter(|e| world.get_entity(*e).is_ok()).collect();
            sel.set_multiple(live);
        }
    }
}

pub enum SpawnEntityKind {
    Preset {
        id: String,
    },
    Component {
        type_id: String,
        display_name: String,
    },
}

pub struct SpawnEntityCmd {
    pub entity: Entity,
    pub kind: SpawnEntityKind,
}

impl UndoCommand for SpawnEntityCmd {
    fn label(&self) -> &str {
        "Spawn"
    }
    fn execute(&mut self, world: &mut World) {
        match &self.kind {
            SpawnEntityKind::Preset { id } => {
                let spawn_fn = world
                    .get_resource::<SpawnRegistry>()
                    .and_then(|r| r.iter().find(|p| p.id == id).map(|p| p.spawn_fn));
                if let Some(f) = spawn_fn {
                    let entity = f(world);
                    // Same one-unique-snake_case-id-per-entity rule the live
                    // spawn path applies, so redo doesn't resurrect the spawn_fn's
                    // spaced default name.
                    let new_id = renzora_scene_api::unique_entity_name(world, id, entity);
                    if let Ok(mut em) = world.get_entity_mut(entity) {
                        em.insert(Name::new(new_id));
                    }
                    self.entity = entity;
                }
            }
            SpawnEntityKind::Component {
                type_id,
                display_name,
            } => {
                let add_fn = world.get_resource::<InspectorRegistry>().and_then(|r| {
                    r.iter()
                        .find(|e| e.type_id == type_id.as_str())
                        .and_then(|e| e.add_fn)
                });
                if let Some(f) = add_fn {
                    let e = world
                        .spawn((Name::new(display_name.clone()), Transform::default()))
                        .id();
                    f(world, e);
                    self.entity = e;
                }
            }
        }
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            sel.set(Some(self.entity));
        }
    }
    fn undo(&mut self, world: &mut World) {
        if let Some(sel) = world.get_resource::<EditorSelection>() {
            if sel.get() == Some(self.entity) {
                sel.clear();
            }
        }
        if let Ok(e) = world.get_entity_mut(self.entity) {
            e.despawn();
        }
    }
}


// ──────────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use super::*;
    // The cap lives with the stacks it bounds, in the contract crate — not
    // copied here, so this test cannot go on asserting a number the engine has
    // stopped using.
    use renzora_shell_api::undo::MAX_DEPTH;

    /// Records every execute/undo into a shared log resource so tests can
    /// assert *which* command ran and in *what order*, plus a net counter.
    #[derive(Resource, Default)]
    struct Log {
        events: Vec<String>,
        counter: i32,
    }

    /// Minimal command with no GPU/asset dependencies. `execute` adds `delta`
    /// to the counter and logs `"exec:{id}"`; `undo` subtracts and logs
    /// `"undo:{id}"`.
    struct CounterCmd {
        id: String,
        delta: i32,
        merge_with_same_id: bool,
    }

    impl CounterCmd {
        fn new(id: &str, delta: i32) -> Box<dyn UndoCommand> {
            Box::new(CounterCmd {
                id: id.to_string(),
                delta,
                merge_with_same_id: false,
            })
        }
        fn mergeable(id: &str, delta: i32) -> Box<dyn UndoCommand> {
            Box::new(CounterCmd {
                id: id.to_string(),
                delta,
                merge_with_same_id: true,
            })
        }
    }

    impl UndoCommand for CounterCmd {
        fn label(&self) -> &str {
            &self.id
        }
        fn execute(&mut self, world: &mut World) {
            let mut log = world.resource_mut::<Log>();
            log.counter += self.delta;
            log.events.push(format!("exec:{}", self.id));
        }
        fn undo(&mut self, world: &mut World) {
            let mut log = world.resource_mut::<Log>();
            log.counter -= self.delta;
            log.events.push(format!("undo:{}", self.id));
        }
        fn merge(&mut self, other: &dyn UndoCommand) -> bool {
            if !self.merge_with_same_id {
                return false;
            }
            let any: &dyn Any = other;
            let Some(o) = any.downcast_ref::<CounterCmd>() else {
                return false;
            };
            if o.id != self.id {
                return false;
            }
            // Fold the other delta into ourselves.
            self.delta += o.delta;
            true
        }
    }

    /// Bare World with the resources the stack logic needs. Uses a non-Scene
    /// active context so the `DocumentTabState` branch is skipped entirely.
    fn world() -> World {
        let mut w = World::new();
        w.insert_resource(Log::default());
        // Not `UndoStacks { active, ..default() }`: the stack map behind it is
        // private now that the type lives in the contract crate, and functional
        // update needs to read every field. Set the one public field instead.
        w.init_resource::<UndoStacks>();
        w.resource_mut::<UndoStacks>().active = UndoContext::Lifecycle;
        w
    }

    fn ctx() -> UndoContext {
        UndoContext::Lifecycle
    }

    fn counter(w: &World) -> i32 {
        w.resource::<Log>().counter
    }

    fn events(w: &World) -> Vec<String> {
        w.resource::<Log>().events.clone()
    }

    /// The eye hides with its own marker and leaves the `Visibility` the game
    /// draws by alone; undo takes the marker off again.
    #[test]
    fn the_eye_hides_with_its_marker_not_visibility() {
        let mut w = World::new();
        let e = w.spawn(Visibility::Inherited).id();
        let mut cmd = VisibilityToggleCmd::new(e, true);
        cmd.execute(&mut w);
        assert!(w.get::<EditorHidden>(e).is_some());
        assert_eq!(w.get::<Visibility>(e), Some(&Visibility::Inherited));
        cmd.undo(&mut w);
        assert!(w.get::<EditorHidden>(e).is_none());
        // Redo is a second execute and must land in the same place.
        cmd.execute(&mut w);
        assert!(w.get::<EditorHidden>(e).is_some());
    }

    /// A scene saved before the marker carries the old eye's `Hidden`. Opening
    /// the eye clears it, and undo puts exactly that back.
    #[test]
    fn opening_the_eye_on_an_old_hidden_entity_shows_it_and_undo_restores() {
        let mut w = World::new();
        let e = w.spawn(Visibility::Hidden).id();
        let mut cmd = VisibilityToggleCmd::new(e, false);
        cmd.execute(&mut w);
        assert_eq!(w.get::<Visibility>(e), Some(&Visibility::Inherited));
        assert!(w.get::<EditorHidden>(e).is_none());
        cmd.undo(&mut w);
        assert_eq!(w.get::<Visibility>(e), Some(&Visibility::Hidden));
        assert!(w.get::<EditorHidden>(e).is_none());
    }

    #[test]
    fn execute_applies_command_and_records_it() {
        let mut w = world();
        execute(&mut w, ctx(), CounterCmd::new("a", 5));

        assert_eq!(counter(&w), 5, "execute should run the command");
        assert_eq!(events(&w), vec!["exec:a"]);
        let stacks = w.resource::<UndoStacks>();
        assert!(stacks.can_undo(&ctx()));
        assert!(!stacks.can_redo(&ctx()));
        let (undo, redo) = stacks.labels(&ctx());
        assert_eq!(undo, vec!["a"]);
        assert!(redo.is_empty());
    }

    #[test]
    fn record_pushes_without_executing() {
        let mut w = world();
        record(&mut w, ctx(), CounterCmd::new("a", 5));

        // record must NOT call execute.
        assert_eq!(counter(&w), 0);
        assert!(events(&w).is_empty());
        assert!(w.resource::<UndoStacks>().can_undo(&ctx()));
    }

    #[test]
    fn push_three_undo_twice_yields_exact_state() {
        let mut w = world();
        execute(&mut w, ctx(), CounterCmd::new("a", 1));
        execute(&mut w, ctx(), CounterCmd::new("b", 10));
        execute(&mut w, ctx(), CounterCmd::new("c", 100));
        assert_eq!(counter(&w), 111);

        let active = ctx();
        w.resource_mut::<UndoStacks>().active = active.clone();

        undo_once(&mut w); // undo c
        undo_once(&mut w); // undo b

        assert_eq!(counter(&w), 1, "only 'a' should remain applied");
        // Most recent undone first.
        assert_eq!(
            events(&w),
            vec!["exec:a", "exec:b", "exec:c", "undo:c", "undo:b"]
        );

        let stacks = w.resource::<UndoStacks>();
        let (undo, redo) = stacks.labels(&active);
        assert_eq!(undo, vec!["a"], "one entry left on undo stack");
        // redo deque is front=oldest-undone .. back=next-to-redo. `c` was
        // undone first (front), `b` second and is next to be redone (back).
        assert_eq!(redo, vec!["c", "b"]);
    }

    #[test]
    fn redo_reapplies_in_original_order() {
        let mut w = world();
        execute(&mut w, ctx(), CounterCmd::new("a", 1));
        execute(&mut w, ctx(), CounterCmd::new("b", 10));
        execute(&mut w, ctx(), CounterCmd::new("c", 100));

        undo_once(&mut w); // undo c
        undo_once(&mut w); // undo b
        assert_eq!(counter(&w), 1);

        redo_once(&mut w); // redo b (next-to-redo is back of redo deque)
        assert_eq!(counter(&w), 11);
        redo_once(&mut w); // redo c
        assert_eq!(counter(&w), 111);

        assert_eq!(
            events(&w).iter().filter(|e| e.starts_with("exec")).count(),
            5,
            "3 initial execs + 2 redos"
        );
        let stacks = w.resource::<UndoStacks>();
        assert!(stacks.can_undo(&ctx()));
        assert!(!stacks.can_redo(&ctx()), "redo stack drained");
        let (undo, _redo) = stacks.labels(&ctx());
        assert_eq!(undo, vec!["a", "b", "c"]);
    }

    #[test]
    fn new_action_after_undo_clears_redo_stack() {
        let mut w = world();
        execute(&mut w, ctx(), CounterCmd::new("a", 1));
        execute(&mut w, ctx(), CounterCmd::new("b", 10));

        undo_once(&mut w); // undo b -> redo has [b]
        assert!(w.resource::<UndoStacks>().can_redo(&ctx()));

        // A brand-new action must invalidate the redo branch.
        execute(&mut w, ctx(), CounterCmd::new("c", 100));

        let stacks = w.resource::<UndoStacks>();
        assert!(!stacks.can_redo(&ctx()), "redo invalidated by new action");
        let (undo, redo) = stacks.labels(&ctx());
        assert_eq!(undo, vec!["a", "c"]);
        assert!(redo.is_empty());
        assert_eq!(counter(&w), 101, "a(1) + c(100), b was undone");
    }

    #[test]
    fn undo_on_empty_stack_is_noop_and_emits_exhausted() {
        let mut w = world();
        w.init_resource::<Messages<UndoExhausted>>();

        undo_once(&mut w);

        assert_eq!(counter(&w), 0);
        assert!(events(&w).is_empty());
        let msgs = w.resource::<Messages<UndoExhausted>>();
        assert_eq!(
            msgs.iter_current_update_messages().count(),
            1,
            "undo on empty stack writes UndoExhausted"
        );
    }

    #[test]
    fn redo_on_empty_stack_is_noop_and_emits_exhausted() {
        let mut w = world();
        w.init_resource::<Messages<UndoExhausted>>();

        redo_once(&mut w);

        assert_eq!(counter(&w), 0);
        assert!(events(&w).is_empty());
        let msgs = w.resource::<Messages<UndoExhausted>>();
        assert_eq!(msgs.iter_current_update_messages().count(), 1);
    }

    #[test]
    fn clear_drops_both_stacks_for_context() {
        let mut w = world();
        execute(&mut w, ctx(), CounterCmd::new("a", 1));
        undo_once(&mut w); // populate redo
        {
            let s = w.resource::<UndoStacks>();
            assert!(s.can_redo(&ctx()));
        }

        w.resource_mut::<UndoStacks>().clear(&ctx());

        let s = w.resource::<UndoStacks>();
        assert!(!s.can_undo(&ctx()));
        assert!(!s.can_redo(&ctx()));
        let (undo, redo) = s.labels(&ctx());
        assert!(undo.is_empty() && redo.is_empty());
    }

    #[test]
    fn clear_is_scoped_to_one_context() {
        let mut w = world();
        execute(&mut w, UndoContext::Lifecycle, CounterCmd::new("a", 1));
        execute(
            &mut w,
            UndoContext::Other("x".into()),
            CounterCmd::new("b", 2),
        );

        w.resource_mut::<UndoStacks>().clear(&UndoContext::Lifecycle);

        let s = w.resource::<UndoStacks>();
        assert!(!s.can_undo(&UndoContext::Lifecycle));
        assert!(
            s.can_undo(&UndoContext::Other("x".into())),
            "other context untouched"
        );
    }

    #[test]
    fn clear_all_wipes_every_context() {
        let mut w = world();
        execute(&mut w, UndoContext::Lifecycle, CounterCmd::new("a", 1));
        execute(
            &mut w,
            UndoContext::Other("x".into()),
            CounterCmd::new("b", 2),
        );

        w.resource_mut::<UndoStacks>().clear_all();

        let s = w.resource::<UndoStacks>();
        assert!(!s.can_undo(&UndoContext::Lifecycle));
        assert!(!s.can_undo(&UndoContext::Other("x".into())));
    }

    #[test]
    fn capacity_evicts_oldest_entries() {
        let mut w = world();
        // Push one more than the cap.
        for i in 0..(MAX_DEPTH + 1) {
            record(&mut w, ctx(), CounterCmd::new(&format!("c{i}"), 1));
        }

        let s = w.resource::<UndoStacks>();
        let (undo, _redo) = s.labels(&ctx());
        assert_eq!(undo.len(), MAX_DEPTH, "stack capped at MAX_DEPTH");
        // Oldest ("c0") evicted; newest still present at the back.
        assert_eq!(undo.first().map(String::as_str), Some("c1"));
        assert_eq!(
            undo.last().map(String::as_str),
            Some(format!("c{}", MAX_DEPTH).as_str())
        );
    }

    #[test]
    fn merge_folds_two_pushes_into_one_entry() {
        let mut w = world();
        // Two consecutive mergeable pushes with the same id collapse into a
        // single undo entry, with deltas folded together.
        record(&mut w, ctx(), CounterCmd::mergeable("drag", 1));
        record(&mut w, ctx(), CounterCmd::mergeable("drag", 4));

        let (undo, _redo) = w.resource::<UndoStacks>().labels(&ctx());
        assert_eq!(undo, vec!["drag"], "two merges -> one entry");

        // `record` does NOT execute, so the counter is still 0 here. Undoing
        // the single merged entry reverses the *combined* delta (1 + 4 = 5),
        // taking the counter to -5 — proving the second push folded into the
        // first (delta 5) rather than stacking as two separate entries.
        undo_once(&mut w);
        assert_eq!(counter(&w), -5);
    }

    #[test]
    fn seal_prevents_merge_of_next_edit() {
        let mut w = world();
        // Two mergeable pushes normally collapse (see above). A seal between
        // them marks a gesture boundary, so the second must NOT merge.
        record(&mut w, ctx(), CounterCmd::mergeable("drag", 1));
        seal(&mut w, &ctx());
        record(&mut w, ctx(), CounterCmd::mergeable("drag", 4));

        let (undo, _redo) = w.resource::<UndoStacks>().labels(&ctx());
        assert_eq!(undo, vec!["drag", "drag"], "seal splits the two gestures");
    }

    #[test]
    fn push_after_seal_resets_the_seal() {
        let mut w = world();
        // A seal only blocks the *next* push; the one after should merge again.
        record(&mut w, ctx(), CounterCmd::mergeable("drag", 1));
        seal(&mut w, &ctx());
        record(&mut w, ctx(), CounterCmd::mergeable("drag", 4)); // new entry (sealed)
        record(&mut w, ctx(), CounterCmd::mergeable("drag", 8)); // merges into it
        let (undo, _redo) = w.resource::<UndoStacks>().labels(&ctx());
        assert_eq!(undo, vec!["drag", "drag"], "seal is consumed by one push");
    }

    #[test]
    fn snapshot_cmd_restores_before_then_after() {
        let mut w = world();
        fn restore(w: &mut World, v: &i32) {
            w.resource_mut::<Log>().counter = *v;
        }
        // Simulate a gesture that already mutated state to 99; record before/after.
        w.resource_mut::<Log>().counter = 99;
        record(
            &mut w,
            ctx(),
            Box::new(SnapshotCmd {
                label: "snap".to_string(),
                before: 10_i32,
                after: 99_i32,
                restore,
                merge_key: None,
            }),
        );
        w.resource_mut::<UndoStacks>().active = ctx();

        undo_once(&mut w);
        assert_eq!(counter(&w), 10, "undo restores the before blob");
        redo_once(&mut w);
        assert_eq!(counter(&w), 99, "redo restores the after blob");
    }

    #[test]
    fn snapshot_cmd_merges_by_key_keeping_first_before() {
        let mut w = world();
        fn restore(w: &mut World, v: &i32) {
            w.resource_mut::<Log>().counter = *v;
        }
        let mk = |before: i32, after: i32| -> Box<dyn UndoCommand> {
            Box::new(SnapshotCmd {
                label: "graph".to_string(),
                before,
                after,
                restore,
                merge_key: Some("graph".to_string()),
            })
        };
        // Simulate a scrub: three per-frame snapshots with the same key collapse
        // into one entry spanning the first `before` (0) to the last `after` (3).
        record(&mut w, ctx(), mk(0, 1));
        record(&mut w, ctx(), mk(1, 2));
        record(&mut w, ctx(), mk(2, 3));
        let (undo, _redo) = w.resource::<UndoStacks>().labels(&ctx());
        assert_eq!(undo, vec!["graph"], "three keyed snapshots merge into one");
        w.resource_mut::<UndoStacks>().active = ctx();
        w.resource_mut::<Log>().counter = 3; // state is at the scrub's end
        undo_once(&mut w);
        assert_eq!(counter(&w), 0, "undo of the merged entry returns to first before");
    }

    #[test]
    fn non_merging_push_does_not_collapse() {
        let mut w = world();
        // Distinct ids must NOT merge even when mergeable.
        record(&mut w, ctx(), CounterCmd::mergeable("a", 1));
        record(&mut w, ctx(), CounterCmd::mergeable("b", 1));
        let (undo, _redo) = w.resource::<UndoStacks>().labels(&ctx());
        assert_eq!(undo, vec!["a", "b"]);
    }

    #[test]
    fn merge_clears_redo_branch() {
        let mut w = world();
        // Back is mergeable "drag"; populate the redo branch, then a same-id
        // mergeable arrives and must clear redo (merge path, not push path).
        record(&mut w, ctx(), CounterCmd::mergeable("drag", 1)); // undo=[drag]
        record(&mut w, ctx(), CounterCmd::new("z", 0)); // undo=[drag,z]
        undo_once(&mut w); // undo=[drag], redo=[z]
        assert!(w.resource::<UndoStacks>().can_redo(&ctx()));

        record(&mut w, ctx(), CounterCmd::mergeable("drag", 9)); // merges into back

        let s = w.resource::<UndoStacks>();
        assert!(!s.can_redo(&ctx()), "merge must clear the redo branch");
        let (undo, _redo) = s.labels(&ctx());
        assert_eq!(undo, vec!["drag"]);
    }

    #[test]
    fn can_undo_redo_false_for_unknown_context() {
        let w = world();
        let s = w.resource::<UndoStacks>();
        assert!(!s.can_undo(&UndoContext::Other("never".into())));
        assert!(!s.can_redo(&UndoContext::Other("never".into())));
        let (undo, redo) = s.labels(&UndoContext::Other("never".into()));
        assert!(undo.is_empty() && redo.is_empty());
    }
}

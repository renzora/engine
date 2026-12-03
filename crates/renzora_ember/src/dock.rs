//! Dockable panel layout — a reusable bevy_ui component.
//!
//! The [`DockTree`] model (a binary tree of `Split`s and `Leaf`s) plus the
//! bevy_ui reconciler and interaction systems that render and drive it:
//! draggable split dividers, tab drag-docking with drop zones + insertion
//! markers, in-place tab switching, hover, and a tab-bar secondary resize
//! handle. Used by the editor shell and available to games.
//!
//! ## Using it
//! Add [`DockPlugin`], set [`Dock::tree`], spawn a node tagged [`DockArea`]
//! where the dock should render, and flip [`DockDirty`] to build it. Each leaf's
//! content is left to the consumer — query the public [`DockLeaf`] and fill it
//! (the editor fills it with panels; a game with whatever).
//!
//! ## Layout
//! This file is the plugin and the public seam. The rest is split by concern:
//!
//! - [`tree`] — the model, and **nothing else**: no bevy_ui, so the layout is
//!   serialisable and the tree surgery is testable without a `World`
//! - [`reconcile`] — turning a tree into entities, and theming them
//! - [`drag`] — divider resize + tab/leaf drag and drop-zone resolution
//! - [`windows`] — floating dock windows, from tear-off to teardown
//! - [`interact`] — tab switch, focus, hover, close, collapse, undock
//! - [`components`] — what tabs/leaves/dividers carry, and the consumer seams
//! - [`routing`] — which of the three tree kinds a dock area belongs to
//! - [`sizing`]: side panels keep their size in pixels as the window resizes

use bevy::input::common_conditions::input_just_pressed;
use bevy::prelude::*;

use crate::UiInteraction;

pub mod components;
pub mod drag;
mod interact;
mod os_frame;
mod reconcile;
mod routing;
/// Installed by `EmberRuntimePlugin`: scroll areas need the cursor in a game too.
pub(crate) use routing::track_global_cursor;
mod sizing;
pub mod tree;
pub mod windows;

// The dock's surface has always been flat (`renzora_ember::dock::DockTree`,
// `::DockLeaf`, `::panel_active`, …) and a dozen crates spell it that way.
// Splitting the file is an internal concern, so the seam is re-exported rather
// than pushed onto every consumer.
pub use components::{
    tab_pane, BottomSnap, BottomSnapRequest, BottomStripMarkers, DockLeaf, DockTab,
    FixedAreaHeader, FocusPanelRequest, FocusedPanel, GlobalCursor, GrabRootDivider, TabPane,
};
pub use drag::DockDragWatch;
pub use tree::{DockTree, DropZone, SplitDirection};
pub use windows::{DockWindowRequest, DockWindowRequests, DockWindowState, DockWindows, FloatingDockArea};

use components::sync_panes;
use windows::DockWindowCloseRequests;

/// Adds the dock reconciler + interaction systems and the resources they need.
pub struct DockPlugin;

impl Plugin for DockPlugin {
    fn build(&self, app: &mut App) {
        // Registered here as well as by `renzora_project_watch`, and
        // `add_message` is idempotent so the second call is free.
        //
        // This crate links into the runtime as well as the editor, and the
        // watcher is Editor-scope, so a build that took the dock but not the
        // watcher would otherwise hand any reader of it a message nobody
        // registered, which panics on its first frame. (`scan_project_fonts`,
        // the reader this was added for, now follows `ProjectIndex` instead.)
        app.add_message::<renzora_project_api::project_files::ProjectFileChanged>()
            .init_resource::<Dock>()
            .init_resource::<DockDirty>()
            .init_resource::<FixedDock>()
            .init_resource::<DockWindows>()
            .init_resource::<DockWindowRequests>()
            .init_resource::<DockWindowCloseRequests>()
            .init_resource::<windows::FloatDrag>()
            .init_resource::<FocusPanelRequest>()
            .init_resource::<FocusedPanel>()
            .init_resource::<drag::PendingSwitch>()
            .init_resource::<drag::DraggedDivider>()
            .init_resource::<sizing::HeldSizes>()
            .init_resource::<BottomSnapRequest>()
            .init_resource::<BottomStripMarkers>()
            .init_resource::<GrabRootDivider>()
            .init_resource::<drag::TabDrag>()
            .init_resource::<DockDragWatch>()
            .add_systems(
                Update,
                (
                    // Before anything that routes by area: until the fixed
                    // area's entity is known, its leaves look like the
                    // primary's to `area_tree_mut` and a drag would edit the
                    // wrong tree.
                    track_fixed_dock_area.run_if(any_match_filter::<Added<FixedDockArea>>),
                    // Both drags live in resources, not `Local`s, so each gate
                    // sees a drag in flight and keeps it running to its release.
                    drag::divider_drag.run_if(drag::divider_drag_may_act),
                    drag::tab_drag.run_if(drag::tab_drag_may_act),
                    // Grip-press tear-offs land before the spawn below, so the
                    // window appears the same frame, like the Ctrl+drag path.
                    interact::tab_grip_interact.in_set(crate::UiInteractionReactions),
                    // Same frame as the tear-off gesture so the new window
                    // appears on the very next present. It returns at once with
                    // no request queued.
                    windows::spawn_dock_windows.run_if(windows::dock_window_requested),
                    // After spawn (picks up the tear-off grab the same frame).
                    windows::float_window_drag,
                    // After the tear-off follow, so this frame's grace for a
                    // window being torn off is set before its moves are read.
                    os_frame::float_os_move_redock,
                    // Each takes its request out of a resource and returns at
                    // once when there is none. In a chain, so a switch queued by
                    // the request is seen by the second gate the same frame.
                    interact::apply_focus_request
                        .run_if(|req: Res<FocusPanelRequest>| req.0.is_some()),
                    interact::apply_tab_switch
                        .run_if(|pending: Res<drag::PendingSwitch>| pending.0.is_some()),
                    // A pure function of the tabs' hover, their leaf's active tab
                    // and the theme; all three show up as changes.
                    interact::tab_hover.run_if(interact::tab_look_changed),
                    interact::tab_close_hover.run_if(any_match_filter::<(
                        With<components::TabClose>,
                        Changed<crate::UiCursor>,
                    )>),
                    // Keyed on a mouse press rather than `UiInteraction`, but a
                    // button going down is one of the set's triggers too.
                    interact::tab_close_click.in_set(crate::UiInteractionReactions),
                    // Rebuild last, in the same frame the model mutates, so the
                    // dock doesn't show a stale layout for a frame (flicker).
                    reconcile::rebuild_dock,
                    // Side panels keep their pixel size as the window resizes.
                    // After the divider drag, so a drag this frame reads as the
                    // user's ratio rather than one to hold against.
                    sizing::hold_panel_sizes,
                    // Toggle per-tab pane visibility after any rebuild.
                    sync_panes.run_if(components::panes_may_need_sync),
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    reconcile::add_panel_click.in_set(crate::UiInteractionReactions),
                    // Both return unless their button just went down.
                    interact::track_focused_panel.run_if(input_just_pressed(MouseButton::Left)),
                    // Gated on exactly the message it reads.
                    reconcile::tab_strip_wheel.run_if(on_message::<bevy::input::mouse::MouseWheel>),
                    // Both already skip everything unless the theme changed or a
                    // part was just built; eager, so each condition's tick moves.
                    reconcile::apply_dock_style.run_if(
                        resource_changed::<crate::style::Theme>
                            .or_eager(any_match_filter::<Added<reconcile::DockPart>>),
                    ),
                    reconcile::pad_dock_edges.run_if(
                        resource_changed::<crate::style::Theme>
                            .or_eager(any_match_filter::<(Added<DockArea>, Without<FixedDockArea>)>),
                    ),
                    windows::float_window_controls.in_set(crate::UiInteractionReactions),
                    interact::tab_grip_hover.run_if(any_match_filter::<(
                        Changed<UiInteraction>,
                        Or<(With<reconcile::TabGrip>, With<components::DockTab>)>,
                    )>),
                    interact::tab_context_menu.run_if(input_just_pressed(MouseButton::Right)),
                    interact::bottom_collapse_click.in_set(crate::UiInteractionReactions),
                ),
            )
            // In PostUpdate, before `camera_system` evaluates render targets: a
            // dock window and its camera must die in the same frame (see
            // `DockWindowCloseRequests`). This also catches windows despawned
            // externally (e.g. Alt+F4 via bevy's `close_when_requested`) in the
            // same frame their `Window` component is removed.
            .add_systems(
                PostUpdate,
                (windows::process_dock_window_closes, windows::guard_dock_target_cameras)
                    .chain()
                    .before(bevy::camera::CameraUpdateSystems),
            );
    }
}

/// The live dock layout. Set [`Dock::tree`]; divider/tab drags mutate it in
/// place; it persists across rebuilds.
#[derive(Resource)]
pub struct Dock {
    pub tree: DockTree,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            tree: DockTree::Empty,
        }
    }
}

/// Run-condition: `true` while `id` is the active (visible) tab in its dock
/// leaf — `false` when it's a background tab or not in the dock at all.
///
/// Gate a panel's per-frame *view* systems with `.run_if(panel_active("id"))` so
/// they stand down while the panel isn't on screen. This is the systems-level
/// companion to the reactive layer's hidden-pane skip: reactions/keyed-lists are
/// gated automatically, but plain `Update` systems (directory scans, thumbnail
/// loading, per-tile layout) need an explicit run-condition, or a backgrounded
/// panel keeps burning frame time over entities nobody can see.
///
/// Gate only *view* work — leave a panel's always-on systems (e.g. the console's
/// log capture, which must keep collecting while hidden) ungated.
pub fn panel_active(
    id: &'static str,
) -> impl Fn(Option<Res<Dock>>, Option<Res<FixedDock>>, Option<Res<DockWindows>>) -> bool + Clone {
    move |dock: Option<Res<Dock>>,
          fixed: Option<Res<FixedDock>>,
          wins: Option<Res<DockWindows>>| {
        dock.is_some_and(|d| d.tree.is_active_tab(id))
            || fixed.is_some_and(|f| f.tree.is_active_tab(id))
            || wins.is_some_and(|w| w.0.iter().any(|s| s.tree.is_active_tab(id)))
    }
}

/// Is `panel` the active (visible) tab in the primary dock, the [`FixedDock`],
/// or any floating dock window? The non-run-condition companion to
/// [`panel_active`] for callers that check from a `World` or with resources in
/// hand.
///
/// The fixed area must be counted here or a panel docked into it would be
/// gated off by its own `panel_active` run-condition — visible on screen and
/// not updating, which is worse than the wasted work the gate exists to avoid.
pub fn panel_visible_anywhere(
    id: &str,
    dock: Option<&Dock>,
    fixed: Option<&FixedDock>,
    wins: Option<&DockWindows>,
) -> bool {
    dock.is_some_and(|d| d.tree.is_active_tab(id))
        || fixed.is_some_and(|f| f.tree.is_active_tab(id))
        || wins.is_some_and(|w| w.0.iter().any(|s| s.tree.is_active_tab(id)))
}

/// A second, non-floating dock area pinned wherever the consumer puts its
/// [`FixedDockArea`] node — the editor shell renders it as the global bottom
/// panel, overlaid on the primary dock and shared by every workspace.
///
/// It is a peer of [`Dock`], not a region inside it. That is the whole point:
/// the primary tree belongs to whichever workspace is active and is swapped
/// wholesale on a workspace switch, so anything living inside it is
/// per-workspace by construction. A tree held out here survives the swap, and
/// resizing it cannot perturb the workspace's split ratios because it isn't in
/// that tree to begin with.
///
/// `area` is filled in by [`track_fixed_dock_area`] once the consumer's node
/// exists; the routing helpers use it to tell this area's leaves apart from the
/// primary's. `dirty` is the per-area rebuild flag — the fixed counterpart of
/// [`DockDirty`], mirroring how each floating window carries its own.
#[derive(Resource)]
pub struct FixedDock {
    pub tree: DockTree,
    /// The [`FixedDockArea`] node, once it has been spawned. `None` before then
    /// (and after a chrome rebuild despawns it, until the next one is tracked).
    pub area: Option<Entity>,
    pub dirty: bool,
}

impl Default for FixedDock {
    fn default() -> Self {
        Self {
            tree: DockTree::Empty,
            area: None,
            dirty: false,
        }
    }
}

/// Tag the node the [`FixedDock`] should render into. The consumer owns where
/// this sits and how big it is; the dock only fills it.
#[derive(Component)]
pub struct FixedDockArea;

/// Keep [`FixedDock::area`] pointing at the live [`FixedDockArea`] node.
///
/// The shell despawns and respawns its whole chrome (theme switches, DPI
/// changes), so this cannot be a one-shot at startup — the entity changes
/// identity underneath us. Re-tracking also re-arms `dirty`, because a freshly
/// spawned area is empty and nothing else would ask for it to be filled.
fn track_fixed_dock_area(
    mut fixed: ResMut<FixedDock>,
    areas: Query<Entity, Added<FixedDockArea>>,
) {
    if let Some(area) = areas.iter().next() {
        fixed.area = Some(area);
        fixed.dirty = true;
    }
}

/// Tag the node the dock should render into. Flip [`DockDirty`] to (re)build.
#[derive(Component)]
pub struct DockArea;

/// Set to rebuild the dock subtree (structure changed, or first build). Tab
/// switches do NOT set this — they update in place.
#[derive(Resource, Default)]
pub struct DockDirty(pub bool);

/// Open (or focus) `panel` in the live dock and flag a rebuild.
///
/// The bevy_ui shell renders from this [`Dock`] model, so a panel added
/// programmatically (a "go to Marketplace" button in another panel, the
/// asset-uploader button, …) only becomes visible once [`DockDirty`] is armed.
/// Mutating the tree via `focus_or_add_panel` alone leaves the rebuild
/// un-triggered until something else (e.g. a theme switch) sets the flag — that
/// was the "nothing happens until I change the theme" bug. Always go through
/// this so both steps happen together.
pub fn open_or_focus_panel(world: &mut World, panel: &str) {
    if let Some(mut dock) = world.get_resource_mut::<Dock>() {
        dock.tree.adopt_panel(panel);
    }
    if let Some(mut dirty) = world.get_resource_mut::<DockDirty>() {
        dirty.0 = true;
    }
}

// ── Defaults a consumer overrides ────────────────────────────────────────────

/// Default tab title + icon for a panel id (humanized + a neutral dot).
/// Consumers override with real metadata (e.g. the editor's panel registry).
pub(crate) fn tab_meta(id: &str) -> (String, &'static str) {
    (humanize(id), "circle")
}

/// `code_editor` → `Code Editor`.
pub fn humanize(id: &str) -> String {
    id.split('_')
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod workspace_switch_tests {
    use super::*;
    use crate::font::EmberFonts;
    use crate::panel::RegisterPanelContent;

    fn fonts() -> EmberFonts {
        EmberFonts {
            ui: Default::default(),
            phosphor: Handle::default(),
            mono: Default::default(),
            default_ui: Default::default(),
            default_mono: Default::default(),
        }
    }

    fn app(tree: DockTree) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.insert_resource(fonts())
            .insert_resource(Dock { tree })
            .insert_resource(DockDirty(true))
            .init_resource::<FixedDock>()
            .init_resource::<DockWindows>()
            .init_resource::<BottomStripMarkers>();
        for id in ["a", "b", "c"] {
            app.register_panel_content(id, false, move |commands, _| {
                commands.spawn((Node::default(), Name::new(format!("built:{id}")))).id()
            });
        }
        // panel-systems-ungated: a test harness driving the dock itself, not a panel's systems
        app.add_systems(Update, (reconcile::rebuild_dock, sync_panes).chain());
        app.world_mut().spawn((Node::default(), DockArea));
        app
    }

    /// Ids of the panes reachable from the dock area, with their leaf's id.
    fn mounted(app: &mut App) -> Vec<String> {
        let world = app.world_mut();
        let area = world.query_filtered::<Entity, With<DockArea>>().single(world).unwrap();
        let mut out = Vec::new();
        let mut stack = vec![area];
        while let Some(e) = stack.pop() {
            if let Some(p) = world.get::<TabPane>(e) {
                out.push(p.id.clone());
            }
            if let Some(kids) = world.get::<Children>(e) {
                stack.extend(kids.iter());
            }
        }
        out.sort();
        out
    }

    #[test]
    fn switching_the_tree_builds_the_new_panels() {
        let mut app = app(DockTree::leaf("a"));
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(mounted(&mut app), vec!["a"]);

        // A workspace switch: a whole new tree, one panel shared, one new.
        app.world_mut().resource_mut::<Dock>().tree = DockTree::tabs(&["b"]);
        app.world_mut().resource_mut::<DockDirty>().0 = true;
        for _ in 0..4 {
            app.update();
        }
        assert_eq!(mounted(&mut app), vec!["b"]);
    }

    /// Once a pane is showing, further rebuilds (the shell re-arms the dock
    /// for a frame or two after a switch) must carry it over, not tear it down
    /// and build it again: that is a visible flicker. Records what is mounted
    /// on every frame and fails on any frame where a mounted pane went away.
    #[test]
    fn rebuilds_after_a_switch_do_not_flicker_the_panes() {
        let mut app = app(DockTree::leaf("a"));
        for _ in 0..4 {
            app.update();
        }
        app.world_mut().resource_mut::<Dock>().tree = DockTree::tabs(&["b"]);
        app.world_mut().resource_mut::<DockDirty>().0 = true;
        let mut frames = Vec::new();
        for frame in 0..8 {
            if frame == 2 || frame == 4 {
                app.world_mut().resource_mut::<DockDirty>().0 = true;
            }
            app.update();
            frames.push(mounted(&mut app));
        }
        let first_shown = frames.iter().position(|f| f == &vec!["b".to_string()]).expect("b never mounted");
        assert!(
            frames[first_shown..].iter().all(|f| f == &vec!["b".to_string()]),
            "pane flickered after it first showed: {frames:?}"
        );
    }
}

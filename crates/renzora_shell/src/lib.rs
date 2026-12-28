//! `renzora_shell` — the bevy_ui-native editor shell.
//!
//! The editor's chrome (menu bar, ribbon, scene switcher, status bar) plus the
//! wiring that drives the reusable [`renzora_ui`] dock. The dock itself —
//! splits, tabs, drag-docking — lives in `renzora_ui::dock`; the shell just
//! supplies the layout, the dock area, and editor-specific behavior.
//!
//! What stays in this file is the parts that own the *whole* shell: the plugin
//! and its system wiring, the workspace layout list, the one function that
//! spawns the chrome tree, and the persistence that writes it back to disk.
//! Each region of the chrome lives in its own module:
//!
//! - [`top_bar`] / [`top_menu`] — the top bar and its hamburger menu
//! - [`ribbon`] — the workspace switcher in the middle of that bar
//! - [`scene_switcher`] / [`documents`]: the open documents, listed and named in
//!   the top bar, and what moving between them does
//! - [`bottom_dock`] / [`panel_sets`] — the global bottom panel
//! - [`status_bar`] — the bottom bar and its theme/language dropups
//! - [`window_chrome`] / [`save_prompts`] — borderless-window controls and the
//!   two "unsaved changes" confirmations
//! - [`theme_bridge`] — theme → ember palette / shaders / fonts
//! - [`panels`] — panel titles, icons and content dispatch

use bevy::prelude::*;
use renzora_ui::UiCursor;

use renzora_ui::dock::{Dock, DockArea, DockDirty};
use renzora_ui::font::{icon_text, EmberFonts};
use renzora_ui::theme::{divider, header_bg, panel_bg, rgb, text_muted, window_bg};
use renzora_ui::interaction::BLOCK;
use renzora_ui::{EmberPlugin, UiInteraction, UiInteractionReactions};

pub mod dock;

pub mod menu_command;
// The macOS menu bar lives outside the window, so only AppKit can draw it. Every
// other platform's menu is the in-app hamburger, which is on all of them.
#[cfg(target_os = "macos")]
mod native_menu;
mod about;
mod bottom_dock;
mod contributors;
mod documents;
mod panel_sets;
mod panels;
mod play_controls;
mod play_focus;
#[cfg(not(target_arch = "wasm32"))]
mod new_plugin;
mod plugin_install;
mod ribbon;
mod save_prompts;
mod scene_switcher;
mod title_bar_colour;
mod status_bar;
mod theme_bridge;
mod toasts;
mod top_bar;
mod top_menu;
mod window_chrome;

use dock::DockTree;

use bottom_dock::{
    animate_bottom_dock, bottom_dock_close_click, bottom_dock_drag_reveal, bottom_dock_grip_press,
    bottom_dock_mode_click, bottom_dock_resize_drag, clamp_bottom_dock_on_load,
    clear_bottom_dock_hover_on_hide, collapsed_bottom_bar_drag, collapsed_bottom_open_click,
    collapsed_bottom_tab_click, collapsed_bottom_tab_hover, sync_bottom_dock_mode_btn,
    sync_bottom_dock_node, sync_collapsed_bottom_bar, toggle_bottom_panel, BottomDock,
    BottomDockBtn, BottomDockCloseBtn, BottomDockDragHide, BottomDockGrip, BottomDockModeBtn,
    BottomDockResize, CollapsedBottomBar, DockAreaWrap, BOTTOM_DOCK_GRIP_H, BOTTOM_DOCK_Z,
};
use documents::{
    doc_tabs_follow_asset_path, sync_active_doc_to_workspace, sync_workspace_to_active_doc,
    DocTabMru,
};
use panel_sets::{
    bottom_set_drag, bottom_set_focus_rename, bottom_set_menu_click, bottom_set_rename_commit,
    build_bottom_set_menu, default_panel_set_name, sync_bottom_set_menu, BottomPanelSets,
    BottomSetDrag, BottomSetRename,
};
use panels::{apply_panel_meta, content_dispatch, seed_panel_meta};
use play_controls::{
    play_btn_click, track_global_scene_cameras, update_play_button, GlobalSceneHasCamera,
};
use ribbon::{
    ribbon_context_menu, ribbon_focus_rename, ribbon_interact, ribbon_rename_commit,
    workspace_add_click, workspace_drop_to_new, RibbonDrag, RibbonRename,
};
use save_prompts::{
    close_tab_prompt_buttons, exit_on_os_close, exit_prompt_buttons, pending_close_after_save,
    pending_exit_after_save, pending_switch_after_save, process_exit_request,
    process_project_switch_request, process_tab_close_request, switch_prompt_buttons,
};
use status_bar::{apply_chrome_style, build_status_bar, ThemeMenuOpen};
use theme_bridge::{
    apply_theme_effects, bump_theme_revision, sync_theme_menu_open, theme_bridge,
    ThemeFilesRevision,
};
use top_bar::{build_top_bar, palette_btn_click, settings_btn_click, shell_action_chip, shell_action_press};
use window_chrome::{
    build_resize_zones, update_maximize_icon, window_btn_click, window_drag, window_resize_start,
};

#[cfg(target_arch = "wasm32")]
use window_chrome::{sync_web_fullscreen_icon, web_fullscreen_click};

#[derive(Default)]
pub struct ShellPlugin;

impl Plugin for ShellPlugin {
    fn build(&self, app: &mut App) {
        info!("[editor] ShellPlugin (bevy_ui editor shell)");
        app.add_plugins(EmberPlugin);
        // `shell_action_press` writes this, so the shell registers it rather
        // than relying on some plugin having called `register_shell_action`.
        // On the web nothing does (the marketplace is native-only), and the
        // system failed its parameter check every frame.
        app.add_message::<renzora_shell_api::ShellActionInvoked>();
        app.add_systems(
            Update,
            toasts::forward_toasts
                .run_if(|t: Option<Res<renzora_shell_api::Toasts>>| t.is_some_and(|t| !t.is_empty())),
        );
        // Restore the persisted per-workspace dock layout if one exists, else use
        // the built-in defaults. When restoring, append any *new* built-in
        // workspace whose name the saved file predates — so engine updates that
        // add a default workspace still surface it instead of being shadowed by an
        // older saved set. (A workspace the user deliberately removed reappearing
        // is the accepted trade-off; the alternative hides new defaults.)
        let defaults = dock::workspace_layouts();
        let restored = dock::load_dock_layouts();
        // Whether there was a layout file at all. It is the difference between
        // the two reasons the bottom panel can arrive empty below — nothing
        // saved yet, versus something saved by a build that kept the panel
        // inside the workspace trees.
        let fresh = restored.is_none();
        let (mut layouts, active, floating, closed_bottoms, saved_bottom) = match restored {
            Some((mut saved, active, floating, closed, bottom)) => {
                dock::upgrade_saved_layouts(&mut saved);
                for (name, tree) in defaults {
                    if !saved.iter().any(|(n, _)| n == &name) {
                        saved.push((name, tree));
                    }
                }
                let active = active.min(saved.len().saturating_sub(1));
                (saved, active, floating, closed, bottom)
            }
            None => (defaults, 0, Vec::new(), Default::default(), None),
        };
        // The bottom panel is global: one tree, shared by every workspace,
        // living beside the workspace layouts rather than inside one of them.
        // No shipped default puts it in a workspace tree, so there are three
        // cases and they must not be confused for one another:
        //
        // - a layout file that already has one — use it;
        // - no layout file at all — the shipped default (`default_bottom_dock`);
        // - a layout file *without* one — written by a build that kept a bottom
        //   strip in each workspace tree (and possibly a closed stash per
        //   workspace), so fold them all together once. See `migrate_bottom_dock`
        //   for why that fold deduplicates and why skipping it loses panels.
        //   Substituting the default here instead would silently discard the
        //   panels that user had arranged.
        let bottom_dock = match saved_bottom {
            Some(b) => b,
            None if fresh => dock::default_bottom_dock(),
            None => dock::migrate_bottom_dock(&mut layouts, &closed_bottoms),
        };
        // The panel's named tab-sets. A layout file that predates them (or one
        // just synthesized by the migration above) has none, which means the
        // single set it does have is whatever `tree` holds.
        let mut sets: Vec<(String, DockTree)> = bottom_dock
            .sets
            .iter()
            .map(|s| (s.name.clone(), s.tree.clone()))
            .collect();
        if sets.is_empty() {
            sets.push((default_panel_set_name(), bottom_dock.tree.clone()));
        }
        let bottom_active = bottom_dock.active.min(sets.len() - 1);
        app.insert_resource(renzora_ui::dock::FixedDock {
            // The active set's tree, not `bottom_dock.tree` — they agree in
            // every file this build writes, but a file whose `tree` was left
            // behind by an older build must not win over the sets.
            tree: sets[bottom_active].1.clone(),
            area: None,
            // Nothing to build until the shell chrome spawns the area node;
            // `track_fixed_dock_area` arms this when it does.
            dirty: false,
        });
        app.insert_resource(BottomPanelSets {
            sets,
            active: bottom_active,
        });
        app.insert_resource(BottomDock {
            height: bottom_dock.height,
            open: bottom_dock.open,
            mode: bottom_dock.mode,
            // Start at whichever end of the travel the restored state names —
            // animating a panel into place on the first frame of a session
            // reads as the editor still loading, not as a transition.
            slide: if bottom_dock.open { 1.0 } else { 0.0 },
        });
        // Empty on purpose. These marked which panels identified a collapsible
        // bottom strip *inside* a workspace tree, so ember could give that leaf
        // a collapse chevron and a snap-closed divider gesture. The bottom panel
        // is its own dock area now, with its own collapse button and its own
        // resize handle owned by the shell — a marker here would put a second,
        // dead chevron on whichever leaf happened to tab `console`, wired to a
        // `BottomSnapRequest` that nothing consumes any more.
        app.insert_resource(renzora_ui::dock::BottomStripMarkers(Vec::new()));
        // The dock starts on the active workspace (overrides DockPlugin's empty).
        app.insert_resource(Dock {
            tree: layouts[active].1.clone(),
        });
        app.insert_resource(ShellLayouts {
            layouts,
            active,
            plugin_provided: std::collections::HashSet::new(),
        });
        // Workspaces a plugin registered through `register_workspace`. This is
        // the dock the editor draws, so this is where they have to land. No tree
        // conversion either: this dock already speaks ember's `DockTree`, which
        // is the type a plugin registers with.
        app.init_resource::<renzora_ui::workspace::PendingWorkspaces>()
            .add_systems(
                Update,
                install_plugin_workspaces.run_if(
                    |p: Res<renzora_ui::workspace::PendingWorkspaces>| !p.0.is_empty(),
                ),
            );
        // The other half of that boundary: publish the workspace list outward
        // and perform switches asked for from outside this crate, so a plugin
        // can drive the ribbon without naming `ShellLayouts`.
        app.init_resource::<renzora_ui::workspace::WorkspaceSwitch>()
            .add_systems(Update, ribbon::exchange_workspace_switch);
        // Reopen persisted floating dock windows. The spawn system queues the
        // requests until ember's fonts are ready, so pushing them this early is
        // safe. (Inserted after `EmberPlugin` above, so `DockPlugin`'s
        // `init_resource` won't overwrite it.)
        if !floating.is_empty() {
            app.insert_resource(renzora_ui::dock::DockWindowRequests(
                floating
                    .into_iter()
                    .filter(|f| !matches!(f.tree, DockTree::Empty))
                    .map(|f| renzora_ui::dock::DockWindowRequest {
                        tree: f.tree,
                        position: f.position.map(|(x, y)| IVec2::new(x, y)),
                        size: UVec2::new(f.size.0.max(160), f.size.1.max(120)),
                        grab: false,
                    })
                    .collect(),
            ));
        }
        app.init_resource::<renzora_shell_api::ShellPanelRegistry>();
        app.init_resource::<renzora_shell_api::ShellStatusRegistry>();
        seed_panel_meta(app);
        // Without this both bottom-panel grip systems fail parameter validation
        // every frame ("Resource does not exist") and silently never run, which
        // reads exactly like a resize handle that isn't being hit.
        app.init_resource::<BottomDockResize>();
        app.init_resource::<BottomDockDragHide>();
        // Empty until the first About open asks GitHub for it.
        app.init_resource::<contributors::Contributors>();
        app.init_resource::<RibbonDrag>();
        app.init_resource::<RibbonRename>();
        app.init_resource::<BottomSetRename>();
        app.init_resource::<BottomSetDrag>();
        app.init_resource::<DocTabMru>();
        app.init_resource::<GlobalSceneHasCamera>();
        // Its answer is a function of the project's autoload list alone, which
        // only moves through a write to `CurrentProject`.
        app.add_systems(
            Update,
            track_global_scene_cameras
                .run_if(resource_exists_and_changed::<renzora_project_api::CurrentProject>),
        );
        // The Game panel alone while an embedded game runs. Exclusive (it
        // swaps whole resources), and cheap: it returns at once unless the
        // game has just started or stopped.
        app.init_resource::<play_focus::PlayFocus>();
        app.init_resource::<play_focus::RestartPending>();
        app.add_systems(
            Update,
            (
                play_focus::play_session_clicks.in_set(UiInteractionReactions),
                play_focus::finish_restart,
                play_focus::play_focus,
                (play_focus::hide_chrome, play_focus::fit_window_to_game)
                    .chain()
                    .run_if(play_focus::play_focus_live),
            )
                .chain(),
        );
        app.add_observer(doc_tabs_follow_asset_path);
        // The hamburger owns its own resource + systems; none of the four needs
        // ordering against anything here.
        top_menu::register(app);
        // Drains commands raised off-schedule — the native menu bar delivers its
        // clicks on a channel, with no system running at the moment of the click.
        menu_command::register(app);
        #[cfg(not(target_arch = "wasm32"))]
        new_plugin::register(app);
        #[cfg(target_os = "macos")]
        native_menu::register(app);
        app.init_resource::<ThemeMenuOpen>();
        app.init_resource::<ThemeFilesRevision>();
        app.add_systems(
            Update,
            (
                manage_shell_root.run_if(shell_root_mismatch),
                apply_panel_meta,
                ribbon_interact.run_if(ribbon::ribbon_drag_may_act),
                ribbon_context_menu
                    .run_if(bevy::input::common_conditions::input_just_pressed(MouseButton::Right)),
                ribbon_focus_rename.run_if(any_with_component::<ribbon::RibbonRenameInput>),
                ribbon_rename_commit.run_if(ribbon::ribbon_rename_live),
                content_dispatch,
                (
                    play_btn_click.in_set(UiInteractionReactions),
                    update_play_button,
                    play_controls::play_caret_click.in_set(UiInteractionReactions),
                    play_controls::update_play_caret,
                    play_controls::fill_device_rows.run_if(play_controls::device_rows_live),
                    scene_switcher::scene_switcher_open.in_set(UiInteractionReactions),
                    scene_switcher::switcher_interact
                        .run_if(resource_exists::<scene_switcher::SwitcherView>),
                ),
                (plugin_install::install_buttons, top_menu::reset_defaults_buttons)
                    .in_set(UiInteractionReactions),
                palette_btn_click.in_set(UiInteractionReactions),
                // `bump_theme_revision` first: an edit to a theme shader this
                // frame should re-apply this frame, not next.
                (
                    bump_theme_revision
                        .run_if(on_message::<renzora_project_api::project_files::ProjectFileChanged>),
                    theme_bridge.run_if(theme_bridge::theme_inputs_changed),
                    sync_theme_menu_open.run_if(theme_bridge::theme_dropup_changed),
                )
                    .chain(),
                (
                    // Its own early-out repaints only on a theme change or a
                    // freshly spawned bar.
                    apply_chrome_style.run_if(
                        resource_changed::<renzora_ui::style::Theme>
                            .or_eager(any_match_filter::<Added<status_bar::ChromeBar>>),
                    ),
                    title_bar_colour::sync_title_bar_colour,
                ),
                (
                    process_tab_close_request.run_if(resource_exists::<save_prompts::TabCloseRequest>),
                    close_tab_prompt_buttons.in_set(UiInteractionReactions),
                    pending_close_after_save
                        .run_if(resource_exists::<save_prompts::PendingCloseAfterSave>),
                ),
                (
                    // Acts only when the active document changes, and switching
                    // documents is a write to `DocumentTabState`.
                    sync_workspace_to_active_doc
                        .run_if(resource_exists_and_changed::<renzora_shell_api::DocumentTabState>),
                    sync_active_doc_to_workspace,
                    persist_dock_layout,
                ),
                (workspace_add_click.in_set(UiInteractionReactions), workspace_drop_to_new),
                // Only the button click is gated: `window_drag` keeps a
                // double-click timer in a `Local`.
                (
                    window_btn_click.in_set(UiInteractionReactions),
                    window_drag,
                    window_resize_start.in_set(UiInteractionReactions),
                    update_maximize_icon,
                ),
                // `exit_on_os_close` first: an Alt+F4 this frame should be
                // answered this frame, not next.
                (
                    exit_on_os_close.run_if(on_message::<bevy::window::WindowCloseRequested>),
                    process_exit_request.run_if(resource_exists::<save_prompts::ExitRequest>),
                    exit_prompt_buttons.in_set(UiInteractionReactions),
                    pending_exit_after_save
                        .run_if(resource_exists::<save_prompts::PendingExitAfterSave>),
                )
                    .chain(),
            ),
        );
        // Kept as its own `add_systems` call: the tuple above is already at the
        // 20-element limit for system tuples.
        app.add_systems(
            Update,
            (
                about::process_about_request.run_if(resource_exists::<about::ShowAboutRequested>),
                about::about_credit_click.in_set(UiInteractionReactions),
                status_bar::status_segment_click.in_set(UiInteractionReactions),
                status_bar::render_status_segments,
                (
                    contributors::poll_contributors,
                    about::about_contributors_fill,
                )
                    .chain(),
                // The third save prompt (File > New/Open/Recent Project). Here
                // rather than beside the other two only because the tuple above
                // is full.
                (
                    process_project_switch_request.run_if(
                        resource_exists::<save_prompts::ProjectSwitchRequest>
                            .or_else(resource_exists::<renzora_project_api::RequestSwitchProject>)
                            .or_else(resource_exists::<renzora_project_api::RequestEditorRestart>),
                    ),
                    switch_prompt_buttons.in_set(UiInteractionReactions),
                    pending_switch_after_save
                        .run_if(resource_exists::<save_prompts::PendingSwitchAfterSave>),
                ),
                // Web-only: the fullscreen toggle that stands in for the
                // window controls.
                #[cfg(target_arch = "wasm32")]
                (web_fullscreen_click, sync_web_fullscreen_icon),
                relocalize_on_language_change,
                (
                    settings_btn_click,
                    shell_action_press,
                    shell_action_chip,
                )
                    .in_set(UiInteractionReactions),
                sync_hierarchy_filter_to_workspace.run_if(dock_trees_changed),
                toggle_bottom_panel,
                (
                    // First: the one-shot load cap settles the restored height
                    // before anything else this frame reads or writes it.
                    clamp_bottom_dock_on_load,
                    sync_collapsed_bottom_bar,
                    collapsed_bottom_tab_click.in_set(UiInteractionReactions),
                    collapsed_bottom_open_click.in_set(UiInteractionReactions),
                    collapsed_bottom_bar_drag,
                    collapsed_bottom_tab_hover.run_if(any_match_filter::<(
                        Changed<UiInteraction>,
                        Or<(
                            With<bottom_dock::CollapsedBottomTab>,
                            With<bottom_dock::CollapsedBottomOpenBtn>,
                        )>,
                    )>),
                    bottom_dock_close_click.in_set(UiInteractionReactions),
                    bottom_dock_mode_click.in_set(UiInteractionReactions),
                    // Act, then rebuild the menu, so a switch or a new set is
                    // reflected in the same frame it was asked for. The rename
                    // commit runs first for the same reason: its result is one
                    // of the things the rebuild has to pick up.
                    bottom_set_rename_commit.run_if(panel_sets::bottom_set_rename_live),
                    // Before the click system and the rebuild: this is what
                    // decides whether a release was a pick or a reorder, and
                    // both change the list the rebuild reads.
                    bottom_set_drag.run_if(panel_sets::bottom_set_drag_may_act),
                    bottom_set_menu_click.in_set(UiInteractionReactions),
                    sync_bottom_set_menu.run_if(panel_sets::bottom_set_menu_stale),
                    bottom_set_focus_rename
                        .run_if(any_with_component::<panel_sets::BottomSetRenameInput>),
                    // Press before drag, so a grip press and the first motion
                    // of the same gesture can't be processed out of order.
                    bottom_dock_grip_press
                        .run_if(bevy::input::common_conditions::input_just_pressed(MouseButton::Left)),
                    bottom_dock_resize_drag.run_if(bottom_dock::bottom_dock_resizing),
                    // After everything that can flip `open`, before the node
                    // sync that draws the result: the auto-hide decides what
                    // `open` should be for this frame, then the animation
                    // advances toward it.
                    bottom_dock_drag_reveal.run_if(bottom_dock::bottom_dock_drag_reveal_live),
                    animate_bottom_dock.run_if(bottom_dock::bottom_dock_sliding),
                    // Last: apply whatever the above decided this frame, so the
                    // panel never renders a frame at a stale height or mode.
                    // Nested so the outer tuple stays inside the 20-system
                    // limit, and chained because both touch `UiInteraction`.
                    // `sync_bottom_dock_node` stays ungated: it re-clears the
                    // hidden controls' `UiInteraction` every frame they are
                    // hidden. The hover clear acts only on a show/hide edge,
                    // and both halves of `shown` live in `BottomDock`.
                    (
                        sync_bottom_dock_node,
                        clear_bottom_dock_hover_on_hide.run_if(resource_changed::<BottomDock>),
                    )
                        .chain(),
                    sync_bottom_dock_mode_btn.run_if(bottom_dock::bottom_dock_mode_btn_stale),
                )
                    .chain(),
            ),
        );
    }
}


/// The ribbon's workspace layouts and which one is active. Switching saves the
/// current dock tree back into the active slot (so per-layout edits persist)
/// and loads the chosen one into the ember [`Dock`].
#[derive(Resource)]
pub(crate) struct ShellLayouts {
    pub(crate) layouts: Vec<(String, DockTree)>,
    pub(crate) active: usize,
    /// Names supplied by a plugin this session, rather than by the built-in
    /// defaults or the save file.
    ///
    /// These are deliberately NOT persisted. A workspace arranges panels, and a
    /// plugin's panels leave with it, so a saved copy outlives the only thing
    /// that could fill it: uninstall the plugin and the ribbon keeps a
    /// workspace whose every tab opens empty, with nothing to explain why. The
    /// plugin re-registers on each launch, so the entry is rebuilt whenever it
    /// is genuinely there.
    ///
    /// The cost is that layout edits to a plugin's workspace do not survive a
    /// restart. That is the right way round: the plugin's tree is the
    /// definition, and the alternative is preserving an arrangement of panels
    /// that may no longer exist.
    pub(crate) plugin_provided: std::collections::HashSet<String>,
}

/// Install workspaces registered through
/// [`renzora_ui::workspace::RegisterWorkspace`].
///
/// Drained every frame rather than once at startup, because a native plugin
/// loads (and reloads, whenever its source moves) long after this crate's
/// `build` has run. A workspace from a plugin that arrives mid-session shows up
/// in the ribbon on the next frame.
///
/// Replaces by name. A reloading plugin re-registers on every rebuild, so
/// appending would grow the ribbon one duplicate per rebuild. Replacing also
/// means a saved layout for that name is overwritten by the plugin's, which is
/// the correct way round: the plugin's tree is the definition, and the saved one
/// may arrange panels that no longer exist.
fn install_plugin_workspaces(
    mut pending: ResMut<renzora_ui::workspace::PendingWorkspaces>,
    mut layouts: ResMut<ShellLayouts>,
) {
    if pending.0.is_empty() {
        return;
    }
    for request in pending.drain() {
        match layouts.layouts.iter().position(|(n, _)| *n == request.name) {
            Some(i) => layouts.layouts[i].1 = request.tree,
            None => layouts.layouts.push((request.name.clone(), request.tree)),
        }
        layouts.plugin_provided.insert(request.name.clone());
        info!("[shell] workspace `{}` registered", request.name);
    }
}

/// Marks the shell's root UI entity so it can be despawned when the backend
/// switches back to egui.
#[derive(Component)]
pub(crate) struct ShellRoot;

/// Live re-localization: when the active language changes, rebuild the chrome so
/// every widget re-reads `renzora_lang_api::t(...)` in the new language — the same
/// despawn-`ShellRoot` path a theme switch uses; `manage_shell_root` respawns the
/// chrome and re-arms `DockDirty`, so the dock rebuilds too (panel contents
/// re-localize, not just the bars).
///
/// Driven off the lock-free `revision()` counter rather than the `LanguageChanged`
/// message, so it needs no message registration and works regardless of plugin
/// load order. The counter is bumped by every pack registration, so it ticks
/// several times during startup; we skip the first observed value (and any tick
/// while the chrome isn't up yet) to avoid a spurious rebuild before the editor
/// has even spawned — only a genuine *change* after that triggers a rebuild.
fn relocalize_on_language_change(
    mut last_rev: Local<u64>,
    mut seen_once: Local<bool>,
    roots: Query<Entity, With<ShellRoot>>,
    mut dirty: ResMut<DockDirty>,
    mut commands: Commands,
) {
    let rev = renzora_lang_api::revision();
    if *last_rev == rev {
        return;
    }
    *last_rev = rev;
    // Swallow the first transition (startup registrations) and any change while
    // the chrome is absent — nothing to rebuild yet.
    if !*seen_once {
        *seen_once = true;
        return;
    }
    if roots.is_empty() {
        return;
    }
    for e in &roots {
        commands.entity(e).try_despawn();
    }
    // Cancel (don't request) any pending dock rebuild — the dock tree dies with
    // the chrome despawned above, and a same-frame `rebuild_dock` against it
    // panics on the dead entities (see `theme_bridge` for the full story).
    // `manage_shell_root` re-arms `DockDirty` when it respawns the chrome.
    dirty.0 = false;
}

// ── Systems ─────────────────────────────────────────────────────────────────

/// Run condition for [`manage_shell_root`]: the chrome's presence disagrees with
/// whether the editor is on screen, which is the only case it acts on. The same
/// test the system opens with, without dispatching it on the frames it passes.
fn shell_root_mismatch(
    splash: Option<Res<State<renzora_project_api::SplashState>>>,
    roots: Query<(), With<ShellRoot>>,
) -> bool {
    let want = splash.is_none_or(|s| *s.get() == renzora_project_api::SplashState::Editor);
    want == roots.is_empty()
}

/// Run condition for [`sync_hierarchy_filter_to_workspace`]: its answer is a
/// function of which panels are visible, and that lives in these three dock
/// trees. Nothing else writes the two resources it sets.
fn dock_trees_changed(
    dock: Option<Res<Dock>>,
    fixed: Option<Res<renzora_ui::dock::FixedDock>>,
    wins: Option<Res<renzora_ui::dock::DockWindows>>,
) -> bool {
    dock.is_some_and(|d| d.is_changed())
        || fixed.is_some_and(|f| f.is_changed())
        || wins.is_some_and(|w| w.is_changed())
}

/// Spawn the chrome + dock area (and trigger the ember dock to build into it),
/// but only once the splash is out of the way.
///
/// The chrome used to be spawned the moment fonts existed, which meant the whole
/// editor (top bar, doc tabs, dock, and every panel in it) was laid out and
/// rendering *underneath* the splash for as long as the splash was up. That is
/// invisible right up until a panel hoists something out of the shell's stacking
/// context: `ui_stack_system` treats any node with a `GlobalZIndex` as a stack
/// root, so the asset browser's drop-to-import overlay (`GlobalZIndex(500)`)
/// sorted level with the splash root's own 500 and, being pushed later, drew
/// *over* it. Dragging a file onto the launcher lit up an import target for a
/// project that isn't open yet.
///
/// Gating the spawn fixes that at the source rather than chasing z-indices: no
/// editor UI exists at all until the editor is what's on screen. Games don't
/// register `SplashState` and get the chrome immediately, which is the same
/// `Option<Res<State<..>>>` test `spawn_dock_windows` uses.
fn manage_shell_root(
    mut commands: Commands,
    fonts: Option<Res<EmberFonts>>,
    tm: Option<Res<renzora_theme::ThemeManager>>,
    theme_menu_open: Res<ThemeMenuOpen>,
    asset_server: Res<AssetServer>,
    splash: Option<Res<State<renzora_project_api::SplashState>>>,
    mut dirty: ResMut<DockDirty>,
    roots: Query<Entity, With<ShellRoot>>,
) {
    let want = splash.is_none_or(|s| *s.get() == renzora_project_api::SplashState::Editor);
    let have = !roots.is_empty();
    if want && !have {
        // Wait for fonts so text/icons render from the first frame.
        let Some(fonts) = fonts else {
            return;
        };
        // Set the palette from the active theme *before* spawning so the chrome
        // never builds with a stale palette (the theme_bridge's per-frame
        // set_palette can otherwise race the rebuild's spawn across a frame).
        let (themes, active) = if let Some(tm) = tm.as_ref() {
            renzora_ui::theme::set_palette(renzora_ui::theme::palette_from_theme(&tm.active_theme));
            apply_theme_effects(
                &tm.active_theme,
                &tm.active_theme_name,
                tm.active_theme_dir(),
                &asset_server,
            );
            (tm.available_themes.clone(), tm.active_theme_name.clone())
        } else {
            (Vec::new(), String::new())
        };
        spawn_shell(&mut commands, &fonts, &themes, &active, theme_menu_open.0);
        // Build the dock into the freshly-spawned `DockArea` (ember rebuilds it
        // from the persisted `Dock.tree`).
        dirty.0 = true;
    } else if !want && have {
        // Leaving the editor for the splash (a project switch). Same teardown as
        // `relocalize_on_language_change`, including cancelling a pending dock
        // rebuild: the dock tree dies with the chrome, and a `rebuild_dock` that
        // still thinks it has work to do would run against the dead entities.
        for e in &roots {
            commands.entity(e).try_despawn();
        }
        dirty.0 = false;
    }
}

// ── Chrome ──────────────────────────────────────────────────────────────────

fn spawn_shell(
    commands: &mut Commands,
    fonts: &EmberFonts,
    themes: &[String],
    active: &str,
    theme_menu_open: bool,
) {
    let font = &fonts.ui;
    let root = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                // Zero minimum, or the root grows to fit its content instead of
                // the window. Bevy 0.20's layout gives a root's automatic
                // minimum height its content height, so a tall panel made the
                // shell twice the window's height and pushed the status bar off
                // the bottom.
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            BackgroundColor(rgb(window_bg())),
            ShellRoot,
            renzora_scene_api::HideInHierarchy,
            Name::new("Renzora Shell"),
        ))
        .id();

    // Top bar, then the dock. The open documents are listed in the top bar's
    // scene switcher rather than a strip of their own (see [`documents`]).
    let top_bar = build_top_bar(commands, font, fonts);

    // Wrapper holding the workspace dock and the global bottom panel overlaid
    // on it. The bottom panel CANNOT be a child of the `DockArea`: ember's
    // `rebuild_area` despawns every child of the area it rebuilds, so the
    // overlay would be destroyed on the next tab drag. As a sibling inside a
    // relatively-positioned wrapper, `bottom: 0` anchors it to the bottom of
    // the dock region — above the collapsed strip and status bar, which are
    // rows below this wrapper in the shell column.
    let dock_wrap = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_basis: Val::Px(0.0),
                position_type: PositionType::Relative,
                // A column so the bottom panel can join the flow in Layout
                // mode and take height off the dock area above it. In Overlay
                // mode the panel is absolute and the dock area is the only
                // in-flow child, so the direction makes no difference there.
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            DockAreaWrap,
            Name::new("dock-wrap"),
        ))
        .id();

    // Dock area — ember reconciles the dock into this (tagged `DockArea`).
    let dock_area = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_grow: 1.0,
                // Zero minimum so a tall panel's content can't inflate the dock
                // area's min-content height and push it past the window (the
                // flexbox min-content trap — `overflow: clip` alone doesn't
                // override it). Without this, tall content blows up every leaf.
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_basis: Val::Px(0.0),
                overflow: Overflow::clip(),
                ..default()
            },
            DockArea,
            Name::new("dock-area"),
        ))
        .id();

    // The global bottom panel: one dock area shared by every workspace,
    // overlaid on the bottom of the dock region. `sync_bottom_dock_node` drives
    // its height and visibility from [`BottomDock`]; ember fills it from
    // [`renzora_ui::dock::FixedDock`].
    //
    // Absolute, so growing it covers the workspace panels instead of
    // compressing them — the workspace's own split ratios are never touched by
    // a bottom-panel resize, which is the behaviour the old in-tree strip could
    // not give (there, dragging its divider *was* an edit to the workspace
    // layout).
    let bottom_dock_area = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                bottom: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Px(dock::BOTTOM_DOCK_HEIGHT),
                min_width: Val::Px(0.0),
                min_height: Val::Px(0.0),
                // Only bites in Layout mode, where the panel is an in-flow row:
                // without it flexbox would shrink the panel instead of the dock
                // area above, and the height we just set would be a suggestion.
                flex_shrink: 0.0,
                border: UiRect::top(Val::Px(1.0)),
                overflow: Overflow::clip(),
                display: Display::None,
                ..default()
            },
            BackgroundColor(rgb(panel_bg())),
            BorderColor::all(rgb(divider())),
            GlobalZIndex(BOTTOM_DOCK_Z),
            DockArea,
            renzora_ui::dock::FixedDockArea,
            // It floats over the workspace panels, so it has to swallow pointer
            // events like any other overlay surface — without this a click or
            // scroll inside it bleeds through to the viewport behind.
            //
            // The `UiCursor` is not optional decoration:
            // `update_pointer_over_overlay` queries `(&UiCursor,
            // &Node)` filtered on `OverlaySurface`, so a surface without one
            // never matches the query and the marker silently does nothing.
            renzora_ui::widgets::OverlaySurface,
            UiCursor::default(),
            Name::new("bottom-dock-area"),
        ))
        .id();

    // Top-edge resize grip for the bottom panel.
    //
    // A sibling of the panel, not a child of it, for the same reason the panel
    // is a sibling of the dock area: `rebuild_area` despawns every child of the
    // area it rebuilds, so a grip parented to the panel would vanish the first
    // time a tab moved inside it. `sync_bottom_dock_node` keeps its `bottom`
    // offset on the panel's top edge.
    let bottom_dock_grip = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                bottom: Val::Px(dock::BOTTOM_DOCK_HEIGHT - BOTTOM_DOCK_GRIP_H * 0.5),
                width: Val::Percent(100.0),
                height: Val::Px(BOTTOM_DOCK_GRIP_H),
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::NONE),
            // One tier above the panel: sibling order is not enough once the
            // panel itself is on a `GlobalZIndex` tier, and the band overhangs
            // the dock area above, whose graph panels hoist themselves to the
            // root order too.
            GlobalZIndex(BOTTOM_DOCK_Z + 1),
            UiInteraction::default(),
            // Not decoration: the marker's insertion hook forces
            // `BLOCK`. Every UI node starts as `PASS_THROUGH`, so without this
            // the press falls straight
            // through to the panel underneath and the grip does nothing —
            // which is exactly how the first cut of this failed.
            renzora_ui::resize::ResizeHandle,
            renzora_ui::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::NsResize),
            BottomDockGrip,
            Name::new("bottom-dock-grip"),
        ))
        .id();

    // Close (collapse) button, top-right of the open panel. A sibling for the
    // same reason as the grip: `rebuild_area` despawns the panel's children.
    let bottom_dock_close = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(6.0),
                bottom: Val::Px(dock::BOTTOM_DOCK_HEIGHT - 26.0),
                width: Val::Px(22.0),
                height: Val::Px(22.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::NONE),
            // Above the panel's own dock content, which sits in the panel's
            // stacking context one tier below.
            GlobalZIndex(BOTTOM_DOCK_Z + 2),
            UiInteraction::default(),
            // Blocks for the same reason as the set dropdown beside it: the
            // header filler underneath is a resize surface, and hover leaking
            // to it puts an ns-resize cursor on this button.
            BLOCK,
            renzora_ui::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            BottomDockCloseBtn,
            BottomDockBtn,
            Name::new("bottom-dock-close"),
        ))
        .id();
    let close_icon = icon_text(
        commands,
        &fonts.phosphor,
        "caret-down",
        text_muted(),
        14.0,
    );
    commands.entity(bottom_dock_close).add_child(close_icon);

    // Overlay/Layout mode button, immediately left of the collapse button.
    // Spawned with the `Overlay` glyph and tooltip; `sync_bottom_dock_mode_btn`
    // swaps both whenever the mode changes (including the first frame after a
    // saved `Layout` is restored, since the resource reads as changed then).
    let bottom_dock_mode = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(30.0),
                bottom: Val::Px(dock::BOTTOM_DOCK_HEIGHT - 26.0),
                width: Val::Px(22.0),
                height: Val::Px(22.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                display: Display::None,
                ..default()
            },
            BackgroundColor(Color::NONE),
            GlobalZIndex(BOTTOM_DOCK_Z + 2),
            UiInteraction::default(),
            // See the collapse button: without this the resize filler under the
            // corner controls takes the hover, and the cursor.
            BLOCK,
            renzora_ui::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            renzora_ui::widgets::HoverTooltip::new(renzora_lang_api::t_or(
                "shell.bottom_dock.mode_overlay",
                "Overlay — floats over the workspace",
            )),
            BottomDockModeBtn,
            BottomDockBtn,
            Name::new("bottom-dock-mode"),
        ))
        .id();
    let mode_icon = icon_text(commands, &fonts.phosphor, "stack", text_muted(), 14.0);
    commands.entity(bottom_dock_mode).add_child(mode_icon);

    let bottom_dock_sets = build_bottom_set_menu(commands, fonts);

    commands.entity(dock_wrap).add_children(&[
        dock_area,
        bottom_dock_area,
        bottom_dock_grip,
        bottom_dock_sets,
        bottom_dock_mode,
        bottom_dock_close,
    ]);

    // Collapsed bottom-panel strip: the closed bottom panel's header stays
    // visible (tabs included); [`sync_collapsed_bottom_bar`] shows it and fills
    // the tabs whenever the bottom panel is closed. Sized/styled to match a
    // dock leaf's tab bar.
    let collapsed_bottom = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(28.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(2.0),
                flex_shrink: 0.0,
                border: UiRect::top(Val::Px(1.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(rgb(header_bg())),
            BorderColor::all(rgb(divider())),
            // Interactive: dragging the strip's background upward reopens the
            // panel and resizes it in one gesture (see
            // [`collapsed_bottom_bar_drag`]).
            //
            // No `HoverCursor` here — it lives on the strip's filler instead.
            // `apply_cursor_icon` takes the first hovered entity carrying one
            // and does no topmost resolution, so a resize cursor on the bar
            // competes with the tabs and the chevron nested inside it and wins
            // often enough to show ns-resize while hovering a tab.
            UiInteraction::default(),
            // It sits over whatever the panels below leave exposed, so it must
            // swallow pointer events like any floating surface — without this a
            // click or scroll on the strip bleeds into the viewport behind it.
            // The `UiCursor` is required: `update_pointer_over_overlay`
            // queries for it, so a surface without one never matches and the
            // marker does nothing.
            renzora_ui::widgets::OverlaySurface,
            UiCursor::default(),
            CollapsedBottomBar,
            Name::new("collapsed-bottom-bar"),
        ))
        .id();

    let statusbar = build_status_bar(commands, fonts, themes, active, theme_menu_open);

    commands
        .entity(root)
        .add_children(&[top_bar, dock_wrap, collapsed_bottom, statusbar]);

    // Borderless-window edge/corner resize grips, overlaid on the perimeter.
    // The OS frame brings its own edges.
    if !renzora_shell_api::EDITOR_OS_FRAME {
        let grips = build_resize_zones(commands);
        commands.entity(root).add_children(&grips);
    }
}

/// Narrow the hierarchy — and Add Entity — to UI canvases while the UI editor is
/// the surface you are working on.
///
/// **Which surface is visible, not which workspace you are in.** Panels move:
/// the UI editor can be docked into any workspace, the UI workspace can be
/// renamed, and a workspace can hold both surfaces at once. Reading the panels
/// answers the question directly instead of guessing from a label.
///
/// The rule is the obvious one. UI editor showing and no viewport → the tree is
/// about UI. Viewport showing → it is about the scene, whether or not the UI
/// editor is up beside it, because with both on screen you are working across
/// them and hiding half the scene is the wrong answer. Neither → unchanged.
///
/// Only canvases, not their contents: a canvas's widgets come from its `.html`
/// and are rebuilt from that file on every load, so the tree would be offering
/// rows whose edits the next rebuild discards. They are already excluded — see
/// the `HideInHierarchy` note in `markup/loader/apply.rs`.
///
/// `HierarchyFilter` has existed for this since before the UI workspace did —
/// its own doc gives "UI workspace only shows cameras + canvases" as the
/// example. Nothing had ever set it. `SpawnCategoryScope` is its companion for
/// Add Entity: a tree showing only UI canvases must not offer to spawn a point
/// light, because the thing you spawned would not appear in the list you
/// spawned it from.
fn sync_hierarchy_filter_to_workspace(
    dock: Option<Res<renzora_ui::dock::Dock>>,
    fixed: Option<Res<renzora_ui::dock::FixedDock>>,
    wins: Option<Res<renzora_ui::dock::DockWindows>>,
    filter: Option<ResMut<renzora_editor_framework::HierarchyFilter>>,
    spawn_scope: Option<ResMut<renzora_editor_api::SpawnCategoryScope>>,
) {
    let visible = |id: &str| {
        renzora_ui::dock::panel_visible_anywhere(
            id,
            dock.as_deref(),
            fixed.as_deref(),
            wins.as_deref(),
        )
    };
    let is_ui = visible("ui_canvas") && !visible("viewport");
    if let Some(mut filter) = filter {
        let desired = if is_ui {
            renzora_editor_framework::HierarchyFilter::OnlyWithComponents(vec!["UiCanvas"])
        } else {
            renzora_editor_framework::HierarchyFilter::All
        };
        if *filter != desired {
            *filter = desired;
        }
    }
    if let Some(mut scope) = spawn_scope {
        let desired = is_ui.then(|| vec!["ui"]);
        if scope.0 != desired {
            scope.0 = desired;
        }
    }
}

// `sync_viewport_view_to_workspace` lived here: it put the viewport into
// `ViewportView::Ui` on entering the UI workspace and gave the previous view
// back on the way out. It was the right fix while the UI editor was mounted
// inside the viewport panel — and it stopped being needed the moment the editor
// became the `ui_canvas` panel, which is what the UI workspace docks. The
// workspace no longer has anything to say about what the viewport is looking at.

/// Persist the per-workspace dock layout to `~/.renzora/layout.json` whenever it
/// settles after a change, so split ratios / panel placement / active tabs come
/// back on the next launch.
///
/// Triggers on a real change to either the live [`Dock`] (a divider/tab drag, a
/// tab switch) or [`ShellLayouts`] (workspace add/remove/rename/reorder), but the
/// write is **debounced** two ways: it waits until the left mouse button is
/// released (a divider drag mutates the tree every frame — we want one write at
/// the end, not hundreds mid-drag), and it skips the disk write when the
/// serialized layout is byte-identical to what was last written (so the system
/// never churns the file). The live active workspace's tree is synced into its
/// slot for the snapshot without mutating [`ShellLayouts`] — mutating it here
/// would re-trigger change detection and spin the system every frame.
#[allow(clippy::too_many_arguments)]
fn persist_dock_layout(
    dock: Res<Dock>,
    layouts: Res<ShellLayouts>,
    bottom: Res<BottomDock>,
    bottom_sets: Res<BottomPanelSets>,
    fixed: Res<renzora_ui::dock::FixedDock>,
    floats: Res<renzora_ui::dock::DockWindows>,
    windows: Query<&Window>,
    mut moved: MessageReader<bevy::window::WindowMoved>,
    mut resized: MessageReader<bevy::window::WindowResized>,
    mouse: Res<ButtonInput<MouseButton>>,
    focus: Res<play_focus::PlayFocus>,
    mut pending: Local<bool>,
    mut last_saved: Local<Option<String>>,
    mut last_snapshot: Local<Option<std::time::Instant>>,
    mut changed_streak: Local<[u32; 6]>,
) {
    // Floating-window geometry changes arrive as window events, not resource
    // mutations: fold them into the trigger so an OS move/resize of a tear-off
    // window persists once it settles.
    let float_geo_changed = moved
        .read()
        .map(|m| m.window)
        .chain(resized.read().map(|r| r.window))
        .any(|w| floats.0.iter().any(|s| s.window == w));
    let changed = [
        dock.is_changed(),
        layouts.is_changed(),
        bottom.is_changed(),
        bottom_sets.is_changed(),
        fixed.is_changed(),
        floats.is_changed(),
    ];
    // A resource that reads as changed on every frame is being written
    // through `ResMut` when nothing changed, which costs every system that
    // watches it (this one included). Say which, once.
    const NAMES: [&str; 6] = ["Dock", "ShellLayouts", "BottomDock", "BottomPanelSets", "FixedDock", "DockWindows"];
    for (i, c) in changed.iter().enumerate() {
        changed_streak[i] = if *c { changed_streak[i].saturating_add(1) } else { 0 };
        if changed_streak[i] == 120 {
            warn!("{} has been marked changed on 120 frames in a row without the layout settling; something writes it every frame", NAMES[i]);
        }
    }
    if changed.iter().any(|c| *c) || float_geo_changed {
        *pending = true;
    }
    // Not while the game has the workspace to itself: the live tree is then
    // the game-only one, and writing it would lose the user's layout. The
    // change stays pending and is written once play focus restores it.
    if !*pending || mouse.pressed(MouseButton::Left) || focus.active() {
        return;
    }
    // At most once a second: the snapshot below clones every workspace tree
    // and serializes the lot, and a layout only has to reach the disk, not
    // follow every frame of a change. A change in the meantime stays pending.
    let now = std::time::Instant::now();
    if last_snapshot.is_some_and(|t| now.duration_since(t) < std::time::Duration::from_secs(1)) {
        return;
    }
    *last_snapshot = Some(now);
    *pending = false;

    // Snapshot all workspaces with the active slot's tree taken from the live
    // dock (the in-resource copy is only synced on workspace switch).
    let mut snapshot = layouts.layouts.clone();
    if let Some(slot) = snapshot.get_mut(layouts.active) {
        slot.1 = dock.tree.clone();
    }
    // Drop the plugin-supplied ones before writing. See `plugin_provided`: a
    // saved workspace outlives the plugin whose panels fill it, so persisting
    // one leaves a ribbon entry full of empty tabs after an uninstall. Done
    // after the active-slot sync above so the live tree is still written when
    // the active workspace is a built-in.
    let active_name = layouts.layouts.get(layouts.active).map(|(n, _)| n.clone());
    snapshot.retain(|(n, _)| !layouts.plugin_provided.contains(n));
    // The saved active index has to point into the list that was actually
    // written, or a restart lands on the wrong workspace (or out of range).
    let active_index = active_name
        .and_then(|n| snapshot.iter().position(|(sn, _)| *sn == n))
        .unwrap_or(0);
    // Snapshot every floating dock window's tree + client geometry.
    let floating: Vec<dock::FloatingLayout> = floats
        .0
        .iter()
        .filter_map(|st| {
            let win = windows.get(st.window).ok()?;
            let position = match win.position {
                bevy::window::WindowPosition::At(p) => Some((p.x, p.y)),
                _ => None,
            };
            Some(dock::FloatingLayout {
                tree: st.tree.clone(),
                position,
                size: (
                    win.resolution.physical_width(),
                    win.resolution.physical_height(),
                ),
            })
        })
        .collect();
    // Same trick as the workspace snapshot above: the live set's copy in the
    // resource is stale between switches, so take that one from `FixedDock`.
    let sets: Vec<dock::BottomPanelSet> = bottom_sets
        .sets
        .iter()
        .enumerate()
        .map(|(i, (name, tree))| dock::BottomPanelSet {
            name: name.clone(),
            tree: if i == bottom_sets.active {
                fixed.tree.clone()
            } else {
                tree.clone()
            },
        })
        .collect();
    let bottom_dock = dock::BottomDockLayout {
        tree: fixed.tree.clone(),
        height: bottom.height,
        open: bottom.open,
        mode: bottom.mode,
        sets,
        active: bottom_sets.active,
    };
    let Some(json) = dock::layout_json(&snapshot, active_index, &floating, &bottom_dock) else {
        return;
    };
    if last_saved.as_deref() == Some(json.as_str()) {
        return;
    }
    match dock::write_layout(&json) {
        Ok(()) => *last_saved = Some(json),
        Err(e) => warn!("[shell] failed to persist dock layout: {e}"),
    }
}

/// Open `url` in the user's default browser (cross-platform).
pub(crate) fn open_url(url: &str) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).spawn();
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = std::process::Command::new("xdg-open").arg(url).spawn();
}

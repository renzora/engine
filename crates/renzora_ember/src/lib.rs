//! `renzora_ember` — Renzora's unified **bevy_ui** UI framework.
//!
//! One crate, used by both the editor and exported games, so UI is authored the
//! same way everywhere (Godot-style). Deliberately **no feature flags**: feature
//! deltas would shift `bevy_dylib`'s SVH and re-split the editor/runtime builds
//! that the plugin ABI relies on, so everything ships together.
//!
//! Modules:
//! - [`theme`] — the bevy-native palette (raw shared colors).
//! - [`style`] — the runtime theming system (`Theme` tokens + `Styled` + repaint).
//! - [`font`] — fonts + text/icon helpers.
//! - [`dock`] — the dockable panel layout component.
//! - [`widgets`] — reusable UI components (buttons, toggles, …).
//!
//! Add [`EmberPlugin`] to register the theme + dock + widget systems. The
//! [`markup`] runtime (folded in from the former `renzora_hui`) installs itself
//! via `renzora::add!` so it runs in games and the editor alike. Migrating in
//! next: `cinder` (particle UI).

use bevy::prelude::*;
use bevy::ui::{CalculatedClip, ComputedStackIndex, UiSystems};
use bevy::window::PrimaryWindow;

use widgets::{ModalSurface, OverlaySurface};

pub mod cursor_icon;
pub mod dock;
pub mod file_kind;
pub mod font;
mod font_atlas_cleanup;
mod hidden_text;
pub mod icons;
pub mod inspector;
/// Hovered / pressed state from Bevy's picking: [`UiInteraction`].
pub mod interaction;
pub use interaction::{UiInteraction, UiInteractionReactions};
pub mod ui_cursor;
pub use ui_cursor::UiCursor;
// The in-game `.html` UI runtime. Gated so the lean export can drop it (and its
// `renzora_game_ui` + `bevy_hui` deps) for a game with no markup UI. Its
// `MarkupPlugin` self-registers via `renzora::add!`, so gating the module out
// also drops that registration. The foundational `cursor_icon`/`icons` systems
// it used to install are now installed by `EmberPlugin` (below) so they run with
// or without markup — every widget needs them.
// The in-game UI canvas + widget library (folded in from the former
// `renzora_game_ui` crate — keeping it separate forced a dependency cycle that
// blocked game UI from using ember's widgets). Gated with `markup` under the
// `game_ui` feature; `GameUiPlugin` self-registers via `renzora::add!`.
#[cfg(feature = "game_ui")]
pub mod game_ui;
/// A game's UI theme, from the project's `ui_theme`.
pub mod game_theme;
#[cfg(feature = "game_ui")]
pub mod markup;
pub mod panel;
pub mod phosphor_map;
pub mod reactive;
pub mod resize;
pub mod settings_sections;
pub mod stacking;
pub mod style;
pub mod theme;
pub mod toolbar;
mod ui_churn;
mod ui_overdraw;
pub mod virtual_scroll;
pub mod widgets;
/// Workspace registration, for a plugin contributing a whole editor mode rather
/// than a single panel. Queued here, drained by `renzora_editor_framework`.
pub mod workspace;

/// Everything ember needs to run its widgets, in every session: the interaction
/// state buttons read, the theme, the widget systems, icons and fonts, and the
/// reactive bindings.
///
/// A runtime plugin, so a shipped game has the same widget toolkit the editor
/// builds its panels from, and a game script can use any of it. It used to be
/// installed only by the editor's shell, as part of [`EmberPlugin`], so in a
/// game nothing derived `UiInteraction` (no button could be pressed), icons
/// drew nothing, and a widget a script spawned sat inert.
#[derive(Default)]
pub struct EmberRuntimePlugin;

impl Plugin for EmberRuntimePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            interaction::UiInteractionPlugin,
            style::ThemePlugin,
            stacking::StackingPlugin,
            widgets::WidgetsPlugin,
            reactive::ReactivePlugin,
            virtual_scroll::VirtualScrollPlugin,
        ));
        // Foundational helpers shared by every widget (hover/drag OS cursor +
        // phosphor icon font). Installed here — not in `markup::MarkupPlugin` —
        // so they run even when the lean export strips the `game_ui` markup
        // module. (When markup IS present, it no longer installs them.)
        cursor_icon::plugin(app);
        icons::plugin(app);
        // The fonts every text-drawing widget takes (`EmberFonts`). These used
        // to be loaded by the dock, so a game, which has no dock, had no fonts
        // and could build no dropdown, label or text input.
        app.init_resource::<font::FontRegistry>()
            .add_message::<renzora_project_api::project_files::ProjectFileChanged>()
            .add_systems(
                Update,
                (
                    // A one-shot: it waits for the icon font, then builds
                    // `EmberFonts` and never has anything to do again.
                    font::load_fonts.run_if(
                        not(resource_exists::<font::EmberFonts>)
                            .and_then(resource_exists::<icons::PhosphorFont>),
                    ),
                    font::scan_project_fonts.run_if(font::project_fonts_may_have_changed),
                ),
            );
        // The screen-space cursor scroll-thumb drags follow (and, in the
        // editor, divider and tab drags and torn-off windows). Also once owned
        // by the dock, which left a game's scroll areas failing every frame.
        // `PreUpdate`, so every `Update` reader sees this frame's position.
        app.init_resource::<dock::GlobalCursor>()
            .add_systems(PreUpdate, dock::track_global_cursor);
        // Each node's mouse position, from picking; see `ui_cursor`.
        ui_cursor::plugin(app);
        // Hidden menus would otherwise lay their text out every frame at any UI
        // scale but 100%: see `hidden_text`.
        hidden_text::plugin(app);
        // Bevy never frees a font atlas; free the ones no text uses any more.
        font_atlas_cleanup::plugin(app);
        // The game's UI theme (`ui_theme`), applied in a game only.
        game_theme::plugin(app);
        // Correct pointer state (clip + occlusion): see `correct_pointer_state`.
        // Runs right after `UiSystems::Focus` (where `UiInteraction` and
        // `UiCursor` are derived from picking) so every consumer reads the
        // corrected values.
        app.add_systems(PreUpdate, correct_pointer_state.after(UiSystems::Focus));
        // Then the "a resize gesture is in flight" flag, off the corrected state.
        resize::plugin(app);
        // Off unless `RENZORA_UI_CHURN` is set: see `ui_churn`.
        ui_churn::plugin(app);
        // Off unless `RENZORA_UI_OVERDRAW` names a file: see `ui_overdraw`.
        ui_overdraw::plugin(app);
    }
}

/// The editor's ember: [`EmberRuntimePlugin`] plus docking, which only the
/// editor's panel layout uses.
///
/// In the editor the runtime has already installed [`EmberRuntimePlugin`], so
/// this adds docking alone; a process with no runtime plugin list (the
/// companion) gets both.
pub struct EmberPlugin;

impl Plugin for EmberPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<EmberRuntimePlugin>() {
            app.add_plugins(EmberRuntimePlugin);
        }
        app.add_plugins(dock::DockPlugin);
    }
}

/// Fix two gaps in Bevy's pointer hit-testing — **clipping** and
/// **occlusion** — so a click or wheel can never land on a widget the user can't
/// actually see/reach, and never fires in two places at once.
///
/// 1. **Clipping.** Bevy's picking clip check (`clip_check_recursive`) only clips
///    a node against a *contiguous* chain of clipping ancestors: the first
///    `overflow: visible` ancestor — the default for a scroll area's content
///    container, or the UI-canvas design frame — ends the walk, so the node is
///    treated as unclipped even when a scroll viewport higher up hides it. So an
///    interactive widget nested in a scroll area stays clickable after it scrolls
///    out of view. `CalculatedClip` does NOT have this gap (`update_clipping`
///    inherits it through visible nodes), so we re-test against it.
///
/// 2. **Occlusion.** A blocking overlay keeps the nodes behind it out of
///    picking's hover map, so their [`UiCursor`] already reads not-over. An
///    overlay that lets the pointer through (a pass-through menu layer) does
///    not, and every panel-level wheel/drag handler (timeline zoom,
///    code-editor scroll, canvas zoom, …) gates on `cursor_over`, so they
///    would fire *through* an open dropdown/menu/modal onto the panel behind
///    it. We clear `cursor_over` (and `UiInteraction`) for any node sitting
///    below the topmost overlay/modal under the cursor that the node isn't
///    part of — so those handlers stand down without each needing its own
///    overlay check.
///
/// Both `CalculatedClip` (PostUpdate) and the cursor are physical, window-global
/// pixels. Only nodes that currently carry pointer state are inspected, so the
/// per-frame cost is the handful of nodes actually under the cursor.
fn correct_pointer_state(
    windows: Query<&Window, With<PrimaryWindow>>,
    // A `ParamSet`: the blocker query reads `UiCursor` while the
    // node query writes it, and an overlay entity is in both — so they alias and
    // must not be borrowed at once. We read `p0` to pick the blocker, then write
    // through `p1`.
    mut queries: ParamSet<(
        // p0 — pointer-blocking surfaces: floating overlays (dropdowns / menus /
        // popups) and modals. A modal blocks everything behind it; an overlay
        // blocks what's under the cursor and stacked below it.
        Query<
            (
                Entity,
                Option<&UiCursor>,
                &ComputedStackIndex,
                &Node,
                Has<ModalSurface>,
            ),
            Or<(With<OverlaySurface>, With<ModalSurface>)>,
        >,
        // p1 — every node carrying pointer state, to be corrected.
        Query<
            (
                Entity,
                Option<&mut UiInteraction>,
                Option<&mut UiCursor>,
                &ComputedStackIndex,
                Option<&CalculatedClip>,
            ),
            Or<(With<UiInteraction>, With<UiCursor>)>,
        >,
    )>,
    parents: Query<&ChildOf>,
) {
    let Some(cursor) = windows.iter().next().and_then(|w| w.physical_cursor_position()) else {
        return;
    };

    // The surface capturing the pointer. A modal wins unconditionally (it covers
    // everything behind it); otherwise it's the highest visible overlay under the
    // cursor. Resolved into an owned value so the blocker borrow ends before we
    // mutate the node query.
    let top_blocker: Option<(Entity, u32)> = {
        let blockers = queries.p0();
        let top_modal = blockers
            .iter()
            .filter(|(_, _, _, node, is_modal)| *is_modal && node.display != Display::None)
            .map(|(e, _, si, _, _)| (e, si.get().unwrap_or(0)))
            .max_by_key(|(_, si)| *si);
        top_modal.or_else(|| {
            blockers
                .iter()
                .filter(|(_, rcp, _, node, is_modal)| {
                    !is_modal && node.display != Display::None && rcp.is_some_and(|r| r.cursor_over)
                })
                .map(|(e, _, si, _, _)| (e, si.get().unwrap_or(0)))
                .max_by_key(|(_, si)| *si)
        })
    };

    for (e, interaction, rcp, si, clip) in &mut queries.p1() {
        // Skip nodes with nothing to clear — avoids the ancestor walk for the
        // vast majority that aren't under the cursor.
        let active = interaction.as_deref().is_some_and(|i| *i != UiInteraction::None)
            || rcp.as_deref().is_some_and(|r| r.cursor_over);
        if !active {
            continue;
        }
        let clipped = clip.is_some_and(|c| !c.contains_point(cursor));
        let occluded = top_blocker.is_some_and(|(b, bsi)| {
            e != b && si.get().unwrap_or(0) < bsi && !is_descendant_of(e, b, &parents)
        });
        if !clipped && !occluded {
            continue;
        }
        if let Some(mut interaction) = interaction {
            if *interaction != UiInteraction::None {
                interaction.set_if_neq(UiInteraction::None);
            }
        }
        if let Some(mut rcp) = rcp {
            // `normalized` is left intact — some callers (e.g. the canvas
            // marquee) intentionally use it past the node's bounds.
            if rcp.cursor_over {
                rcp.cursor_over = false;
            }
        }
    }
}

/// The window-space (physical pixel) rectangle a node's clip leaves visible:
/// the intersection of every clip it inherits. `None` when it is fully clipped.
///
/// Bevy 0.20 stores a clip as a list of rects, each in its clipping ancestor's
/// local space, so rotated and scaled nodes clip correctly. Ember never
/// rotates a clipping container, so mapping each rect's corners back to window
/// space and intersecting the boxes gives the one rectangle 0.19 stored.
pub(crate) fn clip_window_rect(clip: &CalculatedClip) -> Option<Rect> {
    let rects = clip.rects()?;
    let mut out = Rect::new(f32::NEG_INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::INFINITY);
    for r in rects {
        let to_window = r.world_to_clip_local.inverse();
        let a = to_window.transform_point2(r.rect.min);
        let b = to_window.transform_point2(r.rect.max);
        out = out.intersect(Rect::from_corners(a, b));
    }
    Some(out)
}

/// Is `e` a descendant of `ancestor` in the UI tree?
fn is_descendant_of(mut e: Entity, ancestor: Entity, parents: &Query<&ChildOf>) -> bool {
    while let Ok(c) = parents.get(e) {
        let p = c.parent();
        if p == ancestor {
            return true;
        }
        e = p;
    }
    false
}

//! Bevy-native (ember) Hierarchy panel — a full migration of the egui panel.
//!
//! The entity tree (nesting, connector lines, expand/collapse, type icons,
//! selection highlight, click/ctrl/shift select) reads the same
//! `HierarchyTreeCache` + `EditorSelection` the egui panel uses. Layered on
//! (one file each): drag-and-drop reparenting (`drag`), the right-click context
//! menu (`context_menu`), its Attach-an-asset submenu + overlay
//! (`create_asset`), Add Entity (`add_entity`), search + type filter
//! (`filter`), inline rename (`rename`), the empty-scene starter picker
//! (`scene_starter`), the visibility/lock suffix toggles (`row`/`systems`),
//! and the fixed button row under the tree (`footer`).

mod add_entity;
mod asset_drop;
mod components;
mod context_menu;
mod create_asset;
mod drag;
mod filter;
mod footer;
mod marquee;
mod pin;
mod rename;
mod row;
mod scene_drop;
mod scene_starter;
mod systems;
mod tree;

use bevy::platform::collections::HashSet;
use bevy::prelude::*;

use renzora_ember::panel::RegisterPanelContent;
use renzora_ember::UiInteractionReactions;

const PANEL_ID: &str = "hierarchy";

/// The native panel's expand/collapse state (independent of the egui panel's
/// `HierarchyState.expanded`, which lives in a private RwLock).
#[derive(Resource, Default)]
pub(crate) struct HierExpanded(pub HashSet<Entity>);

/// Marks the hierarchy's keyed-list content node so the reveal logic can locate
/// *this* panel's scroll viewport (the content's parent) without colliding with
/// any other [`renzora_ember::widgets::EmberScroll`] in the editor.
#[derive(Component)]
pub(crate) struct HierScrollContent;

/// The panel is too narrow for the header's full "+ Add Entity" label. Set by
/// [`hier_responsive_header`] from the measured panel width; the button collapses
/// to icon-only so the search box keeps a usable width. Before this, the button
/// simply shrank and broke its label onto two lines.
#[derive(Resource, Default)]
pub(crate) struct HierCompact(pub bool);

/// A selection waiting to be revealed (ancestors expanded + scrolled into view).
/// Armed *only* when the primary selection changes — never on cache rebuilds, so
/// it can't fight the user scrolling. Persists a few frames because newly
/// expanded rows take a frame or two to lay out and grow the content height the
/// scroll position clamps against.
#[derive(Resource, Default)]
pub(crate) struct HierRevealPending {
    pub entity: Option<Entity>,
    pub frames: u32,
    /// Whether the in-view decision has been made yet (on the first frame the
    /// target row resolves).
    pub decided: bool,
    /// Outcome of that decision: the row was off-screen, so we scroll-centre it.
    /// When the row was already visible we don't move the scroll at all.
    pub scroll: bool,
}

pub fn register_native_hierarchy(app: &mut App) {
    use renzora_editor_framework::SplashState;
    app.init_resource::<HierExpanded>();
    app.init_resource::<HierCompact>();
    app.init_resource::<HierRevealPending>();
    app.init_resource::<tree::HierFlatCache>();
    app.init_resource::<drag::HierDrag>();
    app.init_resource::<marquee::HierMarquee>();
    app.init_resource::<filter::HierFilter>();
    app.init_resource::<filter::HierSearch>();
    app.init_resource::<rename::HierRename>();
    app.init_resource::<scene_drop::ArmedHierSceneDrop>();
    app.init_resource::<asset_drop::ArmedHierAssetDrop>();
    app.init_resource::<renzora_viewport_api::DropCursorRequest>();
    app.init_resource::<renzora_project_api::ArrowKeysClaimed>();
    // A pinned header (Add Entity) over the scrollable, reactive tree list.
    app.register_panel_content(PANEL_ID, false, |commands, fonts| {
        let root = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    min_height: Val::Px(0.0),
                    ..default()
                },
                Name::new("hierarchy-root"),
                // Scene-asset drop target: dropping a `.bsn` / `.ron` here spawns
                // it as a nested instance (handled in `scene_drop`).
                scene_drop::HierRoot,
                renzora_ember::UiCursor::default(),
            ))
            .id();

        let (add, add_label) = renzora_ember::widgets::icon_label_button_collapsing_parts(
            commands,
            fonts,
            "plus",
            &renzora_lang_api::t("hierarchy.add_entity"),
            |w| w.get_resource::<HierCompact>().is_some_and(|c| c.0),
        );
        commands
            .entity(add)
            .insert((add_entity::HierAddEntity, Name::new("add-entity")));
        // Scoped to UI, the only thing this button offers is a canvas — the
        // spawn list is narrowed to the `ui` category — so "Add Entity"
        // overpromises. Say what it does.
        renzora_ember::reactive::tracked::bind_text(commands, add_label, |w| {
            if crate::state::ui_scoped(w.untracked()) {
                renzora_lang_api::t_or("hierarchy.new_canvas", "New Canvas")
            } else {
                renzora_lang_api::t("hierarchy.add_entity")
            }
        });
        let search = filter::build_search_box(commands, fonts);
        let funnel = filter::build_filter_funnel(commands, fonts);
        let header = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    padding: UiRect::axes(Val::Px(6.0), Val::Px(5.0)),
                    flex_shrink: 0.0,
                    ..default()
                },
                Name::new("hierarchy-header"),
            ))
            .id();
        commands.entity(header).add_children(&[add, search, funnel]);

        let list = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    flex_shrink: 0.0,
                    ..default()
                },
                Name::new("hierarchy-list"),
                HierScrollContent,
            ))
            .id();
        // Virtualized via the shared ember primitive (the hierarchy's own
        // windowing used to live here; it's now one implementation for every
        // panel). `hierarchy_snapshot` returns the full row list; the helper
        // builds only the visible window. The versioned form skips re-running
        // the snapshot entirely on frames where neither the rows nor the scroll
        // position changed (see `tree::hier_flat_version`).
        renzora_ember::virtual_scroll::virtual_scroll_versioned(
            commands,
            list,
            6,
            tree::hier_flat_version,
            tree::hierarchy_snapshot,
        );
        let scroll = renzora_ember::widgets::scroll_view(commands, list);
        // Hit-test target for the right-click quick-add menu (see `context_menu`).
        commands.entity(scroll).insert((
            context_menu::HierListArea,
            renzora_ember::UiCursor::default(),
        ));
        // Parent-stacking overlay: pinned ancestor headers over the top of the
        // scroll viewport (toggled by EditorSettings.hierarchy_parent_stacking).
        let stack_container = pin::build_stack_container(commands);
        commands.entity(scroll).add_child(stack_container);
        commands.insert_resource(pin::HierParentStack {
            container: stack_container,
            current: Vec::new(),
        });
        // While the scene has entities, show the tree; when empty, the starter
        // picker takes its place.
        renzora_ember::reactive::tracked::bind_display(commands, scroll, |w| !scene_starter::scene_is_empty(w));
        let picker = scene_starter::build_picker(commands, fonts);
        renzora_ember::reactive::tracked::bind_display(commands, picker, scene_starter::scene_is_empty);
        // Pinned under the tree, outside the scroll, so it never scrolls away.
        let footer = footer::build_footer(commands, fonts);

        commands.entity(root).add_children(&[header, scroll, picker, footer]);
        root
    });
    // Every condition added inside this block is evaluated even on frames the
    // panel gate skips it, so none may rest on a change tick a hidden-panel
    // frame could use up: each is a test of current state, or rests on a change
    // to the panel's own entities, which are despawned while it is hidden and
    // come back new.
    //
    // Left ungated for that reason: `update_flatten_cache` (its inputs are
    // change ticks on resources that move while the panel is hidden) and
    // `rename_commit` (its `had_focus` latch is reset on frames with no rename,
    // and a gate could carry a stale one into the next).
    app.add_systems(
        Update,
        (
            tree::update_flatten_cache,
            // The `.in_set(UiInteractionReactions)` members only answer a press,
            // so an idle frame skips them on one condition check. The row
            // click's double-click `Local` is written on a press and compared
            // against the clock, so skipping idle frames loses nothing.
            systems::hierarchy_row_click.in_set(UiInteractionReactions),
            systems::hierarchy_reveal_selection,
            systems::hierarchy_scroll_to_selection,
            pin::hierarchy_parent_stack,
            pin::hierarchy_pin_click.in_set(UiInteractionReactions),
            (
                systems::hierarchy_caret_click.in_set(UiInteractionReactions),
                systems::hierarchy_arrow_keys,
            ),
            systems::hierarchy_vis_toggle.in_set(UiInteractionReactions),
            systems::hierarchy_lock_toggle.in_set(UiInteractionReactions),
            systems::hierarchy_badge_click.in_set(UiInteractionReactions),
            (
                drag::hier_drag.run_if(drag::hier_drag_may_act),
                drag::hier_drag_tooltip.run_if(drag::hier_drag_tooltip_live),
                marquee::hier_marquee.run_if(marquee::hier_marquee_may_act),
                marquee::hier_marquee_overlay.run_if(marquee::hier_marquee_overlay_live),
                marquee::hier_marquee_autoscroll.run_if(marquee::hier_marquee_held),
                hier_responsive_header.run_if(any_match_filter::<(
                    With<scene_drop::HierRoot>,
                    Changed<bevy::ui::ComputedNode>,
                )>),
                row::animate_audio_bars.run_if(any_with_component::<row::AudioBar>),
            ),
            (
                // Scene drops land at the scene root wherever they hit the
                // panel; script/material drops target the row under
                // the cursor. Grouped so the tuple stays under bevy's arity cap.
                scene_drop::arm_hier_scene_drop
                    .run_if(resource_exists::<renzora_ui::asset_drag::AssetDragPayload>),
                scene_drop::commit_hier_scene_drop,
                asset_drop::arm_hier_asset_drop.run_if(asset_drop::hier_asset_drop_live),
                asset_drop::commit_hier_asset_drop,
            ),
            context_menu::hier_context_menu,
            add_entity::hier_add_entity_open.in_set(UiInteractionReactions),
            filter::hier_filter_toggle.in_set(UiInteractionReactions),
            filter::hier_filter_clear.in_set(UiInteractionReactions),
            filter::hier_search_sync.run_if(any_match_filter::<(
                With<filter::HierSearchInput>,
                Changed<renzora_ember::widgets::EmberTextInput>,
            )>),
            filter::hier_search_placeholder.run_if(filter::hier_search_placeholder_stale),
            (
                footer::hier_footer_click.in_set(UiInteractionReactions),
                footer::hier_footer_hover.run_if(any_match_filter::<(
                    With<footer::HierFooterAction>,
                    Changed<renzora_ember::UiInteraction>,
                )>),
                footer::take_rename_request.run_if(
                    |request: Res<renzora_editor_api::HierarchyRenameRequest>| request.0.is_some(),
                ),
                rename::focus_rename_field.run_if(any_with_component::<rename::HierRenameInput>),
                rename::rename_commit,
            ),
        )
            .run_if(in_state(SplashState::Editor))
            .run_if(renzora_ember::dock::panel_active(PANEL_ID)),
    );
    // Kept ungated by panel visibility: it publishes `ArrowKeysClaimed`, which
    // ember's arrow-key scrolling and the 2D viewport's nudge both read. Frozen
    // while the hierarchy is backgrounded, a stuck "claimed" would swallow both
    // until the tree came back. A handful of resource reads.
    // panel-systems-ungated: publish_arrow_claim feeds ember's scroll_arrow_keys and renzora_gizmo's 2D nudge — other crates read it
    app.add_systems(
        Update,
        systems::publish_arrow_claim.run_if(in_state(SplashState::Editor)),
    );
    scene_starter::register(app);
    create_asset::register(app);
    footer::register(app);
}

/// Watch the panel width and flip [`HierCompact`] at the point where the header's
/// three controls stop fitting on one line: an "+ Add Entity" pill (~85px), the
/// search box at its usable floor (~56px) and the filter funnel (~24px), plus
/// gaps and padding.
fn hier_responsive_header(
    root: Query<&bevy::ui::ComputedNode, With<scene_drop::HierRoot>>,
    mut compact: ResMut<HierCompact>,
) {
    const COMPACT_WIDTH: f32 = 210.0;
    let Ok(cn) = root.single() else {
        return;
    };
    let width = cn.size().x * cn.inverse_scale_factor();
    if width <= 0.0 {
        return;
    }
    let c = width < COMPACT_WIDTH;
    if compact.0 != c {
        compact.0 = c;
    }
}

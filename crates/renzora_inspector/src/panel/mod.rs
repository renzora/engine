//! The inspector panel: component sections for whatever is selected.
//!
//! Registry-driven: each `InspectorRegistry` entry shows when its `has_fn`
//! matches and renders either a registered bevy_ui drawer, declarative `fields`
//! (a `FieldType` + get/set fn-pointers, rendered generically in [`fields`]), or
//! a placeholder when it has neither.
//!
//! [`rebuild::rebuild_inspector`] (exclusive) rebuilds sections + rows whenever
//! the selection / locked entity / component set / add-overlay changes (hashed
//! signature). Ordinary field-value edits — scalars, `Vec3`, colours — do **not**
//! rebuild; they are reactive via `bind_2way`.
//!
//! Two field reads DO feed the signature, so edits to them rebuild the whole
//! panel, and the distinction is easy to lose:
//!   * `is_enabled_fn` — 37 of 39 implementations read a component *field*
//!     (`s.enabled`, `l.active`, …), so flipping any effect's enable switch
//!     rebuilds every section, not just that one.
//!   * `DynamicEnum` field options — recomputed and hashed each frame, so an
//!     edit that grows or shrinks an option list rebuilds too.
//!
//! Layout: component sections with a header (caret · icon · title · enable
//! toggle · trash) and field rows with a right-aligned label column + boxed
//! value, alternating row striping.
//!
//! | Module | What it holds |
//! |---|---|
//! | [`undo`] | The four undo commands for add / remove / enable |
//! | [`spec`] | What a section and a field are, before either is built |
//! | [`collect`] | Reading the registry (and reflection) into those specs |
//! | [`order`] | The user's own component order, and how it is saved |
//! | [`pages`] | The page rail, and the Info and Relations pages |
//! | [`reorder`] | Dragging a section by its grip to change that order |
//! | [`rebuild`] | The signature, the exclusive rebuild, the top bar |
//! | [`scene_page`] | The Scene page shown while nothing is selected |
//! | [`section`] | Building one section, and filling its body on expand |
//! | [`cull`] | Throwing away the rows of sections scrolled off screen |
//! | [`fields`] | One field row per [`spec::FieldKind`] |
//! | [`assets`] | The asset drop target, shared with drawers in other crates |
//! | [`systems`] | Every click handler and the Add Component overlay |

use bevy::prelude::*;

use renzora_editor_framework::{EditorSelection, FieldValue, InspectorExpandDefault};
use renzora_ember::font::{ui_font, EmberFonts};
use renzora_ember::interaction::PASS_THROUGH;
use renzora_ember::panel::RegisterPanelContent;
use renzora_ember::reactive::Rx;
use renzora_ember::widgets::scroll_view;
use renzora_ember::UiInteractionReactions;

pub(crate) mod assets;
pub(crate) mod collect;
pub(crate) mod cull;
pub(crate) mod fields;
pub(crate) mod group;
pub(crate) mod order;

pub(crate) use group::InspectorGroupsOpen;
pub(crate) mod pages;
pub(crate) mod rebuild;
pub(crate) mod reorder;
pub(crate) mod reset;
pub(crate) mod reveal;
pub(crate) mod scene_page;
pub(crate) mod section;
pub(crate) mod spec;
pub(crate) mod systems;
pub(crate) mod undo;

pub use assets::asset_drop_field;

// Boxed rather than bare `fn` pointers so a row's accessor can *capture* state.
// A hand-written `FieldDef` names its component statically and needs no capture,
// but a reflection-generated row (see [`crate::reflect_source`]) is parameterised
// by a type path + field path known only at runtime — there is no `fn` pointer
// that can carry those. `Arc<dyn Fn>` is `Clone + Send + Sync + 'static`, so it
// still lives in the widget marker Components that drive the edit handlers.
pub(crate) type GetFn = std::sync::Arc<dyn Fn(&World, Entity) -> Option<FieldValue> + Send + Sync>;
pub(crate) type SetFn = std::sync::Arc<dyn Fn(&mut World, Entity, FieldValue) + Send + Sync>;
// Boxed for the same reason as `GetFn`/`SetFn` above: a generated section's
// remove/enable actions are parameterised by a runtime type path.
pub(crate) type Pred = std::sync::Arc<dyn Fn(&World, Entity) -> bool + Send + Sync>;
pub(crate) type Mutate = std::sync::Arc<dyn Fn(&mut World, Entity) + Send + Sync>;
pub(crate) type SetEnabled = std::sync::Arc<dyn Fn(&mut World, Entity, bool) + Send + Sync>;

/// Apply a field edit through the undo system instead of calling `set_fn`
/// directly, so every inspector edit is undoable. Captures the pre-edit value
/// via `get_fn` (state still holds it at this instant) and records a
/// [`renzora_undo::FieldChangeCmd`] on whatever stack is currently active
/// ([`renzora_undo::active_context`]) — the focused document's, usually `Scene`.
///
/// Consecutive edits of the *same* field merge into one step (see
/// `FieldChangeCmd::merge`), so a drag-scrub that fires this every frame is a
/// single undo entry; `renzora_undo`'s gesture seal splits separate gestures.
pub(crate) fn record_field_change(
    w: &mut World,
    entity: Entity,
    name: &'static str,
    get_fn: GetFn,
    set_fn: SetFn,
    new: FieldValue,
) {
    let old = get_fn(w, entity).unwrap_or_else(|| new.clone());
    let ctx = renzora_undo::active_context(w);
    renzora_undo::execute(
        w,
        ctx,
        Box::new(renzora_undo::FieldChangeCmd {
            entity,
            field_name: name,
            old,
            new,
            set_fn: set_fn.clone(),
        }),
    );
}

pub(crate) fn c(rgb: (u8, u8, u8)) -> Color {
    Color::srgb_u8(rgb.0, rgb.1, rgb.2)
}

#[derive(Component)]
pub(crate) struct InspectorRoot;

/// Marks the (stable, never-rebuilt) component-filter text input.
#[derive(Component)]
pub(crate) struct InspectorFilter;

/// Run condition for the inspector's asset drop targets: the left button came
/// up this frame with an asset being dragged, the first thing each checks.
pub(crate) fn asset_dropped(
    mouse: Res<ButtonInput<MouseButton>>,
    payload: Option<Res<renzora_ui::AssetDragPayload>>,
) -> bool {
    payload.is_some() && mouse.just_released(MouseButton::Left)
}

#[derive(Resource, Default)]
pub(crate) struct InspectorState {
    pub(crate) sig: Option<u64>,
    pub(crate) locked: Option<Entity>,
    /// Lowercased component-name filter (empty = show all).
    pub(crate) filter: String,
    /// The page the user picked on the rail. Kept across selections even when
    /// the next entity has no such page, so coming back to one that does
    /// lands on it again (see [`pages::effective_selection`]).
    pub(crate) rail: pages::RailSelection,
    /// The page the last rebuild actually showed, for anything that needs to
    /// know without recomputing it (Add Component opens on this page).
    pub(crate) shown: pages::RailSelection,
}

/// Marks the inspector's expand/collapse-all button in the top bar.
#[derive(Component)]
pub(crate) struct ExpandAllButton;

/// Marks the glyph inside the expand/collapse-all button, so a sync system can
/// keep it showing "expand" vs "collapse" as sections open and close.
#[derive(Component)]
pub(crate) struct ExpandAllGlyph;

/// Marks an inspector component-section header, so the expand/collapse-all
/// button can drive just these sections (not other panels' sections). Carries
/// its category header colour so [`systems::paint_section_headers`] can restore
/// it after a drag has tinted the header.
#[derive(Component)]
pub(crate) struct InspectorSectionHeader {
    /// Which component this section is for — the key both
    /// [`InspectorSectionsOpen`] and the (future) keyed-list reconcile use.
    ///
    /// Deliberately *not* the section's list position. Position is presentation,
    /// not identity: baking it in made adding a component near the top look like
    /// a content change for every section below it.
    pub(crate) type_id: &'static str,
    pub(crate) header_bg: (u8, u8, u8),
}

/// Should a section start expanded under `policy`, ignoring any remembered state?
///
/// Keyed on `type_id`, not the display name — the two are easy to confuse (a
/// section's title is localized at render time), and matching on the display
/// string would silently stop working if a label were reworded. Shared by
/// `collect::collect_sections` and `systems::apply_expand_policy_change` so the
/// two can never drift.
pub(crate) fn policy_open(policy: InspectorExpandDefault, type_id: &str) -> bool {
    match policy {
        InspectorExpandDefault::AllOpen => true,
        InspectorExpandDefault::AllClosed => false,
        // No `name` here any more: the entity id is in the fixed header, which
        // is always visible and has nothing to expand.
        InspectorExpandDefault::Essentials => {
            matches!(type_id, "transform" | "script_component")
        }
    }
}

/// Remembered collapse state per component type.
///
/// Keyed by **type**, not by `(entity, type_id)` like `ScriptSectionsOpen` —
/// script sections are per-entity instances, component sections are per-type, so
/// "I keep Transform collapsed and Material open" should follow the user across
/// selections rather than resetting on every click.
///
/// The Inspector Expand Default setting stays authoritative: changing it clears
/// this map *and* re-applies to the live sections, so the preference is always
/// reachable and can never be permanently shadowed by accumulated per-section
/// toggles.
#[derive(Resource, Default)]
pub(crate) struct InspectorSectionsOpen(pub(crate) std::collections::HashMap<&'static str, bool>);

/// The entity the inspector is showing (the lock wins over the live selection).
pub(crate) fn inspected_entity(w: &Rx) -> Option<Entity> {
    let locked = w.get_resource::<InspectorState>().and_then(|s| s.locked);
    locked.or_else(|| w.get_resource::<EditorSelection>().and_then(|s| s.get()))
}

/// A Phosphor icon by *name* (resolved via ember's map).
pub(crate) fn phosphor_glyph(
    commands: &mut Commands,
    fonts: &EmberFonts,
    name: &str,
    color: (u8, u8, u8),
    size: f32,
) -> Entity {
    let e = renzora_ember::font::icon_text(commands, &fonts.phosphor, name, color, size);
    commands.entity(e).insert(PASS_THROUGH);
    e
}

pub(crate) fn empty_label(commands: &mut Commands, fonts: &EmberFonts, text: &str) -> Entity {
    commands
        .spawn((
            Text::new(text),
            ui_font(&fonts.ui, 12.0),
            TextColor(c(renzora_ember::theme::text_muted())),
            Node {
                margin: UiRect::all(Val::Px(8.0)),
                ..default()
            },
        ))
        .id()
}

pub fn register(app: &mut App) {
    use renzora_editor_framework::SplashState;
    app.init_resource::<InspectorState>();
    app.init_resource::<InspectorSectionsOpen>();
    app.init_resource::<InspectorGroupsOpen>();
    app.init_resource::<reorder::SectionDrag>();
    // Read from disk rather than defaulted: a component order the user dragged
    // into place is a per-user arrangement, like the UI editor's toolbar, and one
    // that forgot on restart would be worse than none.
    app.insert_resource(order::InspectorSectionOrder::from_disk());
    // Reflection-generated sections (see `collect::append_reflected_sections`).
    // Settable from the environment so the hand-written and generated renderings
    // of the same component can be compared without a settings-UI round trip:
    //   RENZORA_REFLECT_INSPECTOR=off   hand-written only (today's behaviour)
    //                             gaps  generated only where nothing is registered (default)
    //                             all   generated for every component, alongside
    app.insert_resource(match std::env::var("RENZORA_REFLECT_INSPECTOR").as_deref() {
        Ok("gaps") => crate::reflect_source::ReflectInspectorMode::FillGaps,
        Ok("all") => crate::reflect_source::ReflectInspectorMode::All,
        _ => crate::reflect_source::ReflectInspectorMode::Off,
    });
    // Bridge to the timeline editor's per-property keyframe buttons.
    // `init_resource` is idempotent — the timeline editor inits these too, so
    // they exist whichever crate loads first (and stay default when it's absent).
    app.init_resource::<renzora_editor_api::ActiveTimeline>();
    app.init_resource::<renzora_editor_api::KeyframeRequests>();
    // `scroll: false` — we manage scrolling ourselves so the top bar (Add
    // Component + filter input + expand-all) stays *fixed* while only the
    // component list scrolls.
    app.register_panel_content("inspector", false, |commands, fonts| {
        // The entity header across the top, the page strip under it, then the
        // fixed toolbar over the scrolling card list, all full width.
        let root = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_width: Val::Px(0.0),
                    min_height: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                Name::new("inspector-panel"),
            ))
            .id();
        // Fixed entity header (icon tile, name, kind, visibility, lock) first:
        // it names what the panel is showing.
        let entity_header = crate::entity_header::build_entity_header_host(commands);
        let rail = pages::build_rail_host(commands);
        // Fixed toolbar over the cards: Add, the filter, expand-all.
        let top = rebuild::build_top_bar(commands, fonts);
        // Scrolling component list (`InspectorRoot` is despawned/repopulated by
        // `rebuild_inspector`; the bars around it are stable).
        let content = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(6.0)),
                    // No gap here: each card carries its own bottom margin (see
                    // `build_section`), so non-card children such as the drop
                    // line add no spacing of their own.
                    row_gap: Val::Px(0.0),
                    ..default()
                },
                InspectorRoot,
                Name::new("inspector-root"),
            ))
            .id();
        let scroll = scroll_view(commands, content);
        let column = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_width: Val::Px(0.0),
                    min_height: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    ..default()
                },
                Name::new("inspector-cards-column"),
            ))
            .id();
        // The fixed part (header, page strip, toolbar) is one block on the
        // theme's header surface, a step lighter than the cards' panel, so the
        // part that stays put reads as the panel's chrome and the cards as its
        // content. A theme colour, not a white wash: those read as flat grey.
        let fixed = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Column,
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(renzora_ember::theme::rgb(renzora_ember::theme::header_bg())),
                BorderColor::all(renzora_ember::theme::rgb(renzora_ember::theme::border())),
                Name::new("inspector-fixed-header"),
            ))
            .id();
        commands.entity(fixed).add_children(&[entity_header, rail, top]);
        commands.entity(column).add_child(scroll);
        commands.entity(root).add_children(&[fixed, column]);
        root
    });
    app.add_systems(
        Update,
        (
            // The `.in_set(UiInteractionReactions)` members do nothing but answer
            // a press, so an idle frame skips them on one condition check; the
            // rest track drags, hover or other state every frame.
            systems::remove_click.in_set(UiInteractionReactions),
            systems::add_button_click.in_set(UiInteractionReactions),
            systems::field_button_click.in_set(UiInteractionReactions),
            systems::reset_click.in_set(UiInteractionReactions),
            systems::add_keyframe_click.in_set(UiInteractionReactions),
            systems::lock_click.in_set(UiInteractionReactions),
            // Deliberately unordered against `screen_menu_dismiss`: an ordering
            // edge inserts an `ApplyDeferred` before dismiss, which flushes the
            // menu this system just queued and lets dismiss despawn it on the
            // frame it appeared — that once broke every right-click menu in the
            // editor. Dismiss skips freshly-added menus on its own.
            crate::entity_header::entity_icon_menu_open.in_set(UiInteractionReactions),
            crate::entity_header::entity_visibility_click.in_set(UiInteractionReactions),
            assets::asset_drop.run_if(asset_dropped),
            assets::asset_clear_click.in_set(UiInteractionReactions),
            assets::asset_create_click.in_set(UiInteractionReactions),
            assets::asset_drop_highlight,
            // The filter box is the only writer of the filter, so it has work
            // only when the box's value (or the box itself) is new. Behind
            // the state test and `panel_active` with `and_then`, so a hidden
            // panel or the splash screen does not use up the change before the
            // system can see it.
            rebuild::inspector_filter_sync.run_if(
                in_state(SplashState::Editor)
                    .and_then(renzora_ember::dock::panel_active("inspector"))
                    .and_then(any_match_filter::<(
                        With<InspectorFilter>,
                        Changed<renzora_ember::widgets::EmberTextInput>,
                    )>),
            ),
            systems::expand_all_click.in_set(UiInteractionReactions),
            systems::sync_expand_glyph,
            systems::paint_section_headers,
            // Reacts only to `Changed<Section>` on these headers.
            systems::remember_inspector_sections.run_if(any_with_component::<InspectorSectionHeader>),
            // Its `Local` holds the policy it last saw, which only a settings
            // write can move. `and_then` so a change made while the panel is
            // hidden, or the settings loaded before the editor opens, are still
            // news when it shows: its first run only records the policy, so a
            // missed one would swallow the user's first real change instead.
            systems::apply_expand_policy_change.run_if(
                in_state(SplashState::Editor)
                    .and_then(renzora_ember::dock::panel_active("inspector"))
                    .and_then(resource_changed::<renzora_editor_framework::EditorSettings>),
            ),
            // Nested: the surrounding tuple is at bevy's 20-element ceiling.
            (
                // Its state lives in `SectionDrag`, and the gate stays open
                // while a press or drag is held there, so the release that
                // ends one is always seen.
                reorder::section_reorder_drag.run_if(reorder::section_drag_may_act),
                reorder::section_reorder_autoscroll.run_if(reorder::section_dragging),
                pages::rail_click.in_set(UiInteractionReactions),
                pages::page_strip_wheel,
                crate::entity_header::entity_name_edit,
                crate::entity_header::entity_custom_colour_toggle.in_set(UiInteractionReactions),
                crate::entity_header::entity_icon_search
                    .run_if(any_with_component::<crate::entity_header::IconSearchInput>),
                scene_page::refresh_scene_stats,
                scene_page::set_boot_scene_click.in_set(UiInteractionReactions),
                scene_page::add_world_env_click.in_set(UiInteractionReactions),
                group::group_header_click.in_set(UiInteractionReactions),
            ),
        )
            .run_if(in_state(SplashState::Editor))
            .run_if(renzora_ember::dock::panel_active("inspector")),
    );
    app.add_systems(
        Update,
        // Chained: the reconciler reads the `Section` open flags that
        // `rebuild_inspector` has just (re)created, so running it after in the
        // same frame means a rebuild lands with its open sections already filled
        // — no one-frame flash of empty bodies on selection change.
        //
        // Culling runs first and only sets flags; the reconciler is still the
        // single place rows are built or thrown away. Putting it ahead of the
        // rebuild also means a scroll and a selection change landing on the same
        // frame resolve in one pass rather than two.
        //
        // The reveal goes just ahead of the reconciler: a section opened this
        // frame still has an unfilled body there, which is how it tells a real
        // open from any other change.
        (
            // Only acts on section bodies carrying a `SectionCull`.
            cull::cull_offscreen_sections.run_if(any_with_component::<cull::SectionCull>),
            rebuild::rebuild_inspector,
            reveal::note_opened_section.pipe(reveal::reveal_opened_section),
            section::reconcile_section_bodies,
        )
            .chain()
            .run_if(in_state(SplashState::Editor))
            .run_if(renzora_ember::dock::panel_active("inspector")),
    );
}

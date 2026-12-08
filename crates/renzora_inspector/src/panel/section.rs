//! Building one component section, and keeping its body's contents in step with
//! whether it is open.
//!
//! A collapsed section builds **nothing**. That is not an optimisation detail —
//! `bevy_ui` does not prune hidden subtrees from its per-frame walk, so a hidden
//! row pays full layout every frame forever. The recipe for filling the body is
//! parked on the body entity as [`SectionBodySpec`] and run on expand.

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;

use renzora_editor_framework::NativeInspectorDrawer;
use renzora_ember::font::EmberFonts;
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::bind_2way;
use renzora_ember::widgets::{toggle_switch, Section};
use renzora_ember::UiInteraction;

use super::cull::SectionCull;
use super::reorder::{build_grip, InspectorSectionRoot};
use super::spec::{comp_name_loc, tracked_read, FieldSpec, SectionSpec};
use super::undo::EnableToggleCmd;
use super::{empty_label, phosphor_glyph, GetFn, InspectorSectionHeader, Mutate, SetFn};

/// The tooltip behind a header's amber gate glyph: which tier is in force, what
/// it did to this effect, and where to change it. The tier is the project's
/// `[rendering] graphics_quality`, which the viewport and the game share.
fn quality_gate_tooltip(
    tier: renzora_viewport_api::GraphicsQuality,
    gate: renzora_viewport_api::QualityGate,
) -> String {
    use renzora_viewport_api::QualityGate;
    let key = match gate {
        QualityGate::Disabled => "inspector.quality_gate.disabled",
        QualityGate::Downgraded => "inspector.quality_gate.downgraded",
    };
    renzora_lang_api::t_args(key, &[("tier", tier.label())])
}

#[derive(Component)]
pub(super) struct RemoveBtn {
    pub(super) remove_fn: Mutate,
    pub(super) entity: Entity,
    /// Component type id (short name), so undo can reflect-restore the removed
    /// component's captured value.
    pub(super) type_id: &'static str,
}

#[derive(Component)]
pub(crate) struct LockBtn {
    pub(crate) entity: Entity,
}

/// Marks a `FieldType::Button` widget so [`super::systems::field_button_click`]
/// runs its action.
#[derive(Component)]
pub(super) struct FieldButton {
    pub(super) set_fn: SetFn,
    pub(super) entity: Entity,
}

/// Marks a per-field reset button so [`super::systems::reset_click`] writes the
/// field's default.
#[derive(Component)]
pub(super) struct ResetBtn {
    pub(super) get_fn: GetFn,
    pub(super) set_fn: SetFn,
    pub(super) entity: Entity,
    pub(super) field_name: &'static str,
    /// The section the field is in, for its Add Component default (see
    /// `reset::default_value`).
    pub(super) type_id: &'static str,
    /// The section's component, tried first when looking for the field's
    /// default.
    pub(super) cid: Option<bevy::ecs::component::ComponentId>,
}

/// Marks a per-field "add keyframe" button. Carries the reflection path the
/// timeline editor matches against the open clip's tracks (see
/// [`super::systems::add_keyframe_click`]).
#[derive(Component)]
pub(super) struct AddKeyframeBtn {
    pub(super) entity: Entity,
    pub(super) component: String,
    pub(super) field: String,
}

/// The recipe for (re)filling a section body, parked on the body entity itself.
///
/// Sections are built collapsed-and-empty and filled on expand, so this has to
/// survive on the body across collapse/expand cycles — it's the only record of
/// how to rebuild rows that were thrown away. `filled` tracks whether the body
/// currently holds its rows, so [`reconcile_section_bodies`] can tell "just
/// expanded" from "already done" without diffing children every frame.
#[derive(Component)]
pub(super) struct SectionBodySpec {
    pub(super) fields: Vec<FieldSpec>,
    pub(super) entity: Entity,
    pub(super) type_id: &'static str,
    pub(super) native_drawer: Option<NativeInspectorDrawer>,
    pub(super) custom: bool,
    pub(super) filled: bool,
    /// The section's enable switch reader, for [`body_signature`].
    pub(super) enabled: Option<super::Pred>,
    /// [`body_signature`] when the rows were last built; `None` until the
    /// reconciler first records it. See [`reconcile_section_bodies`].
    pub(super) rows_sig: Option<u64>,
}

/// What a section's rows depend on besides its own fields' values: its enable
/// switch, and its world-dependent fields (enum options and warnings, whether a
/// group shows). When this changes, that section's rows are built again.
///
/// `rows_shown` is whether the body holds (or is about to hold) its rows.
/// Only then is which rows apply folded in: a collapsed or culled body
/// collects its rows afresh when it fills, so it has nothing to go stale, and
/// skipping it keeps every closed card from reading each of its fields every
/// frame.
fn body_signature(world: &World, spec: &SectionBodySpec, rows_shown: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(read) = &spec.enabled {
        read(world, spec.entity).hash(&mut h);
    }
    if let Some(entry) = world
        .get_resource::<renzora_editor_framework::InspectorRegistry>()
        .and_then(|reg| reg.iter().find(|entry| entry.type_id == spec.type_id))
    {
        super::rebuild::hash_world_dependent_fields(world, spec.entity, &entry.fields, &mut h);
        if rows_shown {
            hash_rows_shown(world, spec.entity, &entry.fields, &mut h);
        }
    }
    h.finish()
}

/// Which of `fields` have a row, by the same rule `collect` builds them with:
/// a field reading `None` has none, and a button reading `false` has none.
///
/// A row that applies only to some values of another field (a shape's Width
/// and Height, gone once it is a Polygon; its Edit Points button, gone once it
/// has points) otherwise stayed as it was built: the card kept showing the
/// rows for the old value until the entity was selected again.
fn hash_rows_shown(world: &World, e: Entity, fields: &[renzora_editor_framework::FieldDef], h: &mut impl std::hash::Hasher) {
    use renzora_editor_framework::{FieldType, FieldValue};
    use std::hash::Hash;
    for field in fields {
        let value = (field.get_fn)(world, e);
        let shown = match field.field_type {
            FieldType::Button { .. } => !matches!(value, Some(FieldValue::Bool(false))),
            _ => value.is_some(),
        };
        shown.hash(h);
        if let FieldType::Group { fields } = &field.field_type {
            hash_rows_shown(world, e, fields, h);
        }
    }
}

/// Build the declarative field rows for a section body (shared by the initial
/// build and the fill-on-expand path so the two can't drift).
///
/// Rows are unpainted: they sit flat on the card (see [`build_section`]). The
/// card is what groups a component's fields now, so an odd/even stripe per row
/// would only add a second, competing structure inside it.
fn fill_section_rows(
    commands: &mut Commands,
    fonts: &EmberFonts,
    fields: &[FieldSpec],
    entity: Entity,
    type_id: &'static str,
    body: Entity,
) {
    let rows = super::group::build_rows(commands, fonts, fields, entity, type_id, None);
    commands.entity(body).add_children(&rows);
}

/// Corner radius of a component card.
pub(super) const CARD_RADIUS: f32 = 8.0;

/// Space between two component cards. The reorder drag centres its drop line
/// in it (see `reorder::section_reorder_drag`).
pub(super) const CARD_GAP: f32 = 6.0;

/// How far the header sits in from the card's edges.
///
/// The header used to run edge to edge as the card's top band, rounded on top
/// only. Pressed against the border like that it read as a strip glued on;
/// inset and rounded on every corner it reads as a control sitting inside the
/// card, and the card's edge stays one unbroken line.
const CARD_INSET: f32 = 4.0;

/// The header's radius: the card's, less the inset, so the two curves run
/// parallel.
const CARD_HEADER_RADIUS: f32 = CARD_RADIUS - CARD_INSET;

/// The card's surface: a small step lighter than the panel and neutral like
/// it. Mixed between two theme colours, so a light theme gets a card a step
/// darker instead.
pub(super) fn card_bg() -> Color {
    use renzora_ember::theme::{mix, panel_bg, text_primary};
    mix(panel_bg(), text_primary(), 0.03)
}

/// The 1px edge of the card and of the header inside it: a translucent black,
/// so it always lands a little darker than whatever it is drawn over, the
/// card on the panel and the tinted header on the card.
///
/// An earlier card had a light border, a step brighter than its surface. That
/// one outlined the card like a box drawn around a box; a darker edge reads as
/// the card's shadow instead, which separates without adding a line to look at.
fn card_edge() -> Color {
    Color::srgba(0.0, 0.0, 0.0, 0.22)
}

/// Keep each section body's contents in sync with its header's open flag: fill
/// on expand, throw the rows away on collapse.
///
/// Also refills one body when its [`body_signature`] changes: its enable
/// switch flipped (some sections insert or remove a component from it, which
/// changes the rows they can show), or a world-dependent field changed (an
/// enum's options or warnings, a group appearing). Both used to be folded into
/// the whole panel's rebuild signature, so flipping any effect's switch rebuilt
/// every section, and the scroll view, measuring the new rows short for a
/// frame, jumped. Every row's value is already a live binding; only the one
/// body whose shape changed needs building again.
///
/// Reconciliation rather than click handling, deliberately — `set_section_open`
/// (expand/collapse-all, and the expand-default policy) moves sections without
/// any click, and observing the resulting *state* covers every path at once.
///
/// Exclusive because native drawers are `fn(&mut World, Entity) -> Entity`.
pub(super) fn reconcile_section_bodies(
    world: &mut World,
    // Scoped to inspector headers: `Section` is a shared ember widget, so a bare
    // `&Section` query would walk every collapsible section in the editor.
    mut headers: Local<QueryState<&Section, With<InspectorSectionHeader>>>,
) {
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else {
        return;
    };

    // (body, open) for every section whose body disagrees with its header.
    //
    // "Should hold rows" is the header's open flag AND the body being on screen
    // — see [`super::cull::cull_offscreen_sections`]. Folding culling in here
    // rather than giving it its own despawn path means there is still exactly one
    // place that builds and one that throws away, so the two can't drift.
    let mut todo: Vec<(Entity, bool)> = Vec::new();
    // Bodies whose signature moved (or was never recorded), with the new one and
    // whether there was an old one to move from.
    let mut resigned: Vec<(Entity, u64, bool)> = Vec::new();
    for sec in headers.iter(world) {
        let body = sec.body();
        let culled = world.get::<SectionCull>(body).is_some_and(|c| c.culled);
        let want = sec.is_open() && !culled;
        if let Some(spec) = world.get::<SectionBodySpec>(body) {
            if world.get_entity(spec.entity).is_ok() {
                let sig = body_signature(world, spec, want);
                if spec.rows_sig != Some(sig) {
                    let was_recorded = spec.rows_sig.is_some();
                    resigned.push((body, sig, was_recorded));
                    // A filled body is rebuilt from scratch: the reconcile
                    // below throws its rows away before filling, as for an
                    // expand. The first recording is the build's own state.
                    if was_recorded && spec.filled && want {
                        todo.push((body, true));
                        continue;
                    }
                }
            }
            if spec.filled != want {
                todo.push((body, want));
            }
        }
    }
    for (body, sig, was_recorded) in resigned {
        // The row list was collected at build: which rows show, and an enum's
        // options and warnings, were read from the world then. A moved
        // signature means that reading is stale, so collect it again, collapsed
        // or not, for whenever the body next fills.
        let fresh = was_recorded
            .then(|| world.get::<SectionBodySpec>(body).map(|s| (s.entity, s.type_id)))
            .flatten()
            .and_then(|(ent, type_id)| super::collect::recollect_fields(world, ent, type_id));
        if let Some(mut spec) = world.get_mut::<SectionBodySpec>(body) {
            spec.rows_sig = Some(sig);
            if let Some(fields) = fresh {
                spec.fields = fields;
            }
        }
    }
    if todo.is_empty() {
        return;
    }

    for (body, open) in todo {
        let Some(spec) = world.get::<SectionBodySpec>(body) else {
            continue;
        };
        let (mut fields, ent, type_id, drawer, custom) = (
            spec.fields.clone(),
            spec.entity,
            spec.type_id,
            spec.native_drawer,
            spec.custom,
        );
        // The list was collected when the section was built; groups folded or
        // unfolded since must come back the way the user left them.
        if let Some(groups) = world.get_resource::<super::InspectorGroupsOpen>() {
            super::group::refresh_open(&mut fields, groups, type_id);
        }
        // A despawned inspected entity outlives its rows here (selection can
        // change in the same frame a section is toggled) — skip rather than
        // build rows whose accessors would miss.
        if open && world.get_entity(ent).is_err() {
            continue;
        }

        let existing: Vec<Entity> = world
            .get::<Children>(body)
            .map(|ch| ch.iter().collect())
            .unwrap_or_default();

        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, world);
            for child in existing {
                // try_despawn: a row's own binding may have retired it already.
                commands.entity(child).try_despawn();
            }
            if open {
                if drawer.is_some() {
                    // filled below, after the queue applies (needs &mut World)
                } else if custom {
                    let note =
                        empty_label(&mut commands, &fonts, &renzora_lang_api::t("inspector.custom_pending"));
                    commands.entity(body).add_child(note);
                } else {
                    fill_section_rows(&mut commands, &fonts, &fields, ent, type_id, body);
                }
            }
        }
        queue.apply(world);

        if open {
            if let Some(drawer) = drawer {
                let content = drawer(world, ent);
                if let Ok(mut em) = world.get_entity_mut(body) {
                    em.add_child(content);
                }
            }
        }
        if let Some(mut spec) = world.get_mut::<SectionBodySpec>(body) {
            spec.filled = open;
        }
    }
}

pub(super) fn build_section(
    commands: &mut Commands,
    fonts: &EmberFonts,
    sec: &SectionSpec,
    entity: Entity,
) -> (Entity, Entity) {
    // Compose the shared ember section (caret · accent icon · title + colored
    // header + ember-owned collapse); override the body padding to the inspector's
    // tighter spacing and add the lock/enable/trash affordances to the header.
    // `sec.title` stays the English identity (sort priority, collapse-state key);
    // localize only the displayed string.
    let sec_title = comp_name_loc(sec.title);
    let (root, header, body) = renzora_ember::widgets::section_with_header_open(
        commands,
        fonts,
        sec.icon,
        &sec_title,
        sec.accent,
        sec.header_bg,
        sec.open,
    );
    commands.entity(header).insert(InspectorSectionHeader {
        type_id: sec.type_id,
        header_bg: sec.header_bg,
    });
    // Names the section for the drag: what a drop records is a ranking of
    // component types, not a list of entities (see [`super::order`]).
    commands.entity(root).insert(InspectorSectionRoot {
        type_id: sec.type_id,
        header,
    });
    // The grip goes ahead of the caret — the far-left column every list that can
    // be dragged puts it in.
    let grip = build_grip(commands, fonts, root);
    commands.entity(header).insert_children(0, &[grip]);
    card_frame(commands, root, header, body, sec.open);
    // A COLLAPSED section builds nothing — it records how to fill itself and
    // `reconcile_section_bodies` does so when (if) the user expands it.
    //
    // Collapsing is not enough on its own: `section_with_header_open` sets the
    // body to `Display::None`, and `bevy_ui` does NOT prune hidden subtrees from
    // its per-frame walk — `compute_hidden_layout` clears the cache and recurses,
    // so a hidden row is *never* cached and pays full layout every frame, forever.
    // An entity with a dozen components and two sections open was laying out every
    // row of the other ten. Native drawers were worse: `drawer(world, ent)` ran and
    // built its whole content for a section nobody could see.
    commands.entity(body).insert((
        SectionBodySpec {
            fields: sec.fields.clone(),
            entity,
            type_id: sec.type_id,
            native_drawer: sec.native_drawer,
            custom: sec.custom,
            filled: sec.open,
            enabled: sec.enable.as_ref().map(|(read, _)| read.clone()),
            rows_sig: None,
        },
        // Starts unmeasured, so a freshly built section is never culled before
        // it has a height to reserve. See `SectionCull::placeholder_h`.
        SectionCull::default(),
    ));
    build_section_rest(commands, fonts, sec, entity, header, body);
    (root, body)
}

/// A card that is not a component: the same frame, header and collapse as a
/// component's card, with the body left for the caller to fill. The Scene
/// page uses it for what belongs to the scene rather than to any entity.
///
/// Built open, and with none of a component card's machinery (no grip, no
/// remembered open state, no culling), since there is no component behind it
/// to reorder, remember or rebuild.
pub(super) fn info_card(
    commands: &mut Commands,
    fonts: &EmberFonts,
    icon: &str,
    title: &str,
    accent: (u8, u8, u8),
    header_bg: (u8, u8, u8),
) -> (Entity, Entity) {
    let (root, header, body) =
        renzora_ember::widgets::section_with_header_open(commands, fonts, icon, title, accent, header_bg, true);
    card_frame(commands, root, header, body, true);
    (root, body)
}

/// Turn a shared ember section into a card: the root gets the surface and
/// rounding, and the header sits inside it, inset by `CARD_INSET`. Before
/// this, a header floated above a run of striped rows with nothing marking
/// where one component ended and the next began; the card's edge is that
/// boundary now. (Full `Node` overrides: mirror the widget's other layout
/// fields when changing them.)
///
/// No `Overflow::clip()` on the card to tidy its corners: a clipping parent
/// eats every dropdown and colour picker its rows open.
fn card_frame(commands: &mut Commands, root: Entity, header: Entity, body: Entity, open: bool) {
    commands.entity(root).insert((
        Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            border_radius: BorderRadius::all(Val::Px(CARD_RADIUS)),
            border: UiRect::all(Val::Px(1.0)),
            padding: UiRect::all(Val::Px(CARD_INSET)),
            margin: UiRect::bottom(Val::Px(CARD_GAP)),
            ..default()
        },
        BackgroundColor(card_bg()),
        BorderColor::all(card_edge()),
    ));
    // The vertical padding is a pixel less than before the border, so the
    // header keeps its height.
    commands.entity(header).insert((
        Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(6.0),
            border: UiRect::all(Val::Px(1.0)),
            padding: UiRect::axes(Val::Px(5.0), Val::Px(4.0)),
            border_radius: BorderRadius::all(Val::Px(CARD_HEADER_RADIUS)),
            ..default()
        },
        BorderColor::all(card_edge()),
    ));
    commands.entity(body).insert(Node {
        width: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(1.0),
        padding: UiRect::new(Val::Px(0.0), Val::Px(0.0), Val::Px(4.0), Val::Px(0.0)),
        // Preserve the collapsed state `section_with_header_open` encoded in the
        // body's `display`; a bare `Node` would default to `Flex` and show a
        // start-collapsed section, desyncing it from its `Section.open` flag (the
        // first collapse click would then no-op).
        display: if open { Display::Flex } else { Display::None },
        ..default()
    });
}

/// The rest of [`build_section`] after the frame: the body's first fill and
/// the header affordances.
fn build_section_rest(
    commands: &mut Commands,
    fonts: &EmberFonts,
    sec: &SectionSpec,
    entity: Entity,
    header: Entity,
    body: Entity,
) {
    if !sec.open {
        // nothing built — `reconcile_section_bodies` fills it on expand
    } else if sec.native_drawer.is_some() {
        // Body is filled by the registered native drawer once the build queue
        // has applied (it needs exclusive &mut World). See `rebuild_inspector`.
    } else if sec.custom {
        let note = empty_label(commands, fonts, &renzora_lang_api::t("inspector.custom_pending"));
        commands.entity(body).add_child(note);
    } else {
        fill_section_rows(commands, fonts, &sec.fields, entity, sec.type_id, body);
    }

    // Header affordances: a spacer pushes the optional lock / enable / trash to
    // the right of the title.
    let spacer = commands
        .spawn((Node { flex_grow: 1.0, ..default() }, PASS_THROUGH))
        .id();
    // (The inspector lock used to hang off the "ID" section header. It belongs
    // to the entity rather than to any one component, so it moved to the entity
    // header with the rest of the identity controls — see `build_lock_button`.)
    let mut extra = vec![spacer];
    // The graphics-quality warning, ahead of the enable toggle: an effect the
    // tier switched off still shows an "on" toggle and live settings, so without
    // this the header positively asserts the opposite of what the viewport does.
    if let Some((tier, gate)) = sec.gate {
        let warn = phosphor_glyph(commands, fonts, "warning", renzora_ember::theme::warn_amber(), 13.0);
        commands.entity(warn).insert((
            // `HoverTooltip` is driven off the entity's own `UiInteraction`, so the
            // glyph has to track one to be hoverable at all.
            UiInteraction::default(),
            renzora_ember::widgets::HoverTooltip::new(quality_gate_tooltip(tier, gate)),
            // Pass, not Block: the glyph sits on the header's click target, and a
            // press on it should still collapse the section like a press anywhere
            // else on the bar. (Block is right for the toggle and trash below,
            // which do something of their own with the click.)
            PASS_THROUGH,
        ));
        extra.push(warn);
    }
    if let Some((_, set_enabled)) = sec.enable.clone() {
        let sw = toggle_switch(commands, sec.enabled_now);
        // Block the press from bubbling to the section header behind it, so
        // flipping the enable switch doesn't also collapse/expand the section
        // (same reason the lock/trash glyphs above carry `BLOCK`).
        commands.entity(sw).insert(BLOCK);
        let g = sec.enable.clone().unwrap().0;
        let sec_cid = sec.cid.clone();
        bind_2way(
            commands,
            sw,
            move |w| tracked_read(w, entity, &sec_cid, |world| g(world, entity)),
            move |w, v: &bool| {
                let target = *v;
                let ctx = renzora_undo::active_context(w);
                renzora_undo::execute(
                    w,
                    ctx,
                    Box::new(EnableToggleCmd { entity, set_enabled: set_enabled.clone(), target }),
                );
            },
        );
        extra.push(sw);
    }
    // Scripts adds from its header: the picker is a header action like the
    // trash on every other card, and it left the drop zone in the body free to
    // be only a drop zone. Styled like the trash glyph beside it.
    if sec.type_id == "script_component" {
        let plus = phosphor_glyph(commands, fonts, "plus", renzora_ember::theme::text_muted(), 13.0);
        commands.entity(plus).insert((
            UiInteraction::default(),
            BLOCK,
            renzora_ember::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
            renzora_ember::widgets::HoverTooltip::new(renzora_lang_api::t("comp.script.add")),
            crate::scripts::AddScriptBtn { entity },
        ));
        extra.push(plus);
    }
    // Scripts and Material hide the header trash: both manage their own
    // contents (per-script remove; the material drawer's own binding controls),
    // so a whole-component delete here is a one-click data-loss hazard. Their
    // registry `remove_fn` stays — it's also the undo half of Add Component.
    let hide_trash = matches!(sec.type_id, "script_component" | "material_ref");
    if let (Some(remove_fn), false) = (sec.remove_fn.clone(), hide_trash) {
        let trash = phosphor_glyph(commands, fonts, "trash", renzora_ember::theme::text_muted(), 13.0);
        commands.entity(trash).insert((
            UiInteraction::default(),
            BLOCK,
            RemoveBtn {
                remove_fn,
                entity,
                type_id: sec.type_id,
            },
        ));
        extra.push(trash);
    }
    commands.entity(header).add_children(&extra);
}

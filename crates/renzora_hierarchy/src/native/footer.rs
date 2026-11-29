//! The fixed footer under the tree: a row of icon buttons that stays put while
//! the tree scrolls, the way a layers panel keeps New Layer and Delete within
//! reach however long the list gets.
//!
//! Every button, the built-in ones included, comes from the contract's
//! [`HierarchyFooterRegistry`], so a crate such as the tilemap editor adds its
//! own without linking this one. The row is built once with the panel; a
//! button whose predicate says no is hidden by toggling its `Node.display`, so
//! nothing is respawned as the selection or the view changes.

use std::sync::Arc;

use bevy::ecs::world::CommandQueue;
use bevy::prelude::*;

use renzora_editor_api::{
    place_above_selection, AppEditorExt, HierarchyFooterButton, HierarchyFooterRegistry,
    HierarchyRenameRequest,
};
use renzora_editor_framework::{EditorCommands, EditorSelection};
use renzora_ember::font::{icon_text, EmberFonts};
use renzora_ember::theme::rgb;
use renzora_ember::widgets::{HoverTooltip, TooltipAnchorAbove};
use renzora_ember::UiInteraction;

use super::rename::HierRename;

/// What a footer button runs when pressed.
#[derive(Component)]
pub(crate) struct HierFooterAction(Arc<dyn Fn(&mut World) + Send + Sync>);

/// The built-in buttons: New Group, Duplicate and Delete.
pub(crate) fn register(app: &mut App) {
    app.init_resource::<HierarchyRenameRequest>();
    app.register_hierarchy_footer_button(
        HierarchyFooterButton::new("hierarchy.new_group", "folder-simple-plus", "New Group")
            .order(0)
            // The UI workspace's tree is a template's markup, rebuilt from its
            // file, where an empty group would not survive the next reload.
            .visible_if(|w| !crate::state::ui_scoped(w))
            .on_activate(new_group),
    );
    app.register_hierarchy_footer_button(
        HierarchyFooterButton::new("hierarchy.duplicate", "copy", "Duplicate the selection (Ctrl+D)")
            .order(100)
            .on_activate(|w| {
                let sources = selection(w);
                if !sources.is_empty() {
                    renzora_undo::duplicate_entities_with_undo(w, &sources);
                    super::context_menu::ready_to_place(w);
                }
            }),
    );
    app.register_hierarchy_footer_button(
        HierarchyFooterButton::new("hierarchy.delete", "trash", "Delete the selection (Delete)")
            .order(1000)
            .on_activate(|w| {
                let entities = selection(w);
                if !entities.is_empty() {
                    renzora_undo::delete_entities_with_undo_reselect(w, &entities);
                }
            }),
    );
}

fn selection(world: &World) -> Vec<Entity> {
    world
        .get_resource::<EditorSelection>()
        .map(|s| s.get_all())
        .unwrap_or_default()
}

/// An empty entity to group things under. In 2D it is a `Node2d`, so it sits
/// in the 2D scene like the "Node 2D" preset does and what is dropped into it
/// keeps drawing there. It goes above the selection, is selected, and opens
/// straight into rename, since "group" is rarely the name anyone wants.
fn new_group(world: &mut World) {
    let entity = world.spawn((Transform::default(), Visibility::default())).id();
    let name = renzora_scene_api::unique_entity_name(world, "Group", entity);
    world.entity_mut(entity).insert(Name::new(name));
    let two_d = world
        .get_resource::<renzora_viewport_api::ViewportSettings>()
        .is_some_and(|s| s.viewport_view == renzora_viewport_api::ViewportView::Two);
    if two_d {
        world.entity_mut(entity).insert(renzora_scene_api::Node2d);
    }
    place_above_selection(world, entity);
    if let Some(sel) = world.get_resource::<EditorSelection>() {
        sel.set(Some(entity));
    }
    renzora_undo::record_spawned(world, &[entity], "New group");
    super::context_menu::ready_to_place(world);
    HierarchyRenameRequest::request(world, entity);
}

/// Build the footer row. The buttons are added a command later, once the
/// registry can be read: the panel builder only has `Commands`.
pub(crate) fn build_footer(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let footer = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::FlexEnd,
                column_gap: Val::Px(2.0),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(4.0)),
                border: UiRect::top(Val::Px(1.0)),
                flex_shrink: 0.0,
                ..default()
            },
            BorderColor::all(rgb(renzora_ember::theme::border())),
            Name::new("hierarchy-footer"),
        ))
        .id();
    let fonts = fonts.clone();
    commands.queue(move |world: &mut World| {
        let entries = world
            .get_resource::<HierarchyFooterRegistry>()
            .map(|r| r.sorted())
            .unwrap_or_default();
        let mut queue = CommandQueue::default();
        {
            let mut commands = Commands::new(&mut queue, world);
            let mut buttons = Vec::with_capacity(entries.len());
            for entry in entries {
                // A bare glyph, no button box, as an image editor's layers
                // footer has it: a row of framed buttons read as a toolbar
                // crammed under the tree. The glyph lights on hover instead
                // (`hier_footer_hover`).
                let button = commands
                    .spawn((
                        Node {
                            width: Val::Px(FOOTER_HIT_PX),
                            height: Val::Px(FOOTER_HIT_PX),
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            ..default()
                        },
                        UiInteraction::default(),
                        HoverTooltip::new(entry.tooltip),
                        // The footer sits at the bottom of the panel, so the
                        // tip opens upward instead of over what is below it.
                        TooltipAnchorAbove,
                        HierFooterAction(entry.activate.clone()),
                        Name::new(format!("hierarchy-footer-{}", entry.id)),
                    ))
                    .id();
                let glyph = icon_text(
                    &mut commands,
                    &fonts.phosphor,
                    entry.icon,
                    renzora_ember::theme::text_muted(),
                    FOOTER_ICON_PX,
                );
                commands.entity(glyph).insert(bevy::picking::Pickable::IGNORE);
                commands.entity(button).add_child(glyph);
                // Untracked on purpose: the predicate takes a plain `&World`,
                // so its reads cannot be recorded. It runs every frame and only
                // writes `Node.display` when the answer changes.
                let visible = entry.visible.clone();
                renzora_ember::reactive::bind_display(&mut commands, button, move |w| visible(w));
                buttons.push(button);
            }
            if let Ok(mut footer) = commands.get_entity(footer) {
                footer.add_children(&buttons);
            }
        }
        queue.apply(world);
    });
    footer
}

/// Size of a footer glyph, and of the square that takes its clicks.
const FOOTER_ICON_PX: f32 = 18.0;
const FOOTER_HIT_PX: f32 = 28.0;

/// Light a footer glyph while the pointer is on it.
pub(crate) fn hier_footer_hover(
    buttons: Query<(&UiInteraction, &Children), (With<HierFooterAction>, Changed<UiInteraction>)>,
    mut glyphs: Query<&mut TextColor>,
) {
    for (interaction, children) in &buttons {
        let lit = matches!(interaction, UiInteraction::Hovered | UiInteraction::Pressed);
        let want = TextColor(rgb(if lit {
            renzora_ember::theme::text_primary()
        } else {
            renzora_ember::theme::text_muted()
        }));
        for child in children.iter() {
            if let Ok(mut color) = glyphs.get_mut(child) {
                if *color != want {
                    *color = want;
                }
            }
        }
    }
}

/// A footer button was pressed: run its action as an editor command.
pub(crate) fn hier_footer_click(
    q: Query<(&UiInteraction, &HierFooterAction), Changed<UiInteraction>>,
    cmds: Option<Res<EditorCommands>>,
) {
    let Some(cmds) = cmds else { return };
    for (interaction, action) in &q {
        if *interaction == UiInteraction::Pressed {
            let run = action.0.clone();
            cmds.push(move |w: &mut World| run(w));
        }
    }
}

/// Hand a [`HierarchyRenameRequest`] to the inline rename.
pub(crate) fn take_rename_request(
    mut request: ResMut<HierarchyRenameRequest>,
    mut rename: ResMut<HierRename>,
) {
    // Read before taking, so an idle frame does not mark the resource changed.
    if request.0.is_some() {
        rename.0 = request.0.take();
    }
}

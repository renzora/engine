//! Checkbox — a toggleable box with an inner check mark.

use bevy::prelude::*;
use bevy::window::SystemCursorIcon;

use crate::reactive::Bound;
use crate::style::{Role, Styled, WidgetState};
use crate::theme::*;
use crate::interaction::PASS_THROUGH;
use crate::UiInteraction;

/// Mark ref; the checked state lives in `Bound<bool>` (so `bind_2way` can drive it).
#[derive(Component)]
pub(crate) struct EmberCheckbox {
    mark: Entity,
}

/// On a checkbox that stands for several others: some of them are on, not all.
///
/// Drawn as a dash in an unfilled box while the checkbox itself is off, so
/// "part of this" does not look the same as "none of this". A click then turns
/// everything on, as from off.
#[derive(Component, Clone, Copy, PartialEq, Eq, Default)]
pub struct CheckboxPartial(pub bool);

/// A checkbox — click to toggle.
pub fn checkbox(commands: &mut Commands, checked: bool) -> Entity {
    let box_e = commands
        .spawn((
            Node {
                width: Val::Px(18.0),
                height: Val::Px(18.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(if checked {
                rgb(accent())
            } else {
                Color::NONE
            }),
            BorderColor::all(rgb(border())),
            UiInteraction::default(),
            Styled::with_state(
                Role::Checkbox,
                if checked {
                    WidgetState::Active
                } else {
                    WidgetState::Normal
                },
            ),
            crate::cursor_icon::HoverCursor(SystemCursorIcon::Pointer),
            Name::new("checkbox"),
        ))
        .id();
    // Inner check mark (a small white square), shown only when checked.
    let mark = commands
        .spawn((
            Node {
                width: Val::Px(8.0),
                height: Val::Px(8.0),
                border_radius: BorderRadius::all(Val::Px(2.0)),
                display: if checked {
                    Display::Flex
                } else {
                    Display::None
                },
                ..default()
            },
            BackgroundColor(rgb(on_accent())),
            PASS_THROUGH,
            Name::new("check"),
        ))
        .id();
    commands.entity(box_e).insert((EmberCheckbox { mark }, Bound::<bool>(checked)));
    commands.entity(box_e).add_child(mark);
    box_e
}

/// Click → flip the model (`Bound<bool>`); visuals follow via [`checkbox_apply`].
pub(crate) fn checkbox_interact(
    mut boxes: Query<(&UiInteraction, &mut Bound<bool>), (With<EmberCheckbox>, Changed<UiInteraction>)>,
) {
    for (interaction, mut b) in &mut boxes {
        if *interaction == UiInteraction::Pressed {
            b.0 = !b.0;
        }
    }
}

/// Model (`Bound<bool>`) → box fill + mark + styled state (click or state push).
pub(crate) fn checkbox_apply(
    mut boxes: Query<
        (&EmberCheckbox, &Bound<bool>, Option<&CheckboxPartial>, &mut BackgroundColor, &mut Styled),
        Or<(Changed<Bound<bool>>, Changed<CheckboxPartial>)>,
    >,
    mut marks: Query<(&mut Node, &mut BackgroundColor), Without<EmberCheckbox>>,
) {
    for (cb, b, partial, mut bg, mut styled) in &mut boxes {
        let partial = !b.0 && partial.is_some_and(|p| p.0);
        bg.0 = if b.0 { rgb(accent()) } else { Color::NONE };
        styled.state = if b.0 {
            WidgetState::Active
        } else {
            WidgetState::Normal
        };
        if let Ok((mut n, mut mark)) = marks.get_mut(cb.mark) {
            n.display = if b.0 || partial { Display::Flex } else { Display::None };
            n.height = Val::Px(if partial { 2.0 } else { 8.0 });
            // The dash sits on the bare box, where the mark's own colour, made
            // to show on the accent fill, could vanish.
            mark.0 = rgb(if partial { accent() } else { on_accent() });
        }
    }
}

//! Segmented control — a row of buttons, one selected.

use bevy::prelude::*;
use bevy::window::SystemCursorIcon;

use crate::font::ui_font;
use crate::style::{Role, Styled, WidgetState};
use crate::theme::*;
use crate::UiInteraction;

#[derive(Component)]
pub(crate) struct EmberSegment {
    group: Entity,
    value: usize,
}

/// The control's container. Carries the selection as `Bound<usize>`, the way
/// [`super::dropdown`] does, so `bind_2way` can drive a segmented control both
/// ways: a click writes the model, and a model changed elsewhere moves the
/// highlight. Without it a segmented control could only be read by querying
/// its segments' styles, so panels hand-built their own tab rows instead.
#[derive(Component)]
pub(crate) struct EmberSegmented;

/// A segmented control (a row of buttons, one selected). Returns the container.
pub fn segmented(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    options: &[&str],
    selected: usize,
) -> Entity {
    build(commands, font, options, selected, false)
}

/// A [`segmented`] control as wide as its parent, its segments sharing that
/// width. For a panel the user can make narrow: the plain one is as wide as its
/// labels and runs off the edge.
pub fn segmented_fill(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    options: &[&str],
    selected: usize,
) -> Entity {
    build(commands, font, options, selected, true)
}

fn build(
    commands: &mut Commands,
    font: &bevy::text::FontSource,
    options: &[&str],
    selected: usize,
    fill: bool,
) -> Entity {
    let group = commands
        .spawn((
            Node {
                width: if fill { Val::Percent(100.0) } else { Val::Auto },
                flex_direction: FlexDirection::Row,
                border_radius: BorderRadius::all(Val::Px(4.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(rgb(card_bg())),
            EmberSegmented,
            crate::reactive::Bound::<usize>(selected),
            Name::new("segmented"),
        ))
        .id();
    let mut kids = Vec::new();
    for (i, label) in options.iter().enumerate() {
        let on = i == selected;
        let seg = commands
            .spawn((
                Node {
                    padding: UiRect::axes(Val::Px(if fill { 3.0 } else { 12.0 }), Val::Px(5.0)),
                    flex_grow: if fill { 1.0 } else { 0.0 },
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                BackgroundColor(if on {
                    rgb(accent())
                } else {
                    Color::NONE
                }),
                UiInteraction::default(),
                EmberSegment { group, value: i },
                Styled::with_state(
                    Role::Segment,
                    if on {
                        WidgetState::Active
                    } else {
                        WidgetState::Normal
                    },
                ),
                crate::cursor_icon::HoverCursor(SystemCursorIcon::Pointer),
                Name::new("segment"),
            ))
            .with_children(|p| {
                p.spawn((
                    Text::new(*label),
                    ui_font(font, 12.0),
                    TextColor(rgb(text_primary())),
                ));
            })
            .id();
        kids.push(seg);
    }
    commands.entity(group).add_children(&kids);
    group
}

pub(crate) fn segmented_interact(
    pressed: Query<(&UiInteraction, &EmberSegment), Changed<UiInteraction>>,
    mut groups: Query<&mut crate::reactive::Bound<usize>, With<EmberSegmented>>,
    mut segments: Query<(&EmberSegment, &mut Styled)>,
) {
    let mut chosen: Option<(Entity, usize)> = None;
    for (interaction, s) in &pressed {
        if *interaction == UiInteraction::Pressed {
            chosen = Some((s.group, s.value));
            break;
        }
    }
    let Some((group, value)) = chosen else {
        return;
    };
    if let Ok(mut bound) = groups.get_mut(group) {
        if bound.0 != value {
            bound.0 = value;
        }
    }
    highlight(&mut segments, group, value);
}

type ChangedGroup = (With<EmberSegmented>, Changed<crate::reactive::Bound<usize>>);

/// Model (`Bound<usize>`) → highlight, when the selection changes from outside
/// (a `bind_2way` syncing from a resource).
pub(crate) fn segmented_apply(
    groups: Query<(Entity, &crate::reactive::Bound<usize>), ChangedGroup>,
    mut segments: Query<(&EmberSegment, &mut Styled)>,
) {
    for (group, bound) in &groups {
        highlight(&mut segments, group, bound.0);
    }
}

fn highlight(segments: &mut Query<(&EmberSegment, &mut Styled)>, group: Entity, value: usize) {
    for (s, mut styled) in segments.iter_mut() {
        if s.group != group {
            continue;
        }
        let want = if s.value == value {
            WidgetState::Active
        } else {
            WidgetState::Normal
        };
        if styled.state != want {
            styled.state = want;
        }
    }
}

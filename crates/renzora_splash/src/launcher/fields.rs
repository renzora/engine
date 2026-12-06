//! Text boxes in the launcher's colours.
//!
//! ember's text input is painted by the editor theme (`Styled(Role::Input)`):
//! a grey box, a blue edge when focused, grey placeholder text. On the
//! launcher's violet sky that read as an editor control dropped onto a poster,
//! and a box nested in another control (the plugin search pill) drew a second
//! rectangle inside the pill. The theme repaints on every hover and focus
//! change, so setting a colour once at spawn does not hold.
//!
//! So while the launcher is up, every text input on screen is taken off the
//! theme and painted here instead: a dark violet field with a lavender edge
//! that brightens on focus, or nothing at all for a [`BareField`]. Nothing but
//! the launcher and its own overlays (sign in, language) is on screen then,
//! since the editor is not built until a project opens, so this cannot reach an
//! editor field.

use bevy::prelude::*;
use renzora_ember::style::Styled;
use renzora_ember::widgets::EmberTextInput;

use super::style::{ca, text, text_faint};

/// A text input that sits inside a control of its own (a search pill) and so
/// has no box: no fill and no edge, only its text.
#[derive(Component, Default)]
pub struct BareField;

pub(crate) fn systems(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (adopt_fields, paint_fields).chain().run_if(any_with_component::<super::SplashRoot>),
    );
}

/// Take each new text input off the editor theme, so the theme's repaint on
/// hover and focus stops fighting [`paint_fields`].
fn adopt_fields(fields: Query<Entity, (With<EmberTextInput>, With<Styled>)>, mut commands: Commands) {
    for field in &fields {
        commands.entity(field).remove::<Styled>();
    }
}

/// Fill, edge and text colour for every text input, compared before writing
/// so an idle field is not flagged as changed every frame.
fn paint_fields(
    mut fields: Query<(&EmberTextInput, &mut BackgroundColor, Option<&mut BorderColor>, Has<BareField>)>,
    mut texts: Query<&mut TextColor>,
) {
    for (input, mut bg, border, bare) in &mut fields {
        let (fill, edge) = if bare {
            (Color::NONE, Color::NONE)
        } else if input.focused {
            (ca(14, 7, 38, 200), ca(204, 194, 255, 220))
        } else {
            (ca(14, 7, 38, 160), ca(170, 145, 255, 70))
        };
        if bg.0 != fill {
            bg.0 = fill;
        }
        if let Some(mut border) = border {
            let want = BorderColor::all(edge);
            if *border != want {
                *border = want;
            }
        }
        // The placeholder is the faint lavender, a typed value white.
        let ink = if input.value.is_empty() { text_faint() } else { text() };
        if let Ok(mut color) = texts.get_mut(input.text_entity) {
            if color.0 != ink {
                color.0 = ink;
            }
        }
    }
}

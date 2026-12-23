//! Overlay — a reusable centered modal: a dimmed full-screen backdrop + a card
//! with a title bar (title + X close). [`overlay`] returns `(root, content)` —
//! fill `content` with anything (a [`super::search::search_list`], a form, an
//! about box…). Ember dismisses it on Escape, a backdrop click, or the X.

use bevy::prelude::*;
use crate::UiCursor;

use crate::font::{icon_text, ui_font, EmberFonts};
use crate::interaction::BLOCK;
use crate::theme::*;
use crate::UiInteraction;


/// The backdrop root of an open overlay (despawn it to close).
#[derive(Component)]
pub struct Overlay;

/// Marks a full-screen modal surface that should capture wheel/scroll so it
/// never bleeds through to panels behind it — *without* the click-outside
/// dismiss behavior of [`Overlay`]. [`overlay`] roots carry both; a custom modal
/// (e.g. the Settings overlay, which closes via its own button) adds just this.
///
/// Requires `HideInHierarchy`, which keeps the modal and everything in it out
/// of scene saves. Without it a modal open during a save had its named widgets
/// (`toggle-switch`, `text-input`, `icon:*`) written into the scene: the Export
/// dialog's "Save and export" did exactly that, and the widgets shipped in the
/// exported game.
#[derive(Component)]
#[require(renzora_scene_api::HideInHierarchy)]
pub struct ModalSurface;

#[derive(Component)]
pub(crate) struct OverlayCard;

#[derive(Component)]
pub(crate) struct OverlayClose;

/// Spawn a centered modal (default size, bordered). Returns
/// `(backdrop_root, content)`.
pub fn overlay(commands: &mut Commands, fonts: &EmberFonts, title: &str) -> (Entity, Entity) {
    overlay_sized(commands, fonts, title, 540.0, 520.0, true)
}

/// [`overlay`] with an explicit fixed `width`×`height` in px, and optional
/// border.
pub fn overlay_sized(
    commands: &mut Commands,
    fonts: &EmberFonts,
    title: &str,
    width: f32,
    height: f32,
    bordered: bool,
) -> (Entity, Entity) {
    overlay_val(commands, fonts, title, Val::Px(width), Val::Px(height), bordered)
}

/// [`overlay_sized`] with the card sized in whatever [`Val`] suits — for an
/// overlay that is a *workspace* rather than a dialog and should take a share of
/// the window rather than a fixed number of pixels.
pub fn overlay_val(
    commands: &mut Commands,
    fonts: &EmberFonts,
    title: &str,
    width: Val,
    height: Val,
    bordered: bool,
) -> (Entity, Entity) {
    let p = overlay_val_parts(commands, fonts, title, width, height, bordered);
    (p.root, p.content)
}

/// Every node [`overlay_val`] builds, for the caller that restyles its own
/// chrome.
///
/// The card and its title bar are a private detail for every other overlay —
/// they are a dialog's frame, and a dialog should not have to think about it.
/// About is the exception: it is the product's own face rather than a dialog,
/// and it repaints both to sit a shade darker than the panels behind it.
pub struct OverlayParts {
    pub root: Entity,
    pub card: Entity,
    pub titlebar: Entity,
    pub content: Entity,
}

/// [`overlay_val`], handing back all four nodes. See [`OverlayParts`].
pub fn overlay_val_parts(
    commands: &mut Commands,
    fonts: &EmberFonts,
    title: &str,
    width: Val,
    height: Val,
    bordered: bool,
) -> OverlayParts {
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                right: Val::Px(0.0),
                bottom: Val::Px(0.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)),
            GlobalZIndex(8000),
            BLOCK,
            Overlay,
            ModalSurface,
            // `overlay_dismiss` asks this whether the press landed on the
            // backdrop itself or on something stacked over it.
            UiCursor::default(),
            Name::new("overlay"),
        ))
        .id();

    let card = commands
        .spawn((
            Node {
                width,
                height,
                flex_direction: FlexDirection::Column,
                min_height: Val::Px(0.0),
                border: UiRect::all(Val::Px(if bordered { 1.0 } else { 0.0 })),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(rgb(popup_bg())),
            BorderColor::all(rgb(border())),
            BLOCK,
            UiCursor::default(),
            OverlayCard,
            Name::new("overlay-card"),
        ))
        .id();

    let titlebar = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(9.0)),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(rgb(header_bg())),
        ))
        .id();
    let title_text = commands
        .spawn((
            Text::new(title),
            ui_font(&fonts.ui, 13.0),
            TextColor(rgb(text_primary())),
        ))
        .id();
    let spacer = commands.spawn(Node { flex_grow: 1.0, ..default() }).id();
    let close = close_button(commands, fonts);
    commands.entity(close).insert((OverlayClose, Name::new("overlay-close")));
    commands
        .entity(titlebar)
        .add_children(&[title_text, spacer, close]);

    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                ..default()
            },
            Name::new("overlay-content"),
        ))
        .id();

    commands.entity(card).add_children(&[titlebar, content]);
    commands.entity(root).add_child(card);
    OverlayParts { root, card, titlebar, content }
}

/// The X in a dialog's title bar: a 22px rounded square with a dark fill of
/// its own, so it reads as a button. Carries `UiInteraction` and the pointer
/// cursor; the caller adds whatever marker its close system listens for.
///
/// One helper for every overlay, modal and floating window, so their close
/// buttons match. A bare glyph in the corner was easy to miss and gave no
/// sign it was something to press; a light fill (white at 6%) read as a
/// disabled grey box against the title bar. Darker than the bar at rest, a
/// step lighter on hover, with the glyph brightening to match.
pub fn close_button(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let close = commands
        .spawn((
            Node {
                width: Val::Px(22.0),
                height: Val::Px(22.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(5.0)),
                ..default()
            },
            BackgroundColor(close_button_rest()),
            UiInteraction::default(),
            crate::cursor_icon::HoverCursor(bevy::window::SystemCursorIcon::Pointer),
        ))
        .id();
    let hovered = move |w: &crate::reactive::Rx| {
        matches!(
            w.get::<UiInteraction>(close),
            Some(UiInteraction::Hovered) | Some(UiInteraction::Pressed)
        )
    };
    crate::reactive::tracked::bind_bg(commands, close, move |w| {
        if hovered(w) {
            Color::srgba(1.0, 1.0, 1.0, 0.10)
        } else {
            close_button_rest()
        }
    });
    let close_icon = icon_text(commands, &fonts.phosphor, "x", text_muted(), 13.0);
    commands.entity(close_icon).insert(crate::interaction::PASS_THROUGH);
    crate::reactive::tracked::bind_text_color(commands, close_icon, move |w| {
        rgb(if hovered(w) { text_primary() } else { text_muted() })
    });
    commands.entity(close).add_child(close_icon);
    close
}

/// The close button's fill at rest: black at 28%, so it lands a step darker
/// than whatever title bar it sits on, in any theme.
fn close_button_rest() -> Color {
    Color::srgba(0.0, 0.0, 0.0, 0.28)
}

/// Escape, a backdrop click (outside the card), or the X closes the overlay.
/// Dismiss the **topmost** overlay on Escape, its X, or a click outside it.
///
/// Topmost, not all of them: overlays stack, and one raised from another has to
/// be closable without taking its opener with it. The marketplace stacks three
/// deep — the store at 9400, an item at 9600, the install dialog at 9700 — and
/// closing the install dialog used to despawn every `Overlay` in the world, so
/// pressing its X dropped the user back to the editor instead of to the store
/// they opened it from.
///
/// `GlobalZIndex` is the ordering because it is the same thing that decides
/// what is drawn on top, so what the user sees in front is what closes. An
/// overlay that never set one keeps `overlay_val`'s default, and overlays
/// sharing the top index close together — they are siblings, not a stack.
///
/// Not everything stacked on an overlay is itself an [`Overlay`]: the
/// marketplace's item popup, its image lightbox and an open dropdown menu are
/// not. They cover the card, so "the mouse is not over a card" was true for
/// every click inside them, and pressing the item popup's X closed the whole
/// Marketplace. So a click counts as outside only when it landed on the
/// overlay's own backdrop, and Escape is left to whatever covers the overlay
/// under the mouse. Both read [`UiCursor`], which was settled in `PreUpdate`:
/// looking for the covering surface here would race with its own close system
/// despawning it earlier in the same frame.
pub(crate) fn overlay_dismiss(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    closes: Query<&UiInteraction, (Changed<UiInteraction>, With<OverlayClose>)>,
    overlays: Query<(Entity, Option<&GlobalZIndex>, Option<&UiCursor>), With<Overlay>>,
    cards: Query<&UiCursor, With<OverlayCard>>,
    mut commands: Commands,
) {
    if overlays.is_empty() {
        return;
    }
    let esc = keys.just_pressed(KeyCode::Escape);
    let x = closes.iter().any(|i| *i == UiInteraction::Pressed);
    let click = mouse.just_pressed(MouseButton::Left);
    if !(esc || x || click) {
        return;
    }
    let top = overlays
        .iter()
        .map(|(_, z, _)| z.map(|z| z.0).unwrap_or(0))
        .max()
        .unwrap_or(0);
    let backdrops = || {
        overlays
            .iter()
            .filter(|(_, z, _)| z.map(|z| z.0).unwrap_or(0) == top)
            .filter_map(|(_, _, cursor)| cursor)
    };
    // The backdrop fills the window, so the mouse being in the window but not
    // over it means something above it is in the way.
    let on_backdrop = backdrops().any(|c| c.cursor_over);
    let covered = !on_backdrop && backdrops().any(|c| c.normalized.is_some());
    let click_outside = click && on_backdrop && !cards.iter().any(|r| r.cursor_over);
    if !(x || click_outside || (esc && !covered)) {
        return;
    }
    for (entity, z, _) in &overlays {
        if z.map(|z| z.0).unwrap_or(0) == top {
            commands.entity(entity).despawn();
        }
    }
}

/// A confirmation dialog: a titled overlay holding a message above a
/// right-aligned row of buttons.
///
/// Returns the overlay root and one entity per label, in the order given. The
/// caller tags those with its own marker components and reads their
/// `UiInteraction` — this owns the shape, not the behaviour, because what the
/// buttons mean differs every time and only their arrangement does not.
///
/// **The last label is the accented one.** Reading order puts the action being
/// offered at the end of the row, which for a confirmation is usually also the
/// destructive one: Escape, a backdrop click and the title bar's × all dismiss,
/// so the safe answer is already reachable without aiming and the one that
/// changes something should have to be clicked.
///
/// This composition existed twice before it existed once: `renzora_shell`'s
/// save prompts had it as a private helper, and the scene-conflict prompt wrote
/// it out again rather than reaching for a widget. Sizing, padding and the
/// button row are exactly the things that should not drift between two dialogs
/// in the same editor.
pub fn confirm_dialog(
    commands: &mut Commands,
    fonts: &EmberFonts,
    title: &str,
    body: impl Into<String>,
    width: f32,
    height: f32,
    labels: &[&str],
) -> (Entity, Vec<Entity>) {
    let (root, content) = overlay_sized(commands, fonts, title, width, height, true);

    // The message takes the space and the row sits under it, so a longer body
    // pushes the buttons down rather than overlapping them.
    commands.entity(content).insert(Node {
        width: Val::Percent(100.0),
        flex_grow: 1.0,
        min_height: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        justify_content: JustifyContent::SpaceBetween,
        padding: UiRect::all(Val::Px(16.0)),
        ..default()
    });

    let message = commands
        .spawn((
            Text::new(body.into()),
            ui_font(&fonts.ui, 13.0),
            TextColor(rgb(text_muted())),
        ))
        .id();

    let row = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::FlexEnd,
            column_gap: Val::Px(8.0),
            ..default()
        })
        .id();

    let buttons: Vec<Entity> = labels
        .iter()
        .map(|label| super::button::button(commands, &fonts.ui, label))
        .collect();
    if let Some(last) = buttons.last() {
        commands
            .entity(*last)
            .insert(crate::style::Styled::new(crate::style::Role::ButtonAccent));
    }

    commands.entity(row).add_children(&buttons);
    commands.entity(content).add_children(&[message, row]);
    (root, buttons)
}

#[cfg(test)]
mod dismiss_tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    /// A bare overlay: the marker plus a z-index, which is all `overlay_dismiss`
    /// reads.
    fn overlay(world: &mut World, z: i32) -> Entity {
        world.spawn((Overlay, GlobalZIndex(z))).id()
    }

    /// Escape with no cursor over any card, which is also the click-outside path.
    fn press_escape(world: &mut World) {
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::Escape);
        world.insert_resource(keys);
        world.insert_resource(ButtonInput::<MouseButton>::default());
        world.run_system_once(overlay_dismiss).unwrap();
    }

    #[test]
    fn a_lone_overlay_closes() {
        let mut world = World::new();
        let only = overlay(&mut world, 8000);
        press_escape(&mut world);
        assert!(world.get_entity(only).is_err(), "the only overlay should close");
    }

    /// The bug: the marketplace stacks the store (9400) under the install
    /// dialog (9700), and dismissing the dialog took the store with it.
    #[test]
    fn only_the_topmost_of_a_stack_closes() {
        let mut world = World::new();
        let store = overlay(&mut world, 9400);
        let install = overlay(&mut world, 9700);

        press_escape(&mut world);

        assert!(world.get_entity(install).is_err(), "the dialog should close");
        assert!(
            world.get_entity(store).is_ok(),
            "the overlay it was opened from must survive"
        );
    }

    /// Closing the top one twice walks back down the stack, rather than the
    /// second dismissal doing nothing.
    #[test]
    fn dismissing_again_closes_the_next_one_down() {
        let mut world = World::new();
        let store = overlay(&mut world, 9400);
        overlay(&mut world, 9700);

        press_escape(&mut world);
        press_escape(&mut world);

        assert!(world.get_entity(store).is_err(), "the second dismissal closes the store");
    }

    /// Same index means siblings, not a stack — they close together.
    #[test]
    fn overlays_sharing_the_top_index_close_together() {
        let mut world = World::new();
        let a = overlay(&mut world, 9000);
        let b = overlay(&mut world, 9000);
        press_escape(&mut world);
        assert!(world.get_entity(a).is_err() && world.get_entity(b).is_err());
    }

    /// An overlay that never set an index still has `overlay_val`'s default, so
    /// a missing component must not read as "on top of everything".
    #[test]
    fn an_overlay_without_a_z_index_is_treated_as_the_bottom() {
        let mut world = World::new();
        let bare = world.spawn(Overlay).id();
        let top = overlay(&mut world, 9700);
        press_escape(&mut world);
        assert!(world.get_entity(top).is_err(), "the indexed overlay is on top");
        assert!(world.get_entity(bare).is_ok(), "the un-indexed one is below it");
    }

    #[test]
    fn nothing_happens_without_a_dismissal() {
        let mut world = World::new();
        let only = overlay(&mut world, 8000);
        world.insert_resource(ButtonInput::<KeyCode>::default());
        world.insert_resource(ButtonInput::<MouseButton>::default());
        world.run_system_once(overlay_dismiss).unwrap();
        assert!(world.get_entity(only).is_ok());
    }

    /// An overlay and its card, with the mouse in the window and over whichever
    /// of the two are said to be hit.
    fn overlay_under_mouse(world: &mut World, on_backdrop: bool, on_card: bool) -> Entity {
        let at = |cursor_over| UiCursor { cursor_over, normalized: Some(Vec2::ZERO) };
        world.spawn((OverlayCard, at(on_card)));
        world.spawn((Overlay, GlobalZIndex(9400), at(on_backdrop))).id()
    }

    fn click(world: &mut World) {
        let mut mouse = ButtonInput::<MouseButton>::default();
        mouse.press(MouseButton::Left);
        world.insert_resource(mouse);
        world.insert_resource(ButtonInput::<KeyCode>::default());
        world.run_system_once(overlay_dismiss).unwrap();
    }

    #[test]
    fn a_click_on_the_backdrop_closes_and_one_on_the_card_does_not() {
        let mut world = World::new();
        // Over the card is over the backdrop too: the card is inside it.
        let store = overlay_under_mouse(&mut world, true, true);
        click(&mut world);
        assert!(world.get_entity(store).is_ok(), "a click on the card keeps it open");

        let mut world = World::new();
        let store = overlay_under_mouse(&mut world, true, false);
        click(&mut world);
        assert!(world.get_entity(store).is_err(), "a click beside the card closes it");
    }

    /// The bug: the marketplace's item popup is not an `Overlay`, and pressing
    /// its X closed the store it was opened from.
    #[test]
    fn a_click_or_escape_in_something_stacked_above_leaves_the_overlay_open() {
        let mut world = World::new();
        let store = overlay_under_mouse(&mut world, false, false);
        click(&mut world);
        assert!(world.get_entity(store).is_ok(), "the click belongs to the popup");
        press_escape(&mut world);
        assert!(world.get_entity(store).is_ok(), "so does Escape");
    }

    /// A modal or floating surface is editor chrome: it carries
    /// `HideInHierarchy`, so a scene save open behind it skips it and every
    /// widget inside it.
    #[test]
    fn modal_and_floating_surfaces_are_hidden_from_saves() {
        let mut world = World::new();
        let modal = world.spawn(ModalSurface).id();
        let popup = world.spawn(crate::widgets::popup::OverlaySurface).id();
        assert!(world.get::<renzora_scene_api::HideInHierarchy>(modal).is_some());
        assert!(world.get::<renzora_scene_api::HideInHierarchy>(popup).is_some());
    }
}

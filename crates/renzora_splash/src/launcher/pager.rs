//! A list shown one screen at a time, with buttons to page through it.
//!
//! The launcher does not scroll: every section is one window tall and the
//! top bar's links glide between them, so a list longer than its section has
//! nowhere to go. [`paged`] holds such a list in a box that fills the space
//! left, and the ‹ › buttons under it move by a screen of whole items: the
//! next page starts at the first item the current one cut off, so a card is
//! never shown in halves across two pages.
//!
//! Public through `renzora_splash::style`, for pages registered from other
//! crates.

use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use bevy::window::SystemCursorIcon;

use renzora_ember::cursor_icon::HoverCursor;
use renzora_ember::font::{icon_text, EmberFonts};
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::bind_bg;
use renzora_ember::UiInteraction;

use super::style::*;

/// How quickly a page turn glides, per second.
const EASE: f32 = 14.0;

/// The clipping box a paged list sits in. `target` is the offset it is
/// gliding to, in logical pixels from the top of the list.
#[derive(Component, Default)]
pub(crate) struct Pager {
    target: f32,
    /// Whether there is anything before and after the current page, for the
    /// buttons. Kept here so they are only touched when it changes.
    room: (bool, bool),
}

/// A page-turn button: `forward` or back, for the [`Pager`] `0`.
#[derive(Component)]
pub(crate) struct PagerBtn {
    pager: Entity,
    forward: bool,
}

/// The row the buttons sit in, hidden while the list fits.
#[derive(Component)]
pub(crate) struct PagerControls(Entity);

/// Hold `list` in a box that fills the rest of its column, paged with buttons
/// beneath it. `list` keeps its own `Node`; its children are the items paged
/// by. The column it goes in must have a definite height, as every launcher
/// section does.
pub fn paged(commands: &mut Commands, fonts: &EmberFonts, list: Entity) -> Entity {
    let frame = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                // Off the bottom strip.
                padding: UiRect::bottom(Val::Px(24.0)),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-paged"),
        ))
        .id();
    // `Overflow::scroll_y` only so `ScrollPosition` applies: nothing here
    // reads the wheel, and the box has no scrollbar.
    let view = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::scroll_y(),
                ..default()
            },
            ScrollPosition::default(),
            Pager::default(),
            PASS_THROUGH,
        ))
        .id();
    commands.entity(view).add_child(list);

    let controls = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::FlexEnd,
                column_gap: Val::Px(8.0),
                margin: UiRect::top(Val::Px(14.0)),
                display: Display::None,
                ..default()
            },
            PagerControls(view),
            PASS_THROUGH,
        ))
        .id();
    let back = page_button(commands, fonts, view, false);
    let forward = page_button(commands, fonts, view, true);
    commands.entity(controls).add_children(&[back, forward]);
    commands.entity(frame).add_children(&[view, controls]);
    frame
}

fn page_button(commands: &mut Commands, fonts: &EmberFonts, pager: Entity, forward: bool) -> Entity {
    let btn = commands
        .spawn((
            Node {
                width: Val::Px(40.0),
                height: Val::Px(40.0),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(20.0)),
                ..default()
            },
            BackgroundColor(btn_dark()),
            BorderColor::all(line()),
            UiInteraction::default(),
            BLOCK,
            HoverCursor(SystemCursorIcon::Pointer),
            PagerBtn { pager, forward },
            Name::new(if forward { "splash-page-next" } else { "splash-page-back" }),
        ))
        .id();
    bind_bg(commands, btn, move |w| if is_hovered(w, btn) { btn_dark_hover() } else { btn_dark() });
    let glyph = icon_text(commands, &fonts.phosphor, if forward { "caret-right" } else { "caret-left" }, ICON_TEXT, 16.0);
    commands.entity(glyph).insert(PASS_THROUGH);
    commands.entity(btn).add_child(glyph);
    btn
}

/// Hold `list` in a box that fills the rest of its column and scrolls, with a
/// scrollbar in the launcher's colours. For a list that is long and read
/// through (plugins, versions, release notes) rather than turned through a
/// screen at a time.
///
/// A margin on the right keeps the items clear of the bar, which ember draws
/// over the content's edge.
pub fn scrolled(commands: &mut Commands, list: Entity) -> Entity {
    let holder = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect { right: Val::Px(18.0), bottom: Val::Px(12.0), ..default() },
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    commands.entity(holder).add_child(list);
    // `scroll_view`'s own `Node` is load-bearing (its track depends on it), so
    // the gap under the scrollbar is a frame around it, not a margin on it.
    // Padding inside the list only spaced the last row: the track still ran
    // down into the bottom strip.
    let view = renzora_ember::widgets::scroll_view(commands, holder);
    let frame = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_height: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::bottom(Val::Px(SCROLL_FOOT)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    commands.entity(frame).add_child(view);
    frame
}

/// The clear space between a scrolled list's scrollbar and whatever is below
/// its section.
const SCROLL_FOOT: f32 = 22.0;

pub(crate) fn systems(app: &mut App) {
    app.add_systems(
        Update,
        (page_click, page_glide).chain().run_if(any_with_component::<Pager>),
    );
    // After ember, which sets the thumb's colour from the editor theme every
    // frame in `Update`: the theme's grey does not belong on the launcher.
    app.add_systems(PostUpdate, tint_scrollbars.run_if(any_with_component::<super::SplashRoot>));
}

/// Paint every scrollbar on screen in the launcher's colours while it is up.
/// Nothing else is on screen then (the editor is not built yet), except
/// ember's language overlay, which is right to match.
fn tint_scrollbars(
    mut thumbs: Query<(&UiInteraction, &mut BackgroundColor), With<renzora_ember::widgets::ScrollThumb>>,
    mut tracks: Query<
        &mut BackgroundColor,
        (With<renzora_ember::widgets::ScrollTrack>, Without<renzora_ember::widgets::ScrollThumb>),
    >,
) {
    for (interaction, mut bg) in &mut thumbs {
        let lit = matches!(interaction, UiInteraction::Hovered | UiInteraction::Pressed);
        let want = if lit { text() } else { ca(204, 194, 255, 150) };
        if bg.0 != want {
            bg.0 = want;
        }
    }
    for mut bg in &mut tracks {
        let want = ca(154, 124, 255, 36);
        if bg.0 != want {
            bg.0 = want;
        }
    }
}

/// A pager's list measured: where each item starts and ends, how tall the list
/// and the box are. Logical pixels, from the top of the list.
struct Measured {
    items: Vec<(f32, f32)>,
    content: f32,
    view: f32,
}

impl Measured {
    fn max(&self) -> f32 {
        (self.content - self.view).max(0.0)
    }

    /// Where the page after the one at `at` starts: the first item the box cut
    /// off at its foot. If that item is the one already at the top (it is
    /// taller than the box), a whole box further instead, or the button
    /// would never move.
    fn next(&self, at: f32) -> f32 {
        let foot = at + self.view;
        let start = self.items.iter().find(|(_, bottom)| *bottom > foot + 0.5).map_or(at, |(top, _)| *top);
        let start = if start <= at + 0.5 && foot < self.content { foot } else { start };
        start.min(self.max()).max(at)
    }

    /// Where the page before the one at `at` starts: the earliest item that
    /// still fits above it in one box.
    fn back(&self, at: f32) -> f32 {
        self.items
            .iter()
            .map(|(top, _)| *top)
            .find(|top| *top >= at - self.view - 0.5)
            .unwrap_or(0.0)
            .min(at)
            .max(0.0)
    }
}

fn measure(
    view: Entity,
    nodes: &Query<(&ComputedNode, &UiGlobalTransform)>,
    children: &Query<&Children>,
) -> Option<Measured> {
    let (view_node, _) = nodes.get(view).ok()?;
    let list = children.get(view).ok()?.iter().next()?;
    let (list_node, list_xf) = nodes.get(list).ok()?;
    let inv = view_node.inverse_scale_factor();
    let list_top = list_xf.translation.y - list_node.size().y * 0.5;
    let items = children
        .get(list)
        .map(|kids| {
            kids.iter()
                .filter_map(|k| nodes.get(k).ok())
                .filter(|(n, _)| n.size().y > 0.0)
                .map(|(n, xf)| {
                    let top = (xf.translation.y - n.size().y * 0.5 - list_top) * inv;
                    (top, top + n.size().y * inv)
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Measured { items, content: list_node.size().y * inv, view: view_node.size().y * inv })
}

fn page_click(
    buttons: Query<(&UiInteraction, &PagerBtn), Changed<UiInteraction>>,
    mut pagers: Query<&mut Pager>,
    nodes: Query<(&ComputedNode, &UiGlobalTransform)>,
    children: Query<&Children>,
) {
    for (interaction, btn) in &buttons {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        let (Ok(mut pager), Some(m)) = (pagers.get_mut(btn.pager), measure(btn.pager, &nodes, &children)) else {
            continue;
        };
        pager.target = if btn.forward { m.next(pager.target) } else { m.back(pager.target) };
    }
}

/// Glide each pager to its page, keep it in range as the list changes, and
/// show the buttons only while there is more than one page, each dimmed when
/// there is nothing its way.
fn page_glide(
    time: Res<Time>,
    mut pagers: Query<(Entity, &mut Pager, &mut ScrollPosition)>,
    nodes: Query<(&ComputedNode, &UiGlobalTransform)>,
    children: Query<&Children>,
    mut controls: Query<(&PagerControls, &mut Node)>,
    mut buttons: Query<(&PagerBtn, &Children)>,
    mut glyphs: Query<&mut TextColor>,
) {
    let lerp = 1.0 - (-time.delta_secs() * EASE).exp();
    for (e, mut pager, mut position) in &mut pagers {
        let Some(m) = measure(e, &nodes, &children) else { continue };
        // A filter or a search can shorten the list under the current page.
        let target = pager.target.clamp(0.0, m.max());
        if target != pager.target {
            pager.target = target;
        }
        let next = if (target - position.y).abs() < 0.5 { target } else { position.y + (target - position.y) * lerp };
        if (position.y - next).abs() > 0.01 {
            position.y = next;
        }
        let room = (target > 0.5, target < m.max() - 0.5);
        if room == pager.room {
            continue;
        }
        pager.room = room;
        for (owner, mut node) in &mut controls {
            if owner.0 == e {
                let want = if room.0 || room.1 { Display::Flex } else { Display::None };
                if node.display != want {
                    node.display = want;
                }
            }
        }
        for (btn, kids) in &mut buttons {
            if btn.pager != e {
                continue;
            }
            let lit = if btn.forward { room.1 } else { room.0 };
            for k in kids.iter() {
                if let Ok(mut c) = glyphs.get_mut(k) {
                    c.0 = if lit { rgb(ICON_TEXT) } else { rgb(ICON_TEXT).with_alpha(0.3) };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Five 100px items with 20px gaps, in a 250px box.
    fn list() -> Measured {
        Measured {
            items: (0..5).map(|i| (i as f32 * 120.0, i as f32 * 120.0 + 100.0)).collect(),
            content: 580.0,
            view: 250.0,
        }
    }

    #[test]
    fn next_starts_at_the_first_item_cut_off() {
        // The box shows items 0 and 1 whole (to 220) and cuts item 2 (240..340).
        assert_eq!(list().next(0.0), 240.0);
    }

    #[test]
    fn the_last_page_stops_at_the_end_of_the_list() {
        let m = list();
        assert_eq!(m.next(240.0), m.max());
        assert_eq!(m.next(m.max()), m.max());
    }

    #[test]
    fn an_item_taller_than_the_box_is_paged_through_a_box_at_a_time() {
        let m = Measured { items: vec![(0.0, 600.0), (620.0, 700.0)], content: 700.0, view: 250.0 };
        assert_eq!(m.next(0.0), 250.0);
        assert_eq!(m.next(250.0), 450.0);
    }

    #[test]
    fn back_returns_to_the_earliest_item_that_fits_above() {
        // From 240, a box of 250 above reaches up to -10: back to the start.
        assert_eq!(list().back(240.0), 0.0);
        // From 330 it reaches 80, so item 1 (at 120) is the first that fits.
        assert_eq!(list().back(330.0), 120.0);
    }
}

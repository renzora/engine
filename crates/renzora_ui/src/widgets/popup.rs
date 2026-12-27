//! Generic popup behavior: a trigger that toggles a panel, with click-outside
//! dismiss — so every dropdown/menu/color-popup gets consistent open/close for
//! free instead of re-implementing it per panel.
//!
//! Attach [`Popup`] to a trigger entity (the clickable element). Ember drives the
//! `panel`'s `Node.display`: clicking the trigger toggles it, and clicking
//! anywhere outside both the trigger and the panel closes it. The panel must
//! carry a `UiCursor` so outside-click can tell when the cursor is
//! over it.

use bevy::prelude::*;
use bevy::ui::{ComputedNode, UiGlobalTransform};
use crate::UiCursor;
use bevy::window::{PrimaryWindow, SystemCursorIcon};

use crate::font::{icon_text, ui_font, EmberFonts};
use crate::interaction::BLOCK;
use crate::reactive::tracked::{bind_bg, bind_text_color};
use crate::theme::*;
use crate::UiInteraction;


/// A menu item's one-shot action, run with `&mut World` when the item is
/// clicked. The menu closes immediately after.
#[derive(Component)]
pub struct MenuAction(pub Box<dyn Fn(&mut World) + Send + Sync>);

/// Hard cap on a [`screen_menu`]'s height; taller menus (e.g. the node-graph
/// "add node" list) clip + scroll with the wheel instead of overflowing the
/// window.
const SCREEN_MENU_MAX_H: f32 = 420.0;

// Row metrics shared by every screen-menu row ([`menu_item`], [`menu_header`],
// [`menu_submenu`](super::submenu::menu_submenu)). The glyph is a little
// larger than the label, so a row is picked by its icon.
//
// The label is 14, which lands on the 13px rung of `font::FONT_SIZE_LADDER`
// like the tree rows' labels; the 12 it was before snapped to 11px, which read
// as cramped once the trees beside the menus grew. The padding grew with it so
// a row has room around its text rather than sitting on the next one.
pub(crate) const MENU_ICON: f32 = 16.0;
pub(crate) const MENU_TEXT: f32 = 14.0;
pub(crate) const MENU_PAD_X: f32 = 8.0;
pub(crate) const MENU_PAD_Y: f32 = 4.0;
pub(crate) const MENU_GAP: f32 = 7.0;

/// Spawn a floating menu at window position `(x, y)`. It's a [`ScreenMenu`] (kept
/// on-screen + pointer-blocking), dismissed by clicking outside it. Fill the
/// returned entity with [`menu_item`] / [`menu_item_styled`] / [`menu_sep`]
/// children, then it runs itself.
///
/// Items live inside a [`scroll_area`](super::scroll_area::scroll_area) capped at
/// [`SCREEN_MENU_MAX_H`], so a long menu scrolls (with a draggable, auto-hiding
/// scrollbar) instead of spilling off-screen. The returned entity is that scroll
/// content — add items to it exactly as before.
pub fn screen_menu(commands: &mut Commands, x: f32, y: f32) -> Entity {
    screen_menu_anchored(commands, x, Val::Px(y), Val::Auto).0
}

/// [`screen_menu`] that also hands back the floating **card** — the node that
/// carries the menu's background, border and corner radius — for a caller that
/// needs to restyle it.
///
/// The card is a private detail for every other caller: items go in the scroll
/// content, and a menu should not have to know there is a scroller between the
/// two. The hamburger's dropdown is the exception, exactly as it is for
/// [`menu_submenu_parts`](super::submenu::menu_submenu_parts) — it is a small
/// panel rather than a context menu, and it paints itself on the top bar's own
/// surface so the two read as one piece of chrome.
pub fn screen_menu_parts(commands: &mut Commands, x: f32, y: f32) -> (Entity, Entity) {
    screen_menu_anchored(commands, x, Val::Px(y), Val::Auto)
}

/// Like [`screen_menu`], but flips the menu to open *upward* from `(x, y)` when
/// the click lands in the lower half of a `win_h`-tall window — so a context menu
/// near the bottom edge grows up from the cursor (the click sits at the menu's
/// bottom) instead of being clamped on top of it. `x` / `y` / `win_h` are window
/// logical pixels.
pub fn screen_menu_flip(commands: &mut Commands, x: f32, y: f32, win_h: f32) -> Entity {
    if y > win_h * 0.5 {
        // Pin the menu's bottom edge at the click; its items stack upward.
        screen_menu_anchored(commands, x, Val::Auto, Val::Px((win_h - y).max(0.0))).0
    } else {
        screen_menu_anchored(commands, x, Val::Px(y), Val::Auto).0
    }
}

/// Anchor a menu to a **button** rather than to the cursor: open downward from
/// `below_y` (the button's bottom edge), flipping up to `above_y` (its top edge)
/// only when `est_h` genuinely won't fit below.
///
/// [`screen_menu_flip`]'s "lower half of the window → open upward" rule is the
/// right one for a *context* menu, where the anchor is the click point and a
/// menu clamped back on-screen would land on top of the cursor. It is the wrong
/// one for a button: the Assets panel is docked at the bottom, so its toolbar
/// sits in the lower half at all times and a two-row dropdown flipped upward
/// over the panel's own tabs with half the window free underneath it.
///
/// The flip decision is [`dropdown::flips_up`](super::dropdown::flips_up), the
/// same predicate `popup_position` and [`dropdown`](super::dropdown) use, so
/// every menu in the editor agrees on when to flip — including its "cramped both
/// ways → stay down rather than flip into *less* room" tiebreak. The window is
/// the bound rather than a `CalculatedClip`, because a [`ScreenMenu`] is a root
/// overlay and no ancestor clips it.
///
/// `est_h` comes from [`screen_menu_est_height`] — a menu has to be placed
/// before layout can measure it, so its height is estimated from its row count,
/// the way `dropdown_toggle` estimates from its option count.
pub fn screen_menu_under(commands: &mut Commands, rect: Rect, win_h: f32, est_h: f32) -> Entity {
    if super::dropdown::flips_up(rect.min.y, rect.max.y, est_h, 0.0, win_h) {
        screen_menu_anchored(
            commands,
            rect.min.x,
            Val::Auto,
            Val::Px((win_h - rect.min.y + 2.0).max(0.0)),
        )
        .0
    } else {
        screen_menu_anchored(commands, rect.min.x, Val::Px(rect.max.y + 2.0), Val::Auto).0
    }
}

/// A trigger button's on-screen rect, recovered from the cursor position and the
/// cursor's normalized position *inside* the button.
///
/// `UiGlobalTransform` would be the obvious source, but a press handler already
/// has the cursor and a `UiCursor` (needed anyway for outside-click
/// dismissal), and this needs no extra query. The asset browser's Add button,
/// [`icon_menu_button`](super::icon_menu::icon_menu_button) and the Import button
/// each had their own copy of this arithmetic before it moved here.
pub fn trigger_rect(cursor: Vec2, rcp: &UiCursor, cn: &ComputedNode) -> Rect {
    let size = cn.size() * cn.inverse_scale_factor();
    let top_left = cursor - (rcp.normalized.unwrap_or(Vec2::ZERO) + Vec2::splat(0.5)) * size;
    Rect::from_corners(top_left, top_left + size)
}

/// Estimated height of a [`screen_menu`] holding `rows` [`menu_item`] rows and
/// `separators` [`menu_sep`] rules, in logical pixels.
///
/// For [`screen_menu_under`], which must decide "does this fit below the
/// button?" *before* the menu exists — waiting for `ComputedNode` means one
/// frame drawn in the wrong place. Derived from the shared row metrics so it
/// tracks them; the 1.25 is the icon glyph's line height, which sets the row
/// height (the label is smaller). Prefer erring low: an under-estimate opens
/// downward and lets [`screen_menu_clamp`] nudge it back on-screen, while an
/// over-estimate flips a menu that would have fit.
///
/// Capped at [`SCREEN_MENU_MAX_H`] because that is where the menu stops growing
/// and starts scrolling — a 40-row menu is 420px tall, not 900.
pub fn screen_menu_est_height(rows: usize, separators: usize) -> f32 {
    const ROW_H: f32 = MENU_ICON * 1.25 + MENU_PAD_Y * 2.0;
    const SEP_H: f32 = 1.0 + 2.0 * 2.0; // rule + vertical margin
    const CARD_CHROME: f32 = (4.0 + 1.0) * 2.0; // card padding + border, both edges
    (rows as f32 * ROW_H + separators as f32 * SEP_H + CARD_CHROME).min(SCREEN_MENU_MAX_H)
}

/// Shared body of [`screen_menu`] / [`screen_menu_flip`]: spawns the floating menu
/// at `left = x` with the given vertical anchor (`top` for downward menus,
/// `bottom` for upward ones — the other should be [`Val::Auto`]).
///
/// Returns `(scroll content, card)`. Almost every caller wants only the first;
/// [`screen_menu_parts`] is the one that needs the card too.
fn screen_menu_anchored(
    commands: &mut Commands,
    x: f32,
    top: Val,
    bottom: Val,
) -> (Entity, Entity) {
    // Scroll content column — callers add their menu items here.
    let content = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                ..default()
            },
            Name::new("screen-menu-items"),
        ))
        .id();
    // Height-capped, scrollable viewport with an auto-hiding scrollbar thumb.
    let scroller = super::scroll_area::scroll_area(commands, content, SCREEN_MENU_MAX_H);
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(x),
                top,
                bottom,
                flex_direction: FlexDirection::Column,
                min_width: Val::Px(184.0),
                padding: UiRect::all(Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(rgb(popup_bg())),
            BorderColor::all(rgb(border())),
            // ── Above every modal, below the overlays that must cover a menu ──
            //
            // This was 9000, which put it UNDER the whole modal band (9200–9600:
            // import, export, terrain settings, auth, the command palette…). A
            // menu opened from inside any of them rendered behind it — invisible,
            // while still eating the click that dismissed it. Nothing hit it for
            // a long time only because no modal had opened a menu.
            //
            // 9700 clears the top of that band and stays under the three things
            // that genuinely outrank a menu: the crash overlay (9800), the hub
            // lightbox (9900) and tooltips (10_000). A menu is transient and
            // dismisses on an outside click, so "always visible above the surface
            // that spawned it" is the rule — it is the one surface the user is
            // actively pointing at.
            GlobalZIndex(9700),
            ScreenMenu,
            OverlaySurface,
            // Block pass-through directly at spawn — inserting it later (via an
            // `Added` system) races with menus that are despawned the same frame
            // (e.g. hover-switching a menu bar), crashing on the dead entity.
            BLOCK,
            UiCursor::default(),
            Name::new("screen-menu"),
        ))
        .id();
    commands.entity(root).add_child(scroller);
    (content, root)
}

/// Marks a floating UI surface (popup panel, dropdown list, context menu) that
/// should swallow pointer wheel/clicks so they never bleed through to the panels
/// or viewport behind it. Attached automatically to popups/dropdowns/menus.
///
/// Requires `HideInHierarchy` for the same reason [`ModalSurface`] does: a
/// floating surface is never scene content, so nothing under it may be saved
/// into the scene, whatever names its widgets carry.
///
/// [`ModalSurface`]: crate::widgets::overlay::ModalSurface
#[derive(Component)]
#[require(renzora_scene_api::HideInHierarchy)]
pub struct OverlaySurface;

/// True while pointer interaction is **captured by a floating overlay or a
/// modal** — i.e. the cursor is over any *visible* [`OverlaySurface`] (dropdown
/// / menu / popup), OR a [`ModalSurface`](super::overlay::ModalSurface) is open
/// (modals block everything behind them regardless of cursor position).
///
/// For a handler that keys off a **node's** `cursor_over`, this is the wrong
/// question and you don't need it: `correct_pointer_state` already clears
/// `cursor_over` on anything the topmost overlay covers, so the handler stands
/// down on its own — and, crucially, a widget *inside* an overlay surface keeps
/// its pointer state. Checking this resource instead breaks that case: the global
/// bottom panel is itself an overlay surface, so a node graph docked into it saw
/// "the cursor is over an overlay" for its own container and refused to zoom.
///
/// What's left for this resource is the handler with no node to ask — a viewport
/// raycast, a world-space drag — which has to know an overlay owns the pointer
/// without having a UI rect of its own to test.
#[derive(Resource, Default)]
pub struct PointerOverOverlay(pub bool);

/// Recompute [`PointerOverOverlay`] each frame from the visible overlay surfaces
/// and any open modal.
pub(crate) fn update_pointer_over_overlay(
    mut res: ResMut<PointerOverOverlay>,
    surfaces: Query<(&UiCursor, &Node), With<OverlaySurface>>,
    modals: Query<(), With<super::overlay::ModalSurface>>,
) {
    let over = !modals.is_empty()
        || surfaces
            .iter()
            .any(|(rcp, node)| node.display != Display::None && rcp.cursor_over);
    if res.0 != over {
        res.0 = over;
    }
}

/// Tag every [`Popup`]'s panel as an [`OverlaySurface`] (and give it a
/// `UiCursor` if it lacks one) so it blocks pass-through.
/// `try_insert`: a popup spawned inside a UI subtree that is torn down the
/// same frame (keyed-list/inspector rebuilds) has a dead panel by the time
/// this command applies — same race the `screen_menu` spawn-time tagging
/// avoids.
pub(crate) fn tag_popup_panels(q: Query<&Popup, Added<Popup>>, mut commands: Commands) {
    for p in &q {
        // `HideInHierarchy` marks this as editor chrome so the scene saver never
        // serializes it (a popup open when auto-save fires would otherwise be
        // baked into the scene as leaked UI).
        commands.entity(p.panel).try_insert((
            OverlaySurface,
            UiCursor::default(),
            renzora_scene_api::HideInHierarchy,
        ));
    }
}

/// An icon + label menu row that runs `on_click` (and closes the menu) when
/// pressed. Standard colors.
pub fn menu_item<F>(
    commands: &mut Commands,
    fonts: &EmberFonts,
    icon: &str,
    label: &str,
    on_click: F,
) -> Entity
where
    F: Fn(&mut World) + Send + Sync + 'static,
{
    menu_item_styled(commands, fonts, icon, label, text_muted(), text_primary(), on_click)
}

/// [`menu_item`] with explicit icon/text colors (e.g. a red Delete).
pub fn menu_item_styled<F>(
    commands: &mut Commands,
    fonts: &EmberFonts,
    icon: &str,
    label: &str,
    icon_color: (u8, u8, u8),
    text_color: (u8, u8, u8),
    on_click: F,
) -> Entity
where
    F: Fn(&mut World) + Send + Sync + 'static,
{
    let row = menu_row_visual(commands, fonts, icon, label, icon_color, text_color);
    commands.entity(row).insert(MenuAction(Box::new(on_click)));
    row
}

/// The *look* of a menu row — box, hover fill, icon and label — with no click
/// behaviour attached.
///
/// Split out of [`menu_item_styled`] for the one caller that can't use
/// [`MenuAction`]: a [`MenuAction`] fires on **press**, and a row that can also
/// be dragged out of its menu has to wait for the button to come back up before
/// it knows the press wasn't the start of a drag. Such a row supplies its own
/// input handling but must still be indistinguishable from every other menu row,
/// which is what this gives it.
pub(crate) fn menu_row_visual(
    commands: &mut Commands,
    fonts: &EmberFonts,
    icon: &str,
    label: &str,
    icon_color: (u8, u8, u8),
    text_color: (u8, u8, u8),
) -> Entity {
    let row = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(MENU_GAP),
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(MENU_PAD_X), Val::Px(MENU_PAD_Y)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            crate::cursor_icon::HoverCursor(SystemCursorIcon::Pointer),
            Name::new("menu-item"),
        ))
        .id();
    bind_bg(commands, row, move |w| if row_lit(w, row) { menu_hover_bg() } else { Color::NONE });
    let ic = icon_text(commands, &fonts.phosphor, icon, icon_color, MENU_ICON);
    let t = commands
        .spawn((
            Text::new(label),
            ui_font(&fonts.ui, MENU_TEXT),
            TextColor(rgb(text_color)),
        ))
        .id();
    menu_row_hover_text(commands, row, ic, icon_color);
    menu_row_hover_text(commands, row, t, text_color);
    commands.entity(row).add_children(&[ic, t]);
    row
}

/// Bind one of `row`'s text entities to brighten while the row is hovered:
/// muted grey lifts to the primary text colour, and anything with a colour of
/// its own (a coloured icon, a destructive red) keeps it, since the soft
/// [`menu_hover_bg`] wash leaves it readable. Shared by every menu row,
/// including [`menu_submenu`](super::submenu::menu_submenu)'s.
pub(crate) fn menu_row_hover_text(
    commands: &mut Commands,
    row: Entity,
    text: Entity,
    rest: (u8, u8, u8),
) {
    bind_text_color(commands, text, move |w| {
        if rest == text_muted() && row_lit(w, row) {
            rgb(text_primary())
        } else {
            rgb(rest)
        }
    });
}

/// Whether a menu row is drawn highlighted: hovered, pressed, or holding the
/// keyboard focus (see [`menu_nav`](super::menu_nav)). One test for every row
/// kind, so a row reached with the arrow keys looks exactly like one under the
/// pointer.
pub(crate) fn row_lit(w: &crate::reactive::Rx, row: Entity) -> bool {
    matches!(w.get::<UiInteraction>(row), Some(UiInteraction::Hovered | UiInteraction::Pressed))
        || w.get_resource::<super::menu_nav::MenuKeyFocus>().is_some_and(|f| f.0 == Some(row))
}

/// A rich menu row for picking a *kind* of thing: the type's icon in a rounded
/// tile washed with its `accent`, the title, and a muted subtitle on the same
/// line. Runs `on_click` (and closes the menu) when pressed.
///
/// It used to put a coloured bar between the icon box and a two-line label
/// with a tiny uppercase subtitle. The bar repeated what the icon's colour
/// already said, and at 8px the subtitle was too small to read; one line with
/// the colour carried by the tile is calmer and fits more rows on screen.
#[allow(clippy::too_many_arguments)]
pub fn menu_card<F>(
    commands: &mut Commands,
    fonts: &EmberFonts,
    icon: &str,
    title: &str,
    subtitle: &str,
    accent: (u8, u8, u8),
    on_click: F,
) -> Entity
where
    F: Fn(&mut World) + Send + Sync + 'static,
{
    let row = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(10.0),
                width: Val::Percent(100.0),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(4.0)),
                border_radius: BorderRadius::all(Val::Px(5.0)),
                ..default()
            },
            BackgroundColor(Color::NONE),
            UiInteraction::default(),
            MenuAction(Box::new(on_click)),
            crate::cursor_icon::HoverCursor(SystemCursorIcon::Pointer),
            Name::new("menu-card"),
        ))
        .id();
    bind_bg(commands, row, move |w| if row_lit(w, row) { rgb(hover_bg()) } else { Color::NONE });

    // The icon tile: the type's colour as a faint wash behind the glyph in
    // full colour, so the row reads as its type at a glance.
    let glyph = icon_text(commands, &fonts.phosphor, icon, accent, 16.0);
    let icon_box = commands
        .spawn((
            Node {
                width: Val::Px(26.0),
                height: Val::Px(26.0),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(rgb(accent).with_alpha(0.14)),
        ))
        .id();
    commands.entity(icon_box).add_children(&[glyph]);

    let title_t = commands
        .spawn((
            Text::new(title),
            ui_font(&fonts.ui, 14.0),
            TextColor(rgb(text_primary())),
            bevy::text::TextLayout::no_wrap(),
            // The subtitle's auto margin must never take its width from here.
            Node {
                flex_shrink: 0.0,
                ..default()
            },
        ))
        .id();
    // Pushed to the row's right edge, so the titles line up in one column and
    // the descriptions in another.
    let sub_t = commands
        .spawn((
            Text::new(subtitle),
            ui_font(&fonts.ui, 11.0),
            TextColor(rgb(text_muted())),
            bevy::text::TextLayout::no_wrap(),
            Node {
                margin: UiRect::left(Val::Auto),
                padding: UiRect::left(Val::Px(16.0)),
                ..default()
            },
        ))
        .id();

    commands.entity(row).add_children(&[icon_box, title_t, sub_t]);
    row
}

/// A non-interactive section header for a [`screen_menu`] — a small, muted,
/// uppercase label (Unreal's content-browser "CREATE BASIC ASSET" style) that
/// titles the group of items beneath it. Not clickable; carries no
/// [`MenuAction`].
pub fn menu_header(commands: &mut Commands, fonts: &EmberFonts, label: &str) -> Entity {
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                padding: UiRect::new(
                    Val::Px(MENU_PAD_X),
                    Val::Px(MENU_PAD_X),
                    Val::Px(5.0),
                    Val::Px(3.0),
                ),
                ..default()
            },
            Name::new("menu-header"),
        ))
        .id();
    let t = commands
        .spawn((
            Text::new(label.to_uppercase()),
            ui_font(&fonts.ui, 10.0),
            TextColor(rgb(text_muted())),
        ))
        .id();
    commands.entity(row).add_children(&[t]);
    row
}

/// A thin divider for a [`screen_menu`].
pub fn menu_sep(commands: &mut Commands) -> Entity {
    commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(1.0),
                margin: UiRect::vertical(Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(rgb(divider())),
        ))
        .id()
}

/// Click a [`MenuAction`] item → run its action (deferred, with `&mut World`) and
/// close every open [`ScreenMenu`].
pub(crate) fn menu_action_run(
    q: Query<(Entity, &UiInteraction), (Changed<UiInteraction>, With<MenuAction>)>,
    menus: Query<Entity, With<ScreenMenu>>,
    mut commands: Commands,
) {
    let mut any = false;
    for (e, interaction) in &q {
        if *interaction == UiInteraction::Pressed {
            any = true;
            commands.queue(move |world: &mut World| {
                let action = world
                    .get_entity_mut(e)
                    .ok()
                    .and_then(|mut em| em.take::<MenuAction>());
                if let Some(action) = action {
                    (action.0)(world);
                }
            });
        }
    }
    if any {
        for m in &menus {
            commands.entity(m).despawn();
        }
    }
}

/// Press outside an open [`ScreenMenu`] → close it.
pub(crate) fn screen_menu_dismiss(
    mouse: Res<ButtonInput<MouseButton>>,
    menus: Query<(Entity, &UiCursor, Ref<ScreenMenu>)>,
    submenus: Query<(&UiCursor, &Node), With<super::submenu::SubPanel>>,
    mut commands: Commands,
) {
    if !mouse.just_pressed(MouseButton::Left) && !mouse.just_pressed(MouseButton::Right) {
        return;
    }
    // A submenu panel hangs *outside* its menu root's rect, so a click inside one
    // reads as "outside the menu" here. Clicking a submenu item is handled by
    // `menu_action_run` (which closes the menu itself); anything else in there
    // must leave the menu standing.
    if super::submenu::cursor_over_submenu(&submenus) {
        return;
    }
    for (e, rcp, menu) in &menus {
        // A menu spawned this frame is the one this very press just opened (a
        // sync point can make it visible here before the press is over), and it
        // has no cursor-over state yet — dismissing it would close menus on the
        // click that asked for them.
        if menu.is_added() {
            continue;
        }
        if !rcp.cursor_over {
            commands.entity(e).despawn();
        }
    }
}

/// Marks a floating menu/overlay positioned in **window coordinates** (absolute
/// `left`/`top`, e.g. a context menu opened at the cursor). Ember gives it two
/// behaviors for free: it absorbs pointer events so hover/click never leaks to
/// nodes behind it, and it's clamped to stay fully on-screen (an overlay opened
/// near an edge is pulled back into view instead of being cut off). Add it to
/// the overlay's root node — that's all.
#[derive(Component)]
pub struct ScreenMenu;

/// Clamp each [`ScreenMenu`]'s absolute top-left so its measured box fits inside
/// the window.
pub(crate) fn screen_menu_clamp(
    windows: Query<&Window, With<PrimaryWindow>>,
    mut menus: Query<(&mut Node, &ComputedNode), With<ScreenMenu>>,
) {
    let Some(win) = windows.iter().next() else {
        return;
    };
    let (ww, wh) = (win.width(), win.height());
    for (mut node, cn) in &mut menus {
        let size = cn.size() * cn.inverse_scale_factor();
        if let Val::Px(x) = node.left {
            let nx = x.min((ww - size.x).max(0.0)).max(0.0);
            if (nx - x).abs() > 0.5 {
                node.left = Val::Px(nx);
            }
        }
        if let Val::Px(y) = node.top {
            let ny = y.min((wh - size.y).max(0.0)).max(0.0);
            if (ny - y).abs() > 0.5 {
                node.top = Val::Px(ny);
            }
        }
        // Upward-anchored menus (see `screen_menu_flip`) position by `bottom`;
        // keep their top edge (`wh - bottom - size.y`) on-screen.
        if let Val::Px(b) = node.bottom {
            let nb = b.min((wh - size.y).max(0.0)).max(0.0);
            if (nb - b).abs() > 0.5 {
                node.bottom = Val::Px(nb);
            }
        }
    }
}

/// Marks a trigger that opens/closes `panel`. Build the panel with
/// `display: Display::None` + a `UiCursor`.
#[derive(Component)]
pub struct Popup {
    pub panel: Entity,
    pub open: bool,
}

impl Popup {
    pub fn new(panel: Entity) -> Self {
        Self { panel, open: false }
    }
}

/// The floating panel a toolbar/icon [`Popup`] opens: the standard popup
/// surface (popup background, hairline border, 6px radius), starting hidden and
/// already tagged [`OverlaySurface`] + `UiCursor`.
///
/// Use this instead of spawning your own panel node. A hand-rolled panel is
/// invisible to `correct_pointer_state`, so clicks on its rows *also* reach
/// whatever is behind it — in the editor that meant a click in a viewport
/// dropdown selecting a scene object and the viewport's crosshair showing
/// through the panel.
pub fn popup_panel(commands: &mut Commands, kids: &[Entity]) -> Entity {
    popup_panel_aligned(commands, kids, PopupAlign::Right)
}

/// Which of the trigger's edges the panel lines up with. `Right` is the
/// toolbar default (the panel grows leftward, staying on screen for controls
/// near the right edge); use `Left` for a trigger at the *start* of a strip,
/// where a right-aligned panel would hang off the left of the window.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PopupAlign {
    Left,
    Right,
}

/// [`popup_panel`] with an explicit edge alignment.
pub fn popup_panel_aligned(commands: &mut Commands, kids: &[Entity], align: PopupAlign) -> Entity {
    let (left, right) = match align {
        PopupAlign::Left => (Val::Px(0.0), Val::Auto),
        PopupAlign::Right => (Val::Auto, Val::Px(0.0)),
    };
    let panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(100.0),
                left,
                right,
                margin: UiRect::top(Val::Px(4.0)),
                min_width: Val::Px(220.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(3.0),
                padding: UiRect::all(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                display: Display::None,
                ..default()
            },
            BackgroundColor(rgb(popup_bg())),
            BorderColor::all(rgb(border())),
            GlobalZIndex(600),
            OverlaySurface,
            UiCursor::default(),
            Name::new("popup-panel"),
        ))
        .id();
    commands.entity(panel).add_children(kids);
    panel
}

/// A compact icon + caret trigger for `panel`, sized to sit in a toolbar strip
/// beside 22px buttons. Carries the [`Popup`], so ember drives open/close and
/// outside-click dismiss; the caller adds its own marker components for
/// styling (accent when the feature it fronts is active, etc.).
pub fn icon_popup_trigger(
    commands: &mut Commands,
    fonts: &EmberFonts,
    icon: &str,
    panel: Entity,
) -> Entity {
    let glyph = icon_text(commands, &fonts.phosphor, icon, text_muted(), 15.0);
    let caret = icon_text(commands, &fonts.phosphor, "caret-down", text_muted(), 8.0);
    let trigger = commands
        .spawn((
            Node {
                width: Val::Px(40.0),
                height: Val::Px(22.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::horizontal(Val::Px(8.0)),
                border_radius: BorderRadius::all(Val::Px(3.0)),
                ..default()
            },
            BackgroundColor(rgb(tab_active())),
            UiInteraction::default(),
            crate::cursor_icon::HoverCursor(SystemCursorIcon::Pointer),
            Popup::new(panel),
            Name::new("icon-popup-trigger"),
        ))
        .id();
    commands.entity(trigger).add_children(&[glyph, caret]);
    trigger
}

/// The `position: relative` wrapper a trigger + its absolutely-positioned panel
/// live in, so the panel anchors to the trigger rather than the window. Add the
/// returned entity to your layout.
pub fn popup_anchor(commands: &mut Commands, trigger: Entity, panel: Entity) -> Entity {
    let wrap = commands
        .spawn((
            Node {
                position_type: PositionType::Relative,
                ..default()
            },
            Name::new("popup-anchor"),
        ))
        .id();
    commands.entity(wrap).add_children(&[trigger, panel]);
    wrap
}

/// Close a popup by its trigger entity (e.g. after picking an option).
pub fn close_popup(commands: &mut Commands, trigger: Entity) {
    commands.queue(move |world: &mut World| {
        let panel = world.get::<Popup>(trigger).map(|p| p.panel);
        if let Some(mut p) = world.get_mut::<Popup>(trigger) {
            p.open = false;
        }
        if let Some(panel) = panel {
            if let Some(mut n) = world.get_mut::<Node>(panel) {
                n.display = Display::None;
            }
        }
    });
}

fn set_panel_display(nodes: &mut Query<&mut Node>, panel: Entity, open: bool) {
    if let Ok(mut n) = nodes.get_mut(panel) {
        let want = if open { Display::Flex } else { Display::None };
        if n.display != want {
            n.display = want;
        }
    }
}

/// Click the trigger → toggle its panel.
pub(crate) fn popup_toggle(
    mut triggers: Query<(&UiInteraction, &mut Popup), Changed<UiInteraction>>,
    mut nodes: Query<&mut Node>,
) {
    for (interaction, mut p) in &mut triggers {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        p.open = !p.open;
        let (panel, open) = (p.panel, p.open);
        set_panel_display(&mut nodes, panel, open);
    }
}

/// Open a popup below its trigger, and flip it above when below is where the
/// room isn't — so popups near the bottom of a window, or of a clipped scroll
/// area, aren't cut off.
///
/// **This queried `GlobalTransform` and therefore did nothing at all.** Bevy
/// 0.19's `Node` requires `UiTransform`/[`UiGlobalTransform`], not the 3D
/// transform pair, so the trigger query matched no entity and every popup kept
/// whichever inset it happened to be authored with — a menu written to open
/// upward opened upward with the whole window free below it, and one written to
/// open downward ran off the bottom edge. The failure was silent because a
/// system that matches nothing is indistinguishable from one with nothing to
/// do.
///
/// Bounds come from the trigger's [`CalculatedClip`] when it has one, not from
/// the window: `GlobalZIndex` fixes paint order, not clipping, so a popup inside
/// a clipping ancestor is cut at *that* rect however much window is left below
/// it. The bottom panel's set menu is the case in point — it lives inside the
/// dock wrapper, which clips at the status bar.
pub(crate) fn popup_position(
    triggers: Query<(Entity, &Popup, &ComputedNode, &UiGlobalTransform)>,
    panels: Query<&ComputedNode>,
    windows: Query<&Window, With<PrimaryWindow>>,
    clips: Query<&bevy::ui::CalculatedClip>,
    mut nodes: Query<&mut Node>,
) {
    let Some(win_h) = windows.iter().next().map(|w| w.physical_height() as f32) else {
        return;
    };
    for (trigger, p, trigger_cn, xf) in &triggers {
        if !p.open {
            continue;
        }
        let Ok(panel_cn) = panels.get(p.panel) else {
            continue;
        };
        let panel_h = panel_cn.size().y;
        // A panel that has never been laid out (or was laid out while hidden,
        // which zeroes it) measures 0, and 0 always "fits" below. Leave the
        // authored placement alone for that one frame rather than snapping the
        // menu down and then back up as the real size arrives.
        if panel_h <= 0.0 {
            continue;
        }
        let half = trigger_cn.size().y * 0.5;
        let center = xf.translation.y;
        let (top_edge, bottom_edge) = clips
            .get(trigger)
            .ok()
            .and_then(crate::clip_window_rect)
            .map_or((0.0, win_h), |c| (c.min.y.max(0.0), c.max.y.min(win_h)));
        // Flip up only when opening below overflows AND there's more room above
        // — cramped both ways, it stays down rather than flipping into *less*
        // space.
        let flip =
            super::dropdown::flips_up(center - half, center + half, panel_h, top_edge, bottom_edge);
        if let Ok(mut n) = nodes.get_mut(p.panel) {
            let (top, bottom) = if flip {
                (Val::Auto, Val::Percent(100.0))
            } else {
                (Val::Percent(100.0), Val::Auto)
            };
            if n.top != top || n.bottom != bottom {
                n.top = top;
                n.bottom = bottom;
                n.margin.top = if flip { Val::Px(0.0) } else { Val::Px(2.0) };
                n.margin.bottom = if flip { Val::Px(2.0) } else { Val::Px(0.0) };
            }
        }
    }
}

/// Press anywhere outside an open popup's trigger + panel → close it.
pub(crate) fn popup_dismiss(
    mouse: Res<ButtonInput<MouseButton>>,
    cursor: Query<&UiCursor>,
    submenus: Query<Entity, With<super::submenu::SubPanel>>,
    eyedroppers: Query<(), With<super::colorpicker::editor::EyedropperOverlay>>,
    mut triggers: Query<(&UiInteraction, &mut Popup)>,
    mut nodes: Query<&mut Node>,
) {
    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }
    // The colour editor's eyedropper is picking for the popup it was started
    // from, so its click lands outside by design and must not close it.
    if !eyedroppers.is_empty() {
        return;
    }
    // A submenu row inside a popup opens a parentless panel outside the popup's
    // rect (see `submenu`), so a click on a switch in it reads as "outside".
    // Closing the popup there would hide the row and take the submenu with it
    // on the very click meant to change something in it. Same rule as
    // `screen_menu_dismiss`.
    let over_submenu = submenus.iter().any(|e| {
        nodes.get(e).is_ok_and(|n| n.display != Display::None)
            && cursor.get(e).is_ok_and(|r| r.cursor_over)
    });
    if over_submenu {
        return;
    }
    for (interaction, mut p) in &mut triggers {
        if !p.open {
            continue;
        }
        let over_panel = cursor.get(p.panel).map(|r| r.cursor_over).unwrap_or(false);
        // Trigger is `None` only when the cursor isn't over it.
        if *interaction == UiInteraction::None && !over_panel {
            p.open = false;
            let panel = p.panel;
            set_panel_display(&mut nodes, panel, false);
        }
    }
}

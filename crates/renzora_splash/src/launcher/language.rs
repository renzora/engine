//! The launcher's language picker: a panel of every registered language, one
//! large tile each, with a search box that finds one by its native name or its
//! code.
//!
//! The editor's status bar opens ember's picker (`renzora_ember`'s
//! `language_picker`), which is drawn in the editor theme: a grey card of small
//! tiles. Over the launcher's sky it read as a dialog from another program, so
//! the launcher draws its own, in its own palette and at a size meant to be
//! read across a desk. What a pick does is the same as ember's: apply the
//! language (`renzora_lang_api::set_active`), save it as the editor preference
//! (`renzora_project_api::save_language`) and close. The launcher relocalizes
//! itself on the change, as it does for ember's.
//!
//! Each tile carries a badge with the language's code in two colours picked
//! from it, the way a project without a snapshot gets its colours. A flag was
//! the other option, but a language is not a country: Portuguese, Spanish,
//! English and Arabic are each the language of many flags, and a picker that
//! chooses one of them for you says something it should not.
//!
//! The panel is spawned at the root, not under the trigger in the top bar, so
//! the top bar's rebuild on a language change cannot take it down mid-pick.

use bevy::prelude::*;
use bevy::window::SystemCursorIcon;

use renzora_ember::cursor_icon::HoverCursor;
use renzora_ember::font::{icon_text, EmberFonts};
use renzora_ember::interaction::{BLOCK, PASS_THROUGH};
use renzora_ember::reactive::tracked::bind_with;
use renzora_ember::widgets::{text_input, EmberTextInput, PAD_X};
use renzora_ember::UiInteraction;

use super::style::*;

/// Put on the node that opens the picker.
#[derive(Component, Default)]
pub(crate) struct LanguageTrigger;

/// The open picker's root, the dimmed backdrop. Only one is ever open.
#[derive(Component)]
struct LanguagePanel;

/// The panel itself, so a press on it is not a press on the backdrop.
#[derive(Component)]
struct LanguageCard;

/// The header's close button.
#[derive(Component)]
struct LanguageClose;

/// The search box.
#[derive(Component)]
struct LanguageSearch;

/// One language: its code, and the lowercase text the search matches against
/// (native name and code, so both "deutsch" and "de" find German).
#[derive(Component)]
struct LanguageChoice {
    code: String,
    haystack: String,
}

pub(crate) fn systems(app: &mut App) {
    app.add_systems(
        Update,
        (
            open_picker.run_if(any_with_component::<super::SplashRoot>),
            (focus_search, filter_choices, pick_choice, close_picker).run_if(any_with_component::<LanguagePanel>),
        ),
    );
}

/// Tile size the panel is sized for, three across. The grid shares out the
/// width that is really there, so a tile ends up a little narrower than this.
const TILE_W: f32 = 236.0;
const TILE_H: f32 = 72.0;
const GAP: f32 = 12.0;
const PANEL_PAD: f32 = 30.0;
/// Three tiles and their gaps, inside the panel's padding, with room for the
/// scrollbar beside them.
const PANEL_W: f32 = TILE_W * 3.0 + GAP * 2.0 + PANEL_PAD * 2.0 + 18.0;

fn open_picker(
    triggers: Query<&UiInteraction, (Changed<UiInteraction>, With<LanguageTrigger>)>,
    open: Query<(), With<LanguagePanel>>,
    fonts: Option<Res<EmberFonts>>,
    mut commands: Commands,
) {
    if !triggers.iter().any(|i| *i == UiInteraction::Pressed) || !open.is_empty() {
        return;
    }
    let Some(fonts) = fonts else { return };
    spawn_picker(&mut commands, &fonts);
}

fn spawn_picker(commands: &mut Commands, fonts: &EmberFonts) {
    let mut langs = renzora_lang_api::available();
    // Alphabetical by native name, so the grid has an order a reader can scan;
    // registration order is just the order the packs happened to load in.
    langs.sort_by_key(|m| display_name(m).to_lowercase());
    let active = renzora_lang_api::active_code();

    let backdrop = commands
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
            BackgroundColor(ca(6, 2, 18, 170)),
            // Over the launcher (500) and its top bar's menus (560).
            GlobalZIndex(9300),
            UiInteraction::default(),
            BLOCK,
            LanguagePanel,
            Name::new("splash-language-picker-panel"),
        ))
        .id();

    let card = commands
        .spawn((
            Node {
                width: Val::Px(PANEL_W),
                max_width: Val::Percent(92.0),
                height: Val::Percent(78.0),
                max_height: Val::Px(680.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(20.0),
                padding: UiRect { left: Val::Px(PANEL_PAD), right: Val::Px(PANEL_PAD - 12.0), top: Val::Px(PANEL_PAD), bottom: Val::Px(8.0) },
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(26.0)),
                ..default()
            },
            BorderColor::all(ca(170, 145, 255, 70)),
            card_gradient(ca(46, 24, 110, 250), ca(16, 8, 40, 250)),
            UiInteraction::default(),
            BLOCK,
            LanguageCard,
        ))
        .id();

    let head = build_head(commands, fonts);
    let search = build_search(commands, fonts);

    let grid = commands
        .spawn((
            // Three equal tracks that share whatever width the scroll view
            // leaves. Fixed-width tiles in a wrapping row added up to a few
            // pixels more than that once the scrollbar took its share, so the
            // third column wrapped and left a hole down the right.
            Node {
                width: Val::Percent(100.0),
                display: Display::Grid,
                grid_template_columns: vec![bevy::ui::RepeatedGridTrack::flex(3, 1.0)],
                align_content: AlignContent::FlexStart,
                column_gap: Val::Px(GAP),
                row_gap: Val::Px(GAP),
                ..default()
            },
            PASS_THROUGH,
            Name::new("splash-language-grid"),
        ))
        .id();
    let tiles: Vec<Entity> = langs.iter().map(|m| build_choice(commands, fonts, m, m.code == active)).collect();
    commands.entity(grid).add_children(&tiles);
    let list = scrolled(commands, grid);

    commands.entity(card).add_children(&[head, search, list]);
    commands.entity(backdrop).add_child(card);
}

/// "Language", what it changes, and a close button.
fn build_head(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::FlexStart,
                padding: UiRect::right(Val::Px(12.0)),
                ..default()
            },
            PASS_THROUGH,
        ))
        .id();
    let titles = commands
        .spawn((
            Node { flex_direction: FlexDirection::Column, row_gap: Val::Px(6.0), flex_grow: 1.0, ..default() },
            PASS_THROUGH,
        ))
        .id();
    let title = label(
        commands,
        fonts,
        renzora_lang_api::t_or("settings.row.language", "Language"),
        Face::SemiBold,
        26.0,
        text(),
    );
    let hint = label(commands, fonts, renzora_lang_api::t("splash.language_hint"), Face::Regular, 13.5, text_muted());
    commands.entity(titles).add_children(&[title, hint]);

    let close = commands
        .spawn((
            Node {
                width: Val::Px(36.0),
                height: Val::Px(36.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(18.0)),
                ..default()
            },
            BackgroundColor(btn_dark()),
            UiInteraction::default(),
            BLOCK,
            HoverCursor(SystemCursorIcon::Pointer),
            LanguageClose,
        ))
        .id();
    bind_with(
        commands,
        close,
        move |w| is_hovered(w, close),
        |w, e, hov: &bool| {
            if let Some(mut bg) = w.get_mut::<BackgroundColor>(e) {
                bg.0 = if *hov { btn_dark_hover() } else { btn_dark() };
            }
        },
    );
    let x = icon_text(commands, &fonts.phosphor, "x", ICON_TEXT, 16.0);
    commands.entity(x).insert(PASS_THROUGH);
    commands.entity(close).add_child(x);

    commands.entity(row).add_children(&[titles, close]);
    row
}

/// A search pill: a magnifying glass and a bare text box, as on Plugins.
fn build_search(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let pill = commands
        .spawn((
            Node {
                height: Val::Px(46.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(4.0),
                margin: UiRect::right(Val::Px(18.0)),
                padding: UiRect { left: Val::Px(18.0), right: Val::Px(10.0), ..default() },
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(23.0)),
                ..default()
            },
            BackgroundColor(ca(14, 7, 38, 170)),
            BorderColor::all(ca(170, 145, 255, 70)),
            BLOCK,
        ))
        .id();
    let mag = icon_text(commands, &fonts.phosphor, "magnifying-glass", ICON_MUTED, 17.0);
    commands.entity(mag).insert(PASS_THROUGH);
    let input = text_input(commands, &fonts.ui, &renzora_lang_api::t("common.search"), "");
    // The caret and click maths measure from `PAD_X`, so it stays the padding.
    commands.entity(input).insert((
        Node {
            flex_grow: 1.0,
            min_width: Val::Px(0.0),
            height: Val::Percent(100.0),
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(PAD_X)),
            overflow: Overflow::clip(),
            ..default()
        },
        BareField,
        LanguageSearch,
    ));
    commands.entity(pill).add_children(&[mag, input]);
    pill
}

/// A language's native name, or its code when the pack left the name empty.
fn display_name(m: &renzora_lang_api::LocaleMeta) -> String {
    if m.name.is_empty() {
        m.code.clone()
    } else {
        m.name.clone()
    }
}

/// One tile: the code badge, the native name, and a tick on the one in use.
fn build_choice(
    commands: &mut Commands,
    fonts: &EmberFonts,
    meta: &renzora_lang_api::LocaleMeta,
    is_active: bool,
) -> Entity {
    let name = display_name(meta);
    let rest = if is_active { glass_strong() } else { glass() };
    let tile = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                min_width: Val::Px(0.0),
                height: Val::Px(TILE_H),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(14.0),
                padding: UiRect::horizontal(Val::Px(14.0)),
                border: UiRect::all(Val::Px(if is_active { 2.0 } else { 1.0 })),
                border_radius: BorderRadius::all(Val::Px(18.0)),
                ..default()
            },
            BackgroundColor(rest),
            BorderColor::all(if is_active { accent() } else { border_soft() }),
            UiInteraction::default(),
            BLOCK,
            HoverCursor(SystemCursorIcon::Pointer),
            LanguageChoice {
                code: meta.code.clone(),
                haystack: format!("{} {}", name, meta.code).to_lowercase(),
            },
            Name::new(format!("splash-language:{}", meta.code)),
        ))
        .id();
    bind_with(
        commands,
        tile,
        move |w| is_hovered(w, tile),
        move |w, e, hov: &bool| {
            if let Some(mut bg) = w.get_mut::<BackgroundColor>(e) {
                bg.0 = if *hov { panel_hover() } else { rest };
            }
            if !is_active {
                if let Some(mut b) = w.get_mut::<BorderColor>(e) {
                    *b = BorderColor::all(if *hov { line() } else { border_soft() });
                }
            }
        },
    );

    let (a, b) = name_colors(&meta.code);
    let badge = commands
        .spawn((
            Node {
                width: Val::Px(44.0),
                height: Val::Px(44.0),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                border_radius: BorderRadius::all(Val::Px(14.0)),
                ..default()
            },
            diagonal(&[a, b]),
            PASS_THROUGH,
        ))
        .id();
    let code = label(commands, fonts, short_code(&meta.code), Face::Bold, 14.0, text());
    commands.entity(code).insert((bevy::text::TextLayout::no_wrap(), PASS_THROUGH));
    commands.entity(badge).add_child(code);

    // The native name in the UI face, not the launcher's Inter weights: the
    // UI face is the one with the fallbacks for Japanese, Arabic, Thai and the
    // rest, and a name drawn as empty boxes is no name at all.
    let name_text = label(commands, fonts, name, Face::Regular, 17.0, text());
    commands.entity(name_text).insert((
        bevy::text::TextLayout::no_wrap(),
        Node { flex_grow: 1.0, min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() },
        PASS_THROUGH,
    ));
    let mut kids = vec![badge, name_text];
    if is_active {
        let tick = icon_text(commands, &fonts.phosphor, "check-circle", ICON_ACCENT, 20.0);
        commands.entity(tick).insert(PASS_THROUGH);
        kids.push(tick);
    }
    commands.entity(tile).add_children(&kids);
    tile
}

/// The code as the badge shows it: "EN", "PT-BR" as "PT", since the badge has
/// room for two or three letters and the region is in the name beside it.
fn short_code(code: &str) -> String {
    code.split(['-', '_']).next().unwrap_or(code).to_uppercase()
}

/// Focus the search box as the picker opens, so typing filters at once.
fn focus_search(mut q: Query<&mut EmberTextInput, Added<LanguageSearch>>) {
    for mut input in &mut q {
        input.focused = true;
    }
}

/// Hide the tiles the search text does not match.
fn filter_choices(
    search: Query<&EmberTextInput, (With<LanguageSearch>, Changed<EmberTextInput>)>,
    mut tiles: Query<(&LanguageChoice, &mut Node)>,
) {
    let Ok(input) = search.single() else { return };
    let query = input.value.trim().to_lowercase();
    for (tile, mut node) in &mut tiles {
        let display = if query.is_empty() || tile.haystack.contains(&query) { Display::Flex } else { Display::None };
        if node.display != display {
            node.display = display;
        }
    }
}

/// Apply the pressed tile's language, save it, and close.
fn pick_choice(
    tiles: Query<(&UiInteraction, &LanguageChoice), Changed<UiInteraction>>,
    panels: Query<Entity, With<LanguagePanel>>,
    mut commands: Commands,
) {
    let Some((_, tile)) = tiles.iter().find(|(i, _)| **i == UiInteraction::Pressed) else {
        return;
    };
    renzora_lang_api::set_active(&tile.code);
    if let Err(e) = renzora_project_api::save_language(&tile.code) {
        warn!("could not save the language preference: {e}");
    }
    for panel in &panels {
        commands.entity(panel).despawn();
    }
}

/// Close on Escape, on the close button, or on a press on the backdrop outside
/// the panel.
fn close_picker(
    keys: Res<ButtonInput<KeyCode>>,
    backdrop: Query<(Entity, &UiInteraction), With<LanguagePanel>>,
    card: Query<&UiInteraction, With<LanguageCard>>,
    close: Query<&UiInteraction, (With<LanguageClose>, Changed<UiInteraction>)>,
    mut commands: Commands,
) {
    let on_card = card.iter().any(|i| *i != UiInteraction::None);
    let shut = keys.just_pressed(KeyCode::Escape)
        || close.iter().any(|i| *i == UiInteraction::Pressed)
        || backdrop.iter().any(|(_, i)| *i == UiInteraction::Pressed) && !on_card;
    if shut {
        for (panel, _) in &backdrop {
            commands.entity(panel).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::short_code;

    #[test]
    fn a_badge_shows_the_language_without_its_region() {
        assert_eq!(short_code("en"), "EN");
        assert_eq!(short_code("pt-BR"), "PT");
        assert_eq!(short_code("zh_TW"), "ZH");
    }
}

//! Two unrelated plugin views that happen to share a word.
//!
//! [`plugins_section`] is the editor's own control over which plugins load at
//! all — a grid of cards, one per installed plugin, ending the Editor page.
//! [`tab_plugins`] is the opposite direction: it renders the settings a loaded
//! plugin *contributed*, one plugin at a time, selected from the sidebar.

use bevy::prelude::*;

use renzora_ui::font::{ui_font, EmberFonts};
use renzora_ui::interaction::{BLOCK, PASS_THROUGH};
use renzora_ui::reactive::Rx;
use renzora_ui::settings_sections::SettingsSectionRegistry;
use renzora_ui::theme::*;
use renzora_ui::widgets::{section, toggle_switch};
use renzora_ui::UiInteraction;

use crate::lang::tr;
use crate::rows::{focus_hide, note_row, settings_row};
use crate::state::A_TEAL;

/// The Plugins "tab" now shows a SINGLE plugin's section — the one selected in
/// the sidebar (`active_sub`), defaulting to the first registered section.
/// Each plugin is its own sidebar category, so this never lists them all.
pub(crate) fn tab_plugins(
    commands: &mut Commands,
    fonts: &EmberFonts,
    col: Entity,
    sections: Option<&SettingsSectionRegistry>,
    active_sub: Option<&str>,
) {
    let entries = sections.map(|s| s.0.as_slice()).unwrap_or_default();
    if entries.is_empty() {
        let lbl = commands
            .spawn((
                Text::new(tr("settings.hint.no_plugins")),
                ui_font(&fonts.ui, 12.0),
                TextColor(rgb(text_muted())),
                Node {
                    margin: UiRect::all(Val::Px(12.0)),
                    ..default()
                },
            ))
            .id();
        commands.entity(col).add_child(lbl);
        return;
    }
    // Render the selected section (or the first if nothing's selected yet).
    let entry = active_sub
        .and_then(|id| entries.iter().find(|e| e.id == id))
        .unwrap_or(&entries[0]);
    let (sec, body) = section(commands, fonts, &entry.icon, &entry.title, A_TEAL);
    commands.entity(col).add_child(sec);
    let content = (entry.build)(commands, fonts);
    commands.entity(body).add_child(content);
}

/// Every plugin the engine found this launch, as a grid of cards with a switch
/// each.
///
/// # Why the list is not a `read_dir`
///
/// "Is this a plugin?" has a non-obvious answer: a *directory* whose manifest
/// declares a `dylib`, or one holding nothing but a prebuilt `build/`. The
/// loader also declines entries for reasons of its own — wrong scope for this
/// binary, no shared engine image, a build that failed. A panel that scans for
/// itself drifts from the engine the first time a rule moves, and then shows a
/// list that is confidently wrong.
///
/// So the loader reports into [`renzora_platform_api::PluginInventory`] as it runs and this
/// renders that. It reads only contract-crate types, which is why the settings
/// crate needs no dependency on the loader.
///
/// # Why a grid
///
/// The population is a few dozen at most, each with a short name and a one-line
/// status, and the question being asked is "which of these is on?" — a scanning
/// question, not a reading one. A single tall column makes that a scroll; cards
/// put the whole set in view at once.
pub(crate) fn plugins_section(
    commands: &mut Commands,
    fonts: &EmberFonts,
    col: Entity,
    focus: Option<&str>,
) {
    let (sec, body) = section(commands, fonts, "puzzle-piece", &tr("settings.cat.plugins"), A_TEAL);
    commands.entity(col).add_child(sec);
    focus_hide(commands, sec, focus, "plugins");
    note_row(commands, fonts, body, &tr("settings.hint.plugins_restart"));

    // Whether the editor volunteers that a plugin is out of date. It silences
    // the startup toast and nothing else: this page, the updater overlay and
    // the store's Updates view all still answer when asked, because asking is
    // what opening them is.
    let t = crate::rows::ctl_toggle(
        commands,
        true,
        |w| {
            w.get_resource::<renzora_platform_api::PluginUpdateReminders>()
                .map(|r| r.0)
                .unwrap_or(true)
        },
        |w, &v| {
            if let Some(mut r) = w.get_resource_mut::<renzora_platform_api::PluginUpdateReminders>() {
                if r.0 == v {
                    return;
                }
                r.0 = v;
            }
            // Written straight away rather than on close: this is a preference
            // about what happens at the *next* startup, and an editor that
            // crashed before a deferred save would discard the one instruction
            // the user gave it.
            #[cfg(not(target_arch = "wasm32"))]
            if let Err(e) = renzora_project_api::save_plugin_update_reminders(v) {
                warn!("[plugins] could not save the update-reminder preference: {e}");
            }
        },
    );
    settings_row(
        commands,
        fonts,
        body,
        0,
        &tr("settings.row.plugin_update_reminders"),
        t,
    );

    // What is actually out of date, when something is. An amber line above the
    // grid rather than only a badge on each card: the grid is seventy tiles and
    // the question "is anything of mine stale" should be answerable without
    // reading all of them.
    let summary = update_summary_row(commands, fonts);
    commands.entity(body).add_child(summary);

    // The project's own first: they are the ones that go wherever the game goes,
    // and the ones that win when a plugin is in both places.
    let own = plugin_group(commands, fonts, true);
    renzora_ui::reactive::tracked::bind_display(commands, own, |w| {
        w.get_resource::<renzora_project_api::CurrentProject>().is_some()
    });
    let all = plugin_group(commands, fonts, false);
    let languages = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(6.0),
            ..default()
        })
        .id();
    commands.entity(body).add_children(&[languages, own, all]);
    #[cfg(not(target_arch = "wasm32"))]
    commands.queue(move |world: &mut World| offer_language_plugins(world, languages));
}

/// Offer to put a scripting language's plugin into a project whose scripts need
/// it, when it is only installed for this user.
///
/// Everything works here without it, which is what makes it worth saying: the
/// first to notice would be the next person to open the project, whose scripts
/// do nothing.
///
/// Looked up once, as the page opens. It reads the project's `scripts/` folder,
/// which a reactive binding would do again and again.
#[cfg(not(target_arch = "wasm32"))]
fn offer_language_plugins(world: &mut World, list: Entity) {
    let Ok(root) = project_root(world) else {
        return;
    };
    let mut used = std::collections::HashSet::new();
    script_extensions_in(&root.join("scripts"), &mut used);
    let wanted: Vec<(String, String)> = renzora_project_api::plugin_exports()
        .into_iter()
        .filter(|plugin| in_all_projects_only(world.get_resource(), &plugin.plugin))
        .filter_map(|plugin| {
            let ext = plugin.script_extensions.iter().find(|ext| used.contains(*ext))?.clone();
            Some((plugin.plugin, ext))
        })
        .collect();
    let Some(fonts) = world.get_resource::<EmberFonts>().cloned() else {
        return;
    };
    let mut commands = world.commands();
    // The page may have been closed between asking for this and now.
    if commands.get_entity(list).is_err() {
        return;
    }
    for (id, ext) in wanted {
        let text = commands
            .spawn((
                Text::new(tr("settings.plugin.language_not_in_project").replace("{ext}", &ext).replace("{id}", &id)),
                ui_font(&fonts.ui, 11.5),
                TextColor(rgb(warn_amber())),
                Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), ..default() },
            ))
            .id();
        let add = renzora_ui::widgets::icon_label_button(
            &mut commands,
            &fonts,
            "arrow-line-up",
            &tr("settings.plugin.add_to_project"),
        );
        commands.entity(add).insert((
            PluginAction { key: PluginKey { id: id.clone(), project: false }, action: Action::Add },
            BLOCK,
        ));
        let row = commands
            .spawn(Node {
                width: Val::Percent(100.0),
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(6.0)),
                ..default()
            })
            .id();
        renzora_ui::reactive::tracked::bind_display(&mut commands, row, move |w| {
            in_all_projects_only(w.get_resource(), &id)
        });
        commands.entity(row).add_children(&[text, add]);
        commands.entity(list).add_child(row);
    }
    world.flush();
}

#[cfg(not(target_arch = "wasm32"))]
fn in_all_projects_only(inventory: Option<&renzora_platform_api::PluginInventory>, id: &str) -> bool {
    inventory.is_some_and(|inventory| {
        let has = |project| inventory.entries.iter().any(|e| e.project == project && e.id == id);
        has(false) && !has(true)
    })
}

/// The extensions of the files under `dir`, lowercase.
#[cfg(not(target_arch = "wasm32"))]
fn script_extensions_in(dir: &std::path::Path, found: &mut std::collections::HashSet<String>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        // `file_type` does not follow links, so one pointing back up cannot
        // send this round in circles.
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            script_extensions_in(&entry.path(), found);
        } else if let Some(ext) = entry.path().extension() {
            found.insert(ext.to_string_lossy().to_lowercase());
        }
    }
}

/// One of the two lists: the open project's plugins, or those installed for all
/// projects. A heading, a button that shows the folder, and the cards.
fn plugin_group(commands: &mut Commands, fonts: &EmberFonts, project: bool) -> Entity {
    let group = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            ..default()
        })
        .id();
    let head = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(10.0),
            padding: UiRect::new(Val::Px(8.0), Val::Px(8.0), Val::Px(10.0), Val::Px(0.0)),
            ..default()
        })
        .id();
    let title = commands
        .spawn((
            Text::new(tr(if project { "settings.plugin.this_project" } else { "settings.plugin.all_projects" })),
            ui_font(&fonts.ui, 12.0),
            TextColor(rgb(text_primary())),
        ))
        .id();
    // "Where is that folder?" is a real question, not a convenience. On macOS
    // the writable plugins root is under `~/Library/Application Support`, and
    // `~/Library` carries the `hidden` flag, so the directory the empty-state
    // hint tells people to drop a plugin into is one Finder will not show them.
    // A button is the only answer that works on every platform without the
    // panel explaining a different path for each.
    let open = renzora_ui::widgets::icon_label_button(
        commands,
        fonts,
        "folder-open",
        &tr("settings.plugin.open_folder"),
    );
    commands.entity(open).insert((OpenPluginsFolder { project }, BLOCK));
    commands.entity(head).add_children(&[title, open]);

    // The grid itself. `keyed_list` spawns each card straight into this
    // container, so the wrapping lives here rather than in the card builder.
    let grid = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                flex_wrap: FlexWrap::Wrap,
                // Percent, so it adds up with the cards' percentage basis to
                // exactly four per row at every width (see `plugin_card`). A
                // pixel gap beside a percentage card is arithmetic that only
                // works out at one panel width.
                column_gap: Val::Percent(1.0),
                row_gap: Val::Px(8.0),
                padding: UiRect::all(Val::Px(8.0)),
                ..default()
            },
            Name::new("plugin-grid"),
        ))
        .id();
    renzora_ui::reactive::tracked::keyed_list(commands, grid, move |rx| plugin_cards(rx, project));
    commands.entity(group).add_children(&[head, grid]);
    group
}

/// The amber line above the grid: how many installed plugins are out of date,
/// and a way straight to the place that fixes them.
///
/// Hidden when nothing is stale rather than showing "0 updates". The absence of
/// the line is the answer, and a permanent row saying nothing is wrong is a row
/// that gets read as wallpaper and then missed when it does say something.
fn update_summary_row(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let row = commands
        .spawn((
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(8.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(6.0)),
                margin: UiRect::horizontal(Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(5.0)),
                ..default()
            },
            BackgroundColor(rgb(renzora_platform_api::PLUGIN_UPDATE_AMBER).with_alpha(0.14)),
            BorderColor::all(rgb(renzora_platform_api::PLUGIN_UPDATE_AMBER).with_alpha(0.5)),
            Name::new("plugin-update-summary"),
        ))
        .id();
    renzora_ui::reactive::tracked::bind_display(commands, row, |w| {
        w.get_resource::<renzora_platform_api::PluginUpdates>().is_some_and(|u| !u.is_empty())
    });

    let ic = renzora_ui::font::icon_text(
        commands,
        &fonts.phosphor,
        "arrow-circle-up",
        renzora_platform_api::PLUGIN_UPDATE_AMBER,
        14.0,
    );
    commands.entity(ic).insert(PASS_THROUGH);
    let label = commands
        .spawn((
            Text::new(String::new()),
            ui_font(&fonts.ui, 11.5),
            TextColor(rgb(text_primary())),
            PASS_THROUGH,
            Node { flex_grow: 1.0, min_width: Val::Px(0.0), ..default() },
        ))
        .id();
    renzora_ui::reactive::tracked::bind_text(commands, label, |w| {
        let Some(u) = w.get_resource::<renzora_platform_api::PluginUpdates>() else {
            return String::new();
        };
        let (ready, blocked) = (u.ready(), u.blocked());
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        match (ready, blocked) {
            (0, 0) => String::new(),
            (0, b) => tr("settings.plugin.updates_blocked").replace("{n}", &b.to_string()),
            (r, 0) => tr("settings.plugin.updates_available")
                .replace("{n}", &r.to_string())
                .replace("{s}", plural(r)),
            (r, b) => format!(
                "{} {}",
                tr("settings.plugin.updates_available")
                    .replace("{n}", &r.to_string())
                    .replace("{s}", plural(r)),
                tr("settings.plugin.updates_blocked").replace("{n}", &b.to_string()),
            ),
        }
    });

    let open = renzora_ui::widgets::icon_label_button(
        commands,
        fonts,
        "storefront",
        &tr("settings.plugin.open_updates"),
    );
    commands.entity(open).insert((OpenPluginUpdates, BLOCK));

    commands.entity(row).add_children(&[ic, label, open]);
    row
}

/// One card's worth of data, lifted out of the world so the build closure owns
/// it — the builder runs later, with only `Commands`.
#[derive(Clone)]
struct PluginCard {
    key: PluginKey,
    enabled: bool,
    /// The project's, and the user has not agreed to run it: it gets a Trust
    /// button where the others have a switch.
    untrusted: bool,
    /// Whether it can go to the other list, which it cannot when that already
    /// has a plugin of the same name.
    movable: bool,
    /// Its artwork, or a path that does not exist, which draws a glyph.
    art: std::path::PathBuf,
    status: String,
    /// Whether `status` describes something wrong, which decides its colour.
    problem: bool,
    /// What the marketplace publishes for this plugin, if anything newer.
    ///
    /// Drawn instead of `status`, not beside it: the card has one status line,
    /// and "there is a 2.1.0" is more use than "Active" on a plugin that is
    /// plainly running. A `Failed` plugin keeps its error, because a compile
    /// error is the more urgent of the two facts.
    update: Option<(String, bool)>,
    /// Whether this plugin can be deleted — false for one sealed inside the
    /// macOS `.app`, which is read-only in every sense that matters (see
    /// `renzora_platform_api::delete_plugin`). Decided once here rather than in the
    /// card builder, which has no world to ask.
    removable: bool,
}

/// Which plugin a control is for. The name alone does not say: the project and
/// the editor may each have one called the same.
#[derive(Clone, PartialEq, Eq)]
struct PluginKey {
    id: String,
    project: bool,
}

fn plugin_cards(rx: &Rx, project: bool) -> renzora_ui::reactive::KeyedSnapshot {
    use renzora_ui::reactive::KeyedSnapshot;

    let empty = || KeyedSnapshot {
        items: Vec::new(),
        build: Box::new(|c: &mut Commands, _: &EmberFonts, _| c.spawn(Node::default()).id()),
    };
    let Some(inventory) = rx.get_resource::<renzora_platform_api::PluginInventory>() else {
        return empty();
    };
    // Read even when nothing is disabled, so the binding subscribes to it and a
    // toggle repaints the card it just changed.
    let disabled = rx.get_resource::<renzora_platform_api::DisabledPlugins>();
    // Same reason: read unconditionally so the snapshot subscribes, and the grid
    // repaints when the check comes back rather than at the next unrelated
    // change to the inventory.
    let updates = rx.get_resource::<renzora_platform_api::PluginUpdates>();
    // Same again: a project's plugins keep their switches in its `project.toml`.
    let current = rx.get_resource::<renzora_project_api::CurrentProject>();
    let in_other = |id: &str| inventory.entries.iter().any(|e| e.project != project && e.id == id);

    let cards: Vec<PluginCard> = inventory
        .sorted()
        .into_iter()
        .filter(|e| e.project == project)
        .map(|e| {
            let off = match (project, current) {
                (true, Some(p)) => p.config.disabled_plugins.contains(&e.id),
                (true, None) => false,
                (false, _) => disabled.is_some_and(|d| d.contains(&e.id)),
            };
            let enabled = !off;
            let (status, problem) = match &e.state {
                // Both halves matter: "Active" is this launch, the switch is
                // intent for the next one. A plugin that is running but toggled
                // off has to say so, or the panel looks like it did nothing.
                renzora_platform_api::PluginState::Loaded if enabled => (tr("settings.plugin.active"), false),
                renzora_platform_api::PluginState::Loaded => (tr("settings.plugin.until_restart"), false),
                renzora_platform_api::PluginState::Disabled if enabled => {
                    (tr("settings.plugin.on_restart"), false)
                }
                renzora_platform_api::PluginState::Disabled => (tr("settings.plugin.disabled"), false),
                renzora_platform_api::PluginState::Untrusted => (tr("settings.plugin.untrusted"), true),
                renzora_platform_api::PluginState::Skipped(why) => (why.clone(), false),
                // A compile error is dozens of lines of rustc output; the whole
                // thing is in the Console, and a card eight pixels tall gets the
                // first line.
                renzora_platform_api::PluginState::Failed(why) => {
                    (why.lines().next().unwrap_or(why).to_string(), true)
                }
            };
            // Asked here rather than in the card builder, which has no world —
            // and answered by the same rule `delete_plugin` enforces, so a
            // button is never offered for something that would be refused.
            let removable = project || renzora_platform_api::plugin_is_removable(&e.id);
            // Suppressed on a plugin that failed to build: that card's one line
            // has to carry the compile error, which is the thing standing between
            // the user and a working plugin. An update it cannot build either is
            // not the news.
            let update = (!problem)
                .then(|| updates.and_then(|u| u.entries.iter().find(|u| u.id == e.id && u.project == project)))
                .flatten()
                .map(|u| (u.available_version.clone(), u.needs_newer_engine));
            let art = match (project, current) {
                (true, Some(p)) => renzora_platform_api::project_plugin_thumbnail_path(&p.path, &e.id),
                _ => renzora_platform_api::plugin_thumbnail_path(&e.id),
            };
            PluginCard {
                key: PluginKey { id: e.id.clone(), project },
                enabled,
                untrusted: e.state == renzora_platform_api::PluginState::Untrusted,
                movable: removable && current.is_some() && !in_other(&e.id),
                art: art.unwrap_or_default(),
                status,
                problem,
                update,
                removable,
            }
        })
        .collect();

    if cards.is_empty() {
        let none = tr(if project { "settings.hint.no_project_plugins" } else { "settings.hint.no_installed_plugins" });
        return KeyedSnapshot {
            items: vec![(0, 0)],
            build: Box::new(move |c: &mut Commands, f: &EmberFonts, _| {
                c.spawn((
                    Text::new(none.clone()),
                    ui_font(&f.ui, 11.0),
                    TextColor(rgb(text_muted())),
                ))
                .id()
            }),
        };
    }

    // Keyed by identity, hashed on everything drawn — so a card rebuilds when
    // its switch or its status changes, and not otherwise.
    let items: Vec<(u64, u64)> = cards
        .iter()
        .map(|c| {
            (
                hash_str(&c.key.id),
                hash_str(&format!(
                    "{}{}{}{}{}{:?}{}",
                    c.enabled,
                    c.untrusted,
                    c.movable,
                    c.status,
                    c.removable,
                    c.update,
                    c.art.display()
                )),
            )
        })
        .collect();

    KeyedSnapshot {
        items,
        build: Box::new(move |c, f, i| plugin_card(c, f, &cards[i])),
    }
}

fn plugin_card(commands: &mut Commands, fonts: &EmberFonts, card: &PluginCard) -> Entity {
    let root = commands
        .spawn((
            Node {
                // Four columns, and a percentage basis is what pins it there:
                // 24% × 4 = 96%, leaving the three 1% gaps (the row sets them in
                // percent too, so this arithmetic holds at any panel width) and
                // 1% of slack against sub-pixel rounding. Four fit on a row and
                // a fifth cannot, whatever the settings pane is resized to.
                //
                // A pixel basis was the previous attempt and is why this comment
                // exists: `flex_basis` is what the wrap decision measures, so a
                // fixed 170 px gives four columns only at the widths that happen
                // to divide that way, and three-and-a-gap everywhere else. The
                // ragged empty column it replaced (a fixed 210 px card) was the
                // same problem one step earlier.
                //
                // **No `flex_grow`.** It shared the leftover space so a row would
                // fill the panel, which is right for a full row and wrong for the
                // last one: flex distributes that space per *line*, so a line
                // holding one card gave it the whole width. The grid ended in a
                // single card four times the size of every other. A card is a
                // fixed share of the row now, and a short last row simply stops
                // early — which is what a grid does.
                flex_basis: Val::Percent(24.0),
                flex_grow: 0.0,
                // Without this a long plugin name pushes the card wider than its
                // share and the row wraps one card early.
                min_width: Val::Px(0.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                padding: UiRect::all(Val::Px(10.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                // The card is the clipping boundary. A `Failed` status is the
                // first line of rustc output, which is arbitrarily long, and a
                // long plugin id is nearly as bad — either would otherwise run
                // out over the neighbouring card.
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(rgb(card_bg())),
            Name::new("plugin-card"),
        ))
        .id();

    // Artwork first, so the grid reads as a shelf of things rather than a list
    // of switches. A plugin without artwork gets a glyph on the same
    // tinted square, which keeps every card the same shape — a card that
    // collapsed to text when art was missing would make the grid ragged, and
    // most plugins do not ship art.
    let thumb = renzora_ui::widgets::file_image_tile(
        commands,
        fonts,
        card.art.clone(),
        "puzzle-piece",
        placeholder(),
        10.0,
    );
    // An amber disc on the artwork's corner, matching the store card's. The
    // status line below says which version; this is what makes the card findable
    // at a glance in a grid of seventy, which is the whole point of a grid.
    if card.update.is_some() {
        let badge = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    top: Val::Px(5.0),
                    right: Val::Px(5.0),
                    width: Val::Px(17.0),
                    height: Val::Px(17.0),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(9.0)),
                    ..default()
                },
                BackgroundColor(rgb(renzora_platform_api::PLUGIN_UPDATE_AMBER)),
                // A dark ring, so the disc reads as a badge on the artwork
                // rather than as part of it. Plugin artwork is arbitrary.
                BorderColor::all(Color::srgba(0.06, 0.06, 0.08, 0.75)),
                PASS_THROUGH,
            ))
            .id();
        let ic = renzora_ui::font::icon_text(
            commands,
            &fonts.phosphor,
            "arrow-up",
            (26, 22, 10),
            10.0,
        );
        commands.entity(ic).insert(PASS_THROUGH);
        commands.entity(badge).add_child(ic);
        // On the tile, which is the positioned box the badge is relative to.
        commands.entity(thumb).add_child(badge);
    }

    // The name gets its own full-width line, and the switch moves to a footer
    // below it. They shared a row while this was a text card; once the artwork
    // went in above them, the switch left too narrow a column for a name like
    // `chromatic_aberration`, which ran off the card. Pinning the switch to the
    // end of the footer also puts every card's control in the same place.
    let foot = commands
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px(6.0),
            ..default()
        })
        .id();

    // A marker plus an explicit click system, NOT `bind_2way`.
    //
    // The two-way binding is right for a settings toggle built once, and wrong
    // here for a specific reason: it writes the model whenever the widget's
    // `Bound` disagrees with the getter, and this getter reads the very resource
    // the setter writes, inside a reactive list whose snapshot also reads it. A
    // switch that gets flipped by anything other than a deliberate click — and
    // UI nodes pass the pointer through by default, so a press reaches every
    // node under the pointer — is then indistinguishable from the user asking
    // for it, and the write persists to disk immediately.
    //
    // That is not hypothetical: the first version of this panel disabled 70 of
    // 74 installed plugins by itself. A marker read on a real press transition
    // has one write path and no loop.
    let sw = if card.untrusted {
        // Whether it is on means nothing until it is allowed to run at all.
        let trust = renzora_ui::widgets::icon_label_button(commands, fonts, "shield-check", &tr("settings.plugin.trust"));
        commands.entity(trust).insert((
            PluginAction { key: card.key.clone(), action: Action::Trust },
            renzora_ui::widgets::HoverTooltip(tr("settings.plugin.trust_tip")),
            BLOCK,
        ));
        trust
    } else {
        let sw = toggle_switch(commands, card.enabled);
        commands.entity(sw).insert((
            PluginToggle { key: card.key.clone() },
            // The switch must swallow its own press rather than let it pass
            // through to whatever is behind it, for the same reason.
            BLOCK,
        ));
        sw
    };

    // `width: 100%` as well as `no_wrap`: a no-wrap text node sizes itself to its
    // content, so there is nothing for `clip` to clip against without one.
    let name = commands
        .spawn((
            Text::new(card.key.id.clone()),
            ui_font(&fonts.ui, 12.0),
            TextColor(rgb(text_primary())),
            bevy::text::TextLayout::no_wrap(),
            Node {
                width: Val::Percent(100.0),
                min_width: Val::Px(0.0),
                overflow: Overflow::clip(),
                ..default()
            },
        ))
        .id();

    // A bare spacer, so the switch sits at the end of the footer on every card
    // whatever else the row holds. See the note above on why a fixed position
    // matters more than the couple of pixels it costs.
    let spacer = commands
        .spawn(Node { flex_grow: 1.0, min_width: Val::Px(0.0), ..default() })
        .id();

    // Delete sits before the switch, so the control every card has is in the
    // same place whether or not this one can be removed — a plugin sealed in the
    // macOS bundle gets no button, and a switch that shifted sideways to fill the
    // gap would make the grid read as two different kinds of card.
    let mut children = vec![spacer];
    if card.movable {
        let (icon, tip) = if card.key.project {
            ("arrow-line-down", "settings.plugin.move_to_all")
        } else {
            ("arrow-line-up", "settings.plugin.move_to_project")
        };
        let mv = renzora_ui::widgets::icon_button(commands, fonts, icon);
        commands.entity(mv).insert((
            PluginAction { key: card.key.clone(), action: Action::Move },
            renzora_ui::widgets::HoverTooltip(tr(tip)),
            BLOCK,
        ));
        children.push(mv);
    }
    if card.removable {
        let del = renzora_ui::widgets::icon_button(commands, fonts, "trash");
        commands.entity(del).insert((
            PluginDelete { key: card.key.clone() },
            // Same reason as the switch: a press that passes through to whatever
            // is behind it is indistinguishable from one aimed at this button,
            // and this one deletes a directory.
            BLOCK,
        ));
        children.push(del);
    }
    children.push(sw);
    commands.entity(foot).add_children(&children);
    // An available update takes the status line. See `PluginCard::update`.
    let (status_text, status_colour) = match &card.update {
        Some((version, true)) => (
            tr("settings.plugin.update_blocked").replace("{v}", version),
            text_muted(),
        ),
        Some((version, false)) => (
            tr("settings.plugin.update_available").replace("{v}", version),
            renzora_platform_api::PLUGIN_UPDATE_AMBER,
        ),
        None if card.problem => (card.status.clone(), warn_amber()),
        None => (card.status.clone(), text_muted()),
    };
    let status = commands
        .spawn((
            Text::new(status_text),
            ui_font(&fonts.ui, 10.0),
            TextColor(rgb(status_colour)),
            // One line: a compile failure's first rustc line is long enough to
            // stretch the card several rows tall and make the grid ragged. The
            // whole message is in the Console, which is where it belongs.
            bevy::text::TextLayout::no_wrap(),
            Node { width: Val::Percent(100.0), min_width: Val::Px(0.0), overflow: Overflow::clip(), ..default() },
        ))
        .id();

    commands.entity(root).add_children(&[thumb, name, status, foot]);
    root
}

/// Marks a plugin card's switch with the plugin it controls.
#[derive(Component)]
pub(crate) struct PluginToggle {
    key: PluginKey,
}

/// Marks a card's delete button with the plugin it would remove.
#[derive(Component)]
pub(crate) struct PluginDelete {
    key: PluginKey,
}

/// Marks a card's Trust or Move button.
#[derive(Component)]
pub(crate) struct PluginAction {
    key: PluginKey,
    action: Action,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Trust,
    /// Between the project and the editor, whichever it is not in.
    Move,
    /// Into the project, keeping the one for all projects: other projects may
    /// use the language too.
    Add,
}

/// Marks a group's "open the plugins folder" button.
#[derive(Component)]
pub(crate) struct OpenPluginsFolder {
    project: bool,
}

/// Marks the update summary's button into the marketplace's Updates view.
#[derive(Component)]
pub(crate) struct OpenPluginUpdates;

/// The summary row's button → the marketplace, on its Updates view.
///
/// Writes a resource rather than calling anything: the settings crate cannot
/// link the marketplace, and a request with no payload needs no more than this.
/// See [`renzora_platform_api::PluginUpdatesRequested`].
///
/// Fires on a press, like [`open_plugins_folder_click`] and for the same reason:
/// the worst a spurious one can do is open a panel.
pub(crate) fn open_plugin_updates_click(
    q: Query<&UiInteraction, (With<OpenPluginUpdates>, Changed<UiInteraction>)>,
    mut commands: Commands,
) {
    if q.iter().any(|i| *i == UiInteraction::Pressed) {
        commands.insert_resource(renzora_platform_api::PluginUpdatesRequested);
    }
}

/// The two buttons on the confirmation dialog, and the plugin they answer for.
#[derive(Component)]
pub(crate) struct PluginDeleteConfirm {
    key: PluginKey,
    /// Whether this is the button that goes through with it.
    confirm: bool,
}

/// Open the plugins folder in the OS file manager.
///
/// Fires on a press rather than a press-and-release: unlike the toggle and the
/// delete button, the worst a spurious one can do is open a window.
pub(crate) fn open_plugins_folder_click(
    q: Query<(&UiInteraction, &OpenPluginsFolder), Changed<UiInteraction>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
) {
    let Some((_, button)) = q.iter().find(|(i, _)| **i == UiInteraction::Pressed) else {
        return;
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = if button.project {
            // Made on the way, as the editor's own is: a file manager sent to a
            // folder that is not there shows an error instead.
            project.map(|p| renzora_platform_api::project_plugins_dir(&p.path)).inspect(|dir| {
                let _ = std::fs::create_dir_all(dir);
            })
        } else {
            renzora_platform_api::plugins_dir()
        };
        match dir {
            Some(dir) => renzora_platform_api::reveal_in_explorer(&dir),
            None => warn!("[plugins] could not work out where the plugins folder is"),
        }
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (button.project, project);
}

/// The Trust and Move buttons.
///
/// Press **and** release, like the switch beside them and for the same reason:
/// one of these lets code run and the other moves a folder.
pub(crate) fn plugin_action_click(
    changed: Query<(Entity, &UiInteraction, &PluginAction), Changed<UiInteraction>>,
    mut armed: Local<Option<Entity>>,
    mut commands: Commands,
) {
    for (entity, interaction, button) in &changed {
        match interaction {
            UiInteraction::Pressed => *armed = Some(entity),
            UiInteraction::Hovered if *armed == Some(entity) => {
                *armed = None;
                let (key, action) = (button.key.clone(), button.action);
                #[cfg(not(target_arch = "wasm32"))]
                commands.queue(move |world: &mut World| {
                    let done = match action {
                        Action::Trust => trust_plugin(world, &key),
                        Action::Move => move_plugin(world, &key),
                        Action::Add => add_to_project(world, &key.id),
                    };
                    if let Err(e) = done {
                        renzora_log_api::console_error("Plugins", format!("{}: {e}", key.id));
                    }
                });
                #[cfg(target_arch = "wasm32")]
                let _ = (key, action, &mut commands);
            }
            _ => {
                if *armed == Some(entity) {
                    *armed = None;
                }
            }
        }
    }
}

/// Agree to run one of the project's plugins, as its source is now.
#[cfg(not(target_arch = "wasm32"))]
fn trust_plugin(world: &mut World, key: &PluginKey) -> Result<(), String> {
    let root = project_root(world)?;
    let dir = renzora_platform_api::project_plugins_dir(&root).join(&key.id);
    renzora_plugin_build::project::trust(&dir).map_err(|e| e.to_string())?;
    // Off now and on at the next start, which is what `Disabled` with the switch
    // on says.
    renzora_platform_api::record_project_plugin(world, key.id.clone(), renzora_platform_api::PluginState::Disabled);
    Ok(())
}

/// Copy a plugin installed for all projects into the open one.
#[cfg(not(target_arch = "wasm32"))]
fn add_to_project(world: &mut World, id: &str) -> Result<(), String> {
    use renzora_plugin_build::project;

    let from = renzora_platform_api::plugin_dir(id).ok_or("its folder could not be found")?;
    let to = renzora_platform_api::project_plugins_dir(&project_root(world)?).join(id);
    project::copy_source(&from, &to, false).map_err(|e| e.to_string())?;
    project::trust(&to).map_err(|e| e.to_string())?;
    // The one for all projects goes on running until the next start.
    renzora_platform_api::record_project_plugin(world, id, renzora_platform_api::PluginState::Disabled);
    Ok(())
}

/// Move a plugin from the project to the editor's own folder, or back.
#[cfg(not(target_arch = "wasm32"))]
fn move_plugin(world: &mut World, key: &PluginKey) -> Result<(), String> {
    use renzora_plugin_build::project;

    let root = project_root(world)?;
    let own = renzora_platform_api::project_plugins_dir(&root).join(&key.id);
    let shared = renzora_platform_api::plugins_dir().ok_or("the editor's plugins folder could not be found")?.join(&key.id);
    let (from, to) = if key.project { (own, shared) } else { (shared, own) };

    // Asked before the copy. Moving a plugin is not agreeing to run it, and out
    // of the project nothing would ask again.
    let trusted = !key.project || project::TrustStore::load().is_trusted(&from);
    if !trusted {
        return Err("trust this plugin before moving it out of the project".into());
    }
    project::copy_source(&from, &to, false).map_err(|e| e.to_string())?;
    project::trust(&to).map_err(|e| e.to_string())?;
    // The copy is complete and in place, so a failure here leaves two plugins
    // rather than none.
    if key.project {
        renzora_platform_api::delete_project_plugin(&root, &key.id)?;
    } else {
        renzora_platform_api::delete_plugin(&key.id)?;
    }

    // It keeps its switch and its state: the code running is the same code.
    let off = set_enabled(world, key, true);
    if off {
        set_enabled(world, &PluginKey { id: key.id.clone(), project: !key.project }, false);
    }
    if let Some(mut inventory) = world.get_resource_mut::<renzora_platform_api::PluginInventory>() {
        for entry in &mut inventory.entries {
            if entry.id == key.id && entry.project == key.project {
                entry.project = !key.project;
            }
        }
    }
    if let Some(mut updates) = world.get_resource_mut::<renzora_platform_api::PluginUpdates>() {
        for update in &mut updates.entries {
            if update.id == key.id && update.project == key.project {
                update.project = !key.project;
            }
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn project_root(world: &World) -> Result<std::path::PathBuf, String> {
    world
        .get_resource::<renzora_project_api::CurrentProject>()
        .map(|p| p.path.clone())
        .ok_or_else(|| "no project is open".to_string())
}

/// Switch a plugin on or off and save it: in `project.toml` for one of the
/// project's, so everyone who opens the project agrees, and in the user's own
/// settings otherwise. Returns whether that changed anything.
///
/// Saved immediately rather than when the page closes. The whole point of the
/// switch is what happens at the NEXT launch, and an editor that crashed before a
/// deferred save would silently discard the one instruction the user gave it.
fn set_enabled(world: &mut World, key: &PluginKey, on: bool) -> bool {
    if key.project {
        let Some(mut project) = world.get_resource_mut::<renzora_project_api::CurrentProject>() else {
            return false;
        };
        if project.config.disabled_plugins.contains(&key.id) != on {
            return false;
        }
        if on {
            project.config.disabled_plugins.retain(|id| *id != key.id);
        } else {
            project.config.disabled_plugins.push(key.id.clone());
        }
        if let Err(e) = project.save_config() {
            warn!("[plugins] could not save project.toml: {e}");
        }
        return true;
    }
    let Some(mut disabled) = world.get_resource_mut::<renzora_platform_api::DisabledPlugins>() else {
        return false;
    };
    if !disabled.set_enabled(&key.id, on) {
        return false;
    }
    if let Err(e) = renzora_project_api::save_disabled_plugins(&disabled.0) {
        warn!("[plugins] could not save the disabled-plugin list: {e}");
    }
    true
}

/// Ask before deleting a plugin.
///
/// Press **and** release on the same button, for the reason
/// [`plugin_toggle_click`] spells out at length — these sit in the same long
/// list of cards, and the consequence here is worse than a wrong toggle.
///
/// The click only opens a dialog; nothing is removed until its confirm button is
/// clicked. That is not ceremony: the directory holds the plugin's *source*, a
/// marketplace plugin is re-downloadable but a hand-written one is not, and
/// there is no undo for a `remove_dir_all`.
pub(crate) fn plugin_delete_click(
    changed: Query<(Entity, &UiInteraction, &PluginDelete), Changed<UiInteraction>>,
    mut armed: Local<Option<Entity>>,
    mut commands: Commands,
    fonts: Option<Res<EmberFonts>>,
) {
    for (entity, interaction, del) in &changed {
        match interaction {
            UiInteraction::Pressed => *armed = Some(entity),
            UiInteraction::Hovered if *armed == Some(entity) => {
                *armed = None;
                let Some(fonts) = fonts.as_ref() else {
                    continue;
                };
                // The overlay root is not kept: `plugin_delete_confirm_click`
                // closes whatever is open, the same way Escape and the backdrop
                // already do, so nothing needs to remember which one this was.
                let (_, buttons) = renzora_ui::widgets::confirm_dialog(
                    &mut commands,
                    fonts,
                    &tr("settings.plugin.delete_title"),
                    // Names the plugin and says what deleting does and does not
                    // do — it frees the disk now and changes what the next
                    // launch loads, but the running code cannot be withdrawn.
                    tr("settings.plugin.delete_body").replace("{id}", &del.key.id),
                    380.0,
                    190.0,
                    &[&tr("common.cancel"), &tr("settings.plugin.delete_confirm")],
                );
                // `confirm_dialog` accents the LAST label, which is the
                // destructive one by its own convention — and Escape, the
                // backdrop and the × all cancel, so the safe answer needs no aim.
                for (i, b) in buttons.iter().enumerate() {
                    commands.entity(*b).insert(PluginDeleteConfirm {
                        key: del.key.clone(),
                        confirm: i + 1 == buttons.len(),
                    });
                }
            }
            _ => {
                if *armed == Some(entity) {
                    *armed = None;
                }
            }
        }
    }
}

/// Carry out — or call off — a delete the dialog asked about.
///
/// A plain `Pressed` is enough here: this button exists only inside a modal the
/// user deliberately opened, so there is no long list for a stray press to
/// arrive from.
pub(crate) fn plugin_delete_confirm_click(
    q: Query<(&UiInteraction, &PluginDeleteConfirm), Changed<UiInteraction>>,
    overlays: Query<Entity, With<renzora_ui::widgets::Overlay>>,
    mut commands: Commands,
) {
    for (interaction, answer) in &q {
        if *interaction != UiInteraction::Pressed {
            continue;
        }
        if answer.confirm {
            let key = answer.key.clone();
            commands.queue(move |world: &mut World| delete_one(world, &key));
        }
        // Either way the dialog is done with. Despawning every overlay matches
        // what `overlay_dismiss` does for Escape and the backdrop — this is the
        // only one open, because it is modal.
        for overlay in &overlays {
            commands.entity(overlay).despawn();
        }
    }
}

/// The delete itself, lifted out so the click system stays about the click.
fn delete_one(world: &mut World, key: &PluginKey) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Err(e) = if key.project {
        project_root(world).and_then(|root| renzora_platform_api::delete_project_plugin(&root, &key.id))
    } else {
        renzora_platform_api::delete_plugin(&key.id)
    } {
        // Left in the inventory on failure, so the card stays and the user can
        // see the plugin is still there rather than watching it vanish from a
        // list while its directory sits on disk.
        warn!("[plugins] {e}");
        return;
    }
    // Drop the card. The grid is a reactive list over this resource, so removing
    // the entry is what makes the card go away — there is no separate refresh.
    if let Some(mut inventory) = world.get_resource_mut::<renzora_platform_api::PluginInventory>() {
        inventory.remove(&key.id, key.project);
    }
    // And forget any disable preference for it, so a plugin reinstalled later
    // under the same name does not come back mysteriously switched off.
    set_enabled(world, key, true);
    info!("[plugins] deleted `{}`; it stops loading at the next launch", key.id);
}

/// Flip a plugin on or off, and persist it.
///
/// # Why this waits for a RELEASE
///
/// Almost every click handler in the editor fires on `UiInteraction::Pressed`, and
/// for a button in a short list that is fine. This one writes a file that decides
/// what loads at the next launch, and its widgets sit in a list seventy rows
/// long — so the cost of a spurious press is not a stray click, it is an editor
/// that comes back with most of its plugins missing. That is not hypothetical:
/// the first version of this panel disabled 70 of 74 installed plugins by itself.
///
/// So a toggle needs a press **and** a release on the same switch. Anything that
/// makes a switch read `Pressed` in passing, such as a drag across the list or a
/// press leaking through a node that did not block it (UI nodes start as
/// `PASS_THROUGH`), never reaches the release half on that same entity, and is
/// dropped.
///
/// `Changed<UiInteraction>` on top of that, so a held press is one event rather
/// than one per frame.
pub(crate) fn plugin_toggle_click(
    changed: Query<(Entity, &UiInteraction, &PluginToggle), Changed<UiInteraction>>,
    mut armed: Local<Option<Entity>>,
    mut commands: Commands,
) {
    for (entity, interaction, toggle) in &changed {
        match interaction {
            // Arm. Nothing is written yet.
            UiInteraction::Pressed => *armed = Some(entity),
            // Released while still over the switch it was pressed on — a click.
            UiInteraction::Hovered if *armed == Some(entity) => {
                *armed = None;
                // The switch's own `switch_interact` has already flipped the
                // visual, so reading `Bound` here would race it. What is saved
                // is the single source of truth and the card rebuilds from it:
                // on if that was off, and off otherwise.
                let key = toggle.key.clone();
                commands.queue(move |world: &mut World| {
                    if !set_enabled(world, &key, true) {
                        set_enabled(world, &key, false);
                    }
                });
            }
            // Left the switch, or released elsewhere. Disarm rather than carry
            // the press to whatever the pointer lands on next.
            _ => {
                if *armed == Some(entity) {
                    *armed = None;
                }
            }
        }
    }
}

fn hash_str(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

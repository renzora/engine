//! My Plugin: a panel for the editor. Open it from Add Panel, under Tools.

use bevy::prelude::*;
use renzora::core::RenzoraShellExt;
use renzora::ui::font::{ui_font, EmberFonts};
use renzora::ui::panel::RegisterPanelContent;
use renzora::ui::reactive::tracked::bind_text;
use renzora::ui::theme::{rgb, text_muted, text_primary};
use renzora::ui::widgets::button;
use renzora::ui::UiInteraction;
use renzora::EditorSelection;

/// Has to be different from every other panel's, so keep the plugin's name in it.
const PANEL: &str = "my_plugin_panel";

/// What the panel shows. A label bound to it redraws when it changes.
#[derive(Resource, Default)]
struct Clicks(u32);

/// Marks the button, so its system can find it.
#[derive(Component)]
struct CountButton;

/// Builds the panel once, the first time its tab is shown. Nothing here runs
/// again: what changes later is bound.
fn build(commands: &mut Commands, fonts: &EmberFonts) -> Entity {
    let root = commands
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexStart,
            row_gap: Val::Px(8.0),
            padding: UiRect::all(Val::Px(10.0)),
            ..default()
        })
        .id();

    let selected = commands
        .spawn((Text::new(""), ui_font(&fonts.ui, 12.0), TextColor(rgb(text_primary()))))
        .id();
    bind_text(commands, selected, |rx| {
        let n = rx.get_resource::<EditorSelection>().map_or(0, |s| s.get_all().len());
        format!("{n} selected")
    });

    let count = button(commands, &fonts.ui, "Count");
    commands.entity(count).insert(CountButton);

    let clicks = commands
        .spawn((Text::new(""), ui_font(&fonts.ui, 11.0), TextColor(rgb(text_muted()))))
        .id();
    bind_text(commands, clicks, |rx| {
        format!("Clicked {} times", rx.get_resource::<Clicks>().map_or(0, |c| c.0))
    });

    commands.entity(root).add_children(&[selected, count, clicks]);
    root
}

fn count_click(
    pressed: Query<&UiInteraction, (With<CountButton>, Changed<UiInteraction>)>,
    mut clicks: ResMut<Clicks>,
) {
    if pressed.iter().any(|i| *i == UiInteraction::Pressed) {
        clicks.0 += 1;
    }
}

#[derive(Default)]
pub struct MyPlugin;

impl Plugin for MyPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Clicks>();
        // The tab, and the name and icon it has in Add Panel.
        app.register_shell_panel(PANEL, "My Plugin", "wrench", "Tools");
        // What is in it. `systems` run only while the panel is visible.
        app.register_panel_content(PANEL, true, build).systems(Update, count_click);
    }
}

// `Editor` plugins never reach the exported game.
renzora::plugin!(MyPlugin, Editor);

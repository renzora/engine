//! Built text takes the UI font: the editor's in the editor, the project's
//! Game UI Font on a game canvas.

use bevy::prelude::*;

/// Text a template built, which takes the UI font: the editor's in the editor,
/// the project's Game UI Font in a game.
///
/// Markup never names a font itself, and the text it built used to keep
/// Bevy's built-in one. So the Game UI Font setting changed every widget a
/// script spawned and none of the `<text>` in a template: a HUD came out in
/// two typefaces. [`apply_ui_font_to_markup_text`] keeps these on the current
/// UI font, including when it changes while they are on screen.
#[derive(Component)]
pub struct MarkupText;

/// Run condition for [`apply_ui_font_to_markup_text`]: markup text was built,
/// or something the font is chosen from changed (the UI fonts, the project's
/// Game UI Font setting, the project's font set). The project going away
/// shows as no change tick, hence the remembered presence.
pub(crate) fn markup_font_may_need_applying(
    fonts: Option<Res<crate::font::EmberFonts>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    registry: Option<Res<crate::font::FontRegistry>>,
    added: Query<(), Added<MarkupText>>,
    mut had_project: Local<Option<bool>>,
) -> bool {
    let came_or_went = had_project.replace(project.is_some()) != Some(project.is_some());
    came_or_went
        || !added.is_empty()
        || fonts.is_some_and(|f| f.is_changed())
        || project.is_some_and(|p| p.is_changed())
        || registry.is_some_and(|r| r.is_changed())
}

/// Give markup text its font, when it is built and whenever the font changes.
///
/// Text on a game canvas (anything under a `UiCanvas`, or under a world
/// canvas's generated root) takes the project's Game UI Font, in the editor
/// as well as in the game, so a HUD looks the same in the viewport as it will
/// when played. Everything else (the editor's own panels) takes the UI font.
pub(crate) fn apply_ui_font_to_markup_text(
    fonts: Option<Res<crate::font::EmberFonts>>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    registry: Option<Res<crate::font::FontRegistry>>,
    server: Option<Res<AssetServer>>,
    parents: Query<&ChildOf>,
    canvases: Query<(), Or<(With<crate::game_ui::UiCanvas>, With<crate::game_ui::world_panel::WorldUiRoot>)>>,
    mut texts: ParamSet<(
        Query<(Entity, &mut TextFont), Added<MarkupText>>,
        Query<(Entity, &mut TextFont), With<MarkupText>>,
    )>,
    mut game_font: Local<(Option<String>, u64, Option<bevy::text::FontSource>)>,
) {
    let Some(fonts) = fonts else { return };

    // The Game UI Font, resolved again only when the setting or the project's
    // fonts change.
    let wanted = project.as_ref().and_then(|p| p.config.ui_font.clone());
    let revision = registry.as_ref().map_or(0, |r| r.revision());
    let game_changed = wanted != game_font.0 || revision != game_font.1;
    if game_changed {
        let source = wanted.as_deref().and_then(|name| {
            registry.as_ref().and_then(|r| r.resolve(name)).or_else(|| {
                let server = server.as_ref()?;
                Some(bevy::text::FontSource::Handle(server.load(name.to_string())))
            })
        });
        *game_font = (wanted, revision, source);
    }

    let on_game_canvas = |mut e: Entity| {
        for _ in 0..256 {
            if canvases.get(e).is_ok() {
                return true;
            }
            match parents.get(e) {
                Ok(p) => e = p.parent(),
                Err(_) => return false,
            }
        }
        false
    };
    let pick = |e: Entity| match (&game_font.2, on_game_canvas(e)) {
        (Some(game), true) => game.clone(),
        _ => fonts.ui.clone(),
    };
    let set = |e: Entity, tf: &mut Mut<TextFont>| {
        let want = pick(e);
        if tf.font != want {
            tf.font = want;
        }
    };
    if fonts.is_changed() || game_changed {
        for (e, mut tf) in &mut texts.p1() {
            set(e, &mut tf);
        }
    } else {
        for (e, mut tf) in &mut texts.p0() {
            set(e, &mut tf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts(ui: &str) -> crate::font::EmberFonts {
        crate::font::EmberFonts {
            ui: bevy::text::FontSource::Family(ui.into()),
            phosphor: Handle::default(),
            mono: bevy::text::FontSource::default(),
            default_ui: bevy::text::FontSource::default(),
            default_mono: bevy::text::FontSource::default(),
        }
    }

    /// Template text takes the UI font when built, and again when it changes;
    /// text nobody built from a template keeps its own.
    #[test]
    fn markup_text_follows_the_ui_font() {
        let mut world = World::new();
        world.insert_resource(fonts("Isometra"));
        let built = world.spawn((Text::new("score"), TextFont::default(), MarkupText)).id();
        let other = world.spawn((Text::new("fps"), TextFont::default())).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_ui_font_to_markup_text);
        schedule.run(&mut world);
        assert_eq!(world.get::<TextFont>(built).unwrap().font, fonts("Isometra").ui);
        assert_eq!(world.get::<TextFont>(other).unwrap().font, bevy::text::FontSource::default());

        world.insert_resource(fonts("Inter"));
        schedule.run(&mut world);
        assert_eq!(world.get::<TextFont>(built).unwrap().font, fonts("Inter").ui);
    }

    /// Text on a game canvas takes the project's Game UI Font even where the
    /// UI font is the editor's; text elsewhere keeps the UI font.
    #[test]
    fn game_canvas_text_takes_the_game_font() {
        let mut world = World::new();
        world.insert_resource(fonts("Inter"));
        let mut project = renzora_project_api::CurrentProject {
            path: std::path::PathBuf::from("/proj"),
            config: Default::default(),
        };
        project.config.ui_font = Some("Isometra".into());
        world.insert_resource(project);
        let mut registry = crate::font::FontRegistry::default();
        registry.entries.push(crate::font::FontEntry {
            name: "Isometra".into(),
            source: bevy::text::FontSource::Family("Isometra".into()),
            origin: crate::font::FontOrigin::Project,
            path: Some("fonts/isometra/Isometra-Regular.ttf".into()),
        });
        world.insert_resource(registry);

        let canvas = world.spawn(crate::game_ui::UiCanvas::default()).id();
        let hud = world
            .spawn((Text::new("score"), TextFont::default(), MarkupText, ChildOf(canvas)))
            .id();
        let panel = world.spawn((Text::new("Inspector"), TextFont::default(), MarkupText)).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(apply_ui_font_to_markup_text);
        schedule.run(&mut world);
        assert_eq!(
            world.get::<TextFont>(hud).unwrap().font,
            bevy::text::FontSource::Family("Isometra".into())
        );
        assert_eq!(world.get::<TextFont>(panel).unwrap().font, fonts("Inter").ui);
    }
}

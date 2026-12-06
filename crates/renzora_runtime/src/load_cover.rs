//! Nothing of a loading scene is seen until it has loaded; global scenes are.
//!
//! A scene spawns in a frame and then fills in for seconds: models arrive,
//! materials resolve, the level's collider builds. The window showed all of
//! that happening, and even with a loading screen the level was visible for
//! the frame or two before the screen's own template was built.
//!
//! So while a freshly loaded scene is held
//! ([`SceneLoadWork::holding`](renzora_platform_api::SceneLoadWork::holding)),
//! every named root of it, and everything under it, is hidden, and a black
//! backdrop goes behind all UI. What stays visible is what is `Persistent`: the
//! global (autoload) scenes, which is where a loading screen belongs, since it
//! has to be there before the scene it covers and outlive it. Their UI draws
//! over the backdrop whatever its sort order, because the backdrop is the
//! lowest thing there is.
//!
//! It never writes `Visibility`. That is what scripts, the inspector and a UI
//! canvas's visibility mode own, and the canvas would turn itself visible again
//! (the same reason `editor_hidden` works this way, issue #75). It forces the
//! derived `InheritedVisibility` off instead, right after Bevy propagates it,
//! which is what drawing reads; and on release touches each root's
//! `Visibility` so Bevy recomputes the real values.
//!
//! The hold starts in the `Update` of the frame the scene loads, and this runs
//! later that frame, so the level is never drawn, not even for one frame.
//!
//! A project can opt out with `show_scene_while_loading`, for a see-through
//! loading screen that shows the level arriving. Read every frame, so turning
//! it on mid-hold releases the cover like the end of the hold does.

use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;
use renzora_scene_api::{HideInHierarchy, Persistent};

/// An engine overlay the hold leaves alone (its own backdrop, the script
/// hold's cover). Engine chrome is usually unnamed or `HideInHierarchy`, but
/// these are named, so they say so explicitly.
#[derive(Component)]
pub struct LoadCoverExempt;

pub(crate) fn register(app: &mut App) {
    app.add_systems(
        PostUpdate,
        follow_load_hold
            .run_if(resource_exists::<renzora_platform_api::SceneLoadWork>)
            .after(VisibilitySystems::VisibilityPropagate)
            .before(VisibilitySystems::CheckVisibility),
    );
}

/// The roots of the loading scene: what a scene file holds at its top level.
/// Global scenes are `Persistent`; editor and engine chrome is unnamed,
/// `HideInHierarchy` or exempt.
type SceneRoot = (
    With<Name>,
    Without<ChildOf>,
    Without<Persistent>,
    Without<HideInHierarchy>,
    Without<LoadCoverExempt>,
);

fn follow_load_hold(
    work: Res<renzora_platform_api::SceneLoadWork>,
    project: Option<Res<renzora_project_api::CurrentProject>>,
    mut commands: Commands,
    roots: Query<Entity, SceneRoot>,
    children: Query<&Children>,
    mut inherited: Query<&mut InheritedVisibility>,
    mut visibility: Query<&mut Visibility>,
    mut was_holding: Local<bool>,
    #[cfg(feature = "ui")] mut backdrop: Local<Option<Entity>>,
) {
    let shown = project.is_some_and(|p| p.config.show_scene_while_loading);
    let holding = work.holding() && !shown;
    if !holding {
        if std::mem::take(&mut *was_holding) {
            // Bevy only recomputes an entity whose `Visibility` or parent
            // changed, so the forced values would otherwise stay.
            for root in &roots {
                if let Ok(mut v) = visibility.get_mut(root) {
                    v.set_changed();
                }
            }
            #[cfg(feature = "ui")]
            if let Some(entity) = backdrop.take() {
                commands.entity(entity).try_despawn();
            }
        }
        return;
    }
    *was_holding = true;

    // Every frame of the hold: entities keep arriving under the roots (a
    // model's meshes), and Bevy recomputes any whose `Visibility` changes.
    let mut stack: Vec<Entity> = roots.iter().collect();
    while let Some(entity) = stack.pop() {
        // Compare first: writing an unchanged value still marks it changed,
        // and UI extraction re-sends every node that is.
        if let Ok(mut iv) = inherited.get_mut(entity) {
            if iv.get() {
                *iv = InheritedVisibility::HIDDEN;
            }
        }
        if let Ok(kids) = children.get(entity) {
            stack.extend(kids.iter());
        }
    }

    #[cfg(feature = "ui")]
    if backdrop.is_none() {
        *backdrop = Some(
            commands
                .spawn((
                    Name::new("load_backdrop"),
                    HideInHierarchy,
                    LoadCoverExempt,
                    Node {
                        position_type: PositionType::Absolute,
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(Color::BLACK),
                    // Under every canvas, over the 3D (UI always is). The sky
                    // and clear colour belong to the camera, not to an entity,
                    // so hiding the scene alone leaves them showing.
                    GlobalZIndex(i32::MIN),
                ))
                .id(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.init_resource::<renzora_platform_api::SceneLoadWork>()
            .add_systems(Update, follow_load_hold);
        app
    }

    fn hold(app: &mut App, on: bool) {
        app.world_mut().resource_mut::<renzora_platform_api::SceneLoadWork>().set_holding(on);
        app.update();
    }

    fn visible(app: &App, e: Entity) -> bool {
        app.world().get::<InheritedVisibility>(e).is_some_and(|v| v.get())
    }

    /// The level and everything under it is hidden while it loads; a global
    /// scene's entities are not, and `Visibility` itself is never written.
    #[test]
    fn hides_the_loading_scene_but_not_global_scenes() {
        let mut app = app();
        let level = app
            .world_mut()
            .spawn((Name::new("level"), Visibility::Inherited, InheritedVisibility::VISIBLE))
            .id();
        let part = app
            .world_mut()
            .spawn((Visibility::Inherited, InheritedVisibility::VISIBLE, ChildOf(level)))
            .id();
        let global = app
            .world_mut()
            .spawn((Name::new("loading_screen"), Visibility::Inherited, InheritedVisibility::VISIBLE, Persistent))
            .id();

        hold(&mut app, true);
        assert!(!visible(&app, level));
        assert!(!visible(&app, part), "everything under a root is hidden too");
        assert!(visible(&app, global), "a global scene stays visible");
        assert_eq!(app.world().get::<Visibility>(level), Some(&Visibility::Inherited));
    }

    /// A project that shows its scene while loading gets nothing hidden.
    #[test]
    fn a_project_can_show_the_scene_while_it_loads() {
        let mut app = app();
        let mut config = renzora_project_api::ProjectConfig::default();
        config.show_scene_while_loading = true;
        app.insert_resource(renzora_project_api::CurrentProject { path: Default::default(), config });
        let level = app
            .world_mut()
            .spawn((Name::new("level"), Visibility::Inherited, InheritedVisibility::VISIBLE))
            .id();
        hold(&mut app, true);
        assert!(visible(&app, level));
    }

    /// Releasing touches each root's `Visibility`, so Bevy's next propagation
    /// puts the real values back.
    #[test]
    fn releasing_asks_bevy_to_recompute() {
        let mut app = app();
        let level = app
            .world_mut()
            .spawn((Name::new("level"), Visibility::Inherited, InheritedVisibility::VISIBLE))
            .id();
        hold(&mut app, true);
        let before = app.world().read_change_tick();
        hold(&mut app, false);
        let ticks = app.world().entity(level).get_change_ticks::<Visibility>().expect("visibility");
        assert!(ticks.is_changed(before, app.world().read_change_tick()));
    }
}

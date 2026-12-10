//! `<for group="enemy"> ... </for>` — repeat a loop body per group member.
//!
//! The loader stamps a [`ForEach`] on the `<for>` container (a styled flex
//! node) and skips spawning its children. Each frame [`update_foreach`] finds
//! every entity in a matching [`EntityGroup`] (a shared, CSS-`class`-style label,
//! NOT the entity's unique id), and — when that set changes — rebuilds the
//! container's children: one copy of the loop body per member, with that entity
//! as the binding host. So inside the body, `{{ Health.current }}` reads the
//! entity this row was spawned for, and `{{ Name }}` its id.
//!
//! Reconciliation is coarse (rebuild the whole list when the matched *set*
//! changes). Per-entity field changes don't need a rebuild — the body's
//! `{{ }}` bindings already re-read their host's components every frame.

use bevy::prelude::*;
use crate::markup::parse::HtmlTemplate;
use renzora_scene_api::EntityGroup;

use crate::markup::loader::build_for_children;

/// Stamped on a `<for>` container. Remembers where its loop body lives in the
/// source template (handle + node path) and which group to match.
#[derive(Component)]
pub struct ForEach {
    template: Handle<HtmlTemplate>,
    node_path: Vec<u32>,
    group: String,
    /// Last matched entity set (sorted), to detect changes.
    last: Vec<Entity>,
    /// Forces a rebuild on the first run even if the set is empty.
    built_once: bool,
}

impl ForEach {
    pub fn new(template: Handle<HtmlTemplate>, node_path: Vec<u32>, group: String) -> Self {
        Self {
            template,
            node_path,
            group,
            last: Vec::new(),
            built_once: false,
        }
    }
}

fn update_foreach(
    mut commands: Commands,
    server: Res<AssetServer>,
    templates: Res<Assets<HtmlTemplate>>,
    grouped: Query<(Entity, &EntityGroup)>,
    mut fors: Query<(Entity, &mut ForEach)>,
    children_q: Query<&Children>,
    has_node: Query<(), With<Node>>,
) {
    for (container, mut fe) in &mut fors {
        if fe.group.is_empty() {
            continue;
        }

        let mut matches: Vec<Entity> = grouped
            .iter()
            .filter(|(_, g)| g.group == fe.group)
            .map(|(e, _)| e)
            .collect();
        matches.sort_by_key(|e| e.to_bits());

        if fe.built_once && matches == fe.last {
            continue;
        }

        // Set changed (or first run): clear the container's item UI and
        // rebuild one body per matched entity. Only despawn `Node`-bearing
        // children so anything non-UI under the container is left alone.
        if let Ok(kids) = children_q.get(container) {
            for child in kids.iter() {
                if has_node.get(child).is_ok() {
                    commands.entity(child).despawn();
                }
            }
        }
        for &matched in &matches {
            build_for_children(
                &mut commands,
                &server,
                &templates,
                &fe.template,
                &fe.node_path,
                matched,
                container,
            );
        }
        fe.last = matches;
        fe.built_once = true;
    }
}

/// Stamped on a `<for>` that is a scene node. Its scene children are the loop
/// body, as entities rather than as markup inside a template.
///
/// Those children are the design: in the editor they are what you select, move
/// and restyle, so there they are shown once and nothing is repeated. In a game
/// they are hidden and one generated copy is built per group member, exactly
/// as a template `<for>` does. The generated rows carry no markup, so they are
/// never saved and never shown in the hierarchy.
///
/// This cannot reuse [`ForEach`]: that one finds its body in a template file
/// and clears the container's `Node` children before each rebuild, and a scene
/// `<for>`'s `Node` children are the user's own entities.
#[derive(Component)]
pub struct SceneForEach {
    group: String,
    /// The body as a template, written from the children the first time rows
    /// are built. Kept so a later change of the matched set does not have to
    /// write it again.
    body: Option<Handle<HtmlTemplate>>,
    last: Vec<Entity>,
    built_once: bool,
}

impl SceneForEach {
    pub fn new(group: String) -> Self {
        Self { group, body: None, last: Vec::new(), built_once: false }
    }
}

/// Fill every scene `<for>` with one row per member of its group. Games only.
fn update_scene_foreach(world: &mut World) {
    use crate::game_ui::components::UiMarkup;

    if world.get_resource::<renzora_project_api::EditorSession>().is_some_and(|s| s.is_editor()) {
        return;
    }
    let mut fors = world.query::<(Entity, &SceneForEach)>();
    let pending: Vec<(Entity, Vec<Entity>)> = fors
        .iter(world)
        .filter(|(_, fe)| !fe.group.is_empty())
        .filter_map(|(entity, fe)| {
            let mut groups = world.try_query::<(Entity, &EntityGroup)>()?;
            let mut matches: Vec<Entity> =
                groups.iter(world).filter(|(_, g)| g.group == fe.group).map(|(e, _)| e).collect();
            matches.sort_by_key(|e| e.to_bits());
            (!fe.built_once || matches != fe.last).then_some((entity, matches))
        })
        .collect();

    for (container, matches) in pending {
        let kids: Vec<Entity> = world.get::<Children>(container).map(|k| k.to_vec()).unwrap_or_default();
        let (body_nodes, rows): (Vec<Entity>, Vec<Entity>) =
            kids.into_iter().filter(|k| world.get::<Node>(*k).is_some()).partition(|k| world.get::<UiMarkup>(*k).is_some());

        let body = match world.get::<SceneForEach>(container).and_then(|fe| fe.body.clone()) {
            Some(handle) => handle,
            None => {
                let html = crate::markup::scene_node::loop_body_html(world, container);
                let parsed = crate::markup::scene_node::parse_html(&html, world.resource::<AssetServer>());
                let template = match parsed {
                    Ok(t) => t,
                    Err(err) => {
                        warn!("renzora_ember: the body of the <for> on {container} does not parse: {err}");
                        if let Some(mut fe) = world.get_mut::<SceneForEach>(container) {
                            fe.built_once = true;
                            fe.last = matches;
                        }
                        continue;
                    }
                };
                world.resource_mut::<Assets<HtmlTemplate>>().add(template)
            }
        };

        for row in rows {
            world.entity_mut(row).despawn();
        }
        // Hidden with `display: none`, not despawned and not `Visibility`: they
        // are the scene's entities, and a hidden-but-laid-out body would still
        // push the rows along.
        for node in body_nodes {
            if let Some(mut n) = world.get_mut::<Node>(node) {
                n.display = Display::None;
            }
        }

        let mut queue = bevy::ecs::world::CommandQueue::default();
        {
            let server = world.resource::<AssetServer>();
            let templates = world.resource::<Assets<HtmlTemplate>>();
            let mut commands = Commands::new(&mut queue, world);
            for &matched in &matches {
                // `[]`: the body template's root is the `<for>` that wraps it.
                build_for_children(&mut commands, server, templates, &body, &[], matched, container);
            }
        }
        queue.apply(world);

        if let Some(mut fe) = world.get_mut::<SceneForEach>(container) {
            fe.body = Some(body);
            fe.last = matches;
            fe.built_once = true;
        }
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (
            update_foreach.run_if(any_with_component::<ForEach>),
            update_scene_foreach.run_if(any_with_component::<SceneForEach>),
        ),
    );
}

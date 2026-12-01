//! Turning an object on an isometric map.
//!
//! A free rotation is meaningless there: tilting an isometric sprite by some
//! angle takes it off the grid it was drawn for. Isometric packs instead draw
//! each facing as its own image, named alike with a letter for the view
//! (`Chair_3_A_Tile.png`, `Chair_3_B_Tile.png`, ... or `Sofa_1_A.png` to
//! `Sofa_1_C.png`). So while the viewport grid is isometric, the selection's
//! rotate handle turns the object to the next facing the pack has, round in
//! order, and mirrors it when the pack drew only one (the usual way a
//! two-view pack makes the other side).

use std::path::Path;

use bevy::prelude::*;

use renzora_project_api::CurrentProject;
use renzora_scene_api::{SpriteImagePath, SpriteLook};

/// The entity the rotate handle asked to turn this frame; set by the 2D
/// picker, which is at Bevy's parameter limit and has no world access.
#[derive(Resource, Default)]
pub struct IsoTurnRequest(pub Option<Entity>);

/// The facing letters a pack names its views with, in turning order.
const FACINGS: [char; 4] = ['A', 'B', 'C', 'D'];

/// Split a file stem into the text before and after its facing letter:
/// `Chair_3_B_Tile` is `("Chair_3_", 'B', "_Tile")`. The letter has to stand on
/// its own between underscores (or end the name), so `Bed_A_4`'s `A` counts
/// and a name that merely contains a capital does not.
fn split_facing(stem: &str) -> Option<(String, char, String)> {
    let parts: Vec<&str> = stem.split('_').collect();
    // The last standalone facing letter wins: it is the one closest to the
    // variant suffix (`GChair_9_A`).
    let at = parts.iter().rposition(|p| p.len() == 1 && FACINGS.contains(&p.chars().next().unwrap_or(' ')))?;
    if at == 0 {
        return None;
    }
    let before = format!("{}_", parts[..at].join("_"));
    let after = if at + 1 < parts.len() { format!("_{}", parts[at + 1..].join("_")) } else { String::new() };
    Some((before, parts[at].chars().next()?, after))
}

/// The next facing's image path after `path`, among the files that exist.
/// `exists` is asked about project-relative paths.
pub(crate) fn next_facing(path: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    let p = Path::new(path);
    let stem = p.file_stem()?.to_str()?;
    let ext = p.extension().and_then(|e| e.to_str()).map(|e| format!(".{e}")).unwrap_or_default();
    let dir = path.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
    let (before, letter, after) = split_facing(stem)?;
    let start = FACINGS.iter().position(|c| *c == letter)?;
    (1..FACINGS.len())
        .map(|i| FACINGS[(start + i) % FACINGS.len()])
        .map(|c| format!("{dir}{before}{c}{after}{ext}"))
        .find(|candidate| exists(candidate))
}

/// Carry out a turn the rotate handle asked for: the next facing's image when
/// the pack has one, otherwise a mirror. One undo step either way.
pub fn apply_iso_turn(world: &mut World) {
    let Some(entity) = world.get_resource_mut::<IsoTurnRequest>().and_then(|mut r| r.0.take()) else {
        return;
    };
    let current = world.get::<SpriteImagePath>(entity).map(|p| p.0.clone());
    let next = current.as_deref().and_then(|path| {
        let project = world.get_resource::<CurrentProject>()?;
        next_facing(path, |candidate| project.resolve_path(candidate).is_file())
    });
    if let Some(next) = next {
        let before = world.get::<SpriteImagePath>(entity).cloned();
        // Inserted, so the image-path observer binds the new picture.
        world.entity_mut(entity).insert(SpriteImagePath(next));
        renzora_undo::record_component_change(world, entity, before, "Turn", None);
        return;
    }
    let before = world.get::<SpriteLook>(entity).copied();
    let mut look = before.unwrap_or_default();
    look.flip_x = !look.flip_x;
    world.entity_mut(entity).insert(look);
    renzora_undo::record_component_change(world, entity, before, "Turn", None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_facing_letter_is_found_between_underscores() {
        assert_eq!(split_facing("Chair_3_B_Tile"), Some(("Chair_3_".into(), 'B', "_Tile".into())));
        assert_eq!(split_facing("GChair_9_A"), Some(("GChair_9_".into(), 'A', String::new())));
        assert_eq!(split_facing("Night_Table_Tile"), None);
        assert_eq!(split_facing("Bed"), None);
    }

    #[test]
    fn turning_steps_to_the_next_facing_that_exists() {
        let have = ["art/Sofa_1_A.png", "art/Sofa_1_B.png", "art/Sofa_1_C.png"];
        let exists = |p: &str| have.contains(&p);
        assert_eq!(next_facing("art/Sofa_1_A.png", exists).as_deref(), Some("art/Sofa_1_B.png"));
        // No D: C wraps round to A.
        assert_eq!(next_facing("art/Sofa_1_C.png", exists).as_deref(), Some("art/Sofa_1_A.png"));
    }

    #[test]
    fn an_object_with_one_view_has_no_next_facing() {
        assert_eq!(next_facing("art/Chair_3_A_Tile.png", |_| false), None);
        assert_eq!(next_facing("art/Plant_2.png", |_| true), None);
    }
}

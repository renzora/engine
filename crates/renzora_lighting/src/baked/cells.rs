//! Where each baked cascade's box stands, when it is drawn again, and what is
//! drawn into each cascade this frame.

use std::sync::{Arc, Mutex};

use bevy::camera::visibility::{SetViewVisibility, ViewVisibility};
use bevy::light::cascade::Cascade;
use bevy::light::{CascadeShadowConfig, Cascades, DirectionalLightShadowMap};
use bevy::prelude::*;
use renzora_scene_api::IsolatedCamera;

use super::casters::{Caster, Casters};
use super::seen::Seen;
use super::CasterCulling;
use crate::Sun;

/// Room to walk before a new box is needed, as a share of the distance the box
/// has to cover. More means fewer bakes and coarser shadows: the room is paid
/// for in texels.
const ROOM: f32 = 0.2;
/// The least room, in metres, so a short cascade is not redrawn every step.
const LEAST_ROOM: f32 = 4.0;
/// How much of the room to use up before drawing the next box. The rest is
/// what the camera may cross while that is being drawn.
const REDRAW_AT: f32 = 0.6;
/// How long the sun must hold still before it is worth baking.
const SUN_SETTLE_SECONDS: f32 = 0.5;
/// The least time between two bakes of one cascade because something in it
/// moved. Its old shadow lingers for that long, so it is short; without it a
/// row of falling crates would bake every frame.
const OUTDATED_SECONDS: f32 = 0.5;
/// Casters that came to rest are correct either way, only slower to draw, so
/// they wait: this many are folded in soon, fewer eventually.
const MANY_SETTLED: usize = 32;
const SETTLED_SOON_SECONDS: f32 = 3.0;
const SETTLED_LATE_SECONDS: f32 = 15.0;
/// How long textures must have stopped arriving before a bake made without
/// them is made again.
const TEXTURE_SECONDS: f32 = 2.0;

/// Identifies one bake, across both worlds.
pub(super) type CellId = u64;

/// One baked box.
#[derive(Clone)]
pub(super) struct Cell {
    pub id: CellId,
    /// The bit that marks the casters drawn in it.
    bit: u64,
    pub cascade: Cascade,
    rotation: Quat,
    center: Vec3,
    radius: f32,
    /// Shadow map size it was made for.
    pub texels: u32,
    asked_at: f32,
    pub casters: Arc<[Entity]>,
}

impl Cell {
    /// Whether every shadow a camera at `eye` can see, `reach` metres in any
    /// direction, is inside.
    fn covers(&self, eye: Vec3, reach: f32) -> bool {
        self.center.distance(eye) + reach <= self.radius
    }

    fn fits(&self, rotation: Quat, texels: u32) -> bool {
        self.rotation == rotation && self.texels == texels
    }

    fn nearly_left(&self, eye: Vec3, reach: f32) -> bool {
        self.center.distance(eye) > REDRAW_AT * (self.radius - reach)
    }
}

/// A light, a camera and one cascade between them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Key {
    pub light: Entity,
    pub camera: Entity,
    pub cascade: u32,
}

struct Slot {
    key: Key,
    current: Option<Cell>,
    next: Option<Cell>,
    rotation: Quat,
    sun_moved_at: f32,
    /// Touched by the planner this frame. A camera that has stopped drawing
    /// (the editor's viewport while nothing changes) keeps its bakes.
    live: bool,
    /// What is drawn into this cascade this frame, on top of `current`.
    casters: Vec<Entity>,
}

/// What the render world needs to know of one cascade this frame.
pub(super) struct PlannedCascade<'a> {
    pub key: Key,
    pub current: Option<CellId>,
    pub next: Option<&'a Cell>,
    pub casters: &'a [Entity],
}

#[derive(Resource, Default)]
pub(super) struct ShadowPlan {
    slots: Vec<Slot>,
    last_id: CellId,
    bits: u64,
}

impl ShadowPlan {
    pub fn cascades(&self) -> impl Iterator<Item = PlannedCascade<'_>> {
        self.slots.iter().filter(|s| s.live).map(|s| PlannedCascade {
            key: s.key,
            current: s.current.as_ref().map(|c| c.id),
            next: s.next.as_ref(),
            casters: &s.casters,
        })
    }

    /// Every bake that is or will be shown, so its texture must be kept.
    pub fn bakes(&self) -> impl Iterator<Item = CellId> + '_ {
        self.slots.iter().flat_map(|s| s.current.iter().chain(&s.next)).map(|c| c.id)
    }

    fn free(&mut self, cell: Cell, casters: &mut Casters) {
        casters.release(cell.bit);
        self.bits &= !cell.bit;
    }

    /// Put finished bakes into use.
    fn finish(&mut self, finished: Vec<(CellId, Vec<Entity>)>, casters: &mut Casters) {
        for (id, missing) in finished {
            let Some(slot) = self
                .slots
                .iter_mut()
                .find(|s| s.next.as_ref().is_some_and(|n| n.id == id))
            else {
                continue;
            };
            let Some(cell) = slot.next.take() else { continue };
            let old = slot.current.take();
            for &entity in cell.casters.iter() {
                match casters.get_mut(entity) {
                    // Changed since the bake was asked for, so what was drawn
                    // may already be wrong.
                    Some(c) if c.changed_at > cell.asked_at => casters.outdated |= cell.bit,
                    None => casters.outdated |= cell.bit,
                    Some(c) => c.baked |= cell.bit,
                }
            }
            for entity in missing {
                if let Some(c) = casters.get_mut(entity) {
                    c.baked &= !cell.bit;
                }
            }
            slot.current = Some(cell);
            if let Some(old) = old {
                self.free(old, casters);
            }
        }
    }
}

/// Bakes the render world has drawn, with the casters it could not draw (a
/// mesh or material that never loaded). Shared rather than sent, because the
/// render world has no other way back.
#[derive(Resource, Clone, Default)]
pub(super) struct FinishedBakes(pub Arc<Mutex<Vec<(CellId, Vec<Entity>)>>>);

/// Decide this frame's cascades, before Bevy derives its culling from them.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn plan_shadows(
    time: Res<Time<Real>>,
    shadow_map: Res<DirectionalLightShadowMap>,
    finished: Res<FinishedBakes>,
    culling: Res<CasterCulling>,
    mut plan: ResMut<ShadowPlan>,
    mut casters: ResMut<Casters>,
    mut suns: Query<(Entity, &Sun, &DirectionalLight, &GlobalTransform, &CascadeShadowConfig, &mut Cascades)>,
    cameras: Query<(&GlobalTransform, &Projection), (With<Camera3d>, Without<IsolatedCamera>)>,
) {
    let now = time.elapsed_secs();
    let texels = shadow_map.size as u32;
    let plan = &mut *plan;
    let casters = &mut *casters;

    let done = finished.0.lock().map(|mut f| std::mem::take(&mut *f)).unwrap_or_default();
    plan.finish(done, casters);
    for slot in &mut plan.slots {
        slot.live = false;
    }

    for (light, sun, directional, transform, config, mut cascades) in &mut suns {
        if !culling.plans(sun, directional) {
            continue;
        }
        let rotation = transform.rotation();
        // Sorted, so the same cascade is baked first whatever order the map
        // happens to be in.
        let mut views: Vec<Entity> = cascades.cascades.keys().copied().collect();
        views.sort_unstable();
        for camera in views {
            let Ok((eye, projection)) = cameras.get(camera) else {
                continue;
            };
            let Some(view_cascades) = cascades.cascades.get_mut(&camera) else {
                continue;
            };
            for (i, cascade) in view_cascades.iter_mut().enumerate() {
                let key = Key { light, camera, cascade: i as u32 };
                let near = if i == 0 {
                    config.minimum_distance
                } else {
                    config.bounds[i - 1] * (1.0 - config.overlap_proportion)
                };
                // How far from the camera the farthest corner of this slice is,
                // whichever way it looks.
                let reach = projection
                    .get_frustum_corners(-near, -config.bounds[i])
                    .iter()
                    .map(|c| c.length())
                    .fold(0.0, f32::max);
                let seen = culling
                    .0
                    .then(|| Seen::new(eye, projection, near, config.bounds[i], transform.forward().into(), cascade.texel_size));
                let view = View { key, eye: eye.translation(), reach, rotation, texels, now, seen };
                plan.step(view, sun.baked_shadows && i > 0, cascade, casters);
            }
        }
    }
    plan.drop_dead_slots(casters, |key| {
        cameras.contains(key.camera)
            && suns
                .get(key.light)
                .is_ok_and(|(_, sun, light, _, config, _)| {
                    culling.plans(sun, light) && (key.cascade as usize) < config.bounds.len()
                })
    });
}

/// One cascade's inputs this frame.
#[derive(Clone, Copy)]
struct View {
    key: Key,
    eye: Vec3,
    reach: f32,
    rotation: Quat,
    texels: u32,
    now: f32,
    /// The slice of the view this cascade shades. `None` to keep every caster
    /// in the box.
    seen: Option<Seen>,
}

impl ShadowPlan {
    fn step(&mut self, view: View, baked: bool, cascade: &mut Cascade, casters: &mut Casters) {
        let View { key, eye, reach, rotation, texels, now, seen } = view;
        let index = self.slots.iter().position(|s| s.key == key).unwrap_or_else(|| {
            self.slots.push(Slot {
                key,
                current: None,
                next: None,
                rotation,
                sun_moved_at: f32::NEG_INFINITY,
                live: true,
                casters: Vec::new(),
            });
            self.slots.len() - 1
        });
        let slot = &mut self.slots[index];
        slot.live = true;
        if slot.rotation != rotation {
            slot.rotation = rotation;
            slot.sun_moved_at = now;
        }

        // A bake that no longer covers what is seen, or was made for another
        // sun, is worse than none. So is any once baking is switched off.
        let useless = |c: &mut Cell| !baked || !c.fits(rotation, texels) || !c.covers(eye, reach);
        let dropped = [slot.current.take_if(useless), slot.next.take_if(useless)];
        for cell in dropped.into_iter().flatten() {
            self.free(cell, casters);
        }

        let slot = &mut self.slots[index];
        let shown_bit = slot.current.as_ref().map_or(0, |c| c.bit);
        if let Some(cell) = &slot.current {
            *cascade = cell.cascade.clone();
        }
        let shadow_box = ShadowBox::new(cascade);
        slot.casters.clear();
        let mut settled = 0;
        for caster in &casters.list {
            if caster.casts && caster.baked & shown_bit == 0 && shadow_box.holds(caster) {
                // Counted seen or not: a bake is for wherever the camera turns
                // next, and must not wait for it to look.
                settled += usize::from(caster.settled(now));
                if seen.as_ref().is_none_or(|s| s.is_shaded_by(caster)) {
                    slot.casters.push(caster.entity);
                }
            }
        }
        slot.casters.sort_unstable();

        if !baked || now - slot.sun_moved_at < SUN_SETTLE_SECONDS {
            return;
        }
        let wanted = match &slot.current {
            // Nothing has settled while a level loads; there would be nothing
            // to put in it.
            None => settled > 0,
            Some(cell) => {
                let age = now - cell.asked_at;
                cell.nearly_left(eye, reach)
                    || (casters.outdated & cell.bit != 0 && age >= OUTDATED_SECONDS)
                    || (settled >= MANY_SETTLED && age >= SETTLED_SOON_SECONDS)
                    || (settled > 0 && age >= SETTLED_LATE_SECONDS)
                    || (casters.texture_at > cell.asked_at && now - casters.texture_at >= TEXTURE_SECONDS)
            }
        };
        // One at a time: each is a whole cascade drawn again, and four of them
        // in one frame is a hitch.
        if wanted && self.slots.iter().all(|s| s.next.is_none()) {
            self.ask_for_bake(index, view, casters);
        }
    }

    fn ask_for_bake(&mut self, index: usize, view: View, casters: &Casters) {
        // A bit each, so 64 at once. Past that (a dozen cameras) the rest
        // simply stay live.
        let bit = !self.bits & self.bits.wrapping_add(1);
        if bit == 0 {
            return;
        }
        let radius = (view.reach + (view.reach * ROOM).max(LEAST_ROOM)).ceil();
        let cascade = boxed_cascade(view.rotation, view.eye, radius, view.texels);
        let shadow_box = ShadowBox::new(&cascade);
        let mut drawn: Vec<Entity> = casters
            .list
            .iter()
            .filter(|c| c.settled(view.now) && shadow_box.holds(c))
            .map(|c| c.entity)
            .collect();
        drawn.sort_unstable();
        self.bits |= bit;
        self.last_id += 1;
        self.slots[index].next = Some(Cell {
            id: self.last_id,
            bit,
            cascade,
            rotation: view.rotation,
            center: view.eye,
            radius,
            texels: view.texels,
            asked_at: view.now,
            casters: drawn.into(),
        });
    }

    fn drop_dead_slots(&mut self, casters: &mut Casters, alive: impl Fn(&Key) -> bool) {
        let mut dropped = Vec::new();
        self.slots.retain_mut(|slot| {
            let keep = slot.live || alive(&slot.key);
            if !keep {
                dropped.extend(slot.current.take());
                dropped.extend(slot.next.take());
            }
            keep
        });
        for cell in dropped {
            self.free(cell, casters);
        }
    }
}

/// A cascade that does not depend on where the camera looks: a cube of the
/// world, square to the light, `radius` metres each way from `center`.
///
/// Built the way Bevy builds its own (`calculate_cascade`), whose notes explain
/// the order things are done in: the box is placed on whole texels and the
/// inverse is written out rather than computed, or shadow edges would crawl.
fn boxed_cascade(rotation: Quat, center: Vec3, radius: f32, texels: u32) -> Cascade {
    let world_from_light = Mat4::from_quat(rotation);
    let light_from_world = world_from_light.transpose();
    let diameter = 2.0 * radius;
    let texel_size = diameter / texels as f32;
    let center = light_from_world.transform_point3(center);
    let near = Vec3::new(
        (center.x / texel_size).floor() * texel_size,
        (center.y / texel_size).floor() * texel_size,
        // The light looks down -Z, so the near plane is the high side.
        center.z + radius,
    );
    let cascade_from_world = Mat4::from_cols(
        light_from_world.x_axis,
        light_from_world.y_axis,
        light_from_world.z_axis,
        (-near).extend(1.0),
    );
    let clip_from_cascade = Mat4::from_cols(
        Vec4::new(1.0 / radius, 0.0, 0.0, 0.0),
        Vec4::new(0.0, 1.0 / radius, 0.0, 0.0),
        Vec4::new(0.0, 0.0, 1.0 / diameter, 0.0),
        Vec4::new(0.0, 0.0, 1.0, 1.0),
    );
    Cascade {
        world_from_cascade: Mat4::from_cols(
            world_from_light.x_axis,
            world_from_light.y_axis,
            world_from_light.z_axis,
            world_from_light * near.extend(1.0),
        ),
        clip_from_cascade,
        clip_from_world: clip_from_cascade * cascade_from_world,
        texel_size,
    }
}

/// The part of the world whose casters matter to a cascade: its box, open
/// toward the light, since what stands between the box and the sun shades it.
struct ShadowBox {
    clip_from_world: Mat4,
    /// How far one metre is in clip space, across and along the light.
    scale: Vec2,
}

impl ShadowBox {
    fn new(cascade: &Cascade) -> Self {
        Self {
            clip_from_world: cascade.clip_from_world,
            scale: Vec2::new(cascade.clip_from_cascade.x_axis.x, cascade.clip_from_cascade.z_axis.z),
        }
    }

    fn holds(&self, caster: &Caster) -> bool {
        caster.everywhere || self.touches(caster.center, caster.radius)
    }

    fn touches(&self, center: Vec3, radius: f32) -> bool {
        // Orthographic, so there is no perspective divide.
        let p = self.clip_from_world.transform_point3(center);
        let across = 1.0 + radius * self.scale.x;
        // Reverse Z: the far side of the box is 0.
        p.x.abs() <= across && p.y.abs() <= across && p.z >= -radius * self.scale.y
    }
}

/// Mark the casters of a bake as visible, so they reach the render world.
///
/// Virtual geometry and skinned meshes are extracted only when some view sees
/// them, and the box being baked reaches past every cascade in use.
pub(super) fn show_what_is_being_baked(plan: Res<ShadowPlan>, mut visibility: Query<&mut ViewVisibility>) {
    for cell in plan.slots.iter().filter(|s| s.live).filter_map(|s| s.next.as_ref()) {
        for &entity in cell.casters.iter() {
            if let Ok(mut visibility) = visibility.get_mut(entity) {
                visibility.set_visible();
            }
        }
    }
}

/// Let everything go once no sun casts through our lists. The caster list goes too: it
/// is kept up by watching for changes, and no one is watching now.
pub(super) fn forget_shadows(mut plan: ResMut<ShadowPlan>, mut casters: ResMut<Casters>) {
    if !plan.slots.is_empty() || !casters.list.is_empty() {
        let last_id = plan.last_id;
        // Ids stay unique, so a bake finishing late is not taken for a new one.
        *plan = ShadowPlan { last_id, ..default() };
        *casters = Casters::default();
    }
}

#[cfg(test)]
mod tests {
    use super::super::casters::caster_at;
    use super::*;

    const TEXELS: u32 = 2048;

    fn entity(i: u32) -> Entity {
        Entity::from_raw_u32(i).unwrap()
    }

    fn sun() -> Quat {
        Transform::default().looking_to(Vec3::new(0.4, -1.0, 0.3), Vec3::Y).rotation
    }

    fn view(eye: Vec3, now: f32) -> View {
        View {
            key: Key { light: entity(1000), camera: entity(1001), cascade: 1 },
            eye,
            reach: 30.0,
            rotation: sun(),
            texels: TEXELS,
            now,
            seen: None,
        }
    }

    /// What Bevy would have fitted this frame; any box will do.
    fn fitted(eye: Vec3) -> Cascade {
        boxed_cascade(sun(), eye, 25.0, TEXELS)
    }

    fn scene(n: u32) -> Casters {
        let mut casters = Casters::default();
        for i in 1..=n {
            casters.update(0.0, caster_at(entity(i), Vec3::new(i as f32, 0.0, 0.0), 0.5));
        }
        casters
    }

    fn step(plan: &mut ShadowPlan, casters: &mut Casters, view: View) -> Cascade {
        let mut cascade = fitted(view.eye);
        plan.step(view, true, &mut cascade, casters);
        cascade
    }

    fn finish_next(plan: &mut ShadowPlan, casters: &mut Casters) -> CellId {
        let id = plan.slots[0].next.as_ref().expect("a bake was asked for").id;
        plan.finish(vec![(id, vec![])], casters);
        id
    }

    #[test]
    fn a_boxed_cascade_holds_its_whole_sphere_whatever_the_sun() {
        let eye = Vec3::new(12.3, 4.5, -67.8);
        for rotation in [Quat::IDENTITY, sun(), Quat::from_rotation_y(2.0)] {
            let c = boxed_cascade(rotation, eye, 40.0, TEXELS);
            for dir in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::ONE.normalize()] {
                for sign in [1.0, -1.0] {
                    let p = c.clip_from_world.project_point3(eye + dir * sign * 39.9);
                    assert!(p.x.abs() <= 1.0 && p.y.abs() <= 1.0 && (0.0..=1.0).contains(&p.z), "{p}");
                }
            }
            // Reverse Z: nearer the sun is a greater depth.
            let light = rotation * Vec3::NEG_Z;
            let toward = c.clip_from_world.project_point3(eye - light).z;
            assert!(toward > c.clip_from_world.project_point3(eye + light).z);
            // The two ways round are each other's inverse.
            let world = c.world_from_cascade * c.clip_from_cascade.inverse();
            assert!((world * c.clip_from_world).abs_diff_eq(Mat4::IDENTITY, 1e-3));
        }
    }

    #[test]
    fn casters_between_the_box_and_the_sun_count_and_ones_behind_it_do_not() {
        let b = ShadowBox::new(&boxed_cascade(sun(), Vec3::ZERO, 10.0, TEXELS));
        let light = sun() * Vec3::NEG_Z;
        assert!(b.touches(Vec3::ZERO, 0.5));
        assert!(b.touches(-light * 500.0, 0.5));
        assert!(!b.touches(light * 20.0, 0.5));
        assert!(!b.touches(sun() * Vec3::X * 12.0, 0.5));
        assert!(b.touches(sun() * Vec3::X * 12.0, 3.0), "it reaches in");
        assert!(b.touches(Vec3::ONE * 1e4, f32::INFINITY), "bounds not known yet");
    }

    #[test]
    fn still_casters_leave_the_live_list_once_baked() {
        let (mut plan, mut casters) = (ShadowPlan::default(), scene(5));
        step(&mut plan, &mut casters, view(Vec3::ZERO, 1.0));
        assert!(plan.slots[0].next.is_none(), "nothing has settled");
        assert_eq!(plan.slots[0].casters.len(), 5);

        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.0));
        assert_eq!(plan.slots[0].casters.len(), 5, "live until the bake is drawn");
        finish_next(&mut plan, &mut casters);

        let cascade = step(&mut plan, &mut casters, view(Vec3::X, 4.1));
        assert!(plan.slots[0].casters.is_empty());
        let cell = plan.slots[0].current.as_ref().unwrap();
        assert_eq!(cascade.clip_from_world, cell.cascade.clip_from_world);
        assert!(plan.slots[0].next.is_none(), "a step to the side needs no new one");
    }

    #[test]
    fn a_moved_caster_is_drawn_live_at_once_and_baked_out_soon() {
        let (mut plan, mut casters) = (ShadowPlan::default(), scene(5));
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.0));
        finish_next(&mut plan, &mut casters);

        casters.update(4.2, caster_at(entity(3), Vec3::Y, 0.5));
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.2));
        assert_eq!(plan.slots[0].casters, vec![entity(3)]);
        assert!(plan.slots[0].next.is_none(), "too soon after the last");
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.6));
        let next = plan.slots[0].next.as_ref().unwrap();
        assert!(!next.casters.contains(&entity(3)));
        assert_eq!(next.casters.len(), 4);
    }

    /// Moved between asking for the bake and it being drawn: the picture may
    /// hold it in either place.
    #[test]
    fn a_caster_that_moves_while_being_baked_makes_the_bake_outdated() {
        let (mut plan, mut casters) = (ShadowPlan::default(), scene(5));
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.0));
        casters.update(4.05, caster_at(entity(3), Vec3::Y, 0.5));
        casters.remove(entity(4));
        finish_next(&mut plan, &mut casters);
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.1));
        assert_eq!(plan.slots[0].casters, vec![entity(3)]);
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.6));
        assert_eq!(plan.slots[0].next.as_ref().unwrap().casters.len(), 3);
    }

    #[test]
    fn what_could_not_be_drawn_stays_live() {
        let (mut plan, mut casters) = (ShadowPlan::default(), scene(5));
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.0));
        let id = plan.slots[0].next.as_ref().unwrap().id;
        plan.finish(vec![(id, vec![entity(2)])], &mut casters);
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.1));
        assert_eq!(plan.slots[0].casters, vec![entity(2)]);
    }

    #[test]
    fn the_next_box_is_ready_before_the_last_runs_out() {
        let (mut plan, mut casters) = (ShadowPlan::default(), scene(5));
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.0));
        let first = finish_next(&mut plan, &mut casters);
        // Half the room of 6 m, then most of it.
        step(&mut plan, &mut casters, view(Vec3::X * 3.0, 5.0));
        assert!(plan.slots[0].next.is_none());
        step(&mut plan, &mut casters, view(Vec3::X * 4.5, 5.2));
        assert!(plan.slots[0].next.is_some());
        assert_eq!(plan.slots[0].current.as_ref().unwrap().id, first, "still the old one");
        let second = finish_next(&mut plan, &mut casters);
        assert_ne!(first, second);
        step(&mut plan, &mut casters, view(Vec3::X * 4.5, 5.3));
        assert!(plan.slots[0].casters.is_empty());
        assert_eq!(plan.bits.count_ones(), 1, "the old one's bit was given back");
    }

    #[test]
    fn a_jump_or_a_moving_sun_falls_back_to_live_shadows() {
        let (mut plan, mut casters) = (ShadowPlan::default(), scene(5));
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.0));
        finish_next(&mut plan, &mut casters);
        let far = Vec3::X * 20.0;
        let cascade = step(&mut plan, &mut casters, view(far, 5.0));
        assert!(plan.slots[0].current.is_none());
        assert_eq!(cascade.clip_from_world, fitted(far).clip_from_world, "Bevy's own");
        assert_eq!(plan.slots[0].casters.len(), 5);

        finish_next(&mut plan, &mut casters);
        for i in 0..20 {
            let now = 6.0 + i as f32 * 0.1;
            let rotation = sun() * Quat::from_rotation_y(0.001 * (i + 1) as f32);
            step(&mut plan, &mut casters, View { rotation, ..view(far, now) });
            assert!(plan.slots[0].current.is_none() && plan.slots[0].next.is_none());
            assert_eq!(plan.slots[0].casters.len(), 5);
        }
    }

    #[test]
    fn only_one_cascade_is_baked_at_a_time() {
        let (mut plan, mut casters) = (ShadowPlan::default(), scene(5));
        let v = view(Vec3::ZERO, 4.0);
        for cascade in 1..4 {
            step(&mut plan, &mut casters, View { key: Key { cascade, ..v.key }, ..v });
        }
        assert_eq!(plan.slots.iter().filter(|s| s.next.is_some()).count(), 1);
    }

    #[test]
    fn a_despawned_camera_gives_its_bakes_back() {
        let (mut plan, mut casters) = (ShadowPlan::default(), scene(5));
        step(&mut plan, &mut casters, view(Vec3::ZERO, 4.0));
        finish_next(&mut plan, &mut casters);
        plan.slots[0].live = false;
        plan.drop_dead_slots(&mut casters, |_| true);
        assert_eq!(plan.slots.len(), 1, "only paused");
        plan.drop_dead_slots(&mut casters, |_| false);
        assert!(plan.slots.is_empty());
        assert_eq!(plan.bits, 0);
        assert!(casters.list.iter().all(|c| c.baked == 0));
    }
}

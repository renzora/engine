//! The instance list `scene::prepare` puts on the GPU, built on the CPU alone
//! so it can be tested (and timed) without a graphics card.
//!
//! A frame changes the list in one of three ways, cheapest first. Nothing
//! changed: it is kept. The same instances were extracted and some of them
//! moved, which is most frames of a game whose camera holds still while
//! characters walk: only the rows that moved are rewritten. Anything else (an
//! instance came into view, a material changed bind group slot, the pool moved
//! a mesh): it is built again. It used to be built again for every one of
//! those, so one walking character cost a whole city's worth of matrix
//! inverses and a full upload, 1.9 ms of render thread a frame in a scene of
//! a few thousand meshes.
//!
//! Everything a row is made from is in its [`InstanceKey`], gathered once per
//! frame. The build looks nothing up twice.

use std::ops::Range;

use bevy::camera::primitives::Frustum;
use bevy::platform::collections::HashMap;

use super::*;

/// What one instance's GPU entries are made from: the extracted instance plus
/// what `prepare` looked up for it, so a material re-prepared into another
/// bind group slot, or a skin given another joint range, counts as a change.
#[derive(Clone)]
pub(super) struct InstanceKey {
    pub main: MainEntity,
    pub mesh: MeshKey,
    pub transform: Affine3A,
    pub not_shadow_receiver: bool,
    pub double_sided: bool,
    pub masked: bool,
    pub material: UntypedAssetId,
    pub layers: [u32; 2],
    pub skinned: bool,
    pub transparent: bool,
    pub center: Vec3,
    /// How far its bounds reach from `center` along each world axis, or
    /// [`EVERYWHERE`] when they cannot be trusted to hold all of it.
    pub reach: Vec3,
    pub binding: Option<(MaterialBindGroupIndex, u32)>,
    pub joint_base: Option<u32>,
}

impl InstanceKey {
    /// Equal in everything but where it stands.
    fn same_but_moved(&self, other: &Self) -> bool {
        self.main == other.main
            && self.mesh == other.mesh
            && self.not_shadow_receiver == other.not_shadow_receiver
            && self.double_sided == other.double_sided
            && self.masked == other.masked
            && self.material == other.material
            && self.layers == other.layers
            && self.skinned == other.skinned
            && self.transparent == other.transparent
            && self.binding == other.binding
            && self.joint_base == other.joint_base
    }
}

/// The reach of an instance every view is taken to see. Not infinity, which
/// times a plane normal's zero is not a number.
pub(super) const EVERYWHERE: Vec3 = Vec3::splat(1e30);

/// What of the list has an instance inside one view.
///
/// The list itself holds more than any one view needs: Bevy counts a mesh as
/// visible when only a shadow map sees it, so every building behind the camera
/// that casts a shadow is in it. The cull pass drops those on the GPU, but the
/// CPU still set each one's material for a draw of nothing, and wgpu checks
/// every texture of a bind group each time it is set and again when the
/// commands are submitted.
///
/// How much it saves depends on where the camera looks. Standing in the main
/// street of a town with 179 materials and 46 transparent instances listed, a
/// view along the street still has 169 and 28 of them in it, and the other
/// way 118 and 4.
#[derive(Default)]
pub(crate) struct InView {
    /// By material-depth id.
    materials: Vec<bool>,
    /// By bucket, masked and transparent.
    buckets: Vec<bool>,
}

impl InView {
    pub fn material(&self, id: u16) -> bool {
        self.materials.get(usize::from(id)).copied().unwrap_or(false)
    }

    pub fn bucket(&self, bucket: usize) -> bool {
        self.buckets.get(bucket).copied().unwrap_or(false)
    }
}

/// Where one mesh's clusters sit in the shared cluster buffer.
#[derive(Clone, Copy)]
pub(super) struct MeshSlot {
    pub first_cluster: u32,
    pub cluster_count: u32,
    pub vertex_base: u32,
    pub vertex_count: u32,
    /// Its first vertex in the skin buffer, when it has joints and weights.
    pub skin_base: Option<u32>,
    pub has_tangents: bool,
}

/// The parts of a row that follow from the instance's transform.
struct Placed {
    world_from_local: [Vec4; 3],
    transpose_a: [Vec4; 2],
    transpose_b: f32,
    max_scale: f32,
    /// `SIGN_DETERMINANT_MODEL_3X3`, or nothing for a mirroring transform.
    sign: u32,
}

impl Placed {
    fn new(transform: &Affine3A) -> Self {
        let affine = Affine3 {
            matrix3: transform.matrix3.into(),
            translation: transform.translation.into(),
        };
        let (transpose_a, transpose_b) = affine.inverse_transpose_3x3();
        let m = transform.matrix3;
        Self {
            world_from_local: affine.to_transpose(),
            transpose_a,
            transpose_b,
            max_scale: m.x_axis.length().max(m.y_axis.length()).max(m.z_axis.length()),
            sign: if m.determinant().is_sign_positive() {
                SIGN_DETERMINANT_MODEL_3X3
            } else {
                0
            },
        }
    }
}

/// What a frame did to the list, so what of it to upload.
#[derive(Debug, PartialEq)]
pub(super) enum Change {
    Nothing,
    /// These rows of `instances`, and maybe the transparent mesh uniforms.
    Moved { rows: Vec<Range<usize>>, transparent: bool },
    Rebuilt,
}

/// Rows nearer to each other than this go up in one write. A write costs far
/// more than the few kilobytes of unchanged rows between them.
const MERGE_ROWS: usize = 32;

/// `rows` entry of an extracted instance that is not drawn this frame.
const NOT_DRAWN: u32 = u32::MAX;

#[derive(Default)]
pub(crate) struct InstanceList {
    /// Everything the current list was built from, one entry per extracted
    /// instance. A static scene extracts the same list every frame.
    keys: Vec<InstanceKey>,
    /// Last frame's, kept so gathering the next allocates nothing.
    spare_keys: Vec<InstanceKey>,
    /// Each key's row in `instances`, or [`NOT_DRAWN`]. Rises with the key.
    rows: Vec<u32>,
    /// The keys whose row was written with a previous transform other than its
    /// current one. The frame after a move must write the new transform as
    /// "previous" too, or TAA and motion blur keep seeing the move forever.
    moving: Vec<u32>,
    previous: HashMap<MainEntity, [Vec4; 3]>,
    spare_previous: HashMap<MainEntity, [Vec4; 3]>,
    material_ids: HashMap<UntypedAssetId, u16>,
    /// Whether `materials` already lists the material with this id. By id
    /// because searching the list once per instance was tens of millions of
    /// comparisons a frame in a city block.
    listed: Vec<bool>,

    pub(super) instances: Vec<GpuInstance>,
    pub(super) mesh_uniforms: Vec<GpuMeshUniform>,
    pub(super) jobs: Vec<GpuSkinJob>,
    pub(super) skinned_vertices: u32,
    pub pair_count: u32,
    /// Every render layer some drawn instance is on, in [`layer_words`] form.
    /// A view on none of them is given no visibility buffer and no cull pass.
    /// The cull shader would drop every instance anyway, but only after a
    /// thread per cluster pair in the scene had checked: the Shape Library's
    /// ten thumbnail cameras each paid a full pass over the Bistro for that,
    /// and the editor ran at 25 fps instead of 42 while they rendered.
    pub layers: [u32; 2],
    /// The materials drawn this frame, with their material-depth ids.
    pub materials: Vec<(UntypedAssetId, u16)>,
    /// The masked raster pass's draws.
    pub masked: Vec<MaskedBucket>,
    /// The transparent instances, each a bucket of its own, numbered after
    /// the masked ones.
    pub transparent: Vec<TransparentInstance>,
    /// The slots every bucket, masked and transparent, needs in total.
    pub masked_total: u32,
}

impl InstanceList {
    pub fn instance_count(&self) -> u32 {
        self.instances.len() as u32
    }

    /// Masked and transparent buckets together: the draws the cull pass
    /// counts into.
    pub fn bucket_count(&self) -> usize {
        self.masked.len() + self.transparent.len()
    }

    /// Each bucket's first slot, masked ones first.
    pub fn bucket_bases(&self) -> impl Iterator<Item = u32> + '_ {
        self.masked.iter().map(|b| b.base).chain(self.transparent.iter().map(|t| t.base))
    }

    /// What a view with these layers and this frustum can see any of.
    ///
    /// Errs towards seeing. A surface that is rasterized but whose material is
    /// not drawn leaves unshaded pixels, where a material drawn for nothing
    /// only costs its draw, so the bounds are given some slack: a pixel and a
    /// bit at the instance's distance, for the sub-pixel jitter TAA and DLSS
    /// move the image by, which the frustum does not have.
    pub fn in_view(&self, layers: [u32; 2], frustum: Option<&Frustum>) -> InView {
        let mut seen = InView {
            materials: vec![false; self.listed.len()],
            buckets: vec![false; self.bucket_count()],
        };
        // Left, right, top, bottom, near: the planes `cull.wesl` tests.
        let planes: [Vec4; 5] = frustum.map_or([Vec4::ZERO; 5], |f| std::array::from_fn(|i| f.half_spaces[i].normal_d()));
        let first_transparent = self.masked.len();
        for (key, &row) in self.keys.iter().zip(&self.rows) {
            if row == NOT_DRAWN || (key.layers[0] & layers[0]) | (key.layers[1] & layers[1]) == 0 {
                continue;
            }
            let center = key.center.extend(1.0);
            let slack = 0.01 + 0.003 * planes[4].dot(center).abs();
            let outside = planes
                .iter()
                .any(|plane| plane.dot(center) + plane.truncate().abs().dot(key.reach) + slack <= 0.0);
            if outside {
                continue;
            }
            let instance = &self.instances[row as usize];
            let bucket = instance.masked_bucket as usize;
            if key.transparent {
                debug_assert!(bucket >= first_transparent);
                seen.buckets[bucket] = true;
                continue;
            }
            seen.materials[(instance.material & 0xffff) as usize] = true;
            if key.masked {
                seen.buckets[bucket] = true;
            }
        }
        seen
    }

    /// Empty the drawn lists, keeping what carries over between builds.
    fn reset(&mut self) {
        self.rows.clear();
        self.moving.clear();
        self.instances.clear();
        self.mesh_uniforms.clear();
        self.jobs.clear();
        self.skinned_vertices = 0;
        self.pair_count = 0;
        self.layers = [0; 2];
        self.listed.clear();
        self.materials.clear();
        self.masked.clear();
        self.transparent.clear();
        self.masked_total = 0;
    }

    /// Nothing is left to draw.
    pub(super) fn clear(&mut self) {
        self.reset();
        self.keys.clear();
        self.previous.clear();
    }

    /// Follow this frame's instances. `slots_moved` says the mesh slots are
    /// not the ones the list was built with, so no row's offsets hold.
    pub(super) fn update(
        &mut self,
        keys: impl Iterator<Item = InstanceKey>,
        slots: &HashMap<MeshKey, MeshSlot>,
        slots_moved: bool,
    ) -> Change {
        let mut next = std::mem::take(&mut self.spare_keys);
        next.clear();
        next.extend(keys);
        let changed = if slots_moved { None } else { self.moved_keys(&next) };
        self.spare_keys = std::mem::replace(&mut self.keys, next);
        match changed {
            Some(changed) => self.patch(changed),
            None => {
                self.rebuild(slots);
                Change::Rebuilt
            }
        }
    }

    /// The entries of `next` standing somewhere else than in the current
    /// list, or `None` when more than that differs.
    fn moved_keys(&self, next: &[InstanceKey]) -> Option<Vec<u32>> {
        if next.len() != self.keys.len() {
            return None;
        }
        let mut moved = Vec::new();
        for (i, (new, old)) in next.iter().zip(&self.keys).enumerate() {
            if !new.same_but_moved(old) {
                return None;
            }
            // `reach` follows the transform, or new bounds that need no row
            // rewritten: `in_view` reads it from the keys.
            if new.transform != old.transform || new.center != old.center {
                moved.push(i as u32);
            }
        }
        Some(moved)
    }

    /// Rewrite the rows of `moved`, and of what moved last frame and now has
    /// a previous transform to catch up on.
    fn patch(&mut self, moved: Vec<u32>) -> Change {
        let mut touched = moved;
        touched.append(&mut self.moving);
        touched.sort_unstable();
        touched.dedup();
        let mut ranges: Vec<Range<usize>> = Vec::new();
        let mut any_transparent = false;
        let first_transparent = self.masked.len() as u32;
        for i in touched {
            let row = self.rows[i as usize];
            if row == NOT_DRAWN {
                continue;
            }
            let row = row as usize;
            let key = &self.keys[i as usize];
            let placed = Placed::new(&key.transform);
            let instance = &mut self.instances[row];
            let previous = instance.world_from_local;
            instance.world_from_local = placed.world_from_local;
            instance.previous_world_from_local = previous;
            instance.local_from_world_transpose_a = placed.transpose_a;
            instance.local_from_world_transpose_b = placed.transpose_b;
            instance.max_scale = placed.max_scale;
            instance.flags = instance.flags & !SIGN_DETERMINANT_MODEL_3X3 | placed.sign;
            if placed.world_from_local != previous {
                self.moving.push(i);
                self.previous.insert(key.main, placed.world_from_local);
            }
            if key.transparent {
                any_transparent = true;
                let entry = &mut self.transparent[(instance.masked_bucket - first_transparent) as usize];
                entry.center = key.center;
                let uniform = &mut self.mesh_uniforms[entry.mesh_index as usize];
                uniform.world_from_local = instance.world_from_local;
                uniform.previous_world_from_local = previous;
                uniform.local_from_world_transpose_a = placed.transpose_a;
                uniform.local_from_world_transpose_b = placed.transpose_b;
                uniform.flags = instance.flags;
            }
            match ranges.last_mut() {
                Some(last) if row < last.end + MERGE_ROWS => last.end = row + 1,
                _ => ranges.push(row..row + 1),
            }
        }
        if ranges.is_empty() {
            return Change::Nothing;
        }
        Change::Moved {
            rows: ranges,
            transparent: any_transparent,
        }
    }

    fn rebuild(&mut self, slots: &HashMap<MeshKey, MeshSlot>) {
        self.reset();
        let last = std::mem::replace(&mut self.previous, std::mem::take(&mut self.spare_previous));
        self.previous.clear();
        // Which rows are transparent: their bucket numbers are only known
        // once every masked bucket exists.
        let mut transparent_rows: Vec<usize> = Vec::new();
        let keys = std::mem::take(&mut self.keys);
        for (i, key) in keys.iter().enumerate() {
            self.rows.push(NOT_DRAWN);
            let Some(slot) = slots.get(&key.mesh) else {
                continue;
            };
            // A skinned mesh is drawn deformed or not at all: its rest pose is
            // a T-pose somewhere near the character, which is worse than a
            // frame without it. Bevy has no joints for it until the skin is
            // extracted.
            let skin = if key.skinned {
                let (Some(joint_base), Some(skin_base)) = (key.joint_base, slot.skin_base) else {
                    continue;
                };
                Some((joint_base, skin_base))
            } else {
                None
            };
            // Not uploaded yet, or not a material the material passes can
            // bind: skip it this frame rather than draw it with someone else's.
            let Some((group, material_slot)) = key.binding else {
                continue;
            };
            let placed = Placed::new(&key.transform);
            let world_from_local = placed.world_from_local;
            let previous = last.get(&key.main).copied().unwrap_or(world_from_local);
            if previous != world_from_local {
                self.moving.push(i as u32);
            }
            self.previous.insert(key.main, world_from_local);

            let mut flags = NO_LOD | placed.sign;
            if !key.not_shadow_receiver {
                flags |= SHADOW_RECEIVER;
            }
            if slot.has_tangents {
                flags |= HAS_TANGENTS;
            }
            let mut skinned_base = 0;
            if let Some((joint_base, skin_base)) = skin {
                flags |= SKINNED;
                skinned_base = self.skinned_vertices;
                self.jobs.push(GpuSkinJob {
                    vertex_base: slot.vertex_base,
                    skin_base,
                    joint_base,
                    out_base: skinned_base,
                });
                self.skinned_vertices += slot.vertex_count;
            }
            // A transparent material never reaches the visibility buffer, so
            // it needs no material-depth id or shading pass.
            let mut material = 0;
            if !key.transparent {
                material = u32::from(self.list_material(key.material));
            }
            if key.double_sided {
                material |= DOUBLE_SIDED;
            }
            let mut masked_bucket = 0;
            if key.transparent {
                material |= TRANSPARENT;
                transparent_rows.push(self.instances.len());
                self.transparent.push(TransparentInstance {
                    material: key.material,
                    group,
                    bucket: 0,
                    mesh_index: self.mesh_uniforms.len() as u32,
                    has_tangents: slot.has_tangents,
                    center: key.center,
                    base: 0,
                    capacity: slot.cluster_count,
                });
                self.mesh_uniforms.push(GpuMeshUniform {
                    world_from_local,
                    previous_world_from_local: previous,
                    local_from_world_transpose_a: placed.transpose_a,
                    local_from_world_transpose_b: placed.transpose_b,
                    flags,
                    lightmap_uv_rect: [0; 2],
                    first_vertex_index: 0,
                    current_skin_index: u32::MAX,
                    material_and_lightmap_bind_group_slot: material_slot,
                    tag: 0,
                    morph_descriptor_index: u32::MAX,
                    metadata_index: 0,
                    _pad: [0; 2],
                });
            } else if key.masked {
                material |= MASKED;
                masked_bucket = self.masked_bucket(group, key);
                self.masked[masked_bucket].capacity += slot.cluster_count;
            }

            self.rows[i] = self.instances.len() as u32;
            self.instances.push(GpuInstance {
                world_from_local,
                previous_world_from_local: previous,
                local_from_world_transpose_a: placed.transpose_a,
                local_from_world_transpose_b: placed.transpose_b,
                flags,
                material_slot,
                material,
                first_cluster: slot.first_cluster,
                cluster_count: slot.cluster_count,
                pair_offset: self.pair_count,
                max_scale: placed.max_scale,
                layers: key.layers,
                masked_bucket: masked_bucket as u32,
                vertex_base: slot.vertex_base,
                skinned_base,
                _pad: [0; 3],
            });
            self.pair_count += slot.cluster_count;
            self.layers[0] |= key.layers[0];
            self.layers[1] |= key.layers[1];
        }
        self.keys = keys;
        self.spare_previous = last;

        let mut base = 0;
        for bucket in &mut self.masked {
            bucket.base = base;
            base += bucket.capacity;
        }
        let first_transparent = self.masked.len() as u32;
        for (t, (entry, &row)) in self.transparent.iter_mut().zip(&transparent_rows).enumerate() {
            entry.bucket = first_transparent + t as u32;
            entry.base = base;
            base += entry.capacity;
            self.instances[row].masked_bucket = entry.bucket;
        }
        self.masked_total = base;
    }

    /// The masked draw `key` belongs to, made if it is the first.
    fn masked_bucket(&mut self, group: MaterialBindGroupIndex, key: &InstanceKey) -> usize {
        let found = self
            .masked
            .iter()
            .position(|b| b.group == group && b.double_sided == key.double_sided);
        found.unwrap_or_else(|| {
            self.masked.push(MaskedBucket {
                group,
                double_sided: key.double_sided,
                material: key.material,
                base: 0,
                capacity: 0,
            });
            self.masked.len() - 1
        })
    }

    /// A material's id, stable between frames, with the material put on the
    /// list of those to draw. 1-based: 0 is "no virtual geometry" in the
    /// material-depth buffer.
    fn list_material(&mut self, material: UntypedAssetId) -> u16 {
        let id = match self.material_ids.get(&material) {
            Some(&id) => id,
            None => {
                if self.material_ids.len() >= u16::MAX as usize - 1 {
                    // Thousands of materials came and went. Start the
                    // numbering over; every id from here is assigned afresh.
                    self.material_ids.clear();
                    self.listed.clear();
                }
                let id = self.material_ids.len() as u16 + 1;
                self.material_ids.insert(material, id);
                id
            }
        };
        let at = usize::from(id);
        if self.listed.len() <= at {
            self.listed.resize(at + 1, false);
        }
        if !self.listed[at] {
            self.listed[at] = true;
            self.materials.push((material, id));
        }
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::AssetIndex;

    fn mesh(n: u32) -> MeshKey {
        (AssetId::from(AssetIndex::from_bits(7)), n)
    }

    fn slots() -> HashMap<MeshKey, MeshSlot> {
        (0..5)
            .map(|n| {
                let slot = MeshSlot {
                    first_cluster: n * 100,
                    cluster_count: 10 + n,
                    vertex_base: n * 1000,
                    vertex_count: 50 + n,
                    skin_base: (n == 4).then_some(300),
                    has_tangents: n % 2 == 0,
                };
                (mesh(n), slot)
            })
            .collect()
    }

    /// A mix of every kind of instance, a few of them undrawable: mesh 9 has
    /// no slot and every 11th has no material yet.
    fn key(n: u32) -> InstanceKey {
        let skinned = n % 7 == 0;
        InstanceKey {
            main: Entity::from_raw_u32(n + 1).unwrap().into(),
            mesh: mesh(if n % 23 == 22 {
                9
            } else if skinned {
                4
            } else {
                n % 4
            }),
            transform: Affine3A::from_translation(Vec3::splat(n as f32)),
            not_shadow_receiver: n % 5 == 0,
            double_sided: n % 3 == 0,
            masked: n % 6 == 1,
            material: AssetId::<StandardMaterial>::from(AssetIndex::from_bits(u64::from(n % 40))).untyped(),
            layers: [1 << (n % 3), 0],
            skinned,
            transparent: n % 9 == 4,
            center: Vec3::splat(n as f32),
            reach: Vec3::ONE,
            binding: (n % 11 != 10).then(|| (MaterialBindGroupIndex(n % 2), n % 40)),
            joint_base: skinned.then_some(n * 64),
        }
    }

    fn bytes(list: &InstanceList) -> (&[u8], &[u8], &[u8]) {
        (
            bytemuck::cast_slice(&list.instances),
            bytemuck::cast_slice(&list.mesh_uniforms),
            bytemuck::cast_slice(&list.jobs),
        )
    }

    fn assert_same(a: &InstanceList, b: &InstanceList, what: &str) {
        assert!(bytes(a) == bytes(b), "{what}: rows differ");
        assert_eq!(a.materials, b.materials, "{what}");
        assert_eq!(a.pair_count, b.pair_count, "{what}");
        assert_eq!(a.layers, b.layers, "{what}");
        assert_eq!(a.masked_total, b.masked_total, "{what}");
        assert_eq!(format!("{:?}{:?}", a.masked, a.transparent), format!("{:?}{:?}", b.masked, b.transparent), "{what}");
    }

    /// Whatever moves, mirrors, appears or goes, and in whatever order, the
    /// patched list is the one a full build makes, and the ranges reported
    /// cover every byte that changed: the GPU copy is only ever fed those.
    #[test]
    fn a_patched_list_equals_a_rebuilt_one() {
        let slots = slots();
        let mut keys: Vec<InstanceKey> = (0..400).map(key).collect();
        let (mut patched, mut rebuilt) = (InstanceList::default(), InstanceList::default());
        let mut on_gpu: Vec<GpuInstance> = Vec::new();
        let mut seed = 1u32;
        let mut random = move |below: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % below
        };
        let mut kinds = [0; 3];
        for frame in 0..300 {
            match random(10) {
                0..=5 => {
                    for _ in 0..random(12) {
                        let at = random(keys.len() as u32) as usize;
                        let flip = if random(4) == 0 { -1.0 } else { 1.0 };
                        let place = Vec3::new(random(50) as f32, 1.0, random(50) as f32);
                        keys[at].transform = Affine3A::from_scale_rotation_translation(
                            Vec3::new(flip, 1.0, 2.0),
                            Quat::from_rotation_y(random(6) as f32),
                            place,
                        );
                        keys[at].center = place;
                    }
                }
                6 => {
                    keys.remove(random(keys.len() as u32) as usize);
                }
                7 => keys.push(key(1000 + frame)),
                _ => {}
            }
            let change = patched.update(keys.iter().cloned(), &slots, false);
            rebuilt.update(keys.iter().cloned(), &slots, true);
            assert_same(&patched, &rebuilt, &format!("frame {frame}"));
            match change {
                Change::Nothing => kinds[0] += 1,
                Change::Moved { rows, .. } => {
                    kinds[1] += 1;
                    for range in rows {
                        on_gpu[range.clone()].copy_from_slice(&patched.instances[range]);
                    }
                }
                Change::Rebuilt => {
                    kinds[2] += 1;
                    on_gpu = patched.instances.clone();
                }
            }
            let (gpu, cpu): (&[u8], &[u8]) = (bytemuck::cast_slice(&on_gpu), bytemuck::cast_slice(&patched.instances));
            assert!(gpu == cpu, "frame {frame}: a change was not reported");
        }
        assert!(kinds.iter().all(|&n| n > 20), "every kind of frame ran: {kinds:?}");
    }

    /// The frame after a move writes the row once more, with the move no
    /// longer in it, and then the list is left alone.
    #[test]
    fn a_move_is_forgotten_a_frame_later() {
        let slots = slots();
        let mut keys: Vec<InstanceKey> = (0..100).map(key).collect();
        let mut list = InstanceList::default();
        assert_eq!(list.update(keys.iter().cloned(), &slots, false), Change::Rebuilt);
        assert_eq!(list.update(keys.iter().cloned(), &slots, false), Change::Nothing);
        keys[1].transform.translation.x += 5.0;
        let once = Change::Moved {
            rows: std::iter::once(1..2).collect(),
            transparent: false,
        };
        assert_eq!(list.update(keys.iter().cloned(), &slots, false), once);
        assert_ne!(list.instances[1].world_from_local, list.instances[1].previous_world_from_local);
        assert_eq!(list.update(keys.iter().cloned(), &slots, false), once);
        assert_eq!(list.instances[1].world_from_local, list.instances[1].previous_world_from_local);
        assert_eq!(list.update(keys.iter().cloned(), &slots, false), Change::Nothing);
    }

    /// A frustum looking down -Z from the origin, 90 degrees wide.
    fn ahead() -> Frustum {
        use bevy::camera::{CameraProjection, PerspectiveProjection};
        PerspectiveProjection {
            fov: std::f32::consts::FRAC_PI_2,
            aspect_ratio: 1.0,
            ..default()
        }
        .compute_frustum(&GlobalTransform::IDENTITY)
    }

    /// Only what reaches into the view counts, by its bounds and not its
    /// centre, and only on a layer the view shows.
    #[test]
    fn a_view_sees_what_is_in_front_of_it() {
        let at = |n: u32, center: Vec3, reach: Vec3| InstanceKey {
            transform: Affine3A::from_translation(center),
            center,
            reach,
            layers: [1, 0],
            masked: false,
            transparent: false,
            skinned: false,
            joint_base: None,
            mesh: mesh(0),
            ..key(n)
        };
        let keys = [
            at(1, Vec3::new(0.0, 0.0, -20.0), Vec3::ONE),
            at(2, Vec3::new(0.0, 0.0, 20.0), Vec3::ONE),
            // Behind the camera, but long enough to reach past it.
            at(3, Vec3::new(0.0, 0.0, 20.0), Vec3::new(1.0, 1.0, 40.0)),
            // Off to the side, and one that only just reaches in.
            at(4, Vec3::new(30.0, 0.0, -20.0), Vec3::ONE),
            at(5, Vec3::new(21.5, 0.0, -20.0), Vec3::ONE),
            // Bounds nobody can trust.
            at(6, Vec3::new(0.0, 0.0, 20.0), EVERYWHERE),
            InstanceKey {
                layers: [2, 0],
                ..at(7, Vec3::new(0.0, 0.0, -20.0), Vec3::ONE)
            },
            InstanceKey {
                masked: true,
                ..at(8, Vec3::new(0.0, 0.0, 20.0), Vec3::ONE)
            },
            InstanceKey {
                transparent: true,
                ..at(9, Vec3::new(0.0, 0.0, -20.0), Vec3::ONE)
            },
        ];
        let mut list = InstanceList::default();
        list.update(keys.iter().cloned(), &slots(), false);
        let ids: Vec<u16> = list.materials.iter().map(|m| m.1).collect();
        assert_eq!(ids.len(), 8, "every opaque instance has a material of its own");

        let ahead = ahead();
        let seen = list.in_view([1, 0], Some(&ahead));
        let materials: Vec<bool> = ids.iter().map(|&id| seen.material(id)).collect();
        assert_eq!(materials, [true, false, true, false, true, true, false, false]);
        assert_eq!([seen.bucket(0), seen.bucket(1)], [false, true], "the masked one is behind");
        assert!(!seen.material(9999) && !seen.bucket(9999));

        // With no frustum the GPU culls nothing either.
        let all = list.in_view([3, 0], None);
        assert!(ids.iter().all(|&id| all.material(id)));
        assert!(all.bucket(0) && all.bucket(1));

        // What walks into view is seen the same frame.
        let mut walked = keys.clone();
        walked[1].transform.translation.z = -20.0;
        walked[1].center.z = -20.0;
        assert!(matches!(list.update(walked.into_iter(), &slots(), false), Change::Moved { .. }));
        assert!(list.in_view([1, 0], Some(&ahead)).material(ids[1]));
    }

    /// How long each kind of frame takes, for a scene of 4000 instances with
    /// 60 moving. Run with `--ignored --nocapture`.
    #[test]
    #[ignore = "a timing, not a check"]
    fn timing() {
        let slots = slots();
        let mut keys: Vec<InstanceKey> = (0..4000).map(key).collect();
        for (name, forced) in [("patched", false), ("rebuilt", true)] {
            let mut list = InstanceList::default();
            list.update(keys.iter().cloned(), &slots, false);
            let start = std::time::Instant::now();
            for _ in 0..500 {
                for key in keys.iter_mut().step_by(67) {
                    key.transform.translation.x += 0.1;
                }
                list.update(keys.iter().cloned(), &slots, forced);
            }
            println!("{name}: {:.3} ms a frame", start.elapsed().as_secs_f64() * 2.0);
        }
        let mut list = InstanceList::default();
        list.update(keys.iter().cloned(), &slots, false);
        let ahead = ahead();
        let start = std::time::Instant::now();
        for _ in 0..500 {
            std::hint::black_box(list.in_view([7, 0], Some(&ahead)));
        }
        println!("in view: {:.3} ms a view", start.elapsed().as_secs_f64() * 2.0);
    }
}

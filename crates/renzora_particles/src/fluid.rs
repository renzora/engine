//! Fluid emitters: particles that push on each other like a liquid.
//!
//! An ordinary particle knows nothing of its neighbours, so a jet of them
//! falls through itself and lies flat on the floor. With [`Fluid::enabled`]
//! the emitter's particles also keep their distance, by position based fluids
//! (Macklin and Müller 2013): after the ordinary step has moved every
//! particle, a few solver passes measure how crowded each one is and move the
//! crowd apart, and the velocity takes up the correction. Chosen over a
//! grid solver (FLIP) because it needs no box around the liquid: an effect may
//! be thrown anywhere in a level, and only its particles cost anything.
//!
//! This module is the settings and the arithmetic, with no GPU in it, so the
//! tests can hold it to account. The solver is `gpu/fluid.wgsl`, run by
//! `gpu::fluid`. There is no CPU solver: a fluid that cannot run on the GPU
//! plays as ordinary particles and says why (`gpu::select`).

use bevy::math::{UVec4, Vec3, Vec4};
use bevy::render::render_resource::ShaderType;
use serde::{Deserialize, Serialize};

use crate::asset::VfxAsset;
use crate::sim::{GpuStepPlan, SEEK_STEP};

/// The largest fluid pool. The neighbour grid's prefix sum runs in blocks of
/// 64 over three levels, which reaches 64^3 cells, and a pool larger than its
/// table would crowd every cell.
pub const MAX_FLUID_CAPACITY: u32 = 1 << 18;
pub const MAX_FLUID_ITERATIONS: u32 = 16;
pub const MAX_FLUID_SUBSTEPS: u32 = 8;
/// Smallest particle radius. Below it the kernels' ninth powers leave `f32`.
pub const MIN_FLUID_RADIUS: f32 = 0.001;
pub const MAX_FLUID_RADIUS: f32 = 10.0;

/// Particles updated in one frame, over all the steps it runs. A replay after
/// an edit is hundreds of steps, and running them all in one frame, as other
/// GPU emitters do, would hold the GPU long enough for the driver to reset it.
/// A fluid spreads its replay over frames instead.
const PARTICLE_STEPS_PER_FRAME: u32 = 1 << 20;
const MIN_STEPS_PER_FRAME: u32 = 4;
/// The most substeps one planned step is cut into, whatever its length.
const MAX_SPLIT: f32 = 64.0;
/// Slow motion down to about a hundredth is smooth.
const MAX_HALVINGS: u32 = 6;

/// How an emitter's particles behave as a liquid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fluid {
    pub enabled: bool,
    /// Half the distance neighbouring particles settle at, in simulation
    /// units. This is what sets the density: there is no separate rest density
    /// to keep in step with it.
    pub radius: f32,
    /// 0..1: how firmly crowding is corrected. Low is springy.
    pub stiffness: f32,
    /// 0..1: how much of the difference from its neighbours' velocity a
    /// particle loses in a 60th of a second. Water is near 0, honey near 1.
    pub viscosity: f32,
    /// How hard neighbours pull together, roughly in m/s² at the surface.
    pub surface_tension: f32,
    /// Solver passes per substep.
    pub iterations: u32,
    /// Substeps per 60th of a second.
    pub substeps: u32,
    #[serde(skip_serializing_if = "is_default_surface")]
    pub surface: LiquidSurface,
}

fn is_default_surface(s: &LiquidSurface) -> bool {
    *s == LiquidSurface::default()
}

/// `asset` with its liquids' looks set aside, and what of its gases may change
/// while they burn, or `None` when it has neither. Two versions of an effect that agree on this simulate alike, so going from
/// one to the other needs no replay: with a fluid that is hundreds of solver
/// steps, at every notch of a dragged slider.
pub fn without_looks(asset: &VfxAsset) -> Option<Box<VfxAsset>> {
    asset.emitters.iter().any(|e| e.fluid.draws_surface() || e.is_gas()).then(|| {
        let mut plain = Box::new(asset.clone());
        for e in &mut plain.emitters {
            if e.is_gas() {
                e.gas = e.gas.shape();
            }
            e.fluid.surface = LiquidSurface { enabled: e.fluid.surface.enabled, ..Default::default() };
        }
        plain
    })
}

/// How a fluid is drawn: as one liquid surface (`gpu::liquid`), in the colour
/// its particles have, or as the particles themselves.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiquidSurface {
    /// Off draws the particles, by the emitter's render settings.
    pub enabled: bool,
    /// How far light goes through the liquid, in metres, before it has taken
    /// on the liquid's colour. Large is clear.
    pub clarity: f32,
    /// 0..1: how much the liquid itself scatters light back. Clean water is
    /// near 0; milk, mud and paint are 1, which hides what is behind them.
    pub cloudiness: f32,
    /// 0..1: how much what is behind bends, 1 being water.
    pub refraction: f32,
    /// 0..1: how blurred its reflections are.
    pub roughness: f32,
    /// 0..1: how far the particles are blended together.
    pub smoothing: f32,
}

impl Default for LiquidSurface {
    fn default() -> Self {
        Self { enabled: true, clarity: 0.6, cloudiness: 0.15, refraction: 1.0, roughness: 0.08, smoothing: 0.5 }
    }
}

impl LiquidSurface {
    /// Every value inside its range, whatever the file said.
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        let unit = |v: f32, fallback: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { fallback };
        Self {
            enabled: self.enabled,
            clarity: if self.clarity.is_finite() { self.clarity.clamp(0.001, 1000.0) } else { d.clarity },
            cloudiness: unit(self.cloudiness, d.cloudiness),
            refraction: unit(self.refraction, d.refraction),
            roughness: unit(self.roughness, d.roughness),
            smoothing: unit(self.smoothing, d.smoothing),
        }
    }
}

impl Default for Fluid {
    fn default() -> Self {
        Self {
            enabled: false,
            radius: 0.05,
            stiffness: 0.9,
            viscosity: 0.05,
            surface_tension: 4.0,
            iterations: 4,
            substeps: 2,
            surface: LiquidSurface::default(),
        }
    }
}

impl Fluid {
    /// Every value inside its range, whatever the file said.
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        let or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        Self {
            enabled: self.enabled,
            radius: or(self.radius, d.radius).clamp(MIN_FLUID_RADIUS, MAX_FLUID_RADIUS),
            stiffness: or(self.stiffness, d.stiffness).clamp(0.0, 1.0),
            viscosity: or(self.viscosity, d.viscosity).clamp(0.0, 1.0),
            surface_tension: or(self.surface_tension, d.surface_tension).clamp(0.0, 100.0),
            iterations: self.iterations.clamp(1, MAX_FLUID_ITERATIONS),
            substeps: self.substeps.clamp(1, MAX_FLUID_SUBSTEPS),
            surface: self.surface.sanitized(),
        }
    }

    /// Whether the particles are drawn as a liquid surface.
    pub fn draws_surface(&self) -> bool {
        self.enabled && self.surface.enabled
    }
}

/// `FluidParams` in `gpu/fluid_bindings.wgsl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct GpuFluidParams {
    /// x smoothing radius, y its square, z its inverse, w rest spacing.
    pub scale: Vec4,
    /// x density kernel factor, y gradient kernel factor, both over the rest
    /// density so a settled liquid measures 1; z the constraint softness;
    /// w the furthest one pass may move a particle.
    pub kernel: Vec4,
    /// x viscosity, y surface tension, z the speed a correction may always add,
    /// w the speed under which liquid counts as still.
    pub tune: Vec4,
    /// x cells, y z w the bits of a cell index each axis takes.
    pub grid: UVec4,
}

impl GpuFluidParams {
    pub fn new(fluid: &Fluid, capacity: u32) -> Self {
        let f = fluid.sanitized();
        let spacing = 2.0 * f.radius;
        // Two spacings reach about thirty neighbours, enough for a smooth
        // density without the cost of a wider search.
        let h = 2.0 * spacing;
        let poly6 = 315.0 / (64.0 * std::f32::consts::PI * h.powi(9));
        let spiky = -45.0 / (std::f32::consts::PI * h.powi(6));

        // The rest density is what the density kernel itself measures in a
        // block at rest spacing, so the radius means what it says.
        let mut rest = 0.0;
        let mut squares = 0.0;
        for x in -2i32..=2 {
            for y in -2i32..=2 {
                for z in -2i32..=2 {
                    let r = Vec3::new(x as f32, y as f32, z as f32).length() * spacing;
                    if r >= h {
                        continue;
                    }
                    rest += poly6 * (h * h - r * r).powi(3);
                    if r > 0.0 {
                        squares += (spiky * (h - r) * (h - r)).powi(2);
                    }
                }
            }
        }
        // Softness in proportion to the gradient a settled particle has, so
        // one stiffness feels the same at every radius.
        let settled = squares / (rest * rest);
        let softness = settled * (0.05 + (1.0 - f.stiffness) * 4.0);
        let table = table_size(capacity);
        let [bx, by, bz] = grid_bits(table);
        Self {
            scale: Vec4::new(h, h * h, 1.0 / h, spacing),
            kernel: Vec4::new(poly6 / rest, spiky / rest, softness, 0.2 * h),
            tune: Vec4::new(f.viscosity, f.surface_tension, 30.0 * spacing, 3.0 * spacing),
            grid: UVec4::new(table, bx, by, bz),
        }
    }
}

/// Cells in the neighbour grid: a power of two, one or more per particle.
pub fn table_size(capacity: u32) -> u32 {
    capacity.clamp(64, MAX_FLUID_CAPACITY).next_power_of_two()
}

/// Bits of a cell index per axis. Every axis gets at least two, so it is four
/// or more cells round and the three cells a search visits along it are always
/// different ones: two that wrapped to the same cell would count its particles
/// twice.
pub fn grid_bits(table: u32) -> [u32; 3] {
    let bits = table.trailing_zeros();
    let y = bits / 3;
    let z = (bits - y) / 2;
    [bits - y - z, y, z]
}

/// Words the cell buffer takes: a count per cell, the total, and the prefix
/// sum's two upper levels.
pub fn cell_words(table: u32) -> u32 {
    let level1 = table / 64;
    table + 1 + level1 + level1.div_ceil(64)
}

/// The most steps a fluid pool runs in one frame.
pub fn steps_per_frame(capacity: u32) -> usize {
    (PARTICLE_STEPS_PER_FRAME / capacity.max(1)).max(MIN_STEPS_PER_FRAME) as usize
}

/// How far a fluid's steps are from its frames' time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FluidPace {
    /// Seconds of frame time not stepped yet; below zero when a step ran early.
    owed: f32,
    /// How many times the step is halved, for slow motion.
    halvings: u32,
}

impl FluidPace {
    /// How many steps to take for `time` more seconds, and how long each is:
    /// `whole_step`, or less in slow motion.
    pub fn steps(&mut self, time: f32, whole_step: f32) -> (u32, f32) {
        // Slow motion would show each step: shorter ones, changed only when the
        // frames are well outside what the present length suits.
        let mut dt = whole_step / (1u32 << self.halvings) as f32;
        while time < 0.4 * dt && self.halvings < MAX_HALVINGS {
            self.halvings += 1;
            dt *= 0.5;
        }
        while time > 1.6 * dt && self.halvings > 0 {
            self.halvings -= 1;
            dt *= 2.0;
        }
        let mut n = (time / dt).round();
        let owed = self.owed + time - n * dt;
        // The slack is for rounding, which must not add a step on its own.
        if owed > dt * 1.001 {
            n += 1.0;
        } else if owed < -dt * 1.001 && n > 0.0 {
            n -= 1.0;
        }
        let n = n.min(MAX_SPLIT);
        self.owed = (self.owed + time - n * dt).clamp(-dt, dt);
        (n as u32, dt)
    }
}

/// Cut planned steps into substeps of one fixed length, a 60th of a second over
/// `substeps`. A step's births are spread over its substeps, so a jet leaves its
/// shape as a stream and not in clumps.
///
/// The length may not follow the frame's: how far the solver lets a liquid give
/// under its own weight depends on it, so with steps cut from uneven frames a
/// pool two metres deep rose and fell by six centimetres and never lay still.
/// What a frame has over is owed to a later one. Up to a whole step of it, so
/// frames of about one length all get the same number and nothing judders.
pub fn split_steps(plans: &mut Vec<GpuStepPlan>, substeps: u32, pace: &mut FluidPace) {
    let whole_step = SEEK_STEP / substeps.clamp(1, MAX_FLUID_SUBSTEPS) as f32;
    let whole = std::mem::take(plans);
    for plan in whole {
        if plan.spawn_only || plan.dt <= 0.0 {
            plans.push(plan);
            continue;
        }
        let (n, dt) = pace.steps(plan.dt, whole_step);
        if n == 0 {
            if plan.spawn_count > 0 {
                plans.push(GpuStepPlan { dt: 0.0, spawn_only: true, ..plan });
            }
            continue;
        }
        let born = |k: u32| (u64::from(plan.spawn_count) * u64::from(k) / u64::from(n)) as u32;
        for k in 0..n {
            plans.push(GpuStepPlan {
                dt,
                emitter_time: plan.emitter_time + dt * k as f32,
                spawn_count: born(k + 1) - born(k),
                first_id: plan.first_id.wrapping_add(born(k)),
                ..plan
            });
        }
    }
}

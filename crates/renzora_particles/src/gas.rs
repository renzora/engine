//! Gas emitters: smoke and fire that fill a box and swirl.
//!
//! A sprite of smoke is a picture of smoke. With [`Gas::enabled`] the
//! emitter's particles are not drawn at all: each one lets fuel, heat and smoke
//! into a grid of cells around the effect, and pushes the air there along with
//! itself. Everything the graph can do to a particle (where it is born, how it
//! moves, its size, its alpha) is therefore a way to shape the gas.
//!
//! The grid is solved like other real-time smoke (Stam 1999, Fedkiw, Stam and
//! Jensen 2001, with the combustion of Feldman, O'Brien and Arikan 2003): the
//! air carries itself and the gas along, heat lifts it, and a pressure solve
//! keeps it from piling up. A grid and not particles, as the liquid is, because
//! a gas has no surface: it is everywhere in the box, and what is seen of it is
//! mostly the shape of the air.
//!
//! This module is the settings and the arithmetic, with no GPU in it, so the
//! tests can hold it to account. The solver is `gpu/gas.wgsl`, run by
//! `gpu::gas`, and the picture `shaders/gas_draw.wesl`, by `gpu::gas_draw`.
//! There is no CPU solver: gas that cannot run on the GPU plays as ordinary
//! particles and says why (`gpu::select`).

use bevy::math::{Affine3A, Mat4, UVec3, UVec4, Vec3, Vec4};
use bevy::render::render_resource::ShaderType;
use serde::{Deserialize, Serialize};

use crate::fluid::FluidPace;
use crate::pusher::{Pushers, MAX_PUSHERS};
use crate::sim::SEEK_STEP;

pub const MIN_GAS_RESOLUTION: u32 = 16;
pub const MAX_GAS_RESOLUTION: u32 = 160;
pub const MAX_GAS_DETAIL: u32 = 2;
pub const MAX_GAS_CYCLES: u32 = 8;
/// Cells of air and of gas one box may have. The gas takes 24 bytes a cell, so
/// this is 200 MB, and a box that asks for more gets larger cells instead.
const MAX_AIR_CELLS: u32 = 1 << 21;
const MAX_GAS_CELLS: u32 = 1 << 23;
/// The pressure solve halves the grid this often, so each side is a multiple of
/// two to this power.
const COARSEST: u32 = 3;
/// Steps of gas in one frame. A frame longer than this slows the gas down
/// rather than making the next frame longer still.
pub const MAX_GAS_STEPS: u32 = 2;
/// A step is a sixtieth of a second, or two of them where the frames are that
/// long. It was always one, up to four a frame, so the slower a game ran the
/// more of each frame went on its gas: a scene with nine of them spent 12 ms at
/// 16 frames a second and 6 at 32.
const SIXTIETHS_A_STEP: u32 = 2;
/// The step of a gas no camera looks at. Too coarse to watch, but it leaves the
/// smoke about where it would have been.
const UNSEEN_STEP: f32 = 1.0 / 15.0;
/// The step of a blast's gas once it is [`SPENT`] and the view is crowded.
const CROWDED_STEP: f32 = 1.0 / 20.0;
/// Seconds after which a gas that does not loop has burnt out, and what is left
/// is smoke that drifts too slowly to need a step every frame.
const SPENT: f32 = 1.5;
/// Cells of gas in view past which there is a crowd. Three large blasts, or a
/// street of small fires. Under it every gas steps as finely as the frames do.
pub const CROWD: u32 = 4_000_000;
/// How long a looping gas has to have run before it may rest, so that a fire
/// first looked at is already burning and not just being lit.
const WARM: f32 = 8.0;
/// How near a camera whose reflections show gas a gas has to be to matter there.
pub const MIRROR_RANGE: f32 = 30.0;
/// The most source cells a particle reaches each way, as in `gas.wgsl`.
pub const MAX_SOURCE_REACH: f32 = 4.0;

/// How an emitter's particles feed a gas, and how that behaves and looks.
///
/// Lengths are in the effect's own units, metres unless it is scaled.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gas {
    pub enabled: bool,
    /// The box the gas lives in. Outside it there is none.
    pub size: Vec3,
    /// The middle of the box, from the effect's origin.
    pub center: Vec3,
    /// Cells of moving air along the box's longest side.
    pub resolution: u32,
    /// Cells of gas to a cell of air, each way: 1 or 2. The air is what costs,
    /// and the gas is what is seen.
    pub detail: u32,
    /// Rounds of the pressure solver a step.
    pub cycles: u32,
    /// The bottom of the box is solid.
    pub floor: bool,

    /// What a particle's middle fills the gas with, at full alpha.
    pub fuel: f32,
    pub heat: f32,
    pub smoke: f32,

    /// Fuel burnt in a second. High is a short, fierce flame.
    pub burn_rate: f32,
    /// Smoke a unit of burnt fuel leaves.
    pub soot: f32,
    /// How much burning gas swells.
    pub expansion: f32,
    /// How fast heat is lost. High is a short flame.
    pub cooling: f32,
    /// The share of the smoke that thins away in a second.
    pub fade: f32,

    /// How hard full heat lifts, in m/s².
    pub lift: f32,
    /// How hard smoke pulls down.
    pub weight: f32,
    /// 0..1: how much of the small swirls the grid loses is put back.
    pub swirl: f32,
    /// How hard the air is stirred, in m/s².
    pub turbulence: f32,
    /// 0..1: how much of the world's wind it feels.
    pub wind: f32,

    pub smoke_color: [f32; 3],
    /// How much of the light a metre of full smoke stops: 1 is about two
    /// thirds of it.
    pub density: f32,
    /// Multiplies the colour hot gas glows with. White is the physical colour,
    /// which tonemapping washes out to tan, so the default is well into orange.
    pub flame_color: [f32; 3],
    /// How bright the hottest gas is, in cd/m². A wood fire is about
    /// 10,000, which a camera set for daylight shows as brown; the default is
    /// far above it so that a fire shows there.
    pub flame_brightness: f32,
}

impl Default for Gas {
    fn default() -> Self {
        Self {
            enabled: false,
            size: Vec3::new(2.0, 4.0, 2.0),
            center: Vec3::new(0.0, 2.0, 0.0),
            resolution: 64,
            detail: 2,
            cycles: 2,
            floor: true,
            fuel: 1.0,
            // Alight as it comes out: any cooler and the foot of a flame does not
            // glow, so the fire hangs in the air above whatever is burning.
            heat: 1.0,
            smoke: 0.0,
            burn_rate: 2.0,
            soot: 0.35,
            expansion: 0.5,
            cooling: 1.5,
            fade: 0.2,
            lift: 10.0,
            weight: 0.5,
            swirl: 0.4,
            turbulence: 5.0,
            wind: 0.25,
            smoke_color: [0.35, 0.33, 0.32],
            density: 6.0,
            flame_color: [1.0, 0.5, 0.2],
            flame_brightness: 220_000.0,
        }
    }
}

impl Gas {
    /// Every value inside its range, whatever the file said.
    pub fn sanitized(&self) -> Self {
        let d = Self::default();
        let within = |v: f32, fallback: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { fallback };
        let color = |c: [f32; 3], hi: f32| c.map(|v| within(v, 1.0, 0.0, hi));
        Self {
            enabled: self.enabled,
            size: Vec3::from_array(std::array::from_fn(|i| within(self.size[i], d.size[i], 0.01, 1000.0))),
            center: if self.center.is_finite() { self.center } else { d.center },
            resolution: self.resolution.clamp(MIN_GAS_RESOLUTION, MAX_GAS_RESOLUTION),
            detail: self.detail.clamp(1, MAX_GAS_DETAIL),
            cycles: self.cycles.clamp(1, MAX_GAS_CYCLES),
            floor: self.floor,
            fuel: within(self.fuel, d.fuel, 0.0, 4.0),
            heat: within(self.heat, d.heat, 0.0, 2.0),
            smoke: within(self.smoke, d.smoke, 0.0, 4.0),
            burn_rate: within(self.burn_rate, d.burn_rate, 0.0, 60.0),
            soot: within(self.soot, d.soot, 0.0, 4.0),
            expansion: within(self.expansion, d.expansion, 0.0, 20.0),
            cooling: within(self.cooling, d.cooling, 0.0, 60.0),
            fade: within(self.fade, d.fade, 0.0, 60.0),
            lift: within(self.lift, d.lift, -200.0, 200.0),
            weight: within(self.weight, d.weight, -200.0, 200.0),
            swirl: within(self.swirl, d.swirl, 0.0, 1.0),
            turbulence: within(self.turbulence, d.turbulence, 0.0, 200.0),
            wind: within(self.wind, d.wind, 0.0, 1.0),
            smoke_color: color(self.smoke_color, 1.0),
            density: within(self.density, d.density, 0.0, 1000.0),
            flame_color: color(self.flame_color, 100.0),
            flame_brightness: within(self.flame_brightness, d.flame_brightness, 0.0, 1.0e7),
        }
    }

    /// These settings with a script's values over them: a parameter named
    /// `gas.` and a setting, as `gas.lift`. Only those that may change while the
    /// gas runs; the grid's would start it again on every frame of a fade.
    pub fn with_parameters(mut self, values: &std::collections::BTreeMap<String, Vec4>) -> Self {
        // The map is in order, so the gas's are together.
        let given = values.range("gas.".to_string()..).take_while(|(name, _)| name.starts_with("gas."));
        for (name, v) in given {
            let slot = match &name["gas.".len()..] {
                "smoke_color" => {
                    self.smoke_color = [v.x, v.y, v.z];
                    continue;
                }
                "flame_color" => {
                    self.flame_color = [v.x, v.y, v.z];
                    continue;
                }
                "fuel" => &mut self.fuel,
                "heat" => &mut self.heat,
                "smoke" => &mut self.smoke,
                "burn_rate" => &mut self.burn_rate,
                "soot" => &mut self.soot,
                "expansion" => &mut self.expansion,
                "cooling" => &mut self.cooling,
                "fade" => &mut self.fade,
                "lift" => &mut self.lift,
                "weight" => &mut self.weight,
                "swirl" => &mut self.swirl,
                "turbulence" => &mut self.turbulence,
                "wind" => &mut self.wind,
                "density" => &mut self.density,
                "flame_brightness" => &mut self.flame_brightness,
                _ => continue,
            };
            *slot = v.x;
        }
        self.sanitized()
    }

    /// The settings the grid is built for. Any other may change while it runs.
    pub fn shape(&self) -> Self {
        Self {
            enabled: self.enabled,
            size: self.size,
            center: self.center,
            resolution: self.resolution,
            detail: self.detail,
            ..Default::default()
        }
    }

    pub fn grid(&self) -> GasGrid {
        GasGrid::new(&self.sanitized())
    }
}

/// The cells of a [`Gas`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GasGrid {
    /// Cells of air.
    pub air: UVec3,
    /// Cells of gas to one of air, each way.
    pub detail: u32,
    /// The side of a cell of air.
    pub cell: f32,
    /// The box's lowest corner.
    pub origin: Vec3,
}

impl GasGrid {
    fn new(gas: &Gas) -> Self {
        let whole = 1 << COARSEST;
        let mut cell = gas.size.max_element() / gas.resolution as f32;
        loop {
            // Rounded up, so the box is never smaller than asked for.
            let sides = (gas.size / cell / whole as f32 - 1e-3).ceil().max(Vec3::ONE);
            let air = sides.as_uvec3() * whole;
            let cells = air.element_product();
            if cells <= MAX_AIR_CELLS && cells * gas.detail.pow(3) <= MAX_GAS_CELLS {
                let size = air.as_vec3() * cell;
                let mut origin = gas.center - size * 0.5;
                // The bottom stays where it was put: it is what stands on the
                // ground.
                origin.y = gas.center.y - gas.size.y * 0.5;
                return Self { air, detail: gas.detail, cell, origin };
            }
            cell *= 1.1;
        }
    }

    pub fn size(&self) -> Vec3 {
        self.air.as_vec3() * self.cell
    }

    pub fn fine(&self) -> UVec3 {
        self.air * self.detail
    }

    /// The grids of the pressure solve, finest first, with where each starts in
    /// the solver's buffers, and the cells of all of them.
    pub fn levels(&self) -> (Vec<UVec4>, u32) {
        let mut start = 0;
        let levels = (0..=COARSEST)
            .map(|by| {
                let cells = self.air >> by;
                let level = cells.extend(start);
                start += cells.element_product();
                level
            })
            .collect();
        (levels, start)
    }
}

/// `Gas` in `gpu/gas.wgsl` and `shaders/gas_draw.wesl`.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct GasUniform {
    /// Cells of air; w the cells of gas to one of air, each way.
    pub air: UVec4,
    /// x 1 with a solid floor, y the particles, z 1 when the box has moved, w 1
    /// when something pushes the gas.
    pub flags: UVec4,
    /// The box's lowest corner, w the side of a cell of air.
    pub origin: Vec4,
    /// The box's size, w the step in seconds.
    pub size: Vec4,
    pub world_from_box: Mat4,
    pub box_from_world: Mat4,
    pub box_from_sim: Mat4,
    /// Where a place in the box was in it a step ago.
    pub was_from_box: Mat4,
    /// The way up, w the time.
    pub up: Vec4,
    /// The wind.
    pub wind: Vec4,
    /// x lift, y weight, z swirl, w turbulence.
    pub motion: Vec4,
    /// x fade, y cooling, z burn rate, w expansion.
    pub decay: Vec4,
    /// x fuel, y heat, z smoke, w soot.
    pub feed: Vec4,
    /// The smoke's colour, w its density.
    pub smoke: Vec4,
    /// The flame's tint, w its brightness.
    pub flame: Vec4,
    /// The way to the sun, in the box.
    pub to_sun: Vec4,
    /// The sun's light in lux.
    pub sun: Vec4,
    /// The sky's light in cd/m².
    pub sky: Vec4,
    /// [`Pushers::rows`] in the box.
    pub pushers: [Vec4; 2 * MAX_PUSHERS],
}

/// Who could see a gas this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum GasSeen {
    Not,
    /// Not in any view, but near enough to one to show in a mirror.
    Mirrored,
    #[default]
    InView,
}

/// Turns frame time into steps of gas.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GasPace {
    sixtieths: FluidPace,
    /// Time a gas that steps seldom has not stepped yet.
    owed: f32,
    /// In view, but stepping at [`CROWDED_STEP`].
    seldom: bool,
    seen: GasSeen,
}

/// The steps one frame takes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GasSteps {
    pub steps: u32,
    pub dt: f32,
    /// Nobody can see it and it is not kept going.
    pub resting: bool,
}

impl GasPace {
    /// `time` more seconds of a gas that has run for `age`. A `looping` one that
    /// nobody sees may stop where it is, as it looks much the same whenever it
    /// is looked at again. An explosion may not: it would still be a ball of
    /// fire when the player turned round a minute later. `apart` (0..1) keeps
    /// gases that step seldom from all doing it in the same frame. `crowded` is
    /// whether more than [`CROWD`] is in view: six bombs at once took 9 ms a
    /// frame for as long as their smoke hung there.
    pub fn steps(&mut self, time: f32, age: f32, seen: GasSeen, looping: bool, crowded: bool, apart: f32) -> GasSteps {
        let was = std::mem::replace(&mut self.seen, seen);
        if seen == GasSeen::InView && crowded && !looping && age >= SPENT {
            if !std::mem::replace(&mut self.seldom, true) {
                self.owed = apart * CROWDED_STEP;
            }
            return self.seldom(time, CROWDED_STEP);
        }
        self.seldom = false;
        if seen == GasSeen::InView {
            self.owed = 0.0;
            if time <= 0.0 {
                return GasSteps::default();
            }
            let (n, short) = self.sixtieths.steps(time, SEEK_STEP);
            let n = n.min(MAX_GAS_STEPS * SIXTIETHS_A_STEP);
            let steps = n.div_ceil(SIXTIETHS_A_STEP);
            return GasSteps { steps, dt: short * n as f32 / steps.max(1) as f32, resting: false };
        }
        if seen == GasSeen::Not && looping && age >= WARM {
            return GasSteps { resting: true, ..Default::default() };
        }
        if was == GasSeen::InView {
            self.owed = apart * UNSEEN_STEP;
        }
        self.seldom(time, UNSEEN_STEP)
    }

    /// A step of `dt` whenever that much time has gone by.
    fn seldom(&mut self, time: f32, dt: f32) -> GasSteps {
        self.owed += time.max(0.0);
        if self.owed < dt {
            return GasSteps::default();
        }
        // One step whatever is owed: what a long frame has over is let go, as it
        // is in view.
        self.owed = (self.owed - dt).min(dt);
        GasSteps { steps: 1, dt, resting: false }
    }
}

/// What a frame asks of the gas beside its settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GasFrame {
    /// Steps to run, all this long.
    pub steps: u32,
    pub dt: f32,
    /// Nobody can see it, so not even its light is kept up to date.
    pub resting: bool,
    pub time: f32,
    pub world_from_box: Mat4,
    pub box_from_sim: Mat4,
    /// Where the box's places were in it when it last stepped.
    pub was_from_box: Mat4,
    /// The world's wind.
    pub wind: Vec3,
    /// What pushes the gas, in the world.
    pub pushers: Pushers,
}

impl Default for GasFrame {
    fn default() -> Self {
        Self {
            steps: 0,
            dt: SEEK_STEP,
            resting: false,
            time: 0.0,
            world_from_box: Mat4::IDENTITY,
            box_from_sim: Mat4::IDENTITY,
            was_from_box: Mat4::IDENTITY,
            wind: Vec3::ZERO,
            pushers: Pushers::default(),
        }
    }
}

/// The light the smoke is seen by.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GasLight {
    /// World direction towards the sun.
    pub to_sun: Vec3,
    pub sun: Vec3,
    pub sky: Vec3,
}

impl GasUniform {
    pub fn new(gas: &Gas, frame: &GasFrame, light: &GasLight, count: u32) -> Self {
        let gas = gas.sanitized();
        let grid = GasGrid::new(&gas);
        let inverse = frame.world_from_box.inverse();
        let box_from_world = if inverse.is_finite() { inverse } else { Mat4::IDENTITY };
        // Directions keep their length: an effect made twice as large plays the
        // same, only larger.
        let turn = |v: Vec3| box_from_world.transform_vector3(v).normalize_or_zero() * v.length();
        let rgb = |c: [f32; 3], w: f32| Vec4::new(c[0], c[1], c[2], w);
        Self {
            air: grid.air.extend(grid.detail),
            flags: UVec4::new(u32::from(gas.floor), count, u32::from(frame.was_from_box != Mat4::IDENTITY), u32::from(!frame.pushers.is_empty())),
            origin: grid.origin.extend(grid.cell),
            size: grid.size().extend(frame.dt),
            world_from_box: frame.world_from_box,
            box_from_world,
            box_from_sim: frame.box_from_sim,
            was_from_box: frame.was_from_box,
            up: turn(Vec3::Y).extend(frame.time),
            wind: (turn(frame.wind) * gas.wind).extend(0.0),
            motion: Vec4::new(gas.lift, gas.weight, gas.swirl, gas.turbulence),
            decay: Vec4::new(gas.fade, gas.cooling, gas.burn_rate, gas.expansion),
            feed: Vec4::new(gas.fuel, gas.heat, gas.smoke, gas.soot),
            smoke: rgb(gas.smoke_color, gas.density),
            flame: rgb(gas.flame_color, gas.flame_brightness),
            to_sun: turn(light.to_sun).extend(0.0),
            sun: light.sun.extend(0.0),
            sky: light.sky.extend(0.0),
            pushers: frame.pushers.within(Affine3A::from_mat4(box_from_world)).rows(),
        }
    }
}

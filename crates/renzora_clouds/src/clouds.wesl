// Volumetric clouds — a raymarch through a spherical cloud deck wrapped around
// a virtual planet, after "The Real-Time Volumetric Cloudscapes of Horizon Zero
// Dawn" (Schneider/Vos) and "Physically Based Sky, Atmosphere and Cloud
// Rendering in Frostbite" (Hillaire).
//
// This replaces an earlier 2.5D dome that painted FBM straight onto a sphere.
// The difference that matters is that density here is a *field with thickness*:
// a second march toward the sun gives every sample its own shadow, so clouds
// have bright sunward faces and dark undersides instead of a fake vertical
// gradient, and the deck curves down to the horizon on its own because the
// march is against real shell geometry rather than a painted gradient.
//
// The march starts at the camera, so flying up through the deck works: the
// entry interval is solved for all three cases (below, inside, above).
//
// Not a module of its own and has no entry point. `lib.rs`
// (`compute_shader_source`) appends one of the two that call `march_clouds`:
// `lowres.wesl`, which marches each camera's sky at half resolution, and
// `probe.wesl`, which marches the environment cubemap. Both bind the deck
// below as group 0 and their own inputs as group 1.
//
// Everything here is in KILOMETRES with y = altitude above the surface. At a
// 6371 km planet radius, `length(planet_space_position) - radius` in metres
// loses the whole 1.15 km deck to f32 rounding; kilometres plus the analytic
// height expansion in `height_at` keeps every intermediate small.

struct CloudsUniform {
    // xyz = unit vector toward the sun, w unused.
    sun_direction: vec4<f32>,
    // rgb = sun radiance reaching the deck, w unused.
    sun_color: vec4<f32>,
    // rgb = skylight filling the top of the deck, w unused.
    ambient_top: vec4<f32>,
    // rgb = skylight filling the base of the deck, w unused.
    ambient_bottom: vec4<f32>,
    // rgb = horizon haze in the sun's half of the sky, a = how strongly it
    // takes over near the horizon.
    haze_sunward: vec4<f32>,
    // rgb = horizon haze opposite the sun, w unused.
    haze_away: vec4<f32>,
    // xyz = accumulated wind displacement, km. Applied to the *sample*
    // position, so the deck drifts without the ray geometry moving with it.
    wind_offset: vec4<f32>,
    // xy = the warp field's own scroll in km, z = the detail volume's phase in
    // whole turns. Both drive shape evolution; see `shape_warp`.
    morph_offset: vec4<f32>,
    // xy = unit wind direction over world xz. zw unused.
    wind_direction: vec4<f32>,
    // The droplet phase function: x = eccentricity of the forward peak,
    // y = eccentricity of the Draine lobe, z = its alpha, w = its weight.
    phase: vec4<f32>,
    // The high layer: x = altitude in km, y = coverage, z = kind (0 streaky,
    // 0.5 wispy, 1 round), w = opacity.
    high: vec4<f32>,
    // xy = the high layer's own scroll in km, z = its scale, w unused.
    high_offset: vec4<f32>,

    planet_radius: f32,
    bottom_height: f32,
    top_height: f32,
    base_scale: f32,
    detail_scale: f32,
    coverage: f32,
    // Extinction per km at full density.
    extinction: f32,
    detail_strength: f32,
    edge_softness: f32,
    base_softness: f32,
    powder_strength: f32,
    min_transmittance: f32,
    backward_scattering: f32,
    scattering_blend: f32,
    // 0 = low flat sheets, 0.6 = the deck as authored, 1 = clouds that fill
    // the deck's whole depth.
    cloud_type: f32,
    // How far the kind wanders from that across the sky.
    type_variation: f32,
    view_steps: u32,
    shadow_steps: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var<uniform> clouds: CloudsUniform;
@group(0) @binding(1) var base_texture: texture_2d<f32>;
@group(0) @binding(2) var base_sampler: sampler;
@group(0) @binding(3) var detail_texture: texture_3d<f32>;
@group(0) @binding(4) var detail_sampler: sampler;
@group(0) @binding(5) var cirrus_texture: texture_2d<f32>;

// World size of one repeat of the high-cloud atlas at scale 1, in km.
// Duplicated in `lib.rs`, which needs it to wrap the scroll.
const HIGH_PERIOD_KM: f32 = 48.0;

// The camera exposure the authored cloud colours were tuned against: EV100 9.7,
// a new scene camera's default, as `1 / (1.2 * 2^ev100)`. Cloud radiance is
// scaled by the camera's exposure over this, so the deck dims and brightens
// with the sky behind it.
const REFERENCE_EXPOSURE: f32 = 0.0010020;

// Skylight under deep cloud, as a fraction of the open-sky value, and how fast
// it falls to that with optical depth toward the sun. See the skylight term in
// the march: never to zero, because light still arrives sideways and from the
// ground.
// The column warp in `cloud_base`: how often the 3D noise varies (tiles of the
// detail volume per km, so features about 2 km across), how far it displaces
// the silhouette map in km, and how many radians its direction turns from the
// base of the deck to the top.
const COLUMN_WARP_FREQUENCY: f32 = 0.45;
const COLUMN_WARP_KM: f32 = 0.9;
const COLUMN_WARP_TURN: f32 = 3.0;

const SKY_OCCLUDED: f32 = 0.55;
const SKY_OCCLUSION_RATE: f32 = 0.2;

// Ceiling on the span a view ray is considered to cover: it bounds the step size
// below, and stands in as the distance for haze on a ray that met no cloud at
// all. Near the horizon the deck's chord runs for hundreds of km, and by this
// distance the haze has taken the deck over completely anyway.
const MAX_MARCH_KM: f32 = 120.0;

// The view march skips empty space rather than stepping uniformly.
//
// A uniform step has to choose between resolving cloud and reaching the horizon,
// and there is no setting of it that does both: sized for the deck it runs out
// of budget within a few km, and sized for the horizon it lays down slabs
// thicker than the clouds themselves, which is exactly what a deck of
// camera-centred shells looks like. A geometric ramp only moves the problem to
// the tail of the ray.
//
// So the march strides in coarse steps through clear air, and drops to cloud
// resolution on contact. Most of any ray is empty — even an overcast deck is
// mostly the gaps between what the ray happens to cross — so the same budget
// buys several times the reach at a step size the clouds can actually be seen at.
//
// The two sizes are set from the deck's own thickness, so a stylised 8 km-deep
// deck is sampled as well as a 2 km one instead of being sliced into the same
// number of pieces.
const FINE_STEP_FRACTION: f32 = 1.0 / 18.0;
const COARSE_STEP_RATIO: f32 = 5.0;
// Clear fine steps before striding again. Long enough not to flip back and forth
// through a ragged cloud edge, short enough not to waste the budget in a gap.
const EMPTY_RUN_TO_STRIDE: u32 = 8u;
// How many fine steps the deck's depth is cut into, per step of the budget,
// and the most it is ever cut into. The least is `1 / FINE_STEP_FRACTION`,
// which the default budget of 42 lands on, so the default deck marches
// exactly as it did before the budget had a say.
const SLICES_PER_STEP: f32 = 0.4;
const MAX_SLICES: f32 = 40.0;

// Cycles of erosion detail per march step: the value below which all of it is
// kept (four samples per cycle), and the value by which none of it is (two, the
// Nyquist limit). `detail_resolved` crossfades between them, and a unit test
// pins the shipped defaults below the first.
const DETAIL_NYQUIST_SAFE: f32 = 0.25;
const DETAIL_NYQUIST_LIMIT: f32 = 0.5;

// The sun march steps a fixed fraction of the deck's thickness, growing each
// step. Six default steps at 1% reach roughly 8% of the thickness before the
// density has saturated the transmittance, which is enough to separate a lit
// face from a shadowed one; tying it to the thickness means a stylised 8 km-deep
// deck gets a proportionally longer march instead of a useless 100 m one.
const SHADOW_STEP_FRACTION: f32 = 0.01;
const SHADOW_STEP_GROWTH: f32 = 1.3;
// Floor on the sun's slope when stretching that march. Without it a sun on the
// horizon asks for an unbounded path and every cloud in the sky turns black.
const SHADOW_MIN_SLOPE: f32 = 0.12;

// Multiple scattering, after Wrenninge: each octave carries less light, is
// extincted less (so it reaches deeper into the cloud), and scatters more
// isotropically. Without it a single Henyey-Greenstein lobe spans a 400:1 range
// across the sky, and everything more than about 60 degrees off the sun is lit
// by ambient alone — which is exactly what a flat grey cloud looks like.
const MS_OCTAVES: u32 = 3u;
const MS_ATTENUATION: f32 = 0.5;
const MS_EXTINCTION: f32 = 0.5;
const MS_ECCENTRICITY: f32 = 0.5;

// Distance over which haze accumulates, and over which the erosion detail fades
// out. The detail volume is 32 cells repeating every few hundred metres: close
// up that reads as wisps, but a few km out it is below a pixel and all that
// survives is the repeat, tiled across the horizon. Fading it is both the fix
// for that and the cheapest thing in the march to stop paying for.
const HAZE_DISTANCE_KM: f32 = 45.0;
const DETAIL_FADE_KM: f32 = 14.0;

// How much wider than the base silhouette the coverage modulation runs, and the
// rotation applied to it. See `weather`.
const WEATHER_SPREAD: f32 = 11.0;
const WEATHER_ROTATION: vec2<f32> = vec2<f32>(0.8624, 0.5062);

// Shape evolution. Wind alone only *translates* the deck, and a cloud whose
// silhouette never changes reads as a cutout sliding across the sky however
// fast it moves. A vector field displaces the base sample position, and that
// field scrolls along its own axis at its own speed — so at any fixed point in
// the world the displacement is changing, and clouds deform in place rather
// than merely passing through. It runs at a third of the silhouette's frequency:
// low enough that one cloud spans several times its own width of it and
// stretches and folds, rather than just shifting whole.
//
// `WARP_SPREAD` is duplicated in `lib.rs`, which needs it to wrap the scroll.
const WARP_SPREAD: f32 = 3.0;
// Displacement at full swing, as a fraction of the base silhouette's period.
const WARP_FRACTION: f32 = 0.16;

// ── Small helpers ────────────────────────────────────────────────────────────

fn linear_step(lo: f32, hi: f32, v: f32) -> f32 {
    return clamp((v - lo) / (hi - lo), 0.0, 1.0);
}

fn remap(v: f32, lo: f32, hi: f32) -> f32 {
    return (v - lo) / (hi - lo);
}

fn hash13(p_in: vec3<f32>) -> f32 {
    var p = fract(p_in * 1031.1031);
    p += dot(p, p.yzx + 19.19);
    return fract((p.x + p.y) * p.z);
}

// Henyey-Greenstein phase, without the 1/4pi — the radiance here is an artistic
// scale, not a calibrated one, and folding the normalisation in would only mean
// multiplying the sun colour back up by 4pi.
fn henyey_greenstein(cos_theta: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / pow(max(1.0 + g2 - 2.0 * g * cos_theta, 1e-4), 1.5);
}

// Draine's phase function, to the same scale. It is Henyey-Greenstein with a
// `1 + alpha cos^2` factor, renormalised: the factor is what puts the broad
// shoulder on a water droplet's scattering that no sum of plain lobes has.
fn draine(cos_theta: f32, g: f32, alpha: f32) -> f32 {
    return henyey_greenstein(cos_theta, g) * (1.0 + alpha * cos_theta * cos_theta)
        / (1.0 + alpha * (1.0 + 2.0 * g * g) / 3.0);
}

// How strongly a cloud scatters sunlight toward the eye, `spread` narrowing
// every lobe for the wider octaves of multiple scattering.
//
// The forward half is the fit to real water droplets by Jendersie and d'Eon
// (2023): a tight peak for the silver lining on a much broader body. The back
// lobe is the authored one, because the fit leaves the glory out and a cloud
// seen with the sun behind the viewer needs something there.
fn cloud_phase(cos_theta: f32, spread: f32) -> f32 {
    let forward = mix(
        henyey_greenstein(cos_theta, clouds.phase.x * spread),
        draine(cos_theta, clouds.phase.y * spread, clouds.phase.z),
        clouds.phase.w,
    );
    let backward = henyey_greenstein(cos_theta, clouds.backward_scattering * spread);
    return mix(forward, backward, clouds.scattering_blend);
}

fn rotate(v: vec2<f32>, r: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(v.x * r.x - v.y * r.y, v.x * r.y + v.y * r.x);
}

// ── Shell geometry ───────────────────────────────────────────────────────────

struct Roots {
    near: f32,
    far: f32,
    hit: bool,
}

// Intersect a ray leaving radius `r0` at cosine-to-local-up `mu` with the
// concentric sphere of radius `r`.
//
// Solved in the stable quadratic form rather than the textbook one: for the
// near-horizontal rays that cover most of a sky, the linear term and the
// discriminant agree to six digits, and subtracting them for the near root
// cancels away everything f32 had. `r0^2 - r^2` is likewise written as a
// product, because at a planetary radius the two squares agree to seven digits
// on their own.
fn sphere_roots(r0: f32, mu: f32, r: f32) -> Roots {
    let b = r0 * mu;
    let c = (r0 - r) * (r0 + r);
    let disc = b * b - c;
    if disc < 0.0 {
        return Roots(0.0, 0.0, false);
    }
    let sq = sqrt(disc);
    let q = -(b + select(-sq, sq, b >= 0.0));
    if abs(q) < 1e-9 {
        return Roots(0.0, 0.0, false);
    }
    let t0 = q;
    let t1 = c / q;
    return Roots(min(t0, t1), max(t0, t1), true);
}

// The span of the view ray that lies inside the deck. `y <= x` means this pixel
// sees no clouds at all — below the horizon, blocked by the planet, or (from
// above the deck) pointing up and away from it.
fn layer_interval(r0: f32, mu: f32) -> vec2<f32> {
    let miss = vec2<f32>(1.0, -1.0);
    let rb = clouds.planet_radius + clouds.bottom_height;
    let rt = clouds.planet_radius + clouds.top_height;

    let bottom = sphere_roots(r0, mu, rb);
    let top = sphere_roots(r0, mu, rt);
    let ground = sphere_roots(r0, mu, clouds.planet_radius);

    var t0 = 0.0;
    var t1 = 0.0;

    if r0 < rb {
        // Under the deck. Inside both shells, so each has exactly one root
        // ahead of the ray: in through the base, out through the top.
        t0 = bottom.far;
        t1 = top.far;
    } else if r0 > rt {
        // Above the deck — only rays angled back down ever reach it.
        if !top.hit || top.near <= 0.0 {
            return miss;
        }
        t0 = top.near;
        t1 = select(top.far, bottom.near, bottom.hit && bottom.near > 0.0);
    } else {
        // Inside the deck. Start at the eye and leave through whichever shell
        // comes first — this is the case that lets a camera fly through cloud.
        t0 = 0.0;
        t1 = select(top.far, bottom.near, bottom.hit && bottom.near > 0.0);
    }

    // The planet itself is opaque, so a ray that meets the ground stops there.
    // This is also what removes the clouds below the horizon: from under the
    // deck a downward ray hits the ground long before the base shell, which
    // collapses the interval to nothing.
    if ground.hit && ground.near > 0.0 {
        t1 = min(t1, ground.near);
    }

    return vec2<f32>(max(t0, 0.0), t1);
}

// Altitude above the surface at distance `t` along the ray, from the two-term
// expansion of sqrt(r0^2 + 2*r0*mu*t + t^2) - planet_radius.
//
// The leading `a + mu*t` is the flat-earth answer and the quadratic term is the
// curvature drop; the first term dropped is on the order of t^4/r0^3, which at
// the ~175 km tangent distance of a 2.4 km deck is under half a metre.
fn height_at(a: f32, mu: f32, r0: f32, t: f32) -> f32 {
    return a + mu * t + (1.0 - mu * mu) * t * t / (2.0 * r0);
}

// ── Density field ────────────────────────────────────────────────────────────

// `p` is a world-space position in km with y = altitude; `h` is the same point's
// position through the deck, 0 at the base and 1 at the top.
//
// Both textures tile, so the wind offset can grow without ever leaving them and
// the sample coordinates never need wrapping by hand.
fn cloud_base(p: vec3<f32>, h: f32, warp: vec2<f32>, kind: f32) -> f32 {
    // The silhouette map is 2D, so without this every column through the deck
    // read the same texel from base to top, and the side of a cloud was the
    // map's grain stretched vertically: curtains of streaks hanging from every
    // underside. A slow 3D noise displaces where the map is read, in a
    // direction that turns with height, so a column wanders through the map as
    // it rises and its sides break up the way a real cloud's do.
    let q = (p + clouds.wind_offset.xyz) * COLUMN_WARP_FREQUENCY;
    let n = textureSampleLevel(detail_texture, detail_sampler, q, 0.0).r - 0.5;
    let turn = h * COLUMN_WARP_TURN;
    let column = vec2<f32>(cos(turn), sin(turn)) * (n * COLUMN_WARP_KM);
    // Wind is faster aloft, so the top of the deck is carried ahead of its
    // base and a tall cloud leans downwind.
    let shear = clouds.wind_direction.xy * (h * clouds.wind_offset.w);
    let uv = (p.xz + warp + column + shear + clouds.wind_offset.xz)
        * (0.05 * clouds.base_scale);
    let c = textureSampleLevel(base_texture, base_sampler, uv, 0.0).rgb;

    // Guerrilla's height-remap: subtracting a profile that is small in the
    // middle of the deck and large at both ends before the remap is what makes
    // bases flat and tops cauliflower, from a map with no vertical detail.
    //
    // The kind of cloud scales how hard the top is cut back: a low sheet loses
    // everything above its base, a tower keeps the deck's whole depth. It is 1
    // at a kind of 0.6, which is the deck as it was before there were kinds.
    let profile = h * h * c.b * mix(1.9, 0.4, kind) + pow(1.0 - h, 16.0);
    return remap(c.r - profile, c.g, 1.0);
}

fn cloud_detail(p: vec3<f32>) -> f32 {
    // The reference's 1/32 is folded in here because the volume is sampled in
    // normalised coordinates, not texels — which is also what buys the trilinear
    // filtering it had to fake with a manual lerp along one axis.
    let q = (p + clouds.wind_offset.xyz)
        * (1.6 * clouds.base_scale * clouds.detail_scale / 32.0);
    // Walking the volume's third axis over time makes the erosion evolve instead
    // of being carried along rigidly — the fine-grained half of the morph, and
    // free, because the volume is 3D whether or not anything moves through it.
    let morph = vec3<f32>(0.0, clouds.morph_offset.z, 0.0);
    return textureSampleLevel(detail_texture, detail_sampler, q + morph, 0.0).r;
}

// How much of the erosion detail the current step can actually resolve.
//
// The detail volume is high-frequency by design, and its frequency is tied to
// the silhouette's, so raising **Scale** or **Detail Scale** raises it too. Once
// consecutive samples land about a cycle apart it stops being wisps and starts
// beating against the march, and the artefact does not read as noise: it reads
// as combed vertical streaks hanging off the underside of every cloud, which is
// very easy to mistake for something wrong with the cloud shapes.
//
// So it is faded out where the march cannot keep up, which makes the knobs safe
// to turn rather than quietly ruinous past some value nobody documented.
fn detail_resolved(step_km: f32) -> f32 {
    let cycles_per_step =
        step_km * 1.6 * clouds.base_scale * clouds.detail_scale / 32.0;
    return 1.0 - smoothstep(DETAIL_NYQUIST_SAFE, DETAIL_NYQUIST_LIMIT, cycles_per_step);
}

fn thickness_km() -> f32 {
    return max(clouds.top_height - clouds.bottom_height, 1e-4);
}

// Erodes a little off both ends of the deck so it does not terminate in a slab.
fn deck_gradient(h: f32) -> f32 {
    return linear_step(0.0, 0.1, h) - linear_step(0.8, 1.2, h);
}

// Low-frequency coverage modulation — a weather map, in the Guerrilla sense.
//
// The base atlas repeats every ~13 km of world at the default scale, which at
// cloud altitude is close enough together to read as wallpaper along the
// horizon. Sampling the same atlas an order of magnitude wider, and rotated so
// the two lattices never line up, gives every repeat of the silhouette a
// different amount of cloud in it and the eye stops finding the period. The two
// together only come back into phase after a thousand km.
//
// Sampled once per *view* step and carried into the sun march rather than being
// folded into `cloud_density`: it varies over tens of km, so it is constant to
// well inside a texel across the ~150 m the sun march covers, and doing it there
// would multiply this fetch by seven.
//
// Returns the coverage multiplier in x and the kind of cloud in y. The kind
// wanders with the same signal, so where the weather piles cloud up it also
// builds it taller, and a bank is one kind of cloud throughout.
fn weather(xz: vec2<f32>) -> vec2<f32> {
    let uv = (rotate(xz, WEATHER_ROTATION) + clouds.wind_offset.xz)
        * (0.05 * clouds.base_scale / WEATHER_SPREAD);
    let c = textureSampleLevel(base_texture, base_sampler, uv, 0.0).r;
    // Centred on 1 so the authored coverage still means what it says on average,
    // but swinging wide enough on either side to open real gaps and pile up real
    // banks. A timid range here leaves an even blanket, which is the look that
    // gives the repeat away however well the noise itself tiles.
    let coverage = clamp(0.35 + 1.3 * c, 0.0, 1.65);
    let kind = clamp(clouds.cloud_type + (c - 0.5) * 2.0 * clouds.type_variation, 0.0, 1.0);
    return vec2<f32>(coverage, kind);
}

// The displacement applied to the base silhouette, in km. See the note on
// `WARP_SPREAD`. Like `weather`, sampled once per view step.
fn shape_warp(xz: vec2<f32>) -> vec2<f32> {
    let uv = (xz + clouds.morph_offset.xy)
        * (0.05 * clouds.base_scale / WARP_SPREAD);
    let c = textureSampleLevel(base_texture, base_sampler, uv, 0.0).gb;
    // `g` is the remap window, in [-1, 0]; `b` is the height modifier, in [0, 1].
    // Neither was authored as a vector field, but reading two decorrelated
    // channels as one is a free way to get a smooth pseudo-random displacement,
    // and the atlas is already in the cache.
    let swing = vec2<f32>(c.x + 0.5, c.y - 0.5) * 2.0;
    return swing * (WARP_FRACTION / (0.05 * clouds.base_scale));
}

// Normalised density, 0..1. Extinction is applied by the callers so this stays
// a pure shape function that both marches can share.
//
// `coverage` and `detail_fade` come from the view step this sample belongs to,
// for the reasons above.
fn cloud_density(
    p: vec3<f32>,
    h: f32,
    coverage: f32,
    kind: f32,
    warp: vec2<f32>,
    detail_fade: f32,
    step_km: f32,
) -> f32 {
    // The fade in from the base goes in before the erosion and the coverage
    // threshold, so it moves where each column's base *is* rather than
    // dimming every column the same way. Applied last, it multiplied the
    // finished density by one smooth vertical ramp: no noise reached it, so
    // every column faded toward the deck's floor identically, and seen at a
    // shallow angle a row of them was a curtain of vertical streaks over a
    // dead-flat underside. Here a thick column dips lower than a thin one,
    // and the erosion frays the result.
    var m = cloud_base(p, h, warp, kind) * deck_gradient(h) * min(h / clouds.base_softness, 1.0);

    // Erode only where the base shape is thin. Detail carved into a dense core
    // would punch holes through the middle of a cloud rather than fray its rim.
    let erosion = smoothstep(1.0, 0.5, m) * detail_fade;
    if erosion > 0.0 {
        m -= cloud_detail(p) * erosion * clouds.detail_strength;
    }

    // Coverage slides the whole field through the smoothstep window: 0 puts
    // everything below it (clear sky), 1 puts everything above (overcast).
    //
    // The window is never allowed to be narrower than one march step is deep.
    // A threshold sharper than the sampling makes density binary *as sampled*:
    // every step either fully hits or fully misses, so the cloud surface gets
    // quantised to the step positions and the deck comes out as a stack of
    // horizontal plates. Widening it to the step puts the transition across more
    // than one sample and the surface comes back — which is ordinary analytic
    // antialiasing, and it means Edge Softness can be taken to zero for a crisp
    // look without falling off a cliff.
    let softness = max(clouds.edge_softness, step_km / thickness_km());
    m = smoothstep(0.0, softness, m + coverage - 1.0);
    return clamp(m, 0.0, 1.0);
}

// Optical depth from a sample toward the sun — the term that gives a cloud a
// lit face and a shadowed one, and the single largest realism cue in the model.
//
// Depth rather than transmittance, because the multiple-scattering octaves each
// attenuate the *same* path at a different rate; re-marching it once per octave
// would be three times the fetches for a number that is already in hand.
//
// Steps grow geometrically: the near samples decide the rim lighting and need
// resolution, the far ones only need to notice that a neighbouring cloud is in
// the way.
fn sun_optical_depth(
    origin: vec3<f32>,
    thickness: f32,
    coverage: f32,
    kind: f32,
    warp: vec2<f32>,
    detail_fade: f32,
) -> f32 {
    let sun = clouds.sun_direction.xyz;
    // Stretch the march as the sun drops. Light from overhead crosses the deck
    // by the shortest path there is; light from 20 degrees up crosses three
    // times as much cloud to reach the same point, and that is the whole reason
    // a midday sky is bright and flat while an evening one is deep and modelled.
    // A march of fixed length would sample the same 150 m at every sun angle and
    // throw all of that away — the sun's height would change the light's colour
    // and nothing about its shape.
    //
    // `abs`, because after sunset the deck is lit from below the horizon, and
    // that light climbs through it just as slowly.
    var step_km = thickness * SHADOW_STEP_FRACTION / max(abs(sun.y), SHADOW_MIN_SLOPE);
    var t = step_km * 0.5;
    var optical_depth = 0.0;

    for (var i = 0u; i < clouds.shadow_steps; i += 1u) {
        // Local up is +Y to well inside a texel over the few km this march
        // covers — curvature only matters across the whole view ray.
        let p = origin + sun * t;
        let h = (p.y - clouds.bottom_height) / thickness;
        if h > 1.0 || h < 0.0 {
            break;
        }
        optical_depth +=
            cloud_density(p, h, coverage, kind, warp, detail_fade, step_km) * step_km;
        step_km *= SHADOW_STEP_GROWTH;
        t += step_km;
    }

    return optical_depth * clouds.extinction;
}

// ── March ────────────────────────────────────────────────────────────────────

// One layer of the sky along a view ray: premultiplied colour and coverage,
// and how far away it is. A negative distance means the ray met none of it.
struct Layer {
    color: vec4<f32>,
    distance: f32,
}

// The haze between the eye and something `distance_km` away, as its colour and
// how much of it there is. Atmospheric perspective by distance rather than by
// elevation: distant cloud is seen through more air than near cloud, and the
// depth of air is what the eye reads as depth in a sky. Keying it to how far
// the ray travelled before hitting cloud also does the work of hiding the base
// map's repeat, which only becomes visible at the distances haze is thickest.
fn haze_at(dir: vec3<f32>, distance_km: f32) -> vec4<f32> {
    let amount = clamp(
        (1.0 - exp(-distance_km / HAZE_DISTANCE_KM)) * clouds.haze_sunward.a,
        0.0,
        1.0,
    );
    // The haze colour is sampled from the atmosphere at two bearings, toward
    // the sun and away from it, and blended by azimuth, because at sunrise and
    // sunset the two halves of the horizon are not remotely the same colour and
    // a single value paints the whole rim the same shade of orange. `dir_xz`
    // vanishes at the zenith, where haze is thinnest anyway; the max() keeps a
    // NaN from propagating out of that corner.
    let dir_xz = vec2<f32>(dir.x, dir.z);
    let sun_xz = vec2<f32>(clouds.sun_direction.x, clouds.sun_direction.z);
    let alignment = clamp(
        dot(dir_xz, sun_xz) / max(length(dir_xz) * length(sun_xz), 1e-4),
        -1.0,
        1.0,
    );
    let color = mix(clouds.haze_away.rgb, clouds.haze_sunward.rgb, 0.5 + 0.5 * alignment);
    return vec4<f32>(color, amount);
}

// The sheet of ice cloud above the deck: cirrus, cirrostratus, altocumulus.
//
// Not marched. It is thin enough that one sample where the ray crosses its
// altitude is the whole of it, and it is most of what stops a sky reading as
// one deck of cloud against a blank blue backdrop.
fn high_cloud(camera_km: vec3<f32>, r0: f32, mu: f32, dir: vec3<f32>, phases: array<f32, 3>) -> Layer {
    let none = Layer(vec4<f32>(0.0), -1.0);
    if clouds.high.y <= 0.0 || clouds.high.w <= 0.0 {
        return none;
    }
    let radius = clouds.planet_radius + clouds.high.x;
    let shell = sphere_roots(r0, mu, radius);
    if !shell.hit {
        return none;
    }
    // From under it the ray leaves through the far root; from above, only a
    // ray angled back down meets the near one.
    let t = select(shell.near, shell.far, r0 < radius);
    if t <= 0.0 {
        return none;
    }
    let ground = sphere_roots(r0, mu, clouds.planet_radius);
    if ground.hit && ground.near > 0.0 && ground.near < t {
        return none;
    }

    let xz = camera_km.xz + dir.xz * t;
    let uv = (xz + clouds.high_offset.xy) * (clouds.high_offset.z / HIGH_PERIOD_KM);
    let looks = textureSampleLevel(cirrus_texture, base_sampler, uv, 0.0).rgb;
    // The same atlas read far wider and turned, so the layer comes and goes
    // across the sky instead of covering it evenly. The scroll is added after
    // the turn, not before: it wraps at a whole number of this lookup's
    // periods only along the axes it is stored in.
    let patchiness = textureSampleLevel(
        cirrus_texture,
        base_sampler,
        (rotate(xz, WEATHER_ROTATION) + clouds.high_offset.xy)
            * (clouds.high_offset.z / HIGH_PERIOD_KM * 0.19),
        0.0,
    ).a;

    // Streaky to wispy across the first half of the range, wispy to round
    // across the second.
    let kind = clamp(clouds.high.z, 0.0, 1.0);
    let look = mix(
        mix(looks.r, looks.g, linear_step(0.0, 0.5, kind)),
        looks.b,
        linear_step(0.5, 1.0, kind),
    );

    // Coverage bends the texture instead of scaling it: low coverage raises it
    // to a high power and leaves only its brightest strands, high coverage
    // flattens it toward a veil.
    let coverage = clamp(clouds.high.y * mix(0.35, 1.65, patchiness), 0.0, 1.0);
    var density = pow(max(look, 1e-4), mix(2.6, 0.7, coverage));
    density *= smoothstep(0.0, 0.7, coverage);

    // Seen at a shallow angle a thin sheet is a long path, which is why high
    // cloud thickens toward the horizon. `slant` is that path over the sheet's
    // own depth, capped so the horizon does not turn solid.
    let incidence = sqrt(max(1.0 - (r0 / radius) * (r0 / radius) * (1.0 - mu * mu), 0.0));
    let slant = min(1.0 / max(incidence, 0.05), 4.0);
    let depth = density * clouds.high.w * slant;
    let alpha = 1.0 - exp(-depth);
    if alpha < 0.002 {
        return none;
    }

    // Lit as a thin slab: the sunlight scattered toward the eye, self-shadowed
    // by half its own depth, plus the sky above it.
    var direct = 0.0;
    var attenuation = 1.0;
    var extinction = 1.0;
    for (var octave = 0u; octave < MS_OCTAVES; octave += 1u) {
        direct += attenuation * exp(-depth * 0.5 * extinction) * phases[octave];
        attenuation *= MS_ATTENUATION;
        extinction *= MS_EXTINCTION;
    }
    var color = (clouds.sun_color.rgb * direct + clouds.ambient_top.rgb) * alpha;
    let haze = haze_at(dir, t);
    color = mix(color, haze.rgb * alpha, haze.a);
    return Layer(vec4<f32>(color, alpha), t);
}

// The deck along one view ray. See `march_clouds`.
fn march_deck(
    camera_km: vec3<f32>,
    r0: f32,
    mu: f32,
    dir: vec3<f32>,
    dither: f32,
    phases: array<f32, 3>,
) -> Layer {
    let none = Layer(vec4<f32>(0.0), -1.0);
    let altitude = camera_km.y;

    let span = layer_interval(r0, mu);
    if span.y <= span.x {
        return none;
    }

    let thickness = clouds.top_height - clouds.bottom_height;
    let march = min(span.y - span.x, MAX_MARCH_KM);
    let steps = max(clouds.view_steps, 1u);

    // A bigger step budget buys finer steps inside cloud as well as more
    // reach. An edge is drawn across one step at its sharpest, and a step that
    // is wide next to the wisps it crosses catches one in this frame's dither
    // and misses it in the next, which shows as edges that jump. The stride
    // through clear air stays the size it was, so the reach does not shrink.
    let slices = clamp(
        f32(steps) * SLICES_PER_STEP,
        1.0 / FINE_STEP_FRACTION,
        MAX_SLICES,
    );
    let fine_km = thickness / slices;
    let coarse_km = thickness * FINE_STEP_FRACTION * COARSE_STEP_RATIO;
    // Counted in fine steps, so it grows with them: the run has to outlast
    // the stride it rewound, or the march strides again from short of the
    // cloud that stopped it and steps clean over it.
    let empty_limit = u32(ceil(f32(EMPTY_RUN_TO_STRIDE) * slices * FINE_STEP_FRACTION));

    var dt = coarse_km;
    var empty_run = 0u;
    // Dithered by the *fine* step, not the stride. The stride only decides where
    // first contact is noticed, and the rewind refines that anyway; scattering
    // the entry point by a whole stride instead just puts a stride's worth of
    // per-pixel disagreement along every cloud edge, which is where the salt-
    // and-pepper speckle on the rims comes from.
    var t = span.x + fine_km * dither;

    var scattered = vec3<f32>(0.0);
    var transmittance = 1.0;
    // Distance to the first cloud the ray meets, for the haze below. -1 = none.
    var hit_distance = -1.0;

    for (var i = 0u; i < steps; i += 1u) {
        // The schedule can overshoot the exit, and `h` is clamped, so a sample
        // past the top of the deck would still report the gradient's value there
        // rather than nothing at all.
        if t > span.y {
            break;
        }

        let h_km = height_at(altitude, mu, r0, t);
        let h = clamp((h_km - clouds.bottom_height) / thickness, 0.0, 1.0);
        let p = vec3<f32>(camera_km.x + dir.x * t, h_km, camera_km.z + dir.z * t);

        // All three are constant across this sample's sun march (see `weather`).
        let sky = weather(p.xz);
        let coverage = clamp(clouds.coverage * sky.x, 0.0, 1.0);
        let kind = sky.y;
        let warp = shape_warp(p.xz);
        let detail_fade =
            (1.0 - clamp(t / DETAIL_FADE_KM, 0.0, 1.0)) * detail_resolved(dt);

        let density = cloud_density(p, h, coverage, kind, warp, detail_fade, dt);

        if density <= 0.0 {
            empty_run += 1u;
            if empty_run >= empty_limit {
                dt = coarse_km;
            }
            t += dt;
            continue;
        }

        // First contact while striding: back up and re-enter at cloud
        // resolution. Shading this sample where it stands would put a whole
        // coarse step of optical depth into one slab, and at cloud densities
        // that is opaque on its own — every cloud would gain a hard front face.
        if dt > fine_km {
            t = max(t - dt, span.x);
            dt = fine_km;
            empty_run = 0u;
            continue;
        }

        empty_run = 0u;

        if hit_distance < 0.0 {
            hit_distance = t;
        }

        let sigma = density * clouds.extinction;
        let step_transmittance = exp(-sigma * dt);
        let sun_depth = sun_optical_depth(p, thickness, coverage, kind, warp, detail_fade);

        // Multiple scattering, as a sum of octaves over the one sun path:
        // each carries less light, is extincted less, and scatters more
        // isotropically than the last. The deepest octave is what keeps a
        // cloud's shaded body lit instead of collapsing to the ambient term.
        var direct = 0.0;
        var attenuation = 1.0;
        var extinction = 1.0;
        for (var octave = 0u; octave < MS_OCTAVES; octave += 1u) {
            direct += attenuation * exp(-sun_depth * extinction) * phases[octave];
            attenuation *= MS_ATTENUATION;
            extinction *= MS_EXTINCTION;
        }

        // Powder: a thin sunlit edge has had little chance to scatter light
        // back toward the eye yet, so it reads darker than its density
        // alone suggests. Without it, cloud rims look like cut paper.
        //
        // Measured over a fixed slice of the deck rather than over `dt`, which
        // the march resizes as it goes — keying it to the step would darken
        // cloud for no reason but which stride the march happened to be on.
        let powder = 1.0 - exp(-sigma * thickness * 0.1);
        let sunlight =
            clouds.sun_color.rgb * direct * mix(1.0, powder, clouds.powder_strength);
        // Skylight is occluded by the cloud above a point as well as lit by
        // the sky around it. The sun march has just measured how much cloud
        // lies toward the sun, which by day is mostly the cloud overhead, so
        // it doubles as that occlusion for free. Without it every underside
        // got the same flat fill whatever towered above it, and the bases read
        // as one painted sheet; with it a thick column has a darker base than
        // a thin wisp, which is most of what makes a base look like a base.
        //
        // Weighted toward the base. Applied evenly it greyed whole clouds:
        // the depth toward the sun is large anywhere inside a cloud a few
        // hundred metres thick, so every body sat at the floor, sunlit sides
        // included. The sky still reaches a cloud's sides and top; it is the
        // underside that has the column standing on it.
        let base_weight = (1.0 - h) * (1.0 - h);
        let sky_occlusion = mix(
            1.0,
            mix(SKY_OCCLUDED, 1.0, exp(-sun_depth * SKY_OCCLUSION_RATE)),
            base_weight,
        );
        let skylight =
            mix(clouds.ambient_bottom.rgb, clouds.ambient_top.rgb, h) * sky_occlusion;

        // Hillaire's energy-conserving integration: integrate the source
        // term across the whole segment analytically instead of sampling it
        // at one point and multiplying by dt, which is what keeps the result
        // stable as the step size changes from zenith to horizon.
        scattered += transmittance * (sunlight + skylight) * (1.0 - step_transmittance);
        transmittance *= step_transmittance;

        if transmittance < clouds.min_transmittance {
            transmittance = 0.0;
            break;
        }

        t += dt;
    }

    let alpha = 1.0 - transmittance;
    if alpha < 0.002 {
        return none;
    }

    let distance_km = select(march, hit_distance, hit_distance >= 0.0);
    let haze = haze_at(dir, distance_km);
    // The colours are premultiplied, so the haze is scaled by alpha to stay in
    // that space.
    let color = mix(scattered, haze.rgb * alpha, haze.a);
    return Layer(vec4<f32>(color, alpha), distance_km);
}

/// The clouds along one view ray: premultiplied colour in the authored
/// (reference-exposure) scale, and coverage. `eye` is in world metres,
/// `dither` in [0, 1) places the first sample within a fine step.
///
/// Shared by the half-resolution sky pass (`lowres.wesl`) and by the sky probe
/// (`probe.wesl`), which marches the same clouds into the environment cubemap
/// so reflections and sky light see them.
fn march_clouds(eye: vec3<f32>, dir: vec3<f32>, dither: f32) -> vec4<f32> {
    let camera_km = eye * 0.001;
    let r0 = clouds.planet_radius + camera_km.y;
    let mu = dir.y;

    // The phase depends only on the angle to the sun, so all of it is hoisted
    // out of the march rather than recomputed at every sample: once per
    // multiple-scattering octave, each wider than the last.
    let cos_theta = dot(dir, clouds.sun_direction.xyz);
    var phases: array<f32, 3>;
    var spread = 1.0;
    for (var octave = 0u; octave < MS_OCTAVES; octave += 1u) {
        phases[octave] = cloud_phase(cos_theta, spread);
        spread *= MS_ECCENTRICITY;
    }

    let deck = march_deck(camera_km, r0, mu, dir, dither, phases);
    let high = high_cloud(camera_km, r0, mu, dir, phases);

    // Nearer over further. The high layer is behind the deck from the ground
    // and in front of it from above both. Premultiplied transparent black is a
    // true no-op against the blend equation, so a ray that met neither returns
    // it rather than discarding.
    if deck.distance < 0.0 {
        return high.color;
    }
    if high.distance < 0.0 {
        return deck.color;
    }
    let deck_in_front = deck.distance <= high.distance;
    let front = select(high.color, deck.color, deck_in_front);
    let back = select(deck.color, high.color, deck_in_front);
    return front + back * (1.0 - front.a);
}

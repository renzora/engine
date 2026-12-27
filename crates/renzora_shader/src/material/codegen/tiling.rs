//! WGSL for anti-tiling and for triplanar projection.
//!
//! The texture is laid down once per hexagonal patch, each copy turned and
//! shifted at random, and a pixel blends the three copies around it, so no two
//! neighbouring patches show the same piece and the repeat has nothing regular
//! left to show. After Mikkelsen, "Practical Real-Time Hex-Tiling" (2022).
//!
//! Two properties are worth keeping when changing this:
//!
//! * **The patches depend on the UV alone.** Colour, normal, roughness and
//!   height are separate nodes that never see each other, and they line up only
//!   because each works out the same patches, turns and weights from the same
//!   UV. Weighting the copies by what was sampled (as the old terrain surface
//!   did, by height) would let the relief drift off the colour.
//! * **A copy that would not show is not read.** The weights are sharpened, so
//!   most pixels need one or two of the three. Every read takes its gradients
//!   as arguments, measured before any branch, because an implicit-derivative
//!   read inside one picks its mip from neighbours that went the other way.

/// The `mat_tile_*` helpers.
pub(super) const ANTI_TILING_WGSL: &str = r#"
struct MatPatches {
    w: vec3<f32>,
    a: vec2<f32>,
    b: vec2<f32>,
    c: vec2<f32>,
};

fn mat_tile_hash(p: vec2<f32>) -> vec2<f32> {
    var q = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + 33.33);
    return fract((q.xx + q.yz) * q.zy);
}

// The three patches around `uv` and how much of each shows. A patch is a
// little over half a repeat across, so none holds a whole copy of the image.
fn mat_tile_patches(uv: vec2<f32>) -> MatPatches {
    let s = uv * 1.7320508;
    let skewed = vec2<f32>(s.x, -0.57735027 * s.x + 1.15470054 * s.y);
    let corner = floor(skewed);
    let f = fract(skewed);
    let z = 1.0 - f.x - f.y;
    let upper = step(0.0, -z);
    let flip = 2.0 * upper - 1.0;
    var h: MatPatches;
    h.a = corner + vec2<f32>(upper, upper);
    h.b = corner + vec2<f32>(upper, 1.0 - upper);
    h.c = corner + vec2<f32>(1.0 - upper, upper);
    // Sharpened: an even blend of three copies washes the detail out. The
    // small cut then drops a copy to exactly zero, without a visible step.
    var w = max(vec3<f32>(-z * flip, upper - f.y * flip, upper - f.x * flip), vec3<f32>(0.0));
    w = w * w;
    w = w * w;
    w = max(w / max(w.x + w.y + w.z, 1e-6) - 0.03, vec3<f32>(0.0));
    h.w = w / max(w.x + w.y + w.z, 1e-6);
    return h;
}

// Turns UVs into a patch's own copy. `spin` 1 is any angle, 0 none.
fn mat_tile_turn(cell: vec2<f32>, spin: f32) -> mat2x2<f32> {
    let angle = (mat_tile_hash(cell).x - 0.5) * 6.2831853 * spin;
    return mat2x2<f32>(cos(angle), sin(angle), -sin(angle), cos(angle));
}

fn mat_tile_shift(cell: vec2<f32>) -> vec2<f32> {
    return mat_tile_hash(cell + vec2<f32>(17.31, 5.17));
}

fn mat_tile_copy(tex: texture_2d<f32>, smp: sampler, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>, cell: vec2<f32>, spin: f32) -> vec4<f32> {
    let turn = mat_tile_turn(cell, spin);
    return textureSampleGrad(tex, smp, turn * uv + mat_tile_shift(cell), turn * gx, turn * gy);
}

fn mat_tile_sample(tex: texture_2d<f32>, smp: sampler, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>, spin: f32, on: bool) -> vec4<f32> {
    if !on {
        return textureSampleGrad(tex, smp, uv, gx, gy);
    }
    let h = mat_tile_patches(uv);
    var sum = vec4<f32>(0.0);
    if h.w.x > 0.0 { sum += h.w.x * mat_tile_copy(tex, smp, uv, gx, gy, h.a, spin); }
    if h.w.y > 0.0 { sum += h.w.y * mat_tile_copy(tex, smp, uv, gx, gy, h.b, spin); }
    if h.w.z > 0.0 { sum += h.w.z * mat_tile_copy(tex, smp, uv, gx, gy, h.c, spin); }
    return sum;
}

// One copy of a normal map as a tilt along (u, v). Green points up the image,
// against v, unless `green` is -1 (a DirectX map). The tilt is turned back
// with its patch, or the light would seem to move from one to the next.
fn mat_tile_tilt_copy(tex: texture_2d<f32>, smp: sampler, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>, cell: vec2<f32>, spin: f32, green: f32) -> vec2<f32> {
    let n = mat_tile_copy(tex, smp, uv, gx, gy, cell, spin).rg * 2.0 - 1.0;
    return transpose(mat_tile_turn(cell, spin)) * vec2<f32>(n.x, -n.y * green);
}

fn mat_tile_tilt(tex: texture_2d<f32>, smp: sampler, uv: vec2<f32>, gx: vec2<f32>, gy: vec2<f32>, spin: f32, green: f32, on: bool) -> vec2<f32> {
    if !on {
        let n = textureSampleGrad(tex, smp, uv, gx, gy).rg * 2.0 - 1.0;
        return vec2<f32>(n.x, -n.y * green);
    }
    let h = mat_tile_patches(uv);
    var sum = vec2<f32>(0.0);
    if h.w.x > 0.0 { sum += h.w.x * mat_tile_tilt_copy(tex, smp, uv, gx, gy, h.a, spin, green); }
    if h.w.y > 0.0 { sum += h.w.y * mat_tile_tilt_copy(tex, smp, uv, gx, gy, h.b, spin, green); }
    if h.w.z > 0.0 { sum += h.w.z * mat_tile_tilt_copy(tex, smp, uv, gx, gy, h.c, spin, green); }
    return sum;
}
"#;

/// The `mat_tri_*` helpers, which call the ones above.
///
/// With anti-tiling the side projections stand the image upright and only
/// shift its patches, so strata in a rock face stay level. Without it they
/// keep the axes Triplanar Sample has always used (`yz` and `xy`), so a saved
/// material looks as it did, and the normal map follows the same choice.
pub(super) const TRIPLANAR_WGSL: &str = r#"
// How much each projection shows, an axis that barely does cut to zero so its
// reads are skipped: on a hillside one or two carry the whole pixel.
fn mat_tri_weights(n: vec3<f32>, sharpness: f32) -> vec3<f32> {
    var w = pow(abs(n), vec3<f32>(sharpness));
    w = max(w / max(w.x + w.y + w.z, 1e-6) - 0.02, vec3<f32>(0.0));
    return w / max(w.x + w.y + w.z, 1e-6);
}

fn mat_tri_x(p: vec3<f32>, on: bool) -> vec2<f32> {
    return select(p.yz, vec2<f32>(p.z, -p.y), on);
}

fn mat_tri_z(p: vec3<f32>, on: bool) -> vec2<f32> {
    return select(p.xy, vec2<f32>(p.x, -p.y), on);
}

fn mat_tri_sample(tex: texture_2d<f32>, smp: sampler, p: vec3<f32>, gx: vec3<f32>, gy: vec3<f32>, n: vec3<f32>, sharpness: f32, on: bool) -> vec4<f32> {
    let w = mat_tri_weights(n, sharpness);
    var sum = vec4<f32>(0.0);
    if w.x > 0.0 { sum += w.x * mat_tile_sample(tex, smp, mat_tri_x(p, on), mat_tri_x(gx, on), mat_tri_x(gy, on), 0.0, on); }
    if w.y > 0.0 { sum += w.y * mat_tile_sample(tex, smp, p.xz, gx.xz, gy.xz, 1.0, on); }
    if w.z > 0.0 { sum += w.z * mat_tile_sample(tex, smp, mat_tri_z(p, on), mat_tri_z(gx, on), mat_tri_z(gy, on), 0.0, on); }
    return sum;
}

fn mat_tri_height(tilt: vec2<f32>) -> f32 {
    return sqrt(max(0.0, 1.0 - dot(tilt, tilt)));
}

// The world-space normal: each projection's tilt laid along its own two world
// axes over the surface normal (a whiteout blend), then mixed by the weights.
fn mat_tri_normal(tex: texture_2d<f32>, smp: sampler, p: vec3<f32>, gx: vec3<f32>, gy: vec3<f32>, n: vec3<f32>, sharpness: f32, strength: f32, green: f32, on: bool) -> vec3<f32> {
    let w = mat_tri_weights(n, sharpness);
    var sum = vec3<f32>(0.0);
    if w.x > 0.0 {
        let t = strength * mat_tile_tilt(tex, smp, mat_tri_x(p, on), mat_tri_x(gx, on), mat_tri_x(gy, on), 0.0, green, on);
        let along = select(t, vec2<f32>(-t.y, t.x), on);
        sum += w.x * vec3<f32>(mat_tri_height(t) * n.x, n.y + along.x, n.z + along.y);
    }
    if w.y > 0.0 {
        let t = strength * mat_tile_tilt(tex, smp, p.xz, gx.xz, gy.xz, 1.0, green, on);
        sum += w.y * vec3<f32>(n.x + t.x, mat_tri_height(t) * n.y, n.z + t.y);
    }
    if w.z > 0.0 {
        let t = strength * mat_tile_tilt(tex, smp, mat_tri_z(p, on), mat_tri_z(gx, on), mat_tri_z(gy, on), 0.0, green, on);
        let along = select(t, vec2<f32>(t.x, -t.y), on);
        sum += w.z * vec3<f32>(n.x + along.x, n.y + along.y, mat_tri_height(t) * n.z);
    }
    return normalize(sum);
}
"#;

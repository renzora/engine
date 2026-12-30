// Colliders as part of the liquid, for the generated `fluid_apply`.
//
// A particle against a wall has no neighbours behind it, so by its own count it
// is not crowded, and a pool packs its outer layers nearly twice as tight as
// its middle: a third of a small tank's volume went that way. So a wall counts
// as liquid at rest: it adds the density the missing neighbours would have, and
// pushes back as they would.
//
// The wall is taken to be flat within a smoothing radius. The part of the
// density kernel past a flat wall at distance t (in smoothing radii) then has a
// closed form: 1/2 - 315/256 * integral of (1 - u^2)^4 from 0 to t.

struct Wall {
    // The nearest point of the surface, and the way out of the solid there.
    at: vec3<f32>,
    out: vec3<f32>,
};

// The part of the kernel no wall covers, and the walls' density gradient.
var<private> wall_open: f32;
var<private> wall_push: vec3<f32>;

fn walls_begin() {
    wall_open = 1.0;
    wall_push = vec3<f32>(0.0);
}

fn wall_add(p: vec3<f32>, at: vec3<f32>, out: vec3<f32>) {
    let d = p - at;
    let s = length(d);
    // Not `>=`, so a wall whose geometry is NaN adds nothing.
    if !(s < fluid.scale.x) {
        return;
    }
    var away = d / max(s, 1e-12);
    if s < fluid.scale.x * 1e-3 {
        away = san3(out / max(length(out), 1e-12));
    }
    let t = s * fluid.scale.z;
    let u = t * t;
    let covered = 0.5 - 1.23046875 * t * (1.0 - u * (4.0 / 3.0 - u * (1.2 - u * (4.0 / 7.0 - u / 9.0))));
    // Multiplied and not summed: in a corner two walls cover some of the same
    // space.
    wall_open = wall_open * (1.0 - clamp(covered, 0.0, 0.5));
    let q = (1.0 - u) * (1.0 - u);
    wall_push = wall_push + away * (1.23046875 * q * q * fluid.scale.z);
}

// How many walls a collider has: a box has six on the inside. From outside, a
// particle is near one face of it.
fn wall_count(shape: u32, contain: bool) -> u32 {
    return select(1u, 6u, shape == 2u && contain);
}

fn wall_of(shape: u32, contain: bool, a: vec3<f32>, b: vec3<f32>, p: vec3<f32>, k: u32) -> Wall {
    // What `collide` ignores is no wall either: far enough away to add nothing.
    let none = Wall(vec3<f32>(1e30), vec3<f32>(0.0));
    if shape == 0u {
        let n = normalize_or_zero(b);
        if all(n == vec3<f32>(0.0)) {
            return none;
        }
        return Wall(p - n * dot(p - a, n), n);
    }
    if shape == 1u {
        if b.x == 0.0 {
            return none;
        }
        let d = p - a;
        let out = d / max(length(d), 1e-12);
        return Wall(a + out * abs(b.x), select(out, -out, contain));
    }
    let half = abs(b) * 0.5;
    if contain {
        let side = select(-1.0, 1.0, (k & 1u) == 1u);
        let unit = axis_unit(k / 2u);
        let face = a + unit * (side * half);
        return Wall(p + unit * (face - p), -side * unit);
    }
    let d = p - a;
    let past = abs(d) - half;
    var axis = 0u;
    if past.y > past.x {
        axis = 1u;
    }
    if past.z > past[axis] {
        axis = 2u;
    }
    return Wall(a + clamp(d, -half, half), axis_unit(axis) * select(-1.0, 1.0, d[axis] >= 0.0));
}

// The walls' share of a pass's correction: the particle's own multiplier, since
// a wall has no crowding of its own.
fn wall_shift(multiplier: f32) -> vec3<f32> {
    let by = san3(wall_push * -multiplier);
    let far = length(by);
    return by * min(1.0, fluid.kernel.w / max(far, 1e-12));
}

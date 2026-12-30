// A fluid against the level, for the generated `update` and `fluid_apply`. The
// level is triangles in a hashed grid, gathered by `gpu::level`, in the world's
// space. A particle's own cell lists every triangle within `level_reach` of it.
//
// A triangle has no inside, so nothing here can tell that a particle is on the
// wrong side of one. Instead no particle ever crosses: every move is swept from
// a place it was at rightly, and one that cannot be made to fit is not made.

@group(2) @binding(0) var<storage, read> level: array<u32>;

const LEVEL_HEAD: u32 = 8u;

struct LevelHit {
    hit: bool,
    // On the triangle, and its normal on the side the sweep came from.
    at: vec3<f32>,
    normal: vec3<f32>,
};

// The surfaces the last `level_move` met, and those `level_walls` found.
var<private> level_hits: u32;
var<private> level_normal: array<vec3<f32>, 8>;
// A point, and a radius round it with nothing in it; 0 until one is measured.
var<private> level_open: vec4<f32>;
// The triangles near the particle, so a cell is read once and not at every
// question: every one within `level_about.w` of `level_about.xyz` is here. A
// street's worth of rubble in one cell cost six times the rest of the solver.
const LEVEL_KEPT: u32 = 16u;
var<private> level_about: vec4<f32>;
var<private> level_kept: u32;
var<private> level_near: array<u32, 16>;
var<private> level_count: u32;
var<private> level_at: array<vec3<f32>, 3>;
var<private> level_out: array<vec3<f32>, 3>;

fn level_reach() -> f32 {
    return bitcast<f32>(level[2]);
}

// World units to a simulation unit; `world_scale` in level.rs.
fn level_scale(m: mat4x4<f32>) -> f32 {
    return max(length(m[0].xyz), max(length(m[1].xyz), length(m[2].xyz)));
}

// How far off a surface a particle is kept: enough that rounding never puts it
// on the other side.
fn level_clear(radius: f32) -> f32 {
    return clamp(max(san(radius), level_reach() * 0.035), 0.0005, max(level_reach() * 0.9, 0.0005));
}

// The entries of the cell `p` is in.
fn level_run(p: vec3<f32>) -> vec2<u32> {
    let c = bitcast<vec3<u32>>(vec3<i32>(floor(p * bitcast<f32>(level[1]))));
    let b = LEVEL_HEAD + (((c.x * 73856093u) ^ (c.y * 19349663u) ^ (c.z * 83492791u)) & level[0]);
    return vec2<u32>(level[b], level[b + 1u]) + level[3];
}

fn level_corner(word: u32) -> vec3<f32> {
    return vec3<f32>(bitcast<f32>(level[word]), bitcast<f32>(level[word + 1u]), bitcast<f32>(level[word + 2u]));
}

// The first triangle between two points.
fn level_crossing(p0: vec3<f32>, p1: vec3<f32>) -> LevelHit {
    var out = LevelHit(false, vec3<f32>(0.0), vec3<f32>(0.0));
    let d = p1 - p0;
    let far = length(d);
    if !(far > 0.0) {
        return out;
    }
    let kept = level_covers(p0, 0.0) && level_covers(p1, 0.0);
    // Two reaches apart, so no point of the way is further than one from the
    // cell that is read for it.
    let looks = select(clamp(ceil(far / (2.0 * level_reach())), 1.0, 16.0), 1.0, kept);
    var first = 2.0;
    for (var s = 0.0; s < looks; s = s + 1.0) {
        var run = vec2<u32>(0u, level_kept);
        if !kept {
            run = level_run(p0 + d * ((s + 0.5) / looks));
        }
        for (var k = run.x; k < run.y; k = k + 1u) {
            var w = 0u;
            if kept {
                w = level_near[k];
            } else {
                w = level[k];
            }
            let a = level_corner(w);
            let ab = level_corner(w + 3u) - a;
            let ac = level_corner(w + 6u) - a;
            let n = cross(ab, ac);
            let s0 = dot(n, p0 - a);
            let s1 = dot(n, p1 - a);
            if s0 == 0.0 || s1 * sign(s0) > 0.0 {
                continue;
            }
            let t = s0 / (s0 - s1);
            if !(t < first) {
                continue;
            }
            // A hair wider than it is, so nothing slips between two that share
            // an edge.
            let q = p0 + d * t - a;
            let nn = dot(n, n);
            let v = dot(cross(q, ac), n) / nn;
            let u = dot(cross(ab, q), n) / nn;
            if v < -2e-4 || u < -2e-4 || u + v > 1.0002 {
                continue;
            }
            first = t;
            out = LevelHit(true, a, n * (sign(s0) / sqrt(nn)));
        }
    }
    return out;
}

// The point of a triangle nearest to `p` (Ericson, Real-Time Collision
// Detection, 5.1.5).
fn level_closest(p: vec3<f32>, a: vec3<f32>, ab: vec3<f32>, ac: vec3<f32>) -> vec3<f32> {
    let ap = p - a;
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = ap - ab;
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return a + ab;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = ap - ac;
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return a + ac;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return a + ab + (ac - ab) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    return a + (ab * vb + ac * vc) / (va + vb + vc);
}

// Whether `level_near` has every triangle within `r` of `p`.
fn level_covers(p: vec3<f32>, r: f32) -> bool {
    return distance(p, level_about.xyz) + r <= level_about.w;
}

// Read the cell `p` is in, keep the triangles near `p`, and measure the room it
// has. When there are too many the furthest go, and what is left covers less.
fn level_gather(p: vec3<f32>) {
    var far_of: array<f32, 16>;
    var covers = level_reach();
    var room = covers;
    level_kept = 0u;
    let run = level_run(p);
    for (var k = run.x; k < run.y; k = k + 1u) {
        let w = level[k];
        let a = level_corner(w);
        let far = distance(p, level_closest(p, a, level_corner(w + 3u) - a, level_corner(w + 6u) - a));
        room = min(room, far);
        if !(far < covers) {
            continue;
        }
        if level_kept < LEVEL_KEPT {
            level_near[level_kept] = w;
            far_of[level_kept] = far;
            level_kept = level_kept + 1u;
            continue;
        }
        var last = 0u;
        for (var j = 1u; j < LEVEL_KEPT; j = j + 1u) {
            if far_of[j] > far_of[last] {
                last = j;
            }
        }
        if far < far_of[last] {
            covers = far_of[last];
            level_near[last] = w;
            far_of[last] = far;
        } else {
            covers = far;
        }
    }
    level_about = vec4<f32>(p, covers);
    level_open = vec4<f32>(p, room);
}

// The nearest point of the level to `p`, w its distance, leaving out what lies
// in or behind the first `skip` walls found: the space there is theirs already.
// Told by the plane and not by the direction, or the next triangle of the same
// floor, seen at a slant, would be a wall that pushes sideways. What is further
// than `r` may not be found; w is huge when nothing is.
fn level_nearest(p: vec3<f32>, r: f32, skip: u32) -> vec4<f32> {
    var out = vec4<f32>(0.0, 0.0, 0.0, 1e30);
    let kept = level_covers(p, r);
    var run = vec2<u32>(0u, level_kept);
    if !kept {
        run = level_run(p);
    }
    for (var k = run.x; k < run.y; k = k + 1u) {
        var w = 0u;
        if kept {
            w = level_near[k];
        } else {
            w = level[k];
        }
        let a = level_corner(w);
        let q = level_closest(p, a, level_corner(w + 3u) - a, level_corner(w + 6u) - a);
        let off = p - q;
        let far = length(off);
        if !(far < out.w) {
            continue;
        }
        var same = false;
        for (var j = 0u; j < skip; j = j + 1u) {
            same = same || dot(q - level_at[j], level_out[j]) < 0.5 * dot(p - level_at[j], level_out[j]);
        }
        if !same {
            out = vec4<f32>(q, far);
        }
    }
    return out;
}

// Up to three walls near `p`: a floor, and the two of a corner. The triangles
// of one flat surface are one wall, or a finely cut floor would count as many.
fn level_walls(p: vec3<f32>) {
    level_count = 0u;
    // A wall counts within a smoothing radius, and the grid reaches half as far
    // again (`LOOK_AHEAD` in level.rs): what it is clear of by that much stays
    // clear for a while.
    let counts = level_reach() / 1.5;
    if level_open.w - distance(level_open.xyz, p) > counts {
        return;
    }
    if level_about.w <= 0.0 {
        level_gather(p);
    }
    for (var k = 0u; k < 3u; k = k + 1u) {
        let near = level_nearest(p, counts, k);
        if !(near.w < counts) || near.w <= 0.0 {
            return;
        }
        level_at[k] = near.xyz;
        level_out[k] = (p - near.xyz) / near.w;
        level_count = k + 1u;
    }
}

fn level_met(normal: vec3<f32>) {
    if level_hits < 8u {
        level_normal[level_hits] = normal;
        level_hits = level_hits + 1u;
    }
}

// Where a particle ends up that is at `p0` and would go to `p1`: along what it
// meets, and `clear` off every surface.
fn level_move(p0: vec3<f32>, p1: vec3<f32>, clear: f32) -> vec3<f32> {
    level_hits = 0u;
    // Most of a liquid is nowhere near a wall, and is let go by the distance to
    // the nearest, which `level_walls` has mostly measured already.
    if level_open.w <= 0.0 {
        level_gather(p1);
    }
    if level_open.w - distance(level_open.xyz, p1) > distance(p0, p1) + clear {
        return p1;
    }
    if level_about.w <= 0.0 {
        level_gather(p1);
    }
    var p = p1;
    var fits = false;
    for (var k = 0u; k < 4u; k = k + 1u) {
        let wall = level_crossing(p0, p);
        if !wall.hit {
            fits = true;
            break;
        }
        level_met(wall.normal);
        p = p + wall.normal * (clear - dot(wall.normal, p - wall.at));
    }
    if !fits {
        return p0;
    }
    var eased = false;
    for (var k = 0u; k < 3u; k = k + 1u) {
        let near = level_nearest(p, clear, 0u);
        if !(near.w < clear) || near.w <= 0.0 {
            break;
        }
        let away = (p - near.xyz) / near.w;
        level_met(away);
        p = p + away * (clear - near.w);
        eased = true;
    }
    if eased && level_crossing(p0, p).hit {
        return p0;
    }
    return p;
}

// The backdrop's seasonal looks: the colours `waves.wesl` paints its sky and
// ribbons in, and the decoration drawn over them.
//
// Appended to `waves.wesl` by `waves.rs`, so it uses that file's helpers and
// has no import or entry point of its own. Positions are in the same design
// units (the window is 760 tall), y down.
//
// Every sky stays dark and leans violet or blue: the launcher's cards and text
// are tinted for the everyday sky and are not recoloured with it.
//
// Everything here must also look right at t = 0, which is all that Launcher
// Effects set to Reduced ever shows.

// The numbers `season.rs` sends.
const SEASON_NEW_YEAR: i32 = 1;
const SEASON_VALENTINES: i32 = 2;
const SEASON_EASTER: i32 = 3;
const SEASON_HALLOWEEN: i32 = 4;
const SEASON_CHRISTMAS: i32 = 5;

struct Palette {
    sky: vec3<f32>,
    // The three glows: top left, bottom right, and the soft one right of centre.
    top: vec3<f32>,
    foot: vec3<f32>,
    side: vec3<f32>,
    // The two colours each ribbon shifts between: A in front, B behind.
    a0: vec3<f32>,
    a1: vec3<f32>,
    b0: vec3<f32>,
    b1: vec3<f32>,
};

fn season_palette(season: i32) -> Palette {
    // The everyday look.
    var c = Palette(
        hex(18.0, 8.0, 48.0),
        hex(75.0, 31.0, 176.0), hex(11.0, 110.0, 158.0), hex(214.0, 40.0, 150.0),
        hex(94.0, 240.0, 255.0), hex(154.0, 124.0, 255.0),
        hex(255.0, 95.0, 203.0), hex(255.0, 184.0, 107.0),
    );
    if (season == SEASON_NEW_YEAR) {
        c = Palette(
            hex(10.0, 8.0, 42.0),
            hex(58.0, 40.0, 150.0), hex(20.0, 66.0, 150.0), hex(190.0, 120.0, 50.0),
            hex(255.0, 212.0, 120.0), hex(255.0, 244.0, 206.0),
            hex(140.0, 160.0, 255.0), hex(255.0, 130.0, 205.0),
        );
    } else if (season == SEASON_VALENTINES) {
        c = Palette(
            hex(34.0, 6.0, 42.0),
            hex(122.0, 24.0, 134.0), hex(178.0, 26.0, 92.0), hex(255.0, 80.0, 140.0),
            hex(255.0, 120.0, 175.0), hex(200.0, 130.0, 255.0),
            hex(255.0, 74.0, 118.0), hex(255.0, 184.0, 156.0),
        );
    } else if (season == SEASON_EASTER) {
        c = Palette(
            hex(26.0, 14.0, 60.0),
            hex(112.0, 76.0, 200.0), hex(36.0, 140.0, 126.0), hex(255.0, 140.0, 184.0),
            hex(150.0, 255.0, 212.0), hex(255.0, 238.0, 150.0),
            hex(255.0, 160.0, 212.0), hex(182.0, 172.0, 255.0),
        );
    } else if (season == SEASON_HALLOWEEN) {
        c = Palette(
            hex(20.0, 7.0, 38.0),
            hex(88.0, 28.0, 148.0), hex(186.0, 74.0, 12.0), hex(120.0, 40.0, 160.0),
            hex(255.0, 142.0, 40.0), hex(160.0, 96.0, 255.0),
            hex(150.0, 240.0, 90.0), hex(255.0, 96.0, 50.0),
        );
    } else if (season == SEASON_CHRISTMAS) {
        c = Palette(
            hex(9.0, 11.0, 44.0),
            hex(34.0, 46.0, 144.0), hex(10.0, 104.0, 88.0), hex(180.0, 30.0, 74.0),
            hex(110.0, 255.0, 182.0), hex(150.0, 220.0, 255.0),
            hex(255.0, 84.0, 96.0), hex(255.0, 206.0, 120.0),
        );
    }
    return c;
}

// ── Shared shapes ──

// Coverage of a shape from its distance.
fn inside(d: f32, aa: f32) -> f32 {
    return 1.0 - smoothstep(-0.5 * aa, 0.5 * aa, d);
}

fn turn(p: vec2<f32>, angle: f32) -> vec2<f32> {
    let s = sin(angle);
    let c = cos(angle);
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn segment(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 {
    let ab = b - a;
    return length(p - a - ab * clamp(dot(p - a, ab) / dot(ab, ab), 0.0, 1.0));
}

struct Drifter {
    // From the drifter's centre to this pixel.
    q: vec2<f32>,
    id: u32,
};

// The one drifter that can cover this pixel in an endless field of them moving
// at `vel`. Each lives in a square cell of `size` and strays at most 0.3 of it
// from the middle, so anything smaller than 0.2 of `size` across its radius
// never reaches a neighbour and one lookup is enough. Each column is slid by its
// own amount, or the field would show its rows.
fn drifter(p: vec2<f32>, size: f32, vel: vec2<f32>, t: f32, seed: u32) -> Drifter {
    var w = p - vel * t;
    let column = floor(w.x / size);
    let col_id = u32(i32(column) + 65536) * 73856093u + seed;
    w.y = w.y + hash(col_id) * size;
    let row = floor(w.y / size);
    let id = col_id ^ (u32(i32(row) + 65536) * 19349663u);
    let stray = vec2<f32>(hash(id + 1u) - 0.5, hash(id + 2u) - 0.5) * 0.4;
    let sway = 0.1 * sin(t * (0.5 + 0.5 * hash(id + 3u)) + TAU * hash(id + 4u));
    let centre = (vec2<f32>(column, row) + vec2<f32>(0.5 + stray.x + sway, 0.5 + stray.y)) * size;
    return Drifter(w - centre, id);
}

// ── Christmas: snow, with a few large crystals ──

// A six-armed crystal of radius `r`, as a distance to its lines.
fn crystal(q: vec2<f32>, r: f32) -> f32 {
    let sector = TAU / 6.0;
    let angle = atan2(q.y, q.x);
    let a = abs(angle - round(angle / sector) * sector);
    let p = length(q) * vec2<f32>(cos(a), sin(a));
    let branch = vec2<f32>(0.5, 0.866) * r;
    var d = segment(p, vec2<f32>(0.0), vec2<f32>(r, 0.0));
    d = min(d, segment(p, vec2<f32>(0.42 * r, 0.0), vec2<f32>(0.42 * r, 0.0) + 0.3 * branch));
    d = min(d, segment(p, vec2<f32>(0.7 * r, 0.0), vec2<f32>(0.7 * r, 0.0) + 0.2 * branch));
    return d;
}

fn snow(col_in: vec3<f32>, p: vec2<f32>, t: f32, aa: f32) -> vec3<f32> {
    var col = col_in;
    let white = hex(232.0, 240.0, 255.0);
    // Far to near: larger, faster, softer.
    for (var i = 0; i < 4; i = i + 1) {
        let n = f32(i);
        let s = drifter(p, 44.0 + 30.0 * n, vec2<f32>(6.0 + 4.0 * n, 22.0 + 15.0 * n), t, u32(i) * 977u);
        if (hash(s.id + 5u) > 0.35) {
            let r = (0.8 + 0.7 * n) * (0.7 + 0.6 * hash(s.id + 6u));
            let soft = aa + 0.35 * r;
            let flake = 1.0 - smoothstep(r - soft, r + soft, length(s.q));
            col = over(col, white, flake * (0.42 + 0.08 * n));
        }
    }
    let big = drifter(p, 230.0, vec2<f32>(9.0, 30.0), t, 7919u);
    if (hash(big.id + 5u) > 0.45) {
        let r = 9.0 + 9.0 * hash(big.id + 6u);
        let spin = (hash(big.id + 7u) - 0.5) * 0.8 * t + TAU * hash(big.id + 8u);
        let d = crystal(turn(big.q, spin), r);
        col = over(col, white, 0.55 * hair(d, 0.6, aa) + 0.10 * glow(length(big.q), r * 0.7));
    }
    return col;
}

// ── Valentine's Day: rising hearts ──

// A heart one unit tall with its point at the origin, y up.
fn heart(p_in: vec2<f32>) -> f32 {
    let p = vec2<f32>(abs(p_in.x), p_in.y);
    if (p.x + p.y > 1.0) {
        return length(p - vec2<f32>(0.25, 0.75)) - 0.35355;
    }
    let a = p - vec2<f32>(0.0, 1.0);
    let b = p - 0.5 * max(p.x + p.y, 0.0);
    return sqrt(min(dot(a, a), dot(b, b))) * sign(p.x - p.y);
}

fn hearts(col_in: vec3<f32>, p: vec2<f32>, t: f32, aa: f32) -> vec3<f32> {
    var col = col_in;
    for (var i = 0; i < 3; i = i + 1) {
        let n = f32(i);
        let h = drifter(p, 90.0 + 70.0 * n, vec2<f32>(3.0, -(14.0 + 8.0 * n)), t, u32(i) * 1301u);
        if (hash(h.id + 5u) > 0.45) {
            let size = (9.0 + 9.0 * n) * (0.7 + 0.6 * hash(h.id + 6u));
            let tilt = 0.35 * sin(t * 0.6 + TAU * hash(h.id + 7u));
            let q = turn(h.q, tilt) / size;
            let d = heart(vec2<f32>(q.x, 0.55 - q.y)) * size;
            let tint = mix(hex(255.0, 96.0, 140.0), hex(255.0, 176.0, 208.0), hash(h.id + 8u));
            // A clear body with a brighter rim, like blown glass.
            let body = inside(d, aa) * 0.30;
            let rim = hair(abs(d + 0.6), 1.0, aa) * 0.55;
            col = over(col, tint, body + rim + 0.10 * glow(max(d, 0.0), 0.25 * size));
        }
    }
    return col;
}

// ── Easter: painted eggs and petals ──

fn easter(col_in: vec3<f32>, p: vec2<f32>, t: f32, aa: f32) -> vec3<f32> {
    var col = col_in;
    // Petals: slim ovals tumbling down, which is why their width breathes.
    for (var i = 0; i < 2; i = i + 1) {
        let n = f32(i);
        let f = drifter(p, 74.0 + 46.0 * n, vec2<f32>(12.0 + 6.0 * n, 20.0 + 10.0 * n), t, u32(i) * 1543u);
        if (hash(f.id + 5u) > 0.4) {
            let r = 4.0 + 3.0 * n;
            let phase = TAU * hash(f.id + 6u);
            let flat = 0.25 + 0.3 * abs(sin(t * 0.9 + phase));
            let q = turn(f.q, t * 0.4 + phase) / vec2<f32>(1.0, flat);
            let petal = hex(255.0, 190.0, 220.0);
            col = over(col, petal, 0.55 * inside((length(q) - r) * flat, aa));
        }
    }
    // Eggs, floating up slowly.
    let e = drifter(p, 210.0, vec2<f32>(4.0, -13.0), t, 6007u);
    if (hash(e.id + 5u) > 0.4) {
        let r = 15.0 + 9.0 * hash(e.id + 6u);
        let q = turn(e.q, 0.35 * sin(t * 0.5 + TAU * hash(e.id + 7u))) / r;
        // Narrower towards the top (y is down).
        let d = (length(vec2<f32>(q.x / (0.74 + 0.12 * q.y), q.y)) - 1.0) * r * 0.74;
        let pick = hash(e.id + 8u);
        var shell = hex(255.0, 158.0, 200.0);
        var paint = hex(255.0, 240.0, 176.0);
        if (pick > 0.66) {
            shell = hex(140.0, 226.0, 200.0);
            paint = hex(255.0, 246.0, 250.0);
        } else if (pick > 0.33) {
            shell = hex(178.0, 164.0, 255.0);
            paint = hex(255.0, 196.0, 222.0);
        }
        // A zigzag band across the middle and a stripe either side of it.
        let edge = aa / r;
        let zigzag = abs(q.y - 0.16 * (abs(fract(q.x * 2.2) * 2.0 - 1.0) - 0.5)) - 0.09;
        let stripe = abs(abs(q.y) - 0.46) - 0.05;
        var painted = mix(shell, paint, inside(min(zigzag, stripe), edge));
        // Lit from the upper left.
        painted = painted * (0.82 + 0.18 * clamp(-q.x - q.y, -1.0, 1.0));
        col = over(col, shell, 0.12 * glow(max(d, 0.0), 0.5 * r));
        col = over(col, painted, 0.72 * inside(d, aa));
    }
    return col;
}

// ── Halloween: a moon with bats, and floating jack-o'-lanterns ──

// Where the moon hangs. `width` is the window's, in design units.
fn moon_centre(width: f32) -> vec2<f32> {
    return vec2<f32>(0.82 * width, 150.0);
}

// Drawn under the ribbons, so they pass in front of it.
fn moon(col_in: vec3<f32>, p: vec2<f32>, width: f32, aa: f32) -> vec3<f32> {
    let q = p - moon_centre(width);
    let r = 52.0;
    let d = length(q) - r;
    var face = hex(255.0, 222.0, 168.0);
    // Three soft seas.
    face = over(face, hex(214.0, 168.0, 122.0), 0.55 * glow(length(q - vec2<f32>(-16.0, -12.0)), 11.0));
    face = over(face, hex(214.0, 168.0, 122.0), 0.45 * glow(length(q - vec2<f32>(14.0, 8.0)), 14.0));
    face = over(face, hex(214.0, 168.0, 122.0), 0.40 * glow(length(q - vec2<f32>(-10.0, 24.0)), 8.0));
    let halo = over(col_in, hex(255.0, 170.0, 90.0), 0.34 * glow(max(d, 0.0), 46.0));
    return over(halo, face, 0.82 * inside(d, aa));
}

// A bat one unit from body to wingtip, y up. `flap` is -1 to 1.
fn bat(p: vec2<f32>, flap: f32) -> f32 {
    let x = abs(p.x);
    // The wings bend up and down about the body.
    let y = p.y - flap * 0.4 * x;
    let taper = max(1.0 - x, 0.0);
    let upper = 0.62 * sqrt(x) * taper;
    // Scalloped along the trailing edge.
    let lower = -0.36 * taper * (0.45 + 0.55 * abs(cos(x * 8.0)));
    let wings = max(max(y - upper, lower - y), x - 1.0);
    let body = (length(vec2<f32>(p.x / 0.12, p.y / 0.26)) - 1.0) * 0.12;
    let ears = max(abs(x - 0.06) * 3.0 + p.y - 0.36, 0.1 - p.y) * 0.32;
    return min(wings, min(body, ears));
}

fn bats(col_in: vec3<f32>, p: vec2<f32>, width: f32, t: f32, aa: f32) -> vec3<f32> {
    var col = col_in;
    let centre = moon_centre(width);
    // They never leave the moon's surroundings, where their dark shapes show.
    if (length(p - centre) > 170.0) {
        return col;
    }
    for (var i = 0; i < 5; i = i + 1) {
        let n = f32(i);
        let angle = t * (0.16 + 0.03 * n) + n * 1.31;
        let reach = vec2<f32>(48.0 + 17.0 * n, 20.0 + 9.0 * n);
        let bob = 5.0 * sin(t * 1.3 + n * 2.1);
        let at = centre + vec2<f32>(cos(angle), sin(angle)) * reach + vec2<f32>(0.0, bob);
        let size = 13.0 + 2.5 * f32((i * 3) % 5);
        let q = (p - at) / size;
        let d = bat(vec2<f32>(q.x, -q.y), sin(t * (7.0 + n) + n * 1.7)) * size;
        col = over(col, hex(16.0, 5.0, 30.0), 0.92 * inside(d, aa));
    }
    return col;
}

fn lanterns(col_in: vec3<f32>, p: vec2<f32>, t: f32, aa: f32) -> vec3<f32> {
    var col = col_in;
    // Embers first, behind the lanterns.
    let spark = drifter(p, 62.0, vec2<f32>(5.0, -24.0), t, 3571u);
    if (hash(spark.id + 5u) > 0.55) {
        let flicker = 0.35 + 0.35 * sin(t * 2.3 + TAU * hash(spark.id + 6u));
        col = over(col, hex(255.0, 160.0, 70.0), flicker * glow(length(spark.q), 1.5));
    }

    let l = drifter(p, 250.0, vec2<f32>(5.0, -11.0), t, 4271u);
    if (hash(l.id + 5u) <= 0.42) {
        return col;
    }
    let r = 17.0 + 11.0 * hash(l.id + 6u);
    let flicker = 0.88 + 0.12 * sin(t * 5.0 + TAU * hash(l.id + 7u)) * sin(t * 3.1);
    col = over(col, hex(255.0, 122.0, 24.0), 0.26 * flicker * glow(length(l.q), r * 1.1));
    var q = turn(l.q, 0.16 * sin(t * 0.7 + TAU * hash(l.id + 8u))) / r;
    q.y = -q.y;
    let edge = aa / r;
    let x = abs(q.x);

    // The pumpkin: a middle lobe and one each side, and a stalk.
    let middle = (length(vec2<f32>(q.x / 0.5, q.y / 0.8)) - 1.0) * 0.5;
    let side = (length(vec2<f32>((x - 0.48) / 0.5, q.y / 0.74)) - 1.0) * 0.5;
    let stalk = max(abs(q.x - 0.12 * q.y) - 0.09, abs(q.y - 0.86) - 0.16);
    col = over(col, hex(74.0, 104.0, 44.0), 0.85 * inside(stalk, edge));
    // Darker in the creases between the lobes and round the edge.
    let lobe = clamp(-min(middle, side) / 0.35, 0.0, 1.0);
    let skin = mix(hex(134.0, 48.0, 12.0), hex(238.0, 112.0, 24.0), lobe);
    col = over(col, skin, 0.88 * inside(min(middle, side), edge));

    // The face, lit from inside.
    let eye = max(abs(x - 0.34) * 1.5 + (q.y - 0.10) - 0.30, 0.10 - q.y) * 0.6;
    let nose = max(abs(q.x) * 1.5 + (q.y + 0.10) - 0.12, -0.10 - q.y) * 0.6;
    let lower = -0.56 + 0.55 * x * x;
    // Two teeth hang from the upper lip.
    let tooth = 0.12 * (1.0 - step(0.08, abs(x - 0.22)));
    let upper = -0.26 + 0.10 * x * x - tooth;
    let mouth = max(max(lower - q.y, q.y - upper), x - 0.7);
    let face = min(min(eye, nose), mouth);
    col = over(col, hex(255.0, 214.0, 104.0), flicker * inside(face, edge));
    return col;
}

// ── New Year: fireworks ──

fn fireworks(col_in: vec3<f32>, p: vec2<f32>, width: f32, t: f32, aa: f32) -> vec3<f32> {
    var col = col_in;
    let spokes = 26.0;
    let step_angle = TAU / spokes;
    for (var i = 0; i < 6; i = i + 1) {
        let n = f32(i);
        // Each slot fires on its own clock, somewhere new every time.
        // The periods are out of order on purpose: rising with the slot, they
        // cancelled the staggered starts, and a few seconds in every slot was
        // dark at once.
        let period = 4.3 + 0.83 * f32((i * 2 + 1) % 5);
        let clock = t / period + 0.17 * n + 0.08;
        let shot = u32(floor(clock)) * 6151u + u32(i) * 389u;
        // The last fifth of a slot is dark.
        let age = fract(clock) * 1.25;
        if (age >= 1.0) {
            continue;
        }
        let at = vec2<f32>((n + 0.2 + 0.6 * hash(shot + 1u)) / 6.0 * width, 90.0 + 250.0 * hash(shot + 2u));
        // Fast out, then hanging; and falling as it dies.
        let q = p - at - vec2<f32>(0.0, 34.0 * age * age);
        let reach = 70.0 + 45.0 * hash(shot + 3u);
        let dist = length(q);
        if (dist > reach * 1.15) {
            continue;
        }
        let spread = reach * (1.0 - pow(1.0 - age, 3.0));
        let pick = hash(shot + 4u);
        var tint = hex(255.0, 208.0, 112.0);
        if (pick > 0.75) {
            tint = hex(130.0, 220.0, 255.0);
        } else if (pick > 0.5) {
            tint = hex(255.0, 130.0, 190.0);
        } else if (pick > 0.25) {
            tint = hex(186.0, 160.0, 255.0);
        }
        let angle = atan2(q.y, q.x);
        // Eases in as well as out, so a burst blooms and never flashes.
        let life = smoothstep(0.0, 0.08, age) * (1.0 - age * age);
        // Two shells, the inner one half a spoke round.
        for (var ring = 0; ring < 2; ring = ring + 1) {
            let offset = 0.5 * f32(ring);
            // `i32` first: the spoke index is negative on half the circle.
            let spoke = round(angle / step_angle - offset);
            let wrapped = u32((i32(spoke) + 52) % 26);
            let id = shot + 17u * wrapped + 5003u * u32(ring);
            let r = spread * (1.0 - 0.38 * f32(ring)) * (0.68 + 0.32 * hash(id));
            let dir = (spoke + offset) * step_angle;
            let along = vec2<f32>(cos(dir), sin(dir));
            // A spark and the trail behind it.
            let trail = segment(q, along * r * 0.72, along * r);
            let head = length(q - along * r);
            let twinkle = 0.7 + 0.3 * sin(t * 11.0 + TAU * hash(id + 1u));
            let light = 0.45 * hair(trail, 0.8, aa) + 0.9 * twinkle * glow(head, 1.7);
            col = over(col, mix(tint, vec3<f32>(1.0), 0.35), life * light);
        }
        col = over(col, tint, 0.16 * life * glow(dist, 0.45 * reach));
    }
    return col;
}

// Everything drawn over the ribbons.
fn season_decoration(col: vec3<f32>, season: i32, p: vec2<f32>, width: f32, t: f32, aa: f32) -> vec3<f32> {
    if (season == SEASON_NEW_YEAR) {
        return fireworks(col, p, width, t, aa);
    } else if (season == SEASON_VALENTINES) {
        return hearts(col, p, t, aa);
    } else if (season == SEASON_EASTER) {
        return easter(col, p, t, aa);
    } else if (season == SEASON_HALLOWEEN) {
        return lanterns(bats(col, p, width, t, aa), p, t, aa);
    } else if (season == SEASON_CHRISTMAS) {
        return snow(col, p, t, aa);
    }
    return col;
}

// The splash and loading-screen backdrop: two ribbons of silk drifting across a
// deep violet sky.
//
// A ribbon is a soft haze band with a bundle of hair-thin strands running
// through it. The strands fan apart and pinch back together along the ribbon,
// so it reads as fabric catching the light rather than a neon tube: the first
// version drew each ribbon as one bright 3px line with a glow, which at window
// size was the loudest thing on the screen.
//
// Built in "design units": the frame is scaled so its height is 760 units, the
// height the theme was laid out at, so the ribbons keep their thickness and their
// place on any window. Composed in sRGB (as the layout was) and converted to
// linear once at the end.
//
// params.x = time (s), .y = width px, .z = height px, .w = 1 to animate, 0 to
// hold still (Launcher Effects set to Reduced).
//
// This file is only the picture: no import, no bindings and no entry point.
// `waves.rs` puts a header in front of it and a `fragment` after it twice,
// once as a UI material (the loading screen) and once as a 2D mesh material
// the camera draws (the launcher, whose cards blur what is behind them, and a
// camera's blur only sees what the camera drew). The header declares:
//
//   struct WaveUniforms { params: vec4<f32>, hero: vec4<f32>, season: vec4<f32> }
//                                      season.x = the season, 0 for none: its
//                                      colours and decoration are in seasons.wesl
//   var<uniform> u: WaveUniforms;      hero.x = how far the picture has faded in,
//                                      hero.y = the loading screen's fill (0..1),
//                                      hero.z = 1 to draw the fill, 0 for lit everywhere
//   var picture: texture_2d<f32>;      the launcher's selected project
//   var picture_sampler: sampler;

const TAU: f32 = 6.28318530718;
const DESIGN_H: f32 = 760.0;
/// One full wave, in design units.
const PERIOD: f32 = 1200.0;
/// Strands per ribbon.
const STRANDS: i32 = 11;

fn hex(r: f32, g: f32, b: f32) -> vec3<f32> {
    return vec3<f32>(r, g, b) / 255.0;
}

// Normal "over" compositing of a colour with coverage `a`.
fn over(base: vec3<f32>, top: vec3<f32>, a: f32) -> vec3<f32> {
    return mix(base, top, clamp(a, 0.0, 1.0));
}

// A radial ellipse that fades linearly from full at its centre to nothing at
// 70% of its radii, as the layout's CSS gradients do.
fn blob(uv: vec2<f32>, centre: vec2<f32>, radii: vec2<f32>) -> f32 {
    let d = length((uv - centre) / radii);
    return clamp(1.0 - d / 0.7, 0.0, 1.0);
}

fn glow(d: f32, sigma: f32) -> f32 {
    return exp(-(d * d) / (2.0 * sigma * sigma));
}

// A hairline: full at the centre, gone a pixel and a bit out. Thinner than a
// pixel is drawn as a fainter pixel, which is what keeps it silk and not wire.
fn hair(d: f32, width: f32, aa: f32) -> f32 {
    let w = max(width, aa);
    return (width / w) * (1.0 - smoothstep(w * 0.5 - aa * 0.5, w * 0.5 + aa, d));
}

// Integer hash for the twinkle phases (stable at any resolution).
fn hash(n: u32) -> f32 {
    var x = n * 747796405u + 2891336453u;
    x = ((x >> ((x >> 28u) + 4u)) ^ x) * 277803737u;
    x = (x >> 22u) ^ x;
    return f32(x) / 4294967295.0;
}

// The lavender an unlit ribbon is drawn in on the loading screen, right of the
// fill line: the ribbon is still there, waiting, just without its colour.
fn unlit_hue() -> vec3<f32> {
    return hex(120.0, 100.0, 190.0);
}

// One ribbon over `col`. `wx` is the drifted x, `mid` and `amp` its centre
// line, `spread` how far apart the strands fan at their widest, `a` and `b` the
// two colours it shifts between along its length, `strength` its overall light,
// `lit` 1 for its full colour and 0 for the dim lavender of a ribbon the
// loading screen's fill has not reached yet.
fn ribbon(
    col_in: vec3<f32>,
    p: vec2<f32>,
    wx: f32,
    mid: f32,
    amp: f32,
    spread: f32,
    a: vec3<f32>,
    b: vec3<f32>,
    strength_in: f32,
    seed: f32,
    t: f32,
    aa: f32,
    lit_in: f32,
) -> vec3<f32> {
    var col = col_in;
    let k = TAU / PERIOD;
    let y0 = mid + amp * sin(k * wx);
    let slope = amp * k * cos(k * wx);
    let stretch = 1.0 / sqrt(1.0 + slope * slope);

    // Pale: the hues are mixed a third of the way to white, so they tint the
    // sky instead of shouting over it. Unlit, the colour drains to lavender and
    // the light to under a third.
    let lit = clamp(lit_in, 0.0, 1.0);
    let hue = mix(unlit_hue(), mix(a, b, 0.5 - 0.5 * cos(k * wx + seed)), lit);
    let tint = mix(hue, vec3<f32>(1.0), 0.35 * lit);
    let strength = strength_in * mix(0.3, 1.0, lit);

    // The haze: a wide, faint band the strands sit in.
    let dc = abs(p.y - y0) * stretch;
    col = over(col, hue, 0.16 * strength * glow(dc, spread * 0.9 + 18.0));

    // How open the bundle is here: pinched to a knot every half-period or so,
    // fanned wide between, and slowly breathing.
    let open = 0.18 + 0.82 * (0.5 + 0.5 * sin(k * 1.7 * wx + seed * 3.0 + t * 0.21));

    for (var i = 0; i < STRANDS; i = i + 1) {
        let fi = f32(i);
        let lane = fi / f32(STRANDS - 1) * 2.0 - 1.0; // -1 .. 1
        // Each strand also wanders a little on its own, so the bundle never
        // lines up into a ruled stack.
        let wander = 6.0 * sin(k * (2.3 + 0.37 * fi) * wx + fi * 1.9 + seed + t * (0.13 + 0.02 * fi));
        let y = y0 + lane * spread * open + wander * open;
        let d = abs(p.y - y) * stretch;
        // Brightest in the middle of the bundle, fading to the edges.
        let weight = 1.0 - 0.75 * abs(lane);
        let lit = strength * weight * (0.32 * hair(d, 0.9, aa) + 0.10 * glow(d, 2.2));
        col = over(col, tint, lit);
    }
    return col;
}

/// The whole backdrop at `uv` (0,0 top left to 1,1 bottom right), as the
/// linear colour the target expects.
fn backdrop(uv: vec2<f32>) -> vec4<f32> {
    let res = max(vec2<f32>(u.params.y, u.params.z), vec2<f32>(1.0));
    let t = u.params.x * u.params.w;
    let scale = DESIGN_H / res.y;
    // Design-unit position, and the size of one pixel in design units.
    let p = uv * res * scale;
    let aa = scale;

    // ── Sky ──
    let season = i32(u.season.x + 0.5);
    let colours = season_palette(season);
    let width = res.x * scale;
    var col = colours.sky;
    col = over(col, colours.top, 0.85 * blob(uv, vec2<f32>(0.15, 0.0), vec2<f32>(0.7, 0.6)));
    col = over(col, colours.foot, 0.8 * blob(uv, vec2<f32>(1.0, 1.0), vec2<f32>(0.6, 0.7)));
    col = over(col, colours.side, 0.32 * blob(uv, vec2<f32>(0.75, 0.35), vec2<f32>(0.5, 0.5)));

    // ── The selected project's picture ──
    // Over the sky and under the ribbons, so the ribbons keep drifting across
    // it. Here rather than in a node of its own: a separate layer either hid
    // the ribbons (opaque) or went milky (translucent over the sky).
    let fade = u.hero.x;
    if (fade > 0.0) {
        let sky = col;
        let tex = vec2<f32>(textureDimensions(picture));
        // Cover: the larger scale, so it reaches every edge, cropped and never
        // squashed.
        let fit = max(res.x / max(tex.x, 1.0), res.y / max(tex.y, 1.0));
        let q = (uv * res - 0.5 * res) / (tex * fit) + vec2<f32>(0.5);
        // The texture is sRGB, sampled as linear; back to sRGB to compose.
        let pic = pow(textureSampleLevel(picture, picture_sampler, q, 0.0).rgb, vec3<f32>(1.0 / 2.2));
        // Darkened, more on the left where the greeting and the details are
        // read, and towards the foot under the bottom strip.
        let right = smoothstep(0.0, 0.6, uv.x);
        let foot = 1.0 - 0.4 * smoothstep(0.65, 1.0, uv.y);
        let shade = pic * mix(0.3, 0.55, right) * foot;
        // The gradient tint: the sky's own violet, blue and pink laid back
        // over the picture, so it sits in the theme rather than on top of it.
        let tinted = over(shade, sky, mix(0.55, 0.35, right));
        col = mix(col, tinted, fade);
    }

    if (season == SEASON_HALLOWEEN) {
        col = moon(col, p, width, aa);
    }

    // ── The loading screen's fill ──
    // The ribbons are its progress bar: lit left of the fill line, dim right
    // of it. `hero.z` turns it on (the launcher leaves it 0, so its ribbons
    // are lit everywhere) and `hero.y` is how far along the load is. The lit
    // side is a little brighter than the launcher's, so a half-loaded screen
    // reads as half lit and not as half dimmed.
    let filling = u.hero.z > 0.5;
    let fill = clamp(u.hero.y, 0.0, 1.0);
    var lit = 1.0;
    var boost = 1.0;
    if (filling) {
        // Two pixels of soft edge, so the line does not stair-step.
        let px = 1.0 / res.x;
        lit = 1.0 - smoothstep(fill - px, fill + px, uv.x);
        boost = 1.15;
    }

    // ── Ribbon B: pink and amber, drifting right, behind ribbon A ──
    {
        let wx = p.x - t * (PERIOD / 62.0);
        let bob = -13.0 * (1.0 - cos(TAU * t / 15.0));
        col = ribbon(col, p, wx, 548.0 + bob, 97.0, 26.0,
            colours.b0, colours.b1, 0.85 * boost, 1.3, t, aa, lit);
    }

    // ── Ribbon A: cyan and violet, drifting left ──
    {
        let wx = p.x + t * (PERIOD / 46.0);
        let bob = -13.0 * (1.0 - cos(TAU * t / 11.0));
        col = ribbon(col, p, wx, 488.0 + bob, -75.0, 30.0,
            colours.a0, colours.a1, 1.0 * boost, 0.0, t, aa, lit);
    }

    // ── The wisp: one thin white thread ──
    {
        let wx = p.x + t * (PERIOD / 34.0);
        let k = TAU / PERIOD;
        let y = 420.0 + 75.0 * sin(k * wx);
        let slope = 75.0 * k * cos(k * wx);
        let d = abs(p.y - y) / sqrt(1.0 + slope * slope);
        let thread = mix(unlit_hue(), vec3<f32>(1.0), lit);
        col = over(col, thread, mix(0.3, 1.0, lit) * (0.28 * hair(d, 1.0, aa) + 0.08 * glow(d, 2.5)));
    }

    // ── The fill's leading edge ──
    // A soft upright glow where lit meets unlit, only across the ribbons'
    // band, so the eye finds where the load has got to. Gone at 0 and at 100,
    // where there is no edge to mark.
    if (filling && fill > 0.0 && fill < 1.0) {
        let dx = (uv.x - fill) * res.x * scale;
        let band = smoothstep(300.0, 420.0, p.y) * (1.0 - smoothstep(580.0, 700.0, p.y));
        let edge = 0.5 * glow(dx, 2.0) + 0.16 * glow(dx, 16.0);
        col = over(col, hex(225.0, 245.0, 255.0), band * edge);
    }

    // ── Dust: a few points of light, each twinkling on its own clock ──
    {
        let cell_size = 190.0;
        let cell = floor(p / cell_size);
        let id = (u32(i32(cell.x) + 4096) * 73856093u) ^ (u32(i32(cell.y) + 4096) * 19349663u);
        if (hash(id) > 0.55) {
            let centre = (cell + vec2<f32>(0.15 + 0.7 * hash(id + 1u), 0.15 + 0.7 * hash(id + 2u))) * cell_size;
            let r = 1.0 + 0.7 * hash(id + 3u);
            let d = length(p - centre);
            let phase = hash(id + 4u) * 4.0;
            let tw = 0.1 + 0.6 * (0.5 - 0.5 * cos(TAU * (t + phase) / 4.0));
            let pick = hash(id + 5u);
            var dust = vec3<f32>(1.0);
            if (pick > 0.8) {
                dust = hex(154.0, 244.0, 255.0);
            } else if (pick > 0.65) {
                dust = hex(255.0, 193.0, 234.0);
            } else if (pick > 0.5) {
                dust = hex(201.0, 184.0, 255.0);
            }
            col = over(col, dust, tw * (1.0 - smoothstep(r - aa, r + aa, d)));
        }
    }

    col = season_decoration(col, season, p, width, t, aa);

    // The layout is in sRGB; the target expects linear.
    return vec4<f32>(pow(col, vec3<f32>(2.2)), 1.0);
}

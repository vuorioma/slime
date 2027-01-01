// Smoke, fire and fog: shapes that are filled instead of having a surface. Added to the
// shader only for a model with volumes. Their records come after all others, and the last
// three of the program say where they are, as volumes.rs writes them.

// How deep in a volume the place is that a material is worked out for.
var<private> deep: f32;

// A box around all volumes, and what is known about them.
struct Volumes {
    centre: vec3f,
    half: vec3f,
    // Their records, from x up to y.
    records: vec2u,
    // No place is denser than this.
    most: f32,
    // The material of all of them, or -1.
    sole: f32,
}
fn the_volumes() -> Volumes {
    let end = arrayLength(&code) - 3u;
    let a = code[end];
    let b = code[end + 1u];
    return Volumes(data(a), data(b), vec2u(a.w, end), max(bitcast<f32>(b.w), 1e-9), bitcast<f32>(code[end + 2u].x));
}

// What fills a place.
struct Filling {
    // How much of the light it stops on each unit of the way.
    density: f32,
    // How much of that goes on in another direction.
    colour: vec3f,
    // The light that it gives off, for each unit of depth and of density.
    glow: vec3f,
}
// `d` is the distance there. The records are those of the volumes.
fn filling_at(p: vec3f, d: f32, sole: f32) -> Filling {
    if d >= 0.0 { return Filling(0.0, vec3f(0.0), vec3f(0.0)); }
    deep = -d;
    var surface = Surface(vec3f(0.0), d, mat2x4f(vec4f(sole, 0.0, 0.0, 0.0), vec4f(1.0, 0.0, 0.0, 0.0)));
    if sole < 0.0 { surface = surface_within(p, FAR); }
    let material = material_at(surface, p, vec3f(0.0, 1.0, 0.0), 1.0);
    return Filling(max(material.finish.x, 0.0), material.colour.rgb, material.emission.rgb);
}

// Where a ray is in the box around them: from x to y, or nowhere if y is less.
fn span_of(all: Volumes, start: vec3f, way: vec3f, end: f32) -> vec2f {
    let hit = through(start - all.centre, not_zero(way), all.half);
    return vec2f(max(hit.x, 0.0), min(end, hit.y));
}

// ---- For the render mode ----

// Random numbers from 0 up to 1, one after the other.
var<private> dice_seed: u32;
fn dice() -> f32 {
    dice_seed = dice_seed * 747796405u + 2891336453u;
    let word = ((dice_seed >> ((dice_seed >> 28u) + 4u)) ^ dice_seed) * 277803737u;
    return f32(((word >> 22u) ^ word) >> 8u) / 16777216.0;
}

// The most places that a ray looks at. One that needs more goes dark, but the GPU
// never works on it for long.
const MOST_PLACES = 384;

// What volumes do to the light on a way.
struct Air {
    // How much of it is left.
    left: f32,
    // What they add to it.
    glow: vec3f,
    // Whether light is sent on in another direction there, only if asked for, and where.
    met: bool,
    t: f32,
    colour: vec3f,
}

// How dense the volumes can be in the cell that p is in, which volumes.rs works out, and
// how far a ray goes in it.
fn densest(p: vec3f, way: vec3f, most: f32) -> vec2f {
    let grid = coarse[OF_DENSITY];
    let at = (p - grid.low.xyz) / grid.low.w;
    let cell = floor(at);
    if any(cell < vec3f(0.0)) || any(cell >= grid.counts.xyz) { return vec2f(most, 0.5 * grid.low.w); }
    let along = not_zero(way);
    let ends = (cell + select(vec3f(0.0), vec3f(1.0), along > vec3f(0.0)) - at) / along;
    let out = max(min(ends.x, min(ends.y, ends.z)), 0.0) * grid.low.w;
    return vec2f(textureLoad(density_near, vec3i(cell), 0).x, out + 0.001 * grid.low.w + grain(p));
}

// Goes from `start` to `end` by random steps. They are as if every place in a cell were as
// dense as any there can be, and where it is not, the ray may go on as if nothing was there.
// That is right on average, however the density changes. With `stops` the ray ends where
// light is sent on, and otherwise it gets darker.
fn cross_volumes(start: vec3f, way: vec3f, end: f32, stops: bool) -> Air {
    var air = Air(1.0, vec3f(0.0), false, 0.0, vec3f(0.0));
    let all = the_volumes();
    let span = span_of(all, start, way, end);
    if span.y <= span.x { return air; }
    let before = records;
    records = all.records;
    var t = span.x;
    // How dense it can be where a random step ended, or 0 if t is not such a place.
    var most = 0.0;
    var i = 0;
    for (; i < MOST_PLACES; i++) {
        let ahead = leap(start, way, t, span.y, FAR, OF_VOLUMES);
        if ahead.x > t { t = ahead.x; most = 0.0; }
        if t >= span.y { break; }
        let p = start + way * t;
        let d = distance_within(p, ahead.y + 4.0 * grain(p) + 0.001 * t);
        if d > 2.0 * grain(p) + 0.0001 * t {
            // Nothing is nearer than d.
            t += d;
            most = 0.0;
            if t >= span.y { break; }
            continue;
        }
        if most > 0.0 && d < 0.0 {
            let here = filling_at(p, d, all.sole);
            let share = min(here.density / most, 1.0);
            air.glow += air.left * share * here.glow;
            if stops {
                if dice() < share {
                    air.met = true;
                    air.t = t;
                    air.colour = here.colour;
                    break;
                }
            } else {
                air.left *= 1.0 - share;
                // One that brings little ends early, and the rest make up for it.
                if air.left < 0.1 {
                    if dice() < 0.5 { air.left = 0.0; break; }
                    air.left *= 2.0;
                }
            }
        }
        // Through one cell after the other, up to where so much is in the way.
        var much = -log(1.0 - dice());
        most = 0.0;
        for (var k = 0; k < 64 && t < span.y; k++) {
            let cell = densest(start + way * t, way, all.most);
            if much < cell.x * cell.y {
                t += much / cell.x;
                most = cell.x;
                break;
            }
            much -= cell.x * cell.y;
            t += cell.y;
        }
        if t >= span.y { break; }
    }
    if i == MOST_PLACES { air.left = 0.0; }
    records = before;
    return air;
}

// ---- For the Fast view ----

const FAST_STEPS = 40;
const FAST_SHADOW = 4;

// The colour behind the volumes as it is seen through them, by even steps. `behind` is how
// far away that is. Light comes from the sun, past what is denser on the way, and evenly from
// the sky.
fn seen_through(start: vec3f, way: vec3f, behind: f32, colour: vec3f, pixel: vec2f) -> vec3f {
    let all = the_volumes();
    let span = span_of(all, start, way, behind);
    if span.y <= span.x { return colour; }
    let before = records;
    records = all.records;
    var t = span.x;
    // Up to the first of them.
    for (var i = 0; i < 48; i++) {
        let d = distance_within(start + way * t, FAR);
        if d < 0.001 * t + 2.0 * grain(start + way * t) { break; }
        t += d;
        if t >= span.y { break; }
    }
    var left = 1.0;
    var sum = vec3f(0.0);
    if t < span.y {
        let size = (span.y - t) / f32(FAST_STEPS);
        // Each pixel starts elsewhere, or the steps would show as layers.
        t += size * fract(52.9829189 * fract(dot(pixel, vec2f(0.06711056, 0.00583715))));
        let light = frame.light.xyz;
        // Half the way through all of them, in steps that double.
        let reach = length(all.half) / 15.0;
        for (var i = 0; i < FAST_STEPS && t < span.y && left > 0.01; i++) {
            let p = start + way * t;
            let here = filling_at(p, distance_within(p, FAR), all.sole);
            t += size;
            if here.density <= 0.0 { continue; }
            var stopped = 0.0;
            var stride = reach;
            var q = p;
            for (var k = 0; k < FAST_SHADOW && stopped < 5.0; k++) {
                q += 0.5 * stride * light;
                stopped += stride * filling_at(q, distance_within(q, FAR), all.sole).density;
                q += 0.5 * stride * light;
                stride *= 2.0;
            }
            // Some of the light that is stopped still gets there by another way.
            let sun = 0.5 * exp(-0.5 * stopped);
            let shown = left * (1.0 - exp(-here.density * size));
            sum += shown * (here.colour * daylight(vec3f(0.0, 1.0, 0.0), sun) + on_screen(here.glow));
            left -= shown;
        }
    }
    records = before;
    return sum + left * colour;
}

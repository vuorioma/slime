// The render mode, in place of the tracer's own fs: follows light backwards
// from the eye through the model, along random ways, once for each pixel and
// sample. The average over many samples is the picture.

// The sum of the samples of each pixel so far, a row after the other.
@group(1) @binding(0) var<storage, read_write> sums: array<vec4f>;
// The same of the colour of the surface that the pixel shows, and of its normal.
// They tell the denoiser where one thing ends and another begins.
@group(1) @binding(3) var<storage, read_write> colours: array<vec4f>;
@group(1) @binding(4) var<storage, read_write> normals: array<vec4f>;
var<private> seen_colour: vec3f;
var<private> eye_at: vec3f;
// Says whether this pixel adds to what is known about the light. It is the same for a block of
// them, as the GPU works on such a block at once and waits for the slowest pixel.
var<private> block_seed: u32;

// The light that falls on places of the model, kept from one path to the next. A path
// that may not go on asks here what light its last surface gets, instead of leaving
// it dark. A place is a cell of a grid, larger the farther it is from the eye, and one
// of six ways to face. The first of them all is for the whole model.
struct Place {
    // Which cell it is, or 0 if it is free.
    key: atomic<u32>,
    count: atomic<u32>,
    // What a matte white surface there sends back, times PRECISE.
    red: atomic<u32>,
    green: atomic<u32>,
    blue: atomic<u32>,
}
@group(1) @binding(5) var<storage, read_write> places: array<Place>;
const PRECISE = 1024.0;
// How wide a cell is, as a part of how far away it is.
const CELL = 0.04;
// How often light is gathered in a place until enough is known about it. One path of
// REFRESH_NEW adds to it before that and one of REFRESH after, up to MOST_KEPT, where the
// sums still fit. The others only read it.
const WELL_KNOWN = 16u;
const REFRESH_NEW = 2u;
const REFRESH = 16u;
const MOST_KEPT = 65536u;
var<private> seen_normal: vec3f;

// A box around something that glows, as lamps.rs finds them.
struct Lamp {
    // The centre, and how much light it gives.
    at: vec4f,
    // The directions of three of its sides, and how far away they are.
    sides: array<vec4f, 3>,
}
@group(1) @binding(1) var<storage, read> lamps: array<Lamp>; // lamps

// The interpreter runs on the records from x up to y: those of what is opaque, or
// those of the glass, which come after them. Lines marked glass are only there for a
// model with a material that lets light through.
var<private> records: vec2u; // glass
struct Glass {
    // The centre of a box around all of it, and its first record.
    centre: vec3f,
    first: u32,
    half_size: vec3f,
    // How many of the pieces there are.
    count: u32,
    // Clear shapes that bend light by different amounts, such as water in a glass, are
    // apart: the first record of each, the end of them, and the index of refraction. The
    // lines about it are marked mixed, and only there for a model with such shapes, in
    // place of those marked single.
    pieces: array<vec4u, 8>, // mixed
}
@group(1) @binding(2) var<uniform> glass: Glass; // glass
// The piece that is deepest where clear_within looked last, and the one that a path
// leaves as it passes from one into another.
var<private> piece: u32; // mixed
var<private> left_piece: u32; // mixed
fn index_of(which: u32) -> f32 { return bitcast<f32>(glass.pieces[which].z); } // mixed
// How many times light passes into glass or out of it on its way between
// two other surfaces.
const MOST_PANES = 16;

// The most that one path adds after its first surface. Rare and very bright
// ones would leave specks that take thousands of samples to go away.
const BRIGHTEST = 10.0;
// Smoother than this, a surface shows the sun as a disc in its reflection.
// The rest gets its highlight from a ray that is aimed at the sun.
const SHARP = 0.25;

fn hashed(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// Owen's scrambling of the bits of a number, by a hash. From Laine and Karras.
fn scrambled(bits: u32, seed: u32) -> u32 {
    var x = reverseBits(bits) + seed;
    x ^= x * 0x6c50b47cu;
    x ^= x * 0xb82f1e52u;
    x ^= x * 0xc7afe638u;
    x ^= x * 0x8d22f6e6u;
    return reverseBits(x);
}

// Two numbers from 0 up to 1 for this sample, by Sobol. Over the samples they
// are spread more evenly than random ones. Every seed gives other ones.
fn spread_pair(sample: u32, seed: u32) -> vec2f {
    let i = scrambled(sample, seed);
    var second = 0u;
    var column = 0x80000000u;
    for (var left = i; left != 0u; left >>= 1u) {
        if (left & 1u) != 0u { second ^= column; }
        column ^= column >> 1u;
    }
    let bits = vec2u(scrambled(reverseBits(i), hashed(seed ^ 1u)), scrambled(second, hashed(seed ^ 2u)));
    return vec2f(bits >> vec2u(8u)) / 16777216.0;
}

// Two directions at right angles to this one and to each other. From Duff et al.
fn beside(n: vec3f) -> mat3x3f {
    let s = select(-1.0, 1.0, n.z >= 0.0);
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    return mat3x3f(vec3f(1.0 + s * n.x * n.x * a, s * b, -s * n.x), vec3f(b, s + n.y * n.y * a, -n.y), n);
}

// Where a ray meets the model.
struct Met {
    // How far along the ray.
    t: f32,
    // The distance there, for the normal.
    d: f32,
    // 1 for a surface, 0 when the ray leaves the model, and -1 when it got
    // stuck near a surface that it skims along.
    found: i32,
}

// `far` is how long the path is up to the start, and the surface is nearer to
// it than `within`.
fn march(start: vec3f, way: vec3f, far: f32, nearest: f32) -> Met {
    records = vec2u(0u, glass.first); // glass
    var t = 0.0;
    var end = frame.rays.w;
    if frame.centre.w > 0.0 {
        let origin = unrotate(start, frame.angles.xyz) - frame.centre.xyz;
        let hit = through(origin, not_zero(unrotate(way, frame.angles.xyz)), frame.half_size.xyz);
        if hit.y < max(hit.x, 0.0) { return Met(0.0, 0.0, 0); }
        t = max(hit.x, 0.0);
        end = min(end, hit.y);
    }
    var within = nearest;
    for (var i = 0; i < most_steps(); i++) {
        if t > end { return Met(t, 0.0, 0); }
        let p = start + way * t;
        held_back = 1.0; // displace
        let raw = distance_within(p, within);
        var d = raw;
        d *= held_back; // displace
        let last = i == most_steps() - 1;
        if d < max(0.5 * grain(p), select(0.00015, 0.002, last) * (far + t)) { return Met(t, raw, 1); }
        t += raw;
        within = 2.002 * raw + 0.00001 * t + 2.0 * grain(p);
        within = max(within, max(grain(p), 0.0003 * (far + t))); // displace
    }
    return Met(t, 0.0, -1);
}

// The normal from four samples.
fn normal_near(p: vec3f, d: f32, spread: f32) -> vec3f {
    var slope = vec3f(0.0);
    for (var k = 0u; k < 4u; k++) {
        let corner = vec3f(vec3u((k + 3u) >> 1u, k, k >> 1u) & vec3u(1u)) * 2.0 - 1.0;
        slope += corner * distance_within(p + spread * corner, max(d, 0.0) + 4.0 * spread);
    }
    return normalize(slope);
}

// The distance to what is clear. Where pieces overlap, the one that is deepest there
// counts, and its records are the ones that are run next.
fn clear_within(p: vec3f, limit: f32) -> f32 { // mixed
    var nearest = limit; // mixed
    for (var k = 0u; k < glass.count; k++) { // mixed
        records = glass.pieces[k].xy; // mixed
        let d = distance_within(p, nearest); // mixed
        if d < nearest { nearest = d; piece = k; } // mixed
    } // mixed
    records = glass.pieces[piece].xy; // mixed
    return nearest; // mixed
} // mixed
fn clear_within(p: vec3f, limit: f32) -> f32 { return distance_within(p, limit); } // single

// Where a ray passes into glass, or out of it, between `from_t` and `end`. found
// is 1 on the way in, 2 on the way out, 3 from one piece into another, and 0 if it
// does none of these. The records are then those of the piece that has this surface.
fn cross_glass(start: vec3f, way: vec3f, far: f32, from_t: f32, end: f32) -> Met {
    var t = from_t;
    var d = 0.0;
    var before = from_t;
    records = vec2u(glass.first, arrayLength(&code)); // glass
    let hit = through(start - glass.centre, not_zero(way), glass.half_size); // glass
    t = max(from_t, hit.x); // glass
    let last = min(end, hit.y); // glass
    var within = FAR; // glass
    var inside = false; // glass
    var own = 0u; // mixed
    var beyond = -1.0; // mixed
    for (var i = 0; i < most_steps() && t < last; i++) { // glass
        let p = start + way * t; // glass
        held_back = 1.0; // displace
        let raw = clear_within(p, within); // glass
        d = abs(raw); // glass
        d *= held_back; // displace
        let enough = max(0.5 * grain(p), 0.00015 * (far + t)); // glass
        if i == 0 { inside = raw < 0.0; } // glass
        if i == 0 { own = piece; } // mixed
        if inside && raw >= 0.0 { // glass
            // Behind the surface, by a step that was too long if it is far.
            var outside = t; // glass
            for (var k = 0; k < 12 && outside - before > enough; k++) { // glass
                t = 0.5 * (before + outside); // glass
                d = clear_within(start + way * t, FAR); // glass
                if d >= 0.0 { outside = t; } else { before = t; } // glass
            } // glass
            records = glass.pieces[own].xy; // mixed
            return Met(outside, 0.0, 2); // glass
        } // glass
        if inside { // mixed
            // Halfway between the last place in the one and the first in the other,
            // again and again.
            if piece != own { beyond = t; left_piece = piece; } else if beyond > 0.0 { before = t; } // mixed
            if beyond > 0.0 { // mixed
                if beyond - before > 0.25 * enough { // mixed
                    t = 0.5 * (before + beyond); // mixed
                    continue; // mixed
                } // mixed
                piece = left_piece; // mixed
                left_piece = own; // mixed
                records = glass.pieces[own].xy; // mixed
                return Met(beyond, 0.0, 3); // mixed
            } // mixed
        } // mixed
        // Two pieces that touch are one. So inside, being near to a surface is not enough.
        if !inside && i > 0 && d < enough { return Met(t, raw, 1); } // glass
        before = t; // glass
        t += max(abs(raw), enough); // glass
        // Inside, nothing says how near the surface of another piece is.
        within = select(2.002 * raw + 0.00001 * t + 2.0 * grain(p), FAR, inside); // glass
        within = max(within, max(grain(p), 0.0003 * (far + t))); // glass
    } // glass
    return Met(t, 0.0, 0);
}

// How far on a ray has to go to be past a surface that it crosses.
fn past(spread: f32, normal: vec3f, way: vec3f) -> f32 {
    return 2.0 * spread / max(abs(dot(normal, way)), 0.2);
}

// What light is left after a surface of glass, where it goes straight on. Twice this
// is the colour, for a pane that has two of them.
fn tint(material: Material) -> vec3f {
    return sqrt(max(material.colour.rgb, vec3f(0.0)));
}

// What the glass on the way does to light that comes from `end` to `start`.
struct Through {
    // How much is left of it.
    left: vec3f,
    // What the glass itself gives off, that of the first piece apart.
    nearest: vec3f,
    glow: vec3f,
    // How many surfaces of it there are.
    count: i32,
}
fn through_glass(start: vec3f, way: vec3f, far: f32, end: f32) -> Through {
    var all = Through(vec3f(1.0), vec3f(0.0), vec3f(0.0), 0);
    var t = 0.0; // glass
    var medium = vec3f(1.0); // mixed
    for (var i = 0; i < MOST_PANES; i++) { // glass
        let met = cross_glass(start, way, far, t, end); // glass
        if met.found == 0 { break; } // glass
        all.count++; // glass
        let p = start + way * met.t; // glass
        let spread = max(grain(p), 0.0003 * (far + met.t)); // glass
        let normal = normal_near(p, met.d, spread); // glass
        if met.found == 3 { records = glass.pieces[piece].xy; } // mixed
        let material = material_at(surface_within(p, max(met.d, 0.0) + spread), p, normal, 3.0 * spread); // glass
        let clear = material.emission.w * (1.0 - clamp(material.finish.y, 0.0, 1.0)); // glass
        if met.found == 3 { // mixed
            all.left *= medium * tint(material) * clear; // mixed
            medium = tint(material); // mixed
            t = met.t + spread; // mixed
            continue; // mixed
        } // mixed
        medium = tint(material); // mixed
        if met.found == 1 { // glass
            if i == 0 { all.nearest = material.emission.rgb; } else { all.glow += all.left * material.emission.rgb; } // glass
            all.left *= clear * (1.0 - fresnel(vec3f(head_on(material.map.y)), abs(dot(normal, way)))); // glass
        } // glass
        if clear <= 0.0 { all.left = vec3f(0.0); break; } // glass
        all.left *= tint(material); // glass
        t = met.t + past(spread, normal, way); // glass
    } // glass
    return all;
}

// The light that falls directly, which is the sun unless it is moved.
struct Sun {
    // What a white surface that faces it sends back.
    light: vec3f,
    // The cosine of half the angle that it is wide.
    edge: f32,
    // How much is left of the light from all around.
    around: f32,
}
fn the_sun() -> Sun {
    let own = frame.sun.w < 0.5;
    let wide = max(frame.rays.x, 0.001);
    let share = direct_share();
    return Sun(
        select(frame.sunshine.rgb, vec3f(0.8), own) * share,
        1.0 / sqrt(1.0 + wide * wide),
        select(1.0, 1.0 - share, own) * max(frame.look.x, 1.0)
    );
}

// The picture of the sky without its sun, which comes from the_sun: what is
// just beside it goes there instead.
fn sky_light(way: vec3f) -> vec3f {
    var toward = way;
    let sun = frame.sun.xyz;
    let along = dot(way, sun);
    if frame.sun.w > 0.5 && along > 0.99756 {
        let aside = way - along * sun;
        let side = select(beside(sun)[0], normalize(aside), dot(aside, aside) > 1e-9);
        toward = 0.99619 * sun + 0.08716 * side;
    }
    return textureSampleLevel(sky_clear, sky_evenly, sky_uv(toward), 0.0).rgb;
}

// How much of the light a surface that is not metal mirrors head on.
fn head_on(index: f32) -> f32 {
    let part = (index - 1.0) / (index + 1.0);
    return part * part;
}

fn fresnel(front: vec3f, facing: f32) -> vec3f {
    let away = 1.0 - clamp(facing, 0.0, 1.0);
    let squared = away * away;
    return front + (1.0 - front) * squared * squared * away;
}

// A direction as a lamp's box has it.
fn on_sides(lamp: Lamp, v: vec3f) -> vec3f {
    return vec3f(dot(lamp.sides[0].xyz, v), dot(lamp.sides[1].xyz, v), dot(lamp.sides[2].xyz, v));
}
fn half_of(lamp: Lamp) -> vec3f {
    return vec3f(lamp.sides[0].w, lamp.sides[1].w, lamp.sides[2].w);
}

// The areas of the faces of a lamp's box that can be seen from `from_lamp`: one for
// each axis, as only the nearer one of two can be.
fn faces(from_lamp: vec3f, half: vec3f) -> vec3f {
    return select(vec3f(0.0), 4.0 * half.yzx * half.zxy, abs(from_lamp) > half);
}

// How often a lamp is aimed at from here, beside the others: more if it is bright
// and near. Never from inside its box, or if it is behind the surface.
fn interest(lamp: Lamp, p: vec3f, normal: vec3f) -> f32 {
    let half = half_of(lamp);
    let gap = max(abs(on_sides(lamp, p - lamp.at.xyz)) - half, vec3f(0.0));
    let near = dot(gap, gap);
    let above = dot(lamp.at.xyz - p, normal) + dot(half, abs(on_sides(lamp, normal)));
    if near <= 0.0 || above <= 0.0 { return 0.0; }
    return lamp.at.w / (near + dot(half, half));
}

// How likely `aimed` is to take this direction, for each unit of solid angle.
fn aim_density(p: vec3f, normal: vec3f, way: vec3f) -> f32 {
    var all = 0.0; // lamps
    var sum = 0.0; // lamps
    for (var i = 0u; i < arrayLength(&lamps); i++) { // lamps
        let much = interest(lamps[i], p, normal); // lamps
        all += much; // lamps
        if much > 0.0 { sum += much * box_density(lamps[i], p, way); } // lamps
    } // lamps
    if all > 0.0 { return sum / all; } // lamps
    return 0.0;
}

// The same for one lamp. A ray enters a box through one of the faces that can be seen.
fn box_density(lamp: Lamp, p: vec3f, way: vec3f) -> f32 {
    let half = half_of(lamp);
    let origin = on_sides(lamp, p - lamp.at.xyz);
    let along = not_zero(on_sides(lamp, way));
    let enters = (-sign(along) * half - origin) / along;
    let leaves = (sign(along) * half - origin) / along;
    let t = max(enters.x, max(enters.y, enters.z));
    if t <= 0.0 || t > min(leaves.x, min(leaves.y, leaves.z)) { return 0.0; }
    let areas = faces(origin, half);
    let slant = select(select(abs(along.z), abs(along.y), t == enters.y), abs(along.x), t == enters.x);
    return t * t / (max(areas.x + areas.y + areas.z, 1e-20) * max(slant, 1e-6));
}

// How a surface sends light on, seen from where the path came. Directions are
// on the axes of the surface, with z along its normal.
struct Finish {
    front: vec3f,
    matte: vec3f,
    alpha2: f32,
    // How often a path is mirrored by it, not scattered.
    chance: f32,
    from_here: vec3f,
}

// The highlight of light from there, without the colour, where a matte
// white surface has 1.
fn highlight(finish: Finish, there: vec3f, halfway: vec3f) -> f32 {
    let bend = halfway.z * halfway.z * (finish.alpha2 - 1.0) + 1.0;
    let a = vec2f(finish.from_here.z, there.z);
    let hidden = a + sqrt(finish.alpha2 + (1.0 - finish.alpha2) * a * a);
    return finish.alpha2 / (bend * bend * hidden.x * hidden.y);
}

// How likely a path is to go on in this direction, for each unit of solid angle.
fn bounce_density(finish: Finish, there: vec3f) -> f32 {
    let halfway = normalize(there + finish.from_here);
    let hidden = there.z + sqrt(finish.alpha2 + (1.0 - finish.alpha2) * there.z * there.z);
    let mirrored = 0.5 * highlight(finish, there, halfway) * hidden;
    return (finish.chance * mirrored + (1.0 - finish.chance) * there.z) / 3.14159265;
}

// The light that a ray toward one of the lamps brings, as this surface sends it on. A path
// that goes on by chance can find the same light: each counts by how likely it is
// to, so that together they count it once.
fn aimed(finish: Finish, start: vec3f, axes: mat3x3f, far: f32, nearest: f32, pick: vec2f, at: vec2f) -> vec3f {
    let normal = axes[2]; // lamps
    var all = 0.0; // lamps
    for (var i = 0u; i < arrayLength(&lamps); i++) { all += interest(lamps[i], start, normal); } // lamps
    if all <= 0.0 { return vec3f(0.0); } // lamps
    var left = pick.x * all; // lamps
    var chosen = 0u; // lamps
    for (var i = 0u; i < arrayLength(&lamps); i++) { // lamps
        let much = interest(lamps[i], start, normal); // lamps
        if much <= 0.0 { continue; } // lamps
        chosen = i; // lamps
        left -= much; // lamps
        if left < 0.0 { break; } // lamps
    } // lamps
    let lamp = lamps[chosen]; // lamps
    let half = half_of(lamp); // lamps
    let origin = on_sides(lamp, start - lamp.at.xyz); // lamps
    let areas = faces(origin, half); // lamps
    let place = pick.y * (areas.x + areas.y + areas.z); // lamps
    let spot = (2.0 * at - 1.0); // lamps
    var point = vec3f(spot, sign(origin.z)); // lamps
    if place < areas.x { point = vec3f(sign(origin.x), spot); } // lamps
    else if place < areas.x + areas.y { point = vec3f(spot.x, sign(origin.y), spot.y); } // lamps
    let from_start = point * half - origin; // lamps
    let way = normalize(from_start.x * lamp.sides[0].xyz + from_start.y * lamp.sides[1].xyz + from_start.z * lamp.sides[2].xyz); // lamps
    let there = way * axes; // lamps
    if there.z <= 0.0 { return vec3f(0.0); } // lamps
    let met = march(start, way, far, nearest); // lamps
    var glow = vec3f(0.0); // lamps
    if met.found == 1 { // lamps
        let p = start + way * met.t; // lamps
        let spread = max(grain(p), 0.0003 * (far + met.t)); // lamps
        var facing = -way; // lamps
        facing = normal_near(p, met.d, spread); // lamps fields
        glow = material_at(surface_within(p, max(met.d, 0.0) + spread), p, facing, 3.0 * spread).emission.rgb; // lamps
    } // lamps
    var brought = vec3f(0.0); // lamps
    let halfway = normalize(there + finish.from_here); // lamps
    let mirrored = fresnel(finish.front, dot(halfway, finish.from_here)) * highlight(finish, there, halfway); // lamps
    let sent = (finish.matte + mirrored) * there.z / 3.14159265; // lamps
    let aim = max(aim_density(start, normal, way), 1e-9); // lamps
    if met.found >= 0 { // lamps
        let between = through_glass(start, way, far, select(frame.rays.w, met.t * 0.999, met.found == 1)); // lamps glass
        if between.count > 0 { // lamps glass
            // A path does not get there: it is bent on the way. But a smooth surface
            // mirrors the lamp as its path finds it.
            let dull = finish.matte + select(vec3f(0.0), mirrored, finish.alpha2 >= SHARP * SHARP * SHARP * SHARP); // lamps glass
            brought = (between.glow + between.left * glow) * dull * there.z / (3.14159265 * aim); // lamps glass
            glow = between.nearest; // lamps glass
        } // lamps glass
        return brought + glow * sent / (aim + bounce_density(finish, there)); // lamps
    } // lamps
    return vec3f(0.0);
}

// One of the facets of a rough surface that can be seen from this way. From Dupuy
// and Benyoub.
fn facet_toward(from_here: vec3f, alpha: f32, to: vec2f) -> vec3f {
    let turned = 6.2831853 * to.x;
    let stretched = normalize(vec3f(from_here.xy * alpha, from_here.z));
    let z = (1.0 - to.y) * (1.0 + stretched.z) - stretched.z;
    let r = sqrt(clamp(1.0 - z * z, 0.0, 1.0));
    let cap = vec3f(r * cos(turned), r * sin(turned), z) + stretched;
    return normalize(vec3f(cap.xy * alpha, max(cap.z, 0.000001)));
}

// How much of the light that leaves at this slant other facets do not hold back.
fn smith(alpha2: f32, z: f32) -> f32 {
    return 2.0 * z / (z + sqrt(alpha2 + (1.0 - alpha2) * z * z));
}

// How much of the light inside glass its surface mirrors back.
fn mirrored_inside(facing: f32, index: f32) -> f32 {
    let bent = index * index * (1.0 - facing * facing);
    if bent >= 1.0 { return 1.0; }
    let out = sqrt(1.0 - bent);
    let across = (index * facing - out) / (index * facing + out);
    let along = (index * out - facing) / (index * out + facing);
    return 0.5 * (across * across + along * along);
}

// Where the light of this surface is kept. The cells are found from a random place
// nearby, which hides their edges.
fn place_of(p: vec3f, normal: vec3f, seed: u32) -> u32 {
    let size = exp2(floor(log2(max(CELL * distance(p, eye_at), 1e-5))));
    let axes = beside(normal);
    let moved = vec2f(vec2u(hashed(seed), hashed(seed + 1u)) >> vec2u(8u)) / 16777216.0 - 0.5;
    // A bit above the surface, as many lie right on the edge of a cell.
    let q = p / size + moved.x * axes[0] + moved.y * axes[1] + 0.25 * normal;
    let cell = bitcast<vec3u>(vec3i(floor(q)));
    let a = abs(normal);
    var face = select(select(4u, 2u, a.y >= a.z), 0u, a.x >= max(a.y, a.z));
    face += u32(normal[face / 2u] < 0.0);
    let level = bitcast<u32>(size) >> 23u;
    let mixed_up = hashed(cell.x + hashed(cell.y + hashed(cell.z + hashed(8u * level + face))));
    let key = hashed(mixed_up ^ 0x9e3779b9u) | 1u;
    let count = arrayLength(&places) - 9u;
    let first = 1u + mixed_up % count;
    for (var i = first; i < first + 8u; i++) {
        let there = atomicLoad(&places[i].key);
        if there == key { return i; }
        if there == 0u {
            let taken = atomicCompareExchangeWeak(&places[i].key, 0u, key);
            if taken.exchanged || taken.old_value == key { return i; }
        }
    }
    // No room: another cell has to go.
    let i = first + hashed(seed + 2u) % 8u;
    atomicStore(&places[i].key, key);
    atomicStore(&places[i].count, 0u);
    atomicStore(&places[i].red, 0u);
    atomicStore(&places[i].green, 0u);
    atomicStore(&places[i].blue, 0u);
    return i;
}

fn keep(i: u32, light: vec3f) {
    if atomicLoad(&places[i].count) >= MOST_KEPT { return; }
    let whole = vec3u(clamp(light, vec3f(0.0), vec3f(BRIGHTEST)) * PRECISE + 0.5);
    atomicAdd(&places[i].red, whole.r);
    atomicAdd(&places[i].green, whole.g);
    atomicAdd(&places[i].blue, whole.b);
    atomicAdd(&places[i].count, 1u);
}

// The light in a place. While little is known about it, that of the whole model counts too.
fn kept_light(i: u32) -> vec3f {
    let all = vec3f(vec3u(atomicLoad(&places[0].red), atomicLoad(&places[0].green), atomicLoad(&places[0].blue)));
    let usual = all / (PRECISE * f32(max(atomicLoad(&places[0].count), 1u)));
    let here = vec3f(vec3u(atomicLoad(&places[i].red), atomicLoad(&places[i].green), atomicLoad(&places[i].blue)));
    return (here / PRECISE + 2.0 * usual) / (f32(atomicLoad(&places[i].count)) + 2.0);
}

// Finds out more about the light in a place: what comes there straight, and what one ray
// brings from the next surface, by the light that is kept there. If not much is known
// about that one, it gets the same first.
fn gather(place: u32, p: vec3f, facing: vec3f, path: f32, within: f32, sample: u32, seed: u32) {
    let sun = the_sun();
    let sun_axes = beside(frame.light.xyz);
    // A matte white surface.
    let white = Finish(vec3f(0.0), vec3f(1.0), 1.0, 0.0, vec3f(0.0, 0.0, 1.0));
    var start = p;
    var normal = facing;
    var far = path;
    var close = within;
    var found = array<vec3f, 2>(vec3f(0.0), vec3f(0.0));
    var next_place = 0u;
    var next_colour = vec3f(0.0);
    for (var k = 0u; k < 2u; k++) {
        let own = hashed(seed + 16u * k);
        let axes = beside(normal);
        let at = spread_pair(sample, own);
        let cosine = 1.0 - at.y * (1.0 - sun.edge);
        let sine = sqrt(max(1.0 - cosine * cosine, 0.0));
        let around = 6.2831853 * at.x;
        let to_sun = sun_axes * vec3f(sine * cos(around), sine * sin(around), cosine);
        let slant = dot(to_sun, normal);
        if slant > 0.0 && max(sun.light.r, max(sun.light.g, sun.light.b)) > 0.0
            && march(start, to_sun, far, close).found == 0 {
            var direct = sun.light * slant;
            direct *= through_glass(start, to_sun, far, frame.rays.w).left; // glass
            found[k] += direct;
        }
        let picked = spread_pair(sample, hashed(own + 1u)); // lamps
        let spot = spread_pair(sample, hashed(own + 2u)); // lamps
        found[k] += aimed(white, start, axes, far, close, picked, spot); // lamps
        let to = spread_pair(sample, hashed(own + 3u));
        let r = sqrt(to.y);
        let up = sqrt(max(1.0 - to.y, 0.000001));
        let way = normalize(axes * vec3f(r * cos(6.2831853 * to.x), r * sin(6.2831853 * to.x), up));
        let met = march(start, way, far, close);
        // Stuck: nothing is known about what is there.
        if met.found < 0 {
            if k == 0u { return; }
            break;
        }
        var passed = vec3f(1.0);
        passed = through_glass(start, way, far, select(frame.rays.w, met.t * 0.999, met.found == 1)).left; // glass
        records = vec2u(0u, glass.first); // glass
        if met.found == 0 {
            found[k] += min(passed * sun.around * sky_light(way), vec3f(BRIGHTEST));
            if k == 1u { keep(next_place, found[1]); }
            break;
        }
        let q = start + way * met.t;
        far += met.t;
        let spread = max(grain(q), 0.0003 * far);
        let there = normal_near(q, met.d, spread);
        let material = material_at(surface_within(q, max(met.d, 0.0) + spread), q, there, 3.0 * spread);
        var glow = material.emission.rgb;
        let likely = up / 3.14159265; // lamps
        glow *= likely / (likely + aim_density(start, normal, way)); // lamps
        found[k] += min(passed * glow, vec3f(BRIGHTEST));
        let place_there = place_of(q, there, hashed(own + 4u));
        if k == 1u {
            found[1] += passed * material.colour.rgb * kept_light(place_there);
            keep(next_place, found[1]);
            break;
        }
        next_place = place_there;
        next_colour = passed * material.colour.rgb;
        if atomicLoad(&places[next_place].count) >= WELL_KNOWN { break; }
        start = q + 2.0 * spread * there;
        normal = there;
        close = 4.0 * spread + 2.0 * grain(q);
    }
    if next_place > 0u { found[0] += next_colour * kept_light(next_place); }
    keep(place, found[0]);
    keep(0u, found[0]);
}

// The light that comes to the eye along this ray.
fn followed(eye: vec3f, ray: vec3f, sample: u32, seed: u32) -> vec3f {
    // As for the sky.
    seen_colour = vec3f(1.0);
    seen_normal = vec3f(0.0);
    let sun = the_sun();
    let sun_axes = beside(frame.light.xyz);
    var start = eye;
    var way = ray;
    var nearest = FAR;
    var far = 0.0;
    // How much of what is found next reaches the eye.
    var left = vec3f(1.0);
    var light = vec3f(0.0);
    var sees_sun = false;
    // The tint and the roughness of the clear piece that the path is in.
    var medium = vec4f(1.0, 1.0, 1.0, 0.0); // mixed
    // How likely the last surface was to send the path this way, and its normal.
    var likely = 0.0; // lamps
    var last_normal = vec3f(0.0); // lamps
    // How many surfaces light may come from or by before it reaches the eye.
    let most_surfaces = u32(frame.rays.y) + 1u;
    for (var surface = 0u; surface < most_surfaces; surface++) {
        let first = surface == 0u;
        var met = march(start, way, far, nearest);
        if met.found < 0 { break; }
        // Whether it went through glass since the last surface.
        var bent = false; // glass
        // Whether the surface is that of glass, seen from inside.
        var flipped = false; // glass
        // Which glass is before that. The path bends on its way through, or ends at its surface.
        var in_glass = false; // glass
        for (var pane = 0u; pane < u32(MOST_PANES); pane++) { // glass
            let end = select(frame.rays.w, met.t - 4.0 * max(grain(start + way * met.t), 0.0003 * (far + met.t)), met.found == 1); // glass
            let next = cross_glass(start, way, far, 0.0, end); // glass
            if next.found == 0 { break; } // glass
            let p = start + way * next.t; // glass
            let spread = max(grain(p), 0.0003 * (far + next.t)); // glass
            // Toward the side that the path comes from.
            let inward = next.found == 1; // glass
            var normal = select(-1.0, 1.0, inward) * normal_near(p, next.d, spread); // glass
            if next.found == 3 { records = glass.pieces[piece].xy; } // mixed
            var material = material_at(surface_within(p, max(next.d, 0.0) + spread), p, normal, 3.0 * spread); // glass
            if !inward { tilt = -tilt; } // glass fields
            normal = leaning(normal, way); // glass fields
            var slower = select(material.map.y, 1.0 / material.map.y, inward); // glass
            var before = vec3f(1.0); // glass
            if next.found == 3 { // mixed
                slower = index_of(left_piece) / index_of(piece); // mixed
                before = medium.rgb * material.emission.w; // mixed
                material.finish.x = max(material.finish.x, medium.w); // mixed
            } // mixed
            let metal = clamp(material.finish.y, 0.0, 1.0); // glass
            let clear = material.emission.w * (1.0 - metal); // glass
            var goes = vec3f(1.0); // glass
            if inward { // glass
                var glow = material.emission.rgb; // glass
                if bent && likely > 0.0 && !sees_sun { glow = vec3f(0.0); } // lamps glass
                if !bent && likely > 0.0 && max(glow.r, max(glow.g, glow.b)) > 0.0 { // lamps glass
                    glow *= likely / (likely + aim_density(start, last_normal, way)); // lamps glass
                } // lamps glass
                light += select(min(left * glow, vec3f(BRIGHTEST)), left * glow, first); // glass
            } // glass
            let picks = spread_pair(sample, hashed(seed + 1000u + 64u * surface + pane)); // glass
            if inward || clear <= 0.0 { // glass
                let shine = fresnel(mix(vec3f(head_on(material.map.y)), material.colour.rgb, metal), abs(dot(normal, way))); // glass
                goes = clear * (1.0 - shine); // glass
                let stays = dot(shine + (1.0 - shine) * (1.0 - material.emission.w) * material.colour.rgb, vec3f(1.0 / 3.0)); // glass
                let passing = dot(goes * tint(material), vec3f(1.0 / 3.0)); // glass
                let chance = select(clamp(passing / max(passing + stays, 0.000001), 0.1, 0.9), 0.0, clear <= 0.0); // glass
                if picks.x >= chance { // glass
                    left /= 1.0 - chance; // glass
                    met = Met(next.t, next.d, 1); // glass
                    in_glass = true; // glass
                    flipped = next.found == 2; // glass
                    break; // glass
                } // glass
                goes /= chance; // glass
            } // glass
            let axes = beside(normal); // glass
            var from_here = -way * axes; // glass
            from_here.z = max(from_here.z, 0.0001); // glass
            from_here = normalize(from_here); // glass
            let alpha = max(material.finish.x * material.finish.x, 0.0005); // glass
            let facet = facet_toward(from_here, alpha, spread_pair(sample, hashed(seed + 5000u + 64u * surface + pane))); // glass
            var onward = refract(-from_here, facet, slower); // glass
            // From inside, some of the light is mirrored back, and all of it at a slant.
            let mirrored = !inward && (dot(onward, onward) < 0.5 || picks.x < mirrored_inside(dot(facet, from_here), slower)); // glass
            if mirrored { // glass
                onward = reflect(-from_here, facet); // glass
            } else { // glass
                left *= goes * before * tint(material); // glass
                medium = vec4f(tint(material), material.finish.x); // mixed
            } // glass
            if (onward.z > 0.0) != mirrored { left = vec3f(0.0); break; } // glass
            left *= smith(alpha * alpha, abs(onward.z)); // glass
            bent = true; // glass
            start = p + select(-2.0, 2.0, mirrored) * spread * normal; // glass
            way = normalize(axes * onward); // glass
            far += next.t; // glass
            met = march(start, way, far, FAR); // glass
            if met.found < 0 { left = vec3f(0.0); break; } // glass
        } // glass
        if max(left.r, max(left.g, left.b)) <= 0.0 { break; } // glass
        if !in_glass { records = vec2u(0u, glass.first); } // glass
        var found = vec3f(0.0);
        if met.found == 0 {
            if first {
                if frame.look.w < 0.5 { return light; }
                let sky = left * textureSampleLevel(sky_clear, sky_evenly, sky_uv(way), 0.0).rgb;
                if bent { return light + min(sky, vec3f(BRIGHTEST)); } // glass
                return light + sky;
            }
            found = sun.around * sky_light(way);
            if sees_sun && dot(way, frame.light.xyz) > sun.edge {
                found += sun.light / (2.0 * (1.0 - sun.edge));
            }
            light += min(left * found, vec3f(BRIGHTEST));
            break;
        }
        var p = start + way * met.t;
        far += met.t;
        let spread = max(grain(p), 0.0003 * far);
        var normal = normal_near(p, met.d, spread);
        let material = material_at(surface_within(p, max(met.d, 0.0) + spread), p, normal, 3.0 * spread);
        if flipped { normal = -normal; } // glass
        if flipped { tilt = -tilt; } // glass fields
        normal = leaning(normal, way); // fields
        // What is nearer than this to where the path goes on.
        var close = 4.0 * spread + 2.0 * grain(p);
        if in_glass { close = FAR; } // glass
        var glow = material.emission.rgb;
        // It has been counted already.
        if in_glass { glow = vec3f(0.0); } // glass
        // Rays aimed at lamps go straight through glass and find these too.
        var weighed = false; // lamps
        if bent && likely > 0.0 { // lamps glass
            weighed = true; // lamps glass
            if !sees_sun { glow = vec3f(0.0); } // lamps glass
        } // lamps glass
        if !weighed && likely > 0.0 && max(glow.r, max(glow.g, glow.b)) > 0.0 { // lamps
            glow *= likely / (likely + aim_density(start, last_normal, way)); // lamps
        } // lamps
        light += select(min(left * glow, vec3f(BRIGHTEST)), left * glow, first);

        let base = material.colour.rgb;
        if first {
            seen_colour = min(left, vec3f(1.0));
            var own_colour = base;
            if in_glass { own_colour = vec3f(1.0); } // glass
            seen_colour *= own_colour;
            seen_normal = normal;
        }
        let roughness = clamp(material.finish.x, 0.0, 1.0);
        let metal = clamp(material.finish.y, 0.0, 1.0);
        let alpha = max(roughness * roughness, 0.0005);
        let alpha2 = alpha * alpha;
        let front = mix(vec3f(head_on(material.map.y)), base, metal);
        let axes = beside(normal);
        // The eye, or the surface before, from here: z is along the normal.
        var from_here = -way * axes;
        from_here.z = max(from_here.z, 0.0001);
        from_here = normalize(from_here);
        let shine = fresnel(front, from_here.z);
        var matte = base * (1.0 - metal) * (1.0 - shine);
        if in_glass { matte *= 1.0 - material.emission.w; } // glass
        let shiny = dot(shine, vec3f(1.0 / 3.0));
        let dull = dot(matte, vec3f(1.0 / 3.0));
        let chance = select(clamp(shiny / max(shiny + dull, 0.000001), 0.1, 0.9), 1.0, dull <= 0.0);
        let finish = Finish(front, matte, alpha2, chance, from_here);
        let beginning = p + 2.0 * spread * normal;
        let own = hashed(seed + 3u * surface);

        // The last surface sends on the light that is known to be there.
        var ends = !first && surface == most_surfaces - 1u;
        ends = ends && !in_glass; // glass
        if ends {
            let place = place_of(p, normal, hashed(own + 5u));
            let unknown = atomicLoad(&places[place].count) < WELL_KNOWN;
            if block_seed % select(REFRESH, REFRESH_NEW, unknown) == 0u {
                gather(place, beginning, normal, far, close, sample, hashed(own + 6u));
            }
            light += min(left * (matte + shine) * kept_light(place), vec3f(BRIGHTEST));
            break;
        }

        // Straight from the sun.
        let at = spread_pair(sample, own);
        let around = 6.2831853 * at.x;
        let cosine = 1.0 - at.y * (1.0 - sun.edge);
        let sine = sqrt(max(1.0 - cosine * cosine, 0.0));
        let to_sun = sun_axes * vec3f(sine * cos(around), sine * sin(around), cosine);
        let sun_here = to_sun * axes;
        if sun_here.z > 0.0 && max(sun.light.r, max(sun.light.g, sun.light.b)) > 0.0 {
            var sent = matte;
            if roughness >= SHARP {
                let halfway = normalize(sun_here + from_here);
                sent += fresnel(front, dot(halfway, from_here)) * highlight(finish, sun_here, halfway);
            }
            var direct = left * sent * sun.light * sun_here.z;
            if max(direct.r, max(direct.g, direct.b)) > 0.0001
                && march(beginning, to_sun, far, close).found == 0 {
                direct *= through_glass(beginning, to_sun, far, frame.rays.w).left; // glass
                light += select(min(direct, vec3f(BRIGHTEST)), direct, first);
            }
        }

        // Light would need one more surface than a path has to come by the last one.
        if surface == most_surfaces - 1u { break; }
        let picked = spread_pair(sample, hashed(own + 3u)); // lamps
        let spot = spread_pair(sample, hashed(own + 4u)); // lamps
        let lamplight = left * aimed(finish, beginning, axes, far, close, picked, spot); // lamps
        light += select(min(lamplight, vec3f(BRIGHTEST)), lamplight, first); // lamps

        // On to the next surface: mirrored by a facet, or scattered.
        let choice = spread_pair(sample, hashed(own + 1u));
        let to = spread_pair(sample, hashed(own + 2u));
        var next: vec3f;
        if choice.x < chance {
            let facet = facet_toward(from_here, alpha, to);
            next = reflect(-from_here, facet);
            if next.z <= 0.0 { break; }
            left *= fresnel(front, dot(facet, from_here)) * smith(alpha2, next.z) / chance;
            sees_sun = roughness < SHARP;
        } else {
            let turned = 6.2831853 * to.x;
            let r = sqrt(to.y);
            next = vec3f(r * cos(turned), r * sin(turned), sqrt(max(1.0 - to.y, 0.000001)));
            left *= matte / (1.0 - chance);
            sees_sun = false;
        }
        // A path that carries little ends early, and the rest make up for it.
        if surface >= 2u {
            let go_on = clamp(max(left.r, max(left.g, left.b)), 0.05, 1.0);
            if choice.y >= go_on { break; }
            left /= go_on;
        }
        likely = bounce_density(finish, next); // lamps
        last_normal = normal; // lamps
        way = normalize(axes * next);
        start = beginning;
        nearest = close;
    }
    return light;
}

@fragment
fn fs(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let sample = u32(frame.view.w);
    let place = u32(pixel.y) * u32(frame.view.x) + u32(pixel.x);
    let seed = hashed(place);
    // Anywhere in the pixel, which smooths the edges. The first one is in the middle, so
    // that a picture of few samples is sharp.
    let at = floor(pixel.xy) + select(spread_pair(sample, seed), vec2f(0.5), sample == 0u);
    let uv = (at * 2.0 - frame.view.xy) / min(frame.view.x, frame.view.y);
    let eye = frame.look_at.xyz + orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let ray = orbit(normalize(vec3f(uv.x, -uv.y, 2.45)));
    eye_at = eye;
    let block = vec2u(pixel.xy) / 8u;
    block_seed = hashed(block.x + hashed(block.y + hashed(sample)));
    var light = followed(eye, ray, sample, hashed(seed + 1u));
    // One bad sample must not spoil the pixel for good.
    if !(dot(light, light) < 1e20) { light = vec3f(0.0); }
    var sum = vec4f(light, 1.0);
    var colour = vec4f(seen_colour, 1.0);
    var normal = vec4f(seen_normal, 1.0);
    if sample > 0u {
        sum += sums[place];
        colour += colours[place];
        normal += normals[place];
    }
    sums[place] = sum;
    colours[place] = colour;
    normals[place] = normal;
    return vec4f(on_screen(sum.rgb / sum.w), 1.0);
}

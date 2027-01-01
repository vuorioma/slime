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
var<private> seen_normal: vec3f;

// A box around something that glows, as lamps.rs finds them.
struct Lamp {
    // The centre, and how much light it gives.
    at: vec4f,
    // The directions of three of its sides, and how far away they are.
    sides: array<vec4f, 3>,
}
// First where the grid of near_lamps.rs is: its lowest corner and the side of a cell, and
// how many of those there are. Then a list for each cell, and then the lamps.
@group(1) @binding(1) var<storage, read> lamps: array<Lamp>; // lamps

// The list of the cell that p is in: how many lamps it has, and which.
fn lamps_near(p: vec3f) -> Lamp { // lamps
    let grid = lamps[0]; // lamps
    let counts = grid.sides[0].xyz; // lamps
    let cell = vec3u(clamp(floor((p - grid.at.xyz) / grid.at.w), vec3f(0.0), counts - 1.0)); // lamps
    let sizes = vec3u(counts); // lamps
    return lamps[1u + cell.x + sizes.x * (cell.y + sizes.y * cell.z)]; // lamps
} // lamps
const MOST_NEAR = 12u;
fn listed(list: ptr<function, Lamp>, k: u32) -> u32 {
    let place = k + 1u;
    if place < 4u { return u32((*list).at[place]); }
    return u32((*list).sides[place / 4u - 1u][place % 4u]);
}

// The interpreter runs on the records from x up to y: those of what is opaque, or
// those of the glass, which come after them. Lines marked glass are only there for a
// model with a material that lets light through.
var<private> records: vec2u; // glass alone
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

// Whether the path is scattered in a volume last, and not by a surface. Then it can come from
// everywhere.
var<private> in_air: bool; // volume
// How often light is sent on in volumes before it is given up.
const MOST_PUFFS = 24u; // volume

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

// The cards: how many nodes their tree has and where the first card is, then the nodes of // flat
// two rows each, and then the cards of three, as tree in cards.rs lays them out. // flat
@group(1) @binding(11) var<storage, read> leaves: array<vec4u>; // flat
@group(1) @binding(12) var leaf_images: texture_2d_array<f32>; // flat
@group(1) @binding(13) var leaf_smoothly: sampler; // flat
// The colour of the last one that a ray met, and which way it faces there. // flat
var<private> leaf_colour: vec3f; // flat
var<private> leaf_normal: vec3f; // flat
// Whether the last ray met a card.
var<private> on_card: bool;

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
        let ahead = leap(start, way, t, end, within, OF_SOLIDS);
        t = ahead.x;
        within = max(ahead.y, max(grain(start + way * t), 0.0003 * (far + t)));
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

// The first card before what the ray meets, or `met` if there is none. Only rays from the eye, // flat
// through glass too, look for cards: they cast no shadow, and nothing mirrors them. // flat
fn cards_before(start: vec3f, way: vec3f, far: f32, met: Met) -> Met { // flat
    var nearest = met; // flat
    var end = select(frame.rays.w, met.t, met.found != 0); // flat
    on_card = false; // flat
    let over = 1.0 / not_zero(way); // flat
    let count = leaves[0].x; // flat
    let first = leaves[0].y; // flat
    var i = 0u; // flat
    while i < count { // flat
        let low = leaves[1u + 2u * i]; // flat
        let high = leaves[2u + 2u * i]; // flat
        let one = (bitcast<vec3f>(low.xyz) - start) * over; // flat
        let other = (bitcast<vec3f>(high.xyz) - start) * over; // flat
        let enters = min(one, other); // flat
        let leaves_it = max(one, other); // flat
        let from_t = max(max(enters.x, enters.y), max(enters.z, 0.0)); // flat
        let to_t = min(leaves_it.x, min(leaves_it.y, leaves_it.z)); // flat
        if to_t < from_t || from_t >= end { i = high.w; continue; } // flat
        i++; // flat
        let own = low.w & 0xffffffu; // flat
        for (var k = own; k < own + (low.w >> 24u); k++) { // flat
            let place = first + 3u * k; // flat
            let at = bitcast<vec3f>(leaves[place].xyz); // flat
            let across = bitcast<vec3f>(leaves[place + 1u].xyz); // flat
            let up = bitcast<vec3f>(leaves[place + 2u].xyz); // flat
            let normal = cross(across, up); // flat
            let t = dot(at - start, normal) / dot(way, normal); // flat
            if !(t > 0.0) || t >= end { continue; } // flat
            let there = start + way * t - at; // flat
            let on = vec2f(dot(cross(there, up), normal), dot(cross(across, there), normal)) / dot(normal, normal); // flat
            if abs(on.x) > 1.0 || on.y < 0.0 || on.y > 1.0 { continue; } // flat
            let pixels = of_pixel() * (far + t) * f32(textureDimensions(leaf_images).y) / length(up); // flat
            let uv = vec2f(0.5 + 0.5 * on.x, 1.0 - on.y); // flat
            let seen = textureSampleLevel(leaf_images, leaf_smoothly, uv, leaves[place].w, log2(max(pixels, 1.0))); // flat
            if seen.a < 0.5 { continue; } // flat
            end = t; // flat
            nearest = Met(t, 0.0, 1); // flat
            on_card = true; // flat
            leaf_colour = seen.rgb; // flat
            leaf_normal = normalize(select(normal, -normal, dot(normal, way) > 0.0)); // flat
        } // flat
    } // flat
    return nearest; // flat
} // flat
// How much wider a ray gets that the eye sees one pixel by. // flat
fn of_pixel() -> f32 { return 2.0 / (2.45 * min(frame.view.x, frame.view.y)); } // flat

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
    records = vec2u(glass.first, arrayLength(&code)); // glass alone
    records = vec2u(glass.first, the_volumes().records.x); // glass volume
    let hit = through(start - glass.centre, not_zero(way), glass.half_size); // glass
    t = max(from_t, hit.x); // glass
    let last = min(end, hit.y); // glass
    var within = FAR; // glass
    var inside = false; // glass
    var own = 0u; // mixed
    var beyond = -1.0; // mixed
    for (var i = 0; i < most_steps() && t < last; i++) { // glass
        // Inside, the grid never says that nothing is near.
        let ahead = leap(start, way, t, last, within, OF_GLASS); // glass
        if ahead.x > t { t = ahead.x; before = t; } // glass
        if t >= last { break; } // glass
        within = max(ahead.y, max(grain(start + way * t), 0.0003 * (far + t))); // glass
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

// What light is left after a surface of glass, where it goes straight on. Twice this
// is the colour, for a pane that has two of them.
fn tint(material: Material) -> vec3f {
    return sqrt(max(material.colour.rgb, vec3f(0.0)));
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
    var above_it = above > 0.0;
    if in_air { above_it = true; } // volume
    if near <= 0.0 || !above_it { return 0.0; }
    return lamp.at.w / (near + dot(half, half));
}

// How likely `aimed` is to take this direction, for each unit of solid angle.
fn aim_density(p: vec3f, normal: vec3f, way: vec3f) -> f32 {
    var all = 0.0; // lamps
    var sum = 0.0; // lamps
    var list = lamps_near(p); // lamps
    for (var k = 0u; k < u32(list.at.x); k++) { // lamps
        let lamp = lamps[listed(&list, k)]; // lamps
        let much = interest(lamp, p, normal); // lamps
        all += much; // lamps
        if much > 0.0 { sum += much * box_density(lamp, p, way); } // lamps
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
    if in_air { return 0.25 / 3.14159265; } // volume
    let halfway = normalize(there + finish.from_here);
    let hidden = there.z + sqrt(finish.alpha2 + (1.0 - finish.alpha2) * there.z * there.z);
    let mirrored = 0.5 * highlight(finish, there, halfway) * hidden;
    return (finish.chance * mirrored + (1.0 - finish.chance) * there.z) / 3.14159265;
}

// A ray toward one of the lamps, and what this surface sends on of the light that it brings.
// A path that goes on by chance can find the same light: each counts by how likely it is to,
// so that together they count it once.
struct Aim {
    way: vec3f,
    // Through glass, and otherwise.
    dull: vec3f,
    sent: vec3f,
}
fn aim_at(finish: Finish, start: vec3f, axes: mat3x3f, pick: vec2f, at: vec2f) -> Aim {
    var aimed = Aim(vec3f(0.0), vec3f(0.0), vec3f(0.0));
    let normal = axes[2]; // lamps
    var all = 0.0; // lamps
    var list = lamps_near(start); // lamps
    let count = u32(list.at.x); // lamps
    var much: array<f32, MOST_NEAR>; // lamps
    for (var k = 0u; k < count; k++) { // lamps
        much[k] = interest(lamps[listed(&list, k)], start, normal); // lamps
        all += much[k]; // lamps
    } // lamps
    if all <= 0.0 { return aimed; } // lamps
    var left = pick.x * all; // lamps
    var chosen = 0u; // lamps
    for (var k = 0u; k < count; k++) { // lamps
        if much[k] <= 0.0 { continue; } // lamps
        chosen = k; // lamps
        left -= much[k]; // lamps
        if left < 0.0 { break; } // lamps
    } // lamps
    let lamp = lamps[listed(&list, chosen)]; // lamps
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
    var slant = there.z; // lamps
    if in_air { slant = 0.25; } // lamps volume
    if slant <= 0.0 { return aimed; } // lamps
    let halfway = normalize(there + finish.from_here); // lamps
    var mirrored = fresnel(finish.front, dot(halfway, finish.from_here)) * highlight(finish, there, halfway); // lamps
    if in_air { mirrored = vec3f(0.0); } // lamps volume
    var sum = 0.0; // lamps
    for (var k = 0u; k < count; k++) { // lamps
        if much[k] > 0.0 { sum += much[k] * box_density(lamps[listed(&list, k)], start, way); } // lamps
    } // lamps
    // As aim_density says.
    let aim = max(sum / all, 1e-9); // lamps
    let part = slant / 3.14159265; // lamps
    // A path is bent on its way through glass and does not get there. But a smooth surface
    // mirrors the lamp as its path finds it.
    let dull = finish.matte + select(vec3f(0.0), mirrored, finish.alpha2 >= SHARP * SHARP * SHARP * SHARP); // lamps
    aimed = Aim(way, dull * part / aim, (finish.matte + mirrored) * part / (aim + bounce_density(finish, there))); // lamps
    return aimed;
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

// ---- Past the first surface ----
// The ray from the eye needs every detail. What light does after the first surface is seen
// as brightness alone, so it goes in less detail from there. That is not right on average,
// but near.
//
// The GPU gets a copy of the interpreter for every place that calls it, and is slow with too
// many. So the rays to the sun and to a lamp, and the one that goes on, are all followed by
// the same few lines, one after the other.

// The distance at p from the eight cells around it. In y is 0 outside the grid.
fn between(p: vec3f, which: u32) -> vec2f {
    let grid = coarse[which];
    let at = (p - grid.low.xyz) / grid.low.w - 0.5;
    if any(at < vec3f(-0.5)) || any(at >= grid.counts.xyz - 0.5) { return vec2f(FAR, 0.0); }
    let low = floor(at);
    let part = at - low;
    let last = vec3i(grid.counts.xyz) - 1;
    var sum = 0.0;
    for (var k = 0u; k < 8u; k++) {
        let corner = vec3u(k, k >> 1u, k >> 2u) & vec3u(1u);
        let i = clamp(vec3i(low) + vec3i(corner), vec3i(0), last);
        let shares = select(1.0 - part, part, corner == vec3u(1u));
        let share = shares.x * shares.y * shares.z;
        if which == OF_SOLIDS { sum += share * textureLoad(solids_near, i, 0).x; }
        else { sum += share * textureLoad(glass_near, i, 0).x; }
    }
    return vec2f(sum, 1.0);
}
fn middle_of(p: vec3f, which: u32) -> f32 {
    let grid = coarse[which];
    let cell = floor((p - grid.low.xyz) / grid.low.w);
    if any(cell < vec3f(0.0)) || any(cell >= grid.counts.xyz) { return -FAR; }
    if which == OF_SOLIDS { return textureLoad(solids_near, vec3i(cell), 0).x; }
    return textureLoad(glass_near, vec3i(cell), 0).x;
}

// How large a cell of the grid of the solids is, or 0 if there is none.
fn cell_size() -> f32 { return select(0.0, coarse[OF_SOLIDS].low.w, coarse[OF_SOLIDS].counts.x >= 1.0); }

// As `march`, but it takes less to be a hit, and it gives up soon.
fn quick_march(start: vec3f, way: vec3f, far: f32, nearest: f32) -> Met {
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
    let size = cell_size();
    let most = select(min(most_steps(), CLOSE_STEPS), most_steps(), size <= 0.0);
    var within = nearest;
    for (var i = 0; i < most; i++) {
        let ahead = leap(start, way, t, end, within, OF_SOLIDS);
        t = ahead.x;
        if t > end { return Met(t, 0.0, 0); }
        let p = start + way * t;
        within = max(ahead.y, max(grain(p), 0.0003 * (far + t)));
        held_back = 1.0; // displace
        let raw = distance_within(p, within);
        var d = raw;
        d *= held_back; // displace
        let near = min(ROUGHLY * size, min(0.02 * t, 0.003 * (far + t)));
        if d < max(0.5 * grain(p), near + 0.00015 * (far + t)) { return Met(t, raw, 1); }
        // A little too far does no harm.
        t += max(raw, near);
        within = 2.002 * raw + 0.00001 * t + 2.0 * grain(p) + 2.0 * near;
        within = max(within, max(grain(p), 0.0003 * (far + t))); // displace
    }
    // Out of steps, maybe in the open. Something is this near, so that its normal and its paint are found.
    return Met(t, within, -1);
}
// How near to a surface a quick ray has to come, in cells.
const ROUGHLY = 0.08;

fn quick_normal(p: vec3f, way: vec3f) -> vec3f {
    let e = vec2f(coarse[OF_SOLIDS].low.w, 0.0);
    let slope = vec3f(
        between(p + e.xyy, OF_SOLIDS).x - between(p - e.xyy, OF_SOLIDS).x,
        between(p + e.yxy, OF_SOLIDS).x - between(p - e.yxy, OF_SOLIDS).x,
        between(p + e.yyx, OF_SOLIDS).x - between(p - e.yyx, OF_SOLIDS).x
    );
    if !(dot(slope, slope) > 1e-12) || dot(slope, slope) > 1e6 { return -way; }
    let normal = normalize(slope);
    return select(normal, -way, dot(normal, way) > 0.0);
}

// What clear things leave of light that goes straight on, in w how many there are.
fn quick_glass(start: vec3f, way: vec3f, end: f32) -> vec4f {
    var left = vec4f(1.0, 1.0, 1.0, 0.0);
    let size = coarse[OF_GLASS].low.w; // glass
    let hit = through(start - glass.centre, not_zero(way), glass.half_size); // glass
    var t = max(hit.x, 0.0) + 0.5 * size; // glass
    let last = min(end, hit.y); // glass
    // Off the surface that it starts on, which would be in its own way.
    for (var i = 0; i < 12 && t < last; i++) { // glass
        if abs(middle_of(start + way * t, OF_GLASS)) > 0.9 * size { break; } // glass
        t += 0.5 * size; // glass
    } // glass
    for (var i = 0; i < 40 && t < last && left.w < 3.0; i++) { // glass
        let p = start + way * t; // glass
        let d = middle_of(p, OF_GLASS); // glass
        if d == -FAR { break; } // glass
        if d > 0.7 * size { t += max(d - 0.87 * size, 0.5 * size); continue; } // glass
        records = vec2u(glass.first, arrayLength(&code)); // glass alone
        records = vec2u(glass.first, the_volumes().records.x); // glass volume
        let material = material_at(surface_within(p, 2.0 * size), p, -way, size); // glass
        let clear = material.emission.w * (1.0 - clamp(material.finish.y, 0.0, 1.0)); // glass
        left = vec4f(left.rgb * 0.92 * clear * max(material.colour.rgb, vec3f(0.0)), left.w + 1.0); // glass
        if clear <= 0.0 { break; } // glass
        // To the other side of it.
        for (var k = 0; k < 24 && t < last; k++) { // glass
            t += size; // glass
            let inside = middle_of(start + way * t, OF_GLASS); // glass
            if inside > 0.7 * size || inside == -FAR { break; } // glass
            t += max(-inside, 0.0); // glass
        } // glass
    } // glass
    return left;
}

// As cross_volumes, in a few even steps, and only where the grid says that there may be any.
// Most of the light that smoke stops goes on in it, so it dims less than it hides.
fn quick_air(start: vec3f, way: vec3f, end: f32) -> Air { // volume
    var air = Air(1.0, vec3f(0.0), false, 0.0, vec3f(0.0)); // volume
    let all = the_volumes(); // volume
    let span = span_of(all, start, way, end); // volume
    if span.y <= span.x { return air; } // volume
    let before = records; // volume
    records = all.records; // volume
    let size = (span.y - span.x) / f32(AIR_STEPS); // volume
    var t = span.x + size * dice(); // volume
    for (var i = 0; i < AIR_STEPS; i++) { // volume
        let p = start + way * t; // volume
        t += size; // volume
        if densest(p, way, 1.0).x <= 0.0 { continue; } // volume
        let here = filling_at(p, distance_within(p, FAR), all.sole); // volume
        if here.density <= 0.0 { continue; } // volume
        let goes_on = 0.9 * dot(here.colour, vec3f(1.0 / 3.0)); // volume
        let stays = exp(-here.density * size * (1.0 - goes_on)); // volume
        air.glow += air.left * (1.0 - exp(-here.density * size)) * here.glow; // volume
        air.left *= stays; // volume
    } // volume
    records = before; // volume
    return air; // volume
} // volume
// The most times that a quick ray runs the program.
const CLOSE_STEPS = 24;
// How many places in the volumes it looks at.
const AIR_STEPS = 2;

// The most surfaces of glass that bend what the eye sees.
const QUICK_PANES = 4u;

// The light that comes from there, without working out all of its material. One with
// fields has the most in it that it gives anywhere, and gives about half of that.
fn quick_glow(surface: Surface) -> vec3f {
    var glow = vec3f(0.0);
    for (var i = 0u; i < 4u; i++) {
        if surface.paint[1][i] <= 0.0 { continue; }
        let one = materials[u32(surface.paint[0][i])];
        glow += surface.paint[1][i] * select(1.0, 0.5, one.map.z < -1.5) * one.emission.rgb;
    }
    return glow;
}

// What a quick ray comes to.
struct Coming {
    met: Met,
    air_left: f32, // volume
    air_glow: vec3f, // volume
    // What clear things leave of the light, and how many there are.
    straight: vec4f,
}

// The light that comes to the eye along this ray.
fn followed(eye: vec3f, ray: vec3f, sample: u32, first_seed: u32) -> vec3f {
    var seed = first_seed;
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
    var puffs = 0u; // volume
    in_air = false; // volume
    on_card = false;
    // How many surfaces light may come from or by before it reaches the eye.
    // Rays are cheap past the first one, so it takes one more.
    let most_surfaces = u32(frame.rays.y) + 2u;
    var coming: Coming;
    for (var surface = 0u; surface < most_surfaces; surface++) {
        var first = surface == 0u;
        first = first && puffs == 0u; // volume
        var met = coming.met;
        if first { met = march(start, way, far, nearest); }
        if first { met = cards_before(start, way, far, met); } // flat
        if met.found < 0 { break; }
        var air = Air(1.0, vec3f(0.0), false, 0.0, vec3f(0.0)); // volume
        // The light of what burns on the way.
        var burns = vec3f(0.0); // volume
        if first { air = cross_volumes(start, way, select(frame.rays.w, met.t, met.found == 1), true); } else { air.glow = coming.air_glow; } // volume open
        burns = air.glow; // volume open
        // Whether it went through glass since the last surface.
        var bent = false; // glass
        // Whether the surface is that of glass, seen from inside.
        var flipped = false; // glass
        // Which glass is before that. The path bends on its way through, or ends at its surface.
        var in_glass = false; // glass
        if !first { // glass
            bent = coming.straight.w > 0.0; // glass
            burns = coming.air_glow; // glass volume
            // Rays aimed at lamps find these too.
            if bent && likely > 0.0 && !sees_sun { burns = vec3f(0.0); } // glass lamps volume
        } // glass
        for (var pane = 0u; first && pane < u32(MOST_PANES); pane++) { // glass
            let end = select(frame.rays.w, met.t - 4.0 * max(grain(start + way * met.t), 0.0003 * (far + met.t)), met.found == 1); // glass
            let next = cross_glass(start, way, far, 0.0, end); // glass
            air = cross_volumes(start, way, select(end, next.t, next.found != 0), true); // glass volume
            burns = air.glow; // glass volume
            // Rays aimed at lamps go straight through glass and find these too.
            if bent && likely > 0.0 && !sees_sun { burns = vec3f(0.0); } // glass lamps volume
            if !bent && likely > 0.0 { burns *= likely / (likely + aim_density(start, last_normal, way)); } // glass lamps volume
            light += select(min(left * burns, vec3f(BRIGHTEST)), left * burns, first); // glass volume
            burns = vec3f(0.0); // glass volume
            if air.met || next.found == 0 { break; } // glass volume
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
                    on_card = false; // glass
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
            met = cards_before(start, way, far, met); // flat glass
            if met.found < 0 { left = vec3f(0.0); break; } // glass
        } // glass
        if max(left.r, max(left.g, left.b)) <= 0.0 { break; } // glass
        if likely > 0.0 && max(burns.r, max(burns.g, burns.b)) > 0.0 { // lamps volume
            burns *= likely / (likely + aim_density(start, last_normal, way)); // lamps volume
        } // lamps volume
        light += select(min(left * burns, vec3f(BRIGHTEST)), left * burns, first); // volume
        if air.left <= 0.0 { break; } // volume
        if !first { left *= coming.air_left; } // volume
        if !first { left *= coming.straight.rgb; } // glass
        // Where the path goes on from, and how light is sent on there.
        var beginning = vec3f(0.0);
        var normal = vec3f(0.0, 0.0, 1.0);
        var close = FAR;
        var roughness = 0.0;
        var alpha = 1.0;
        var met_at = vec3f(0.0);
        var sent_on = vec3f(0.0);
        var finish = Finish(vec3f(0.0), vec3f(1.0), 1.0, 0.0, vec3f(0.0, 0.0, 1.0));
        if air.met { // volume
            // Smoke sends the light on in any direction, as a matte surface that faces everywhere.
            beginning = start + way * air.t; // volume
            far += air.t; // volume
            left *= air.colour; // volume
            sent_on = air.colour; // volume
            if first { seen_colour = min(left, vec3f(1.0)); } // volume
            puffs++; // volume
            if puffs > MOST_PUFFS { break; } // volume
            seed = hashed(seed + puffs); // volume
            in_air = true; // volume
        } else { // volume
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
        if on_card { // flat
            // No rays go on from a card. It is lit as in the Fast view, and so half the light on // flat
            // its back comes through. One quick ray finds whether a solid keeps the sun away, // flat
            // and the grid of the solids how much of the sky they hide. Cards do neither. // flat
            seen_colour = min(left * leaf_colour, vec3f(1.0)); // flat
            seen_normal = leaf_normal; // flat
            let facing = dot(leaf_normal, frame.light.xyz); // flat
            let around = daylight(leaf_normal, 0.0); // flat
            var direct = daylight(leaf_normal, max(facing, -0.5 * facing)) - around; // flat
            let gap = 4.0 * max(grain(p), 0.0003 * (far + met.t)); // flat
            let side = select(-leaf_normal, leaf_normal, facing > 0.0); // flat
            records = vec2u(0u, glass.first); // flat glass
            if quick_march(p + gap * side, frame.light.xyz, far + met.t, FAR).found != 0 { direct = vec3f(0.0); } // flat
            var open = 1.0; // flat
            if cell_size() > 0.0 { // flat
                let high = 3.0 * cell_size(); // flat
                open = clamp(between(p + vec3f(0.0, high, 0.0), OF_SOLIDS).x / high, 0.0, 1.0); // flat
            } // flat
            return light + left * leaf_colour * (around * mix(0.35, 1.0, open) + direct); // flat
        } // flat
        far += met.t;
        var spread = max(grain(p), 0.0003 * far);
        var material: Material;
        // The grid is too coarse for the normal of what is near for its size.
        let exactly = first || cell_size() <= 0.0 || cell_size() > 0.02 * far;
        if exactly { normal = normal_near(p, met.d, spread); } else { normal = quick_normal(p, way); }
        // In the middle between surfaces there may be none.
        if !(dot(normal, normal) < 2.0) { normal = -way; }
        if !first { spread = max(spread, min(0.05 * cell_size(), 0.002 * far)); }
        material = material_at(surface_within(p, max(met.d, 0.0) + spread), p, normal, 3.0 * spread);
        if flipped { normal = -normal; } // glass
        if flipped { tilt = -tilt; } // glass fields
        normal = leaning(normal, way); // fields
        // What is nearer than this to where the path goes on.
        close = 4.0 * spread + 2.0 * grain(p);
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
            let aims = aim_density(start, last_normal, way); // lamps
            glow *= likely / (likely + aims); // lamps
            // It only just touched a lamp, or it is one that no rays are aimed at.
            if aims <= 0.0 && !sees_sun { glow = min(glow, vec3f(0.5)); } // lamps
        } // lamps
        light += select(min(left * glow, vec3f(BRIGHTEST)), left * glow, first);
        in_air = false; // volume

        let base = material.colour.rgb;
        if first {
            seen_colour = min(left, vec3f(1.0));
            var own_colour = base;
            if in_glass { own_colour = vec3f(1.0); } // glass
            seen_colour *= own_colour;
            seen_normal = normal;
        }
        roughness = clamp(material.finish.x, 0.0, 1.0);
        let metal = clamp(material.finish.y, 0.0, 1.0);
        alpha = max(roughness * roughness, 0.0005);
        let front = mix(vec3f(head_on(material.map.y)), base, metal);
        // The eye, or the surface before, from here: z is along the normal.
        var from_here = -way * beside(normal);
        from_here.z = max(from_here.z, 0.0001);
        from_here = normalize(from_here);
        let shine = fresnel(front, from_here.z);
        var matte = base * (1.0 - metal) * (1.0 - shine);
        if in_glass { matte *= 1.0 - material.emission.w; } // glass
        let shiny = dot(shine, vec3f(1.0 / 3.0));
        let dull = dot(matte, vec3f(1.0 / 3.0));
        // What a smooth surface mirrors is seen sharply, and so is its noise.
        let least = select(0.1, 0.5, first && roughness < SHARP);
        let chance = select(clamp(shiny / max(shiny + dull, 0.000001), least, 0.9), 1.0, dull <= 0.0);
        finish = Finish(front, matte, alpha * alpha, chance, from_here);
        beginning = p + 2.0 * spread * normal;
        met_at = p;
        sent_on = matte + shine;

        } // volume
        let axes = beside(normal);
        let own = hashed(seed + 3u * surface);

        // The last surface also sends on what would come by still others, which is about
        // as much again as it sends back.
        if !first && surface == most_surfaces - 1u { left *= 1.0 + 0.8 * dot(sent_on, vec3f(1.0 / 3.0)); }

        // Straight from the sun.
        let at = spread_pair(sample, own);
        let around = 6.2831853 * at.x;
        let cosine = 1.0 - at.y * (1.0 - sun.edge);
        let sine = sqrt(max(1.0 - cosine * cosine, 0.0));
        let to_sun = sun_axes * vec3f(sine * cos(around), sine * sin(around), cosine);
        let sun_here = to_sun * axes;
        var slant = sun_here.z;
        if in_air { slant = 0.25; } // volume
        let glossy = roughness >= SHARP;
        var sunlight = vec3f(0.0);
        if slant > 0.0 && max(sun.light.r, max(sun.light.g, sun.light.b)) > 0.0 {
            var sent = finish.matte;
            if glossy {
                let halfway = normalize(sun_here + finish.from_here);
                sent += fresnel(finish.front, dot(halfway, finish.from_here)) * highlight(finish, sun_here, halfway);
            }
            let direct = left * sent * sun.light * slant;
            if max(direct.r, max(direct.g, direct.b)) > 0.0001 { sunlight = direct; }
        }

        // Light would need one more surface than a path has to come by the last one.
        var last_one = surface == most_surfaces - 1u;
        var aim = Aim(vec3f(0.0), vec3f(0.0), vec3f(0.0));
        let picked = spread_pair(sample, hashed(own + 3u)); // lamps
        let spot = spread_pair(sample, hashed(own + 4u)); // lamps
        aim = aim_at(finish, beginning, axes, picked, spot); // lamps
        aim.dull *= left; // lamps
        aim.sent *= left; // lamps

        // On to the next surface: mirrored by a facet, or scattered.
        let choice = spread_pair(sample, hashed(own + 1u));
        let to = spread_pair(sample, hashed(own + 2u));
        var next: vec3f;
        if choice.x < finish.chance {
            let facet = facet_toward(finish.from_here, alpha, to);
            next = reflect(-finish.from_here, facet);
            if next.z <= 0.0 { last_one = true; }
            left *= fresnel(finish.front, dot(facet, finish.from_here)) * smith(finish.alpha2, next.z) / finish.chance;
            sees_sun = roughness < SHARP;
        } else {
            let turned = 6.2831853 * to.x;
            let r = sqrt(to.y);
            next = vec3f(r * cos(turned), r * sin(turned), sqrt(max(1.0 - to.y, 0.000001)));
            left *= finish.matte / (1.0 - finish.chance);
            sees_sun = false;
            if in_air { // volume
                let z = 1.0 - 2.0 * to.y; // volume
                next = vec3f(sqrt(max(1.0 - z * z, 0.0)) * vec2f(cos(turned), sin(turned)), z); // volume
            } // volume
        }
        // A path that carries little ends early, and the rest make up for it.
        if !first && !last_one {
            let go_on = clamp(max(left.r, max(left.g, left.b)), 0.05, 1.0);
            if choice.y >= go_on { last_one = true; }
            left /= go_on;
        }
        likely = bounce_density(finish, next); // lamps
        last_normal = normal; // lamps
        way = normalize(axes * next);
        start = beginning;
        nearest = close;

        // The rays to the sun and to a lamp, and the one that goes on.
        for (var k = 0u; k < 3u; k++) {
            var along = way;
            var wanted = !last_one;
            if k == 0u { along = to_sun; wanted = any(sunlight > vec3f(0.0)); }
            if k == 1u { along = aim.way; wanted = any(aim.dull + aim.sent > vec3f(0.0)); }
            if !wanted { continue; }
            var there = quick_march(beginning, along, far, close);
            if there.found != 0 && k == 0u { continue; }
            // One that got stuck is near to something. If it was lost, so would its light be.
            if there.found < 0 { there.found = 1; }
            let until = select(frame.rays.w, there.t, there.found == 1);
            var straight = vec4f(1.0, 1.0, 1.0, 0.0);
            straight = quick_glass(beginning, along, until); // glass
            let thick = quick_air(beginning, along, until); // volume
            if k == 2u {
                coming.met = there;
                coming.straight = straight;
                coming.air_left = thick.left; // volume
                coming.air_glow = thick.glow; // volume
                continue;
            }
            var brought = sunlight;
            brought *= thick.left; // volume
            if k == 1u { // lamps
                var glow = vec3f(0.0); // lamps
                if there.found == 1 { // lamps
                    let p = beginning + along * there.t; // lamps
                    glow = quick_glow(surface_within(p, max(there.d, 0.0) + 0.1 * cell_size() + 0.0003 * (far + there.t) + grain(p))); // lamps
                } // lamps
                glow = glow * thick.left + thick.glow; // lamps volume
                brought = glow * select(aim.sent, aim.dull, straight.w > 0.0); // lamps
            } // lamps
            brought *= straight.rgb;
            light += select(min(brought, vec3f(BRIGHTEST)), brought, first);
        }
        if last_one { break; }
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
    dice_seed = hashed(seed + 77u * hashed(sample + 3u)); // volume
    records = vec2u(0u, the_volumes().records.x); // volume open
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

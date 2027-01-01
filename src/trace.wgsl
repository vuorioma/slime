// One instruction = four words: an opcode and three operands.
@group(0) @binding(0) var<storage, read> code: array<vec4<u32>>;
struct Frame {
    // Width, height, 1 to draw a checkerboard of the texture coordinates
    // instead of the materials, and an unused one.
    view: vec4f,
    // A box around the whole model, on the model's own axes.
    // Centre. w: 1 when the model has a box.
    centre: vec4f,
    // Half size.
    half_size: vec4f,
    // The rotation that carries the box's axes into the world.
    angles: vec4f,
    // Turn around the Y axis, tilt, and distance from the target.
    camera: vec4f,
    // The point the camera looks at and turns around.
    look_at: vec4f,
    // Toward the sun. w: 1, or 0 under a picture of
    // one's own, which has no sun of which we know.
    sun: vec4f,
    // How strongly the surface is shaded, 0 for the plain look: light from the
    // sky, warm and cool, and contact shadows. Then 1 to draw the sky behind the
    // model.
    look: vec4f,
    // What the sun adds to the light on a matte surface that faces it.
    sunshine: vec4f,
    // Toward the light that falls directly: the sun, unless it is moved.
    // w: how strong it is.
    light: vec4f,
    // For the render mode: how wide the light is, the tangent of half its angle, and
    // how many times a path bounces. Then for every ray the most steps, and how far
    // it goes.
    rays: vec4f,
}
@group(0) @binding(1) var<uniform> frame: Frame;
fn most_steps() -> i32 { return i32(frame.rays.z); }
// What one material is made of.
struct Material {
    // Red, green and blue, and -1. For a textured material, the point of the
    // image that it starts at, and in w the layer of the image in `images`.
    colour: vec4f,
    // Roughness, or the density of a volume, and metalness, each from 0 to 1, how many units wide and
    // high the image is on the surface, and 1 for a triplanar image.
    finish: vec4f,
    // The red, green and blue light that the surface gives off by itself, and how
    // much light goes through it.
    emission: vec4f,
    // For a material with an ORM map, the point of that image that it starts
    // at, and its layer; without one the layer is -1, and less for one with fields, which
    // gpu.rs tells about. In w is the index of
    // refraction. What material_at gives back has how open the map says the surface
    // is instead, in x, and the index in y.
    map: vec4f,
}
// Every material of the model. Paint names one by its place in this list.
@group(0) @binding(4) var<storage, read> materials: array<Material>;
// The different images of the textured materials, all of one size, a layer
// each.
@group(0) @binding(5) var images: texture_2d_array<f32>;
@group(0) @binding(6) var tiling: sampler;
// The sky: as it is, and as surfaces reflect it, a level for each roughness.
@group(0) @binding(7) var sky_clear: texture_2d<f32>;
@group(0) @binding(8) var sky_blurred: texture_2d<f32>;
@group(0) @binding(13) var sky_evenly: sampler;
// The light that a matte surface gets from all of it, by which way it faces.
@group(0) @binding(14) var sky_soft: texture_2d<f32>;
// The cards as cards.wgsl draws them, in a model that has any. Lines marked cards
// are only there for such a model.
@group(1) @binding(0) var card_layer: texture_2d<f32>; // cards
const STACK_SIZE = 16;
// Of the first word of an instruction.
const SKIP_ADD = 31u;
const SKIP_CUT = 32u;
const MOVE = 16u;
const PUSH = 0x100000u;
const POP = 0x200000u;
const POSITION = 0x400000u;
const ROTATION = 0x800000u;

fn operands(op: vec4u) -> vec3f {
    return bitcast<vec3f>(op.yzw);
}

// The first three numbers of a record of data, which has none in front.
fn data(record: vec4u) -> vec3f {
    return bitcast<vec3f>(record.xyz);
}

// A corner of an outline without arcs. There are two in each record.
fn corner_of(start: u32, i: u32) -> vec2f {
    let two = bitcast<vec4f>(code[start + i / 2u]);
    return select(two.xy, two.zw, (i & 1u) == 1u);
}

fn corner(q: vec2f) -> f32 {
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0);
}

// Nearest point on any edge, signed by the even-odd crossing rule.
fn polygon(p: vec2f, start: u32, count: u32) -> f32 {
    var a = corner_of(start, count - 1u);
    var closest = dot(p - a, p - a);
    var inside = false;
    for (var i = 0u; i < count; i++) {
        let b = corner_of(start, i);
        let edge = b - a;
        let rel = p - a;
        let size2 = dot(edge, edge);
        if size2 > 0.0 {
            let v = rel - edge * clamp(dot(rel, edge) / size2, 0.0, 1.0);
            closest = min(closest, dot(v,v));
        }
        if (a.y > p.y) != (b.y > p.y) {
            if rel.x < edge.x * rel.y / edge.y { inside = !inside; }
        }
        a = b;
    }
    return select(1.0, -1.0, inside) * sqrt(closest);
}

// A sample as seen from the arc that bends an edge. The third number of a
// VERTEX is the height of the arc before it, as a part of half its chord:
// above 0 to the left of the way and at most 1, half a circle.
struct Bent {
    // Along the chord from its middle, and up to the arc from the centre.
    at: vec2f,
    half: f32, // of the chord
    centre: f32, // how far below the chord it is
    radius: f32,
    // The square of how far the sample is from the centre, less that of the
    // radius. From the chord, so that a flat arc does not lose it.
    over: f32,
}

fn bent(rel: vec2f, edge: vec2f, bend: f32) -> Bent {
    let size = length(edge);
    let way = edge / size;
    let half = 0.5 * size;
    let x = dot(rel, way) - half;
    let up = sign(bend) * (way.x * rel.y - way.y * rel.x);
    let centre = half * (1.0 - bend * bend) / (2.0 * abs(bend));
    let over = x * x + up * up + 2.0 * up * centre - half * half;
    return Bent(vec2f(x, up + centre), half, centre, centre + half * abs(bend), over);
}

// The square of the distance to the arc. It is nearest where the sample is
// in its part of the circle, and at one of its ends elsewhere.
fn bent_away(b: Bent) -> f32 {
    if abs(b.at.x) * b.centre <= b.at.y * b.half {
        let away = b.over / (length(b.at) + b.radius);
        return away * away;
    }
    let end = vec2f(abs(b.at.x) - b.half, b.at.y - b.centre);
    return dot(end, end);
}

// How far along the arc the nearest point is, and in y how long the arc is.
fn bent_walk(b: Bent) -> vec2f {
    let whole = 2.0 * atan2(b.half, b.centre) * b.radius;
    if abs(b.at.x) * b.centre <= b.at.y * b.half {
        return vec2f(0.5 * whole + atan2(b.at.x, b.at.y) * b.radius, whole);
    }
    return vec2f(select(whole, 0.0, b.at.x < 0.0), whole);
}

// The same as polygon, stroke and polygon_walk for an outline with arcs. They
// are apart because lines draw much slower beside the code for arcs.
fn polygon_bent(p: vec2f, start: u32, count: u32) -> f32 {
    var a = data(code[start + count - 1u]).xy;
    var closest = dot(p - a, p - a);
    var inside = false;
    for (var i = 0u; i < count; i++) {
        let corner = data(code[start + i]);
        let b = corner.xy;
        let edge = b - a;
        let rel = p - a;
        let size2 = dot(edge, edge);
        let level = (a.y > p.y) != (b.y > p.y);
        let before = level && rel.x < edge.x * rel.y / edge.y;
        if before { inside = !inside; }
        if corner.z != 0.0 {
            let arc = bent(rel, edge, corner.z);
            closest = min(closest, bent_away(arc));
            // What is between the chord and the arc changes sides. The test
            // for a crossing says which side of the chord the sample is on
            // where it can, so that the two always agree.
            var left = edge.x * rel.y - edge.y * rel.x > 0.0;
            if edge.y == 0.0 { left = (rel.y >= 0.0) == (edge.x > 0.0); }
            if level { left = before == (edge.y > 0.0); }
            if left == (corner.z > 0.0) && arc.over < 0.0 { inside = !inside; }
        } else if size2 > 0.0 {
            let v = rel - edge * clamp(dot(rel, edge) / size2, 0.0, 1.0);
            closest = min(closest, dot(v,v));
        }
        a = b;
    }
    return select(1.0, -1.0, inside) * sqrt(closest);
}

fn stroke_bent(p: vec2f, start: u32, count: u32) -> vec2f {
    var a = data(code[start]).xy;
    var closest = 1e30;
    var walked = 0.0;
    var at = 0.0;
    for (var i = 1u; i < count; i++) {
        let corner = data(code[start + i]);
        let b = corner.xy;
        let edge = b - a;
        if corner.z != 0.0 {
            let arc = bent(p - a, edge, corner.z);
            let away = bent_away(arc);
            let walk = bent_walk(arc);
            if away < closest {
                closest = away;
                at = walked + walk.x;
            }
            walked += walk.y;
            a = b;
            continue;
        }
        let size = length(edge);
        let along = clamp(dot(p - a, edge) / (size * size), 0.0, 1.0);
        let v = p - a - edge * along;
        if dot(v, v) < closest {
            closest = dot(v, v);
            at = walked + along * size;
        }
        walked += size;
        a = b;
    }
    return vec2f(sqrt(closest), at);
}

fn polygon_walk_bent(p: vec2f, start: u32, count: u32) -> f32 {
    var a = data(code[start + count - 1u]).xy;
    var closest = 1e30;
    var walked = 0.0;
    var at = 0.0;
    for (var i = 0u; i < count; i++) {
        let corner = data(code[start + i]);
        let b = corner.xy;
        let edge = b - a;
        let size2 = dot(edge, edge);
        if corner.z != 0.0 {
            let arc = bent(p - a, edge, corner.z);
            let away = bent_away(arc);
            let walk = bent_walk(arc);
            if away < closest {
                closest = away;
                at = walked + walk.x;
            }
            walked += walk.y;
        } else if size2 > 0.0 {
            let along = clamp(dot(p - a, edge) / size2, 0.0, 1.0);
            let v = p - a - edge * along;
            let size = sqrt(size2);
            if dot(v, v) < closest {
                closest = dot(v, v);
                at = walked + along * size;
            }
            walked += size;
        }
        a = b;
    }
    return at;
}

fn turn(v: vec2f, angle: f32) -> vec2f {
    let c = cos(angle);
    let s = sin(angle);
    return c * v + s * vec2f(-v.y, v.x);
}

// Carries a direction from the camera's own axes into the world: tilted
// about X by frame.camera.y, then turned about Y by frame.camera.x.
fn orbit(v: vec3f) -> vec3f {
    let yz = turn(v.yz, frame.camera.y);
    let zx = turn(vec2f(yz.y, v.x), frame.camera.x);
    return vec3f(zx.y, yz.x, zx.x);
}

// Farther than any surface: the limit for a sample about which nothing is
// known yet.
const FAR = 1e20;

fn distance_at(p: vec3f) -> f32 {
    return distance_within(p, FAR);
}

fn surface_at(p: vec3f) -> Surface {
    return surface_within(p, FAR);
}

// Distance to a cone along y from its radius at the bottom and at the top
// and half its height.
fn cone(p: vec3f, size: vec3f) -> f32 {
    let q = vec2f(length(p.xz), p.y);
    let rim = vec2f(size.y, size.z);
    let slant = vec2f(size.y - size.x, 2.0 * size.z);
    let cap = vec2f(q.x - min(q.x, select(size.y, size.x, q.y < 0.0)), abs(q.y) - size.z);
    let wall = q - rim + slant * clamp(dot(rim - q, slant) / dot(slant, slant), 0.0, 1.0);
    let inside = wall.x < 0.0 && cap.y < 0.0;
    return select(1.0, -1.0, inside) * sqrt(min(dot(cap, cap), dot(wall, wall)));
}

// Distance to a line of points, and in y how far along it the nearest point is.
fn stroke(p: vec2f, start: u32, count: u32) -> vec2f {
    var a = corner_of(start, 0u);
    var closest = 1e30;
    var walked = 0.0;
    var at = 0.0;
    for (var i = 1u; i < count; i++) {
        let b = corner_of(start, i);
        let edge = b - a;
        let size = length(edge);
        let along = clamp(dot(p - a, edge) / (size * size), 0.0, 1.0);
        let v = p - a - edge * along;
        if dot(v, v) < closest {
            closest = dot(v, v);
            at = walked + along * size;
        }
        walked += size;
        a = b;
    }
    return vec2f(sqrt(closest), at);
}

// How far a sample is beyond the planes at the ends of a path, if it is near enough
// to them along that. Both distances, and below and above which place they count.
const NO_ENDS = vec4f(-1e10, -1e10, 0.0, 1e30);
fn beyond_ends(ends: vec4f, on: f32) -> f32 {
    return max(select(-1e10, ends.x, on < ends.z), select(-1e10, ends.y, on > ends.w));
}

// Where a sample is seen from the nearest piece of a path: the profile's x
// and y, how far along the path, and in w how far beyond an open path's ends,
// below 0 between them. Two pieces are as near all around the outside of a
// corner. There the one counts on whose side of the corner the sample is, so
// that their surfaces meet in a mitre.
fn swept(p: vec3f, start: u32, count: u32, closed: bool) -> vec4f {
    var a = data(code[start]);
    var closest = 1e30;
    var past = 1e30;
    var walked = 0.0;
    var out = vec4f(0.0);
    for (var i = 1u; i < count; i += 2u) {
        let side = data(code[start + i]);
        let b = data(code[start + i + 1u]);
        let size = length(b - a);
        let way = (b - a) / size;
        let offset = p - a;
        let along = dot(offset, way);
        let beyond = max(-along, along - size);
        let v = offset - way * clamp(along, 0.0, size);
        let away = dot(v, v);
        let tie = 1e-5 * closest;
        if away < closest - tie || (away <= closest + tie && beyond < past) {
            closest = min(away, closest);
            past = beyond;
            var end = -1e10;
            if !closed && i == 1u { end = -along; }
            if !closed && i + 2u >= count { end = max(end, along - size); }
            out = vec4f(dot(offset, side), dot(offset, cross(way, side)), walked + along, end);
        }
        walked += size;
        a = b;
    }
    return out;
}

// Undoes the rotation of the whole model, in reverse order.
fn unrotate(p: vec3f, angles: vec3f) -> vec3f {
    let xy = turn(p.xy, -angles.z);
    let zx = turn(vec2f(p.z, xy.x), -angles.y);
    let yz = turn(vec2f(xy.y, zx.x), -angles.x);
    return vec3f(zx.y, yz);
}

// Undoes a rotation record, a quaternion.
fn unturned(p: vec3f, turned: vec4f) -> vec3f {
    let t = 2.0 * cross(p, turned.xyz);
    return p + turned.w * t + cross(t, turned.xyz);
}

// A corner with its edge round, or below 0 cut off this far from it. What that
// leaves is never nearer than the sharp one. `safe` is for how fast the
// distance to the edge itself can grow.
fn cut_corner(q: vec2f, width: f32, safe: f32) -> f32 {
    let sharp = corner(q);
    if width == 0.0 { return sharp; }
    let edge = select(corner(q + width) - width, q.x + q.y - width, width < 0.0);
    return max(sharp, edge * safe);
}

// Signed distance to a box. q is the offset from its centre, less its half size.
fn box(q: vec3f) -> f32 {
    return length(max(q, vec3f(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
}

// Where a ray enters and leaves a box around the origin: x and y of the
// result. It misses when it leaves before it enters, or behind the eye.
fn through(origin: vec3f, along: vec3f, half_size: vec3f) -> vec2f {
    let a = (-half_size - origin) / along;
    let b = (half_size - origin) / along;
    let low = min(a, b);
    let high = max(a, b);
    return vec2f(max(low.x, max(low.y, low.z)), min(high.x, min(high.y, high.z)));
}

fn not_zero(v: vec3f) -> vec3f {
    return select(v, vec3f(1e-9), abs(v) < vec3f(1e-9));
}

// The colour of a box nested this deeply: blue for the whole model, then
// cyan, green, yellow, orange and red for unions inside unions.
fn level_colour(level: f32) -> vec3f {
    let phase = 0.33 + 0.14 * min(level, 5.0);
    return 0.5 + 0.5 * cos(6.2832 * (phase + vec3f(0.0, 0.33, 0.67)));
}

// Texture coordinates on a box, in units of length. Each face is flat, with
// u to the right and v up for someone who looks at it from outside.
fn box_uv(p: vec3f, half: vec3f) -> vec3f {
    let q = abs(p) - half;
    if q.x >= q.y && q.x >= q.z { return vec3f(sign(p.x) * p.z, p.y, 0.0); }
    if q.y >= q.z { return vec3f(p.x, sign(p.y) * p.z, 0.0); }
    return vec3f(-sign(p.z) * p.x, p.y, 0.0);
}

// Longitude and latitude on a sphere, as lengths along its equator and a
// meridian. u is zero at the front (-z) and jumps at the back.
fn sphere_uv(p: vec3f, radius: f32) -> vec3f {
    let up = clamp(p.y / max(length(p), 1e-9), -1.0, 1.0);
    return vec3f(atan2(p.x, -p.z) * radius, asin(up) * radius, 0.0);
}

// On a cylinder and a cone, u runs around the wall and v up it. The caps
// are flat, with x to the right.
fn cylinder_uv(p: vec3f, radius: f32, half: f32) -> vec3f {
    if length(p.xz) - radius > abs(p.y) - half {
        return vec3f(atan2(p.x, -p.z) * radius, p.y, 0.0);
    }
    return vec3f(p.x, sign(p.y) * p.z, 0.0);
}

// The wall of a cone is as wide in the texture as its wider end.
fn cone_uv(p: vec3f, size: vec3f) -> vec3f {
    let grows = (size.y - size.x) / (2.0 * size.z);
    if length(p.xz) - mix(size.x, size.y, 0.5 + 0.5 * p.y / size.z) > abs(p.y) - size.z {
        let up = p.y * sqrt(1.0 + grows * grows);
        return vec3f(atan2(p.x, -p.z) * max(size.x, size.y), up, 0.0);
    }
    return vec3f(p.x, sign(p.y) * p.z, 0.0);
}

// u around the ring and v around the tube, from its outside upwards.
fn torus_uv(p: vec3f, radius: f32, tube: f32) -> vec3f {
    let out = length(p.xz) - radius;
    return vec3f(atan2(p.x, -p.z) * radius, atan2(p.y, out) * tube, 0.0);
}

// How far the nearest point of a rectangle's outline is along a walk that
// starts at the lower right corner and goes up first.
fn rectangle_walk(p: vec2f, half: vec2f) -> f32 {
    let q = abs(p) - half;
    let c = clamp(p, -half, half);
    if q.x >= q.y {
        if p.x >= 0.0 { return c.y + half.y; }
        return 3.0 * half.y + 2.0 * half.x - c.y;
    }
    if p.y >= 0.0 { return 2.0 * half.y + half.x - c.x; }
    return 4.0 * half.y + 3.0 * half.x + c.x;
}

// How far the nearest point of a polygon's outline is along a walk that
// starts at the last vertex and visits the vertices in their order.
fn polygon_walk(p: vec2f, start: u32, count: u32) -> f32 {
    var a = corner_of(start, count - 1u);
    var closest = 1e30;
    var walked = 0.0;
    var at = 0.0;
    for (var i = 0u; i < count; i++) {
        let b = corner_of(start, i);
        let edge = b - a;
        let size2 = dot(edge, edge);
        if size2 > 0.0 {
            let along = clamp(dot(p - a, edge) / size2, 0.0, 1.0);
            let v = p - a - edge * along;
            let size = sqrt(size2);
            if dot(v, v) < closest {
                closest = dot(v, v);
                at = walked + along * size;
            }
            walked += size;
        }
        a = b;
    }
    return at;
}

// The place on an extrusion. slab is the sample before the profile moved
// it. On the wall, where the profile is the farther of the two, u runs along
// the extrusion and v around the profile. On a cap the profile's plane is
// the texture.
fn extrude_uv(slab: vec3f, walked: f32, slab_distance: f32, profile_distance: f32) -> vec3f {
    if profile_distance > slab_distance { return vec3f(slab.z, walked, 0.0); }
    return vec3f(-sign(slab.z) * slab.x, slab.y, 0.0);
}

// The place under a smooth union. h is how deep the sample is in the blend:
// 0 at its rim, 1 where both operands are equally near, and there the two
// places count the same.
fn blend_uv(a: vec3f, b: vec3f, a_nearer: bool, h: f32) -> vec3f {
    let other = 0.5 * h * h;
    if a_nearer { return mix(a, b, other); }
    return mix(b, a, other);
}

// What a point of the surface is painted with: up to four materials. The
// first column holds their numbers and the second their weights. An entry
// without weight is free.

// The weights of a primitive: nothing has painted it.
const NO_PAINT = mat2x4f(vec4f(0.0), vec4f(0.0));

fn painted_share(paint: mat2x4f) -> f32 {
    return dot(paint[1], vec4f(1.0));
}

// Gives a material more weight. A fifth material takes the place of the
// lightest of the four, or is left out if it is lighter still.
fn weigh(paint: mat2x4f, material: f32, weight: f32) -> mat2x4f {
    if weight <= 0.0 { return paint; }
    var ids = paint[0];
    var weights = paint[1];
    var least = 0u;
    for (var i = 0u; i < 4u; i++) {
        if weights[i] > 0.0 && ids[i] == material {
            weights[i] += weight;
            return mat2x4f(ids, weights);
        }
        if weights[i] < weights[least] { least = i; }
    }
    if weight > weights[least] {
        ids[least] = material;
        weights[least] = weight;
    }
    return mat2x4f(ids, weights);
}

// The paint under a smooth union, blended as the places are. What a fifth
// material loses goes to the four that stay, so that nothing reads as
// unpainted that was painted.
fn blend_paint(a: mat2x4f, b: mat2x4f, a_nearer: bool, h: f32) -> mat2x4f {
    let other = 0.5 * h * h;
    var near = a;
    var far = b;
    if !a_nearer {
        near = b;
        far = a;
    }
    let whole = (1.0 - other) * painted_share(near) + other * painted_share(far);
    var out = mat2x4f(near[0], near[1] * (1.0 - other));
    var ids = far[0];
    var weights = far[1];
    for (var i = 0u; i < 4u; i++) {
        out = weigh(out, ids[i], weights[i] * other);
    }
    let kept = painted_share(out);
    if kept > 0.0 { out = mat2x4f(out[0], out[1] * (whole / kept)); }
    return out;
}

// Gives the material the weight that no paint has claimed yet.
fn painted(paint: mat2x4f, material: f32) -> mat2x4f {
    return weigh(paint, material, max(1.0 - painted_share(paint), 0.0));
}

// The same for a paint that has only this share of the weight.
fn painted_part(paint: mat2x4f, material: f32, share: f32) -> mat2x4f {
    return weigh(paint, material, share * max(1.0 - painted_share(paint), 0.0));
}

// How much of its paint a region gives to a place this far from it: half on
// its edge, all of it `fade` inside and nothing `fade` outside.
fn region_share(away: f32, fade: f32) -> f32 {
    if fade <= 0.0 { return select(0.0, 1.0, away < 0.0); }
    let inside = clamp(0.5 - 0.5 * away / fade, 0.0, 1.0);
    return inside * inside * (3.0 - 2.0 * inside);
}

// What surface_at finds: the texture coordinates in place.xy, the distance,
// and up to four materials with their weights. The weights add up to 1.
struct Surface {
    place: vec3f,
    distance: f32,
    paint: mat2x4f,
}

// An image laid through the world along each axis and mixed by how much the
// surface faces that way, so that no shape can bend it. On a face of a box at
// the origin it lies as box_uv has it. `planes` in skin.rs is the same.
fn triplanar(layer: i32, p: vec3f, start: vec2f, normal: vec3f) -> vec4f {
    let toward = pow(abs(normal), vec3f(4.0));
    let weights = toward / max(toward.x + toward.y + toward.z, 0.000001);
    let way = sign(normal);
    var colour = vec4f(0.0);
    if weights.x > 0.001 { colour += weights.x * textureSampleLevel(images, tiling, start + vec2f(way.x * p.z, -p.y), layer, 0.0); }
    if weights.y > 0.001 { colour += weights.y * textureSampleLevel(images, tiling, start + vec2f(p.x, -way.y * p.z), layer, 0.0); }
    if weights.z > 0.001 { colour += weights.z * textureSampleLevel(images, tiling, start + vec2f(-way.z * p.x, -p.y), layer, 0.0); }
    return colour;
}

// A colour as the image file has it, for an image of plain numbers: the GPU
// takes every image for a picture and turns it into light.
fn as_stored(light: vec3f) -> vec3f {
    return select(1.055 * pow(max(light, vec3f(0.0001)), vec3f(1.0 / 2.4)) - 0.055, 12.92 * light, light <= vec3f(0.0031308));
}

// What the surface is made of there: its materials, mixed by their weights.
// An image is as many units wide and high as its material's scale says,
// tiles, and has its top up where v grows. Its offset is the point of it that
// is where u and v are 0. p is where that is in the world.
// Lines marked triplanar are only there for a model with such a material: the
// tracer takes a third longer with them, even where nothing uses them. Those
// marked orm are for a model with an ORM map.
//
// `beside` is how far apart two points are that a pixel can tell apart, for the bumps.
fn material_at(surface: Surface, p: vec3f, normal: vec3f, beside: f32) -> Material {
    tilt = vec3f(0.0); // fields
    let at = vec2f(surface.place.x, -surface.place.y);
    var ids = surface.paint[0];
    var weights = surface.paint[1];
    var sums = Material(vec4f(0.0), vec4f(0.0), vec4f(0.0), vec4f(0.0));
    for (var i = 0u; i < 4u; i++) {
        if weights[i] <= 0.0 { continue; }
        let material = materials[u32(ids[i])];
        if material.map.z < -1.5 { run_fields(&sums, material, weights[i], at, p, normal, beside); continue; } // fields
        lay(&sums, material, weights[i], at, p, normal);
    }
    let all = max(painted_share(surface.paint), 0.000001);
    tilt /= all; // fields
    return Material(sums.colour / all, sums.finish / all, sums.emission / all, sums.map / all);
}

// Which way the bumps of the last material rise and how steeply, for `leaning`.
var<private> tilt: vec3f; // fields

// The normal with the bumps, kept on the side that is seen along the ray.
fn leaning(normal: vec3f, ray: vec3f) -> vec3f { // fields
    if all(tilt == vec3f(0.0)) { return normal; } // fields
    let bent = normalize(normal - tilt * min(1.0, 3.0 / max(length(tilt), 0.001))); // fields
    return normalize(bent - ray * max(dot(bent, ray) + 0.02, 0.0) * 1.02); // fields
} // fields

// Adds so much of a material to the sums.
fn lay(sums: ptr<function, Material>, material: Material, weight: f32, at: vec2f, p: vec3f, normal: vec3f) {
    var own = vec4f(material.colour.rgb, 1.0);
    if material.colour.w >= 0.0 && material.finish.w > 0.5 { // triplanar
        own = triplanar(i32(material.colour.w), p / material.finish.z, material.colour.xy, normal); // triplanar
    } else // triplanar
    if material.colour.w >= 0.0 {
        own = textureSampleLevel(images, tiling, at / material.finish.z + material.colour.xy, i32(material.colour.w), 0.0);
    }
    var made = material.finish;
    var left = 1.0;
    if material.map.z >= 0.0 { // orm
        var map = textureSampleLevel(images, tiling, at / material.finish.z + material.map.xy, i32(material.map.z), 0.0).rgb; // orm
        if material.finish.w > 0.5 { map = triplanar(i32(material.map.z), p / material.finish.z, material.map.xy, normal).rgb; } // orm triplanar
        map = as_stored(map); // orm
        left = map.r; // orm
        made.x *= map.g; // orm
        made.y *= map.b; // orm
    } // orm
    (*sums).colour += weight * own;
    (*sums).finish += weight * made;
    (*sums).emission += weight * material.emission;
    (*sums).map += weight * vec4f(left, material.map.w, 0.0, 0.0);
}

// Four steps of a program are in the place of a material.
fn field_step(i: u32) -> vec4f { // fields
    switch i & 3u { // fields
        case 0u: { return materials[i >> 2u].colour; } // fields
        case 1u: { return materials[i >> 2u].finish; } // fields
        case 2u: { return materials[i >> 2u].emission; } // fields
        default: { return materials[i >> 2u].map; } // fields
    } // fields
} // fields

// How sharply the surface bends away within r: 1 at the edge of a box, 0 on a flat
// place, and in between on a round one. Four points beside p tell, by how far they
// are outside. Two that are opposite count together, so that a normal which is a little
// off, as where two shapes meet, does not look like an edge. For a cavity the four are
// halfway up from there, and it is 0 if they are as far from everything as on a flat
// place, and 1 if all of them touch something.
fn nearby(p: vec3f, normal: vec3f, r: f32, cavity: bool) -> f32 { // fields
    let a = normalize(cross(normal, select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(normal.y) > 0.9))); // fields
    let b = cross(normal, a); // fields
    var far = vec4f(0.0); // fields
    make_roomy(p, normal, 1.0, 0.1 * r); // fields displace
    for (var k = 0; k < 4; k++) { // fields
        var way = select(a, b, k > 1) * select(1.0, -1.0, (k & 1) == 1); // fields
        if cavity { way = 0.70710678 * (way + normal); } // fields
        far[k] = distance_within(p + r * way, 2.0 * r) / r; // fields
    } // fields
    roomy = 0.0; // fields displace
    if cavity { return 1.0 - 0.25 * dot(clamp(far * 1.41421356, vec4f(0.0), vec4f(1.0)), vec4f(1.0)); } // fields
    return min(length(max(far.xz + far.yw, vec2f(0.0))), 1.0); // fields
} // fields

// Works out a material that differs over the surface, and adds so much of it to the
// sums. fields.rs writes the steps, and has their numbers in `Step`. Each has up to two
// numbers to work with, and a place for what it makes.
fn run_fields(sums: ptr<function, Material>, whole: Material, weight: f32, at: vec2f, p: vec3f, normal: vec3f, beside: f32) { // fields
    var kept: array<f32, 64>; // fields
    var leaf = whole; // fields
    let start = u32(-whole.map.z - 2.0); // fields
    let first_leaf = u32(whole.map.y); // fields
    // For a bump the steps between the last two cases run three times: at a point to
    // one side, at one to the other, and then at p, for the steps that follow.
    let a = normalize(cross(normal, select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(normal.y) > 0.9))); // fields
    let b = cross(normal, a); // fields
    var q = p; // fields
    var heights_beside = vec2f(0.0); // fields
    var round = 0; // fields
    for (var i = 0u; i < u32(whole.map.x); i++) { // fields
        let step = field_step(start + i); // fields
        let word = u32(step.x); // fields
        let to = (word >> 5u) & 63u; // fields
        var x = kept[(word >> 11u) & 63u]; // fields
        var y = kept[(word >> 17u) & 63u]; // fields
        let number = word & 31u; // fields
        if number >= 2u && number <= 13u { // fields
            // One of the two can be in the step itself.
            if step.z == 1.0 { y = step.y; } // fields
            if step.z == 2.0 { y = x; x = step.y; } // fields
        } // fields
        var made = 0.0; // fields
        switch number { // fields
            case 0u: { made = step.y; } // fields
            case 1u: { // fields
                var places = array<f32, 9>(q.x, q.y, q.z, normal.x, normal.y, normal.z, at.x, -at.y, 0.0); // fields
                places[8] = deep; // fields volume
                made = places[u32(step.y)]; // fields
            } // fields
            case 2u: { made = x + y; } // fields
            case 3u: { made = x - y; } // fields
            case 4u: { made = x * y; } // fields
            case 5u: { if y != 0.0 { made = x / y; } } // fields
            case 6u: { made = min(x, y); } // fields
            case 7u: { made = max(x, y); } // fields
            case 8u: { if y != 0.0 { made = x - abs(y) * floor(x / abs(y)); } } // fields
            case 9u: { made = abs(x); } // fields
            case 10u: { made = sqrt(max(x, 0.0)); } // fields
            case 11u: { made = floor(x); } // fields
            case 12u: { made = sin(x); } // fields
            case 13u: { made = cos(x); } // fields
            case 14u: { // fields
                made = clamp((x - step.y) * step.z, 0.0, 1.0); // fields
                if step.w > 0.5 { made *= made * (3.0 - 2.0 * made); } // fields
            } // fields
            case 15u, 16u: { // fields
                let shown = materials[first_leaf + u32(step.y)]; // fields
                var picture = Material(vec4f(0.0), vec4f(0.0), vec4f(0.0), vec4f(0.0)); // fields
                lay(&picture, shown, 1.0, select(at, vec2f(x, -y), number == 16u), q, normal); // fields
                kept[to + 1u] = picture.colour.g; // fields
                kept[to + 2u] = picture.colour.b; // fields
                made = picture.colour.r; // fields
            } // fields
            case 17u, 18u: { made = nearby(p, normal, step.y, number == 18u); } // fields probed
            case 19u: { leaf = materials[first_leaf + u32(step.y)]; } // fields
            case 20u: { leaf.colour = vec4f(clamp(vec3f(kept[to], x, y), vec3f(0.0), vec3f(1.0)), -1.0); } // fields
            case 21u: { leaf.finish.x = clamp(x, 0.0, 1.0); } // fields
            case 22u: { leaf.finish.y = clamp(x, 0.0, 1.0); } // fields
            case 23u: { if x > 0.0 { lay(sums, leaf, weight * x, at, p, normal); } } // fields
            case 24u: { q = p + beside * a; } // fields
            case 26u: { made = noise(step.y * vec3f(x, y, kept[u32(step.w)]), i32(step.z)); } // fields
            case 27u: { leaf.finish.x = max(x, 0.0); } // fields
            case 28u: { leaf.emission = vec4f(max(vec3f(kept[to], x, y), vec3f(0.0)), leaf.emission.w); } // fields
            default: { // fields
                if round < 2 { // fields
                    heights_beside[round] = x; // fields
                    q = p + select(vec3f(0.0), beside * b, round == 0); // fields
                    round += 1; // fields
                    i -= u32(step.y) + 1u; // fields
                } else { // fields
                    tilt += weight / beside * ((heights_beside.x - x) * a + (heights_beside.y - x) * b); // fields
                } // fields
            } // fields
        } // fields
        if number < 19u || number == 26u { kept[to] = made; } // fields
    } // fields
} // fields

// How much of the sky's reflection a surface shows: a factor for its colour
// seen from the front, and what the edge adds. Karis's fit of the GGX
// integral.
fn sheen(roughness: f32, facing: f32) -> vec2f {
    let r = roughness * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
    let edge = min(r.x * r.x, exp2(-9.28 * facing)) * r.x + r.y;
    return vec2f(-1.04, 1.04) * edge + r.zw;
}

// The light that reaches a surface from everywhere, as a part of what the sun
// gives one that faces it. Raise it for brighter shadows.
const AMBIENT = 0.065;

fn brightened(lit: f32) -> f32 {
    return AMBIENT + (1.0 - AMBIENT) * lit;
}

// How much of the light falls directly. A picture of one's own gets darker by as
// much, so that the whole stays as bright.
fn direct_share() -> f32 {
    let strength = frame.light.w;
    return select(strength, strength / (1.0 + strength), frame.sun.w < 0.5);
}

// The light on a matte surface: the plain one, or that of the sky picture, by
// which way the surface faces. The picture has the sun in it, so what that adds
// is taken out first, and comes back as directly as the sun falls. Under a
// picture of one's own the light takes over a part of that of the picture.
fn daylight(normal: vec3f, lit: f32) -> vec3f {
    let look = frame.look;
    let own = frame.sun.w < 0.5;
    if !own && look.x + look.y <= 0.0 { return vec3f(brightened(lit * frame.light.w)); }
    let sun = frame.sunshine.rgb;
    let all = textureSampleLevel(sky_soft, sky_evenly, sky_uv(normal), 0.0).rgb;
    let rest = max(all - sun * max(dot(normal, frame.sun.xyz), 0.0), vec3f(0.0));
    let pictured = select(min(look.x, 1.0), 1.0, own);
    let share = direct_share();
    let left = select(1.0, 1.0 - share, own);
    let around = mix(vec3f(AMBIENT), rest * max(look.x, 1.0), pictured) * left;
    // As bright as the picture makes what faces up.
    let beam = select(mix(vec3f(1.0 - AMBIENT), sun, pictured), vec3f(0.8), own);
    let direct = beam * lit * share;
    // Cool from above and warm from the ground, against a warm sun.
    let sky = mix(vec3f(1.18, 0.98, 0.82), vec3f(0.87, 0.98, 1.2), 0.5 + 0.5 * normal.y);
    return around * mix(vec3f(1.0), sky, look.y)
        + direct * mix(vec3f(1.0), vec3f(1.08, 0.99, 0.86), look.y);
}

// How open the surface is, from 0 to 1: less where something near keeps the
// light from all around away. Four distances between the way the surface faces and up tell how much
// room there is, from close by to a unit away, or less in a small model.
fn openness_at(p: vec3f, normal: vec3f) -> f32 {
    if frame.look.z <= 0.0 { return 1.0; }
    let half = frame.half_size.xyz;
    var away = select(1.0, min(1.0, 0.25 * max(half.x, max(half.y, half.z))), frame.centre.w > 0.0);
    let way = normalize(normal + vec3f(0.0, 0.7, 0.0));
    let facing = dot(way, normal);
    make_roomy(p, way, facing, 0.01 * away); // displace
    var open = 1.0;
    for (var i = 0; i < 4; i++) {
        // What the surface alone would leave.
        let room = away * facing;
        let free = distance_within(p + away * way, 1.01 * room);
        let blocked = clamp(1.0 - free / room, 0.0, 1.0);
        open *= 1.0 - 0.5 * blocked * blocked;
        away *= 0.35;
    }
    roomy = 0.0; // displace
    return pow(open, frame.look.z);
}

// The sky in this direction. Its pixels are larger than the screen's, so they
// are blended by a cubic B-spline, in four reads.
fn backdrop(way: vec3f) -> vec3f {
    let size = vec2f(textureDimensions(sky_clear));
    let at = sky_uv(way) * size - 0.5;
    let f = fract(at);
    let g = 1.0 - f;
    let a = g * g * g / 6.0;
    let b = (4.0 - 6.0 * f * f + 3.0 * f * f * f) / 6.0;
    let d = f * f * f / 6.0;
    let low = a + b;
    let high = 1.0 - low;
    let first = (floor(at) - 0.5 + b / low) / size;
    let last = (floor(at) + 1.5 + d / high) / size;
    let top = low.x * textureSampleLevel(sky_clear, sky_evenly, first, 0.0).rgb
        + high.x * textureSampleLevel(sky_clear, sky_evenly, vec2f(last.x, first.y), 0.0).rgb;
    let bottom = low.x * textureSampleLevel(sky_clear, sky_evenly, vec2f(first.x, last.y), 0.0).rgb
        + high.x * textureSampleLevel(sky_clear, sky_evenly, last, 0.0).rgb;
    return on_screen(low.y * top + high.y * bottom);
}

// The colour of a material under the sun. lit is how directly the
// light falls on it, and open is how open the place is. A rough
// surface spreads its highlight wide and faint. A smooth one and a metal
// reflect the sky instead, which has the sun in it, and a metal does so in its
// own colour and shows little else.
fn finished(material: Material, normal: vec3f, light: vec3f, to_eye: vec3f, lit: f32, open: f32) -> vec3f {
    let base = material.colour.rgb;
    let roughness = clamp(material.finish.x, 0.08, 1.0);
    let metal = clamp(material.finish.y, 0.0, 1.0);
    let sharpness = 2.0 / pow(roughness, 4.0) - 2.0 + 0.001;
    let halfway = normalize(light + to_eye);
    let glint = pow(max(dot(normal, halfway), 0.0001), sharpness) * (sharpness + 2.0) / 8.0 * lit * direct_share();
    let matte = base * daylight(normal, lit) * (1.0 - 0.95 * metal);
    let mirror = max(metal, 1.0 - smoothstep(0.3, 0.6, roughness));
    let front = mix(vec3f(0.04), base, metal);
    var shine = (1.0 - mirror) * front * min(glint, 8.0);
    if mirror > 0.0 {
        // A picture of one's own would show through whatever stands in
        // the model. Blurred, that does not show, nor on a metal, which is mostly
        // small or curved.
        let rough = select(roughness, max(roughness, 0.5 * (1.0 - metal)), frame.sun.w < 0.5);
        let part = sheen(rough, clamp(dot(normal, to_eye), 0.0, 1.0));
        let blur = rough * f32(textureNumLevels(sky_blurred) - 1u);
        let sky = textureSampleLevel(sky_blurred, sky_evenly, sky_uv(reflect(-to_eye, normal)), blur).rgb;
        // No sun where it does not shine.
        let around = min(sky, vec3f(select(1.0, 1000.0, lit > 0.0 || frame.sun.w < 0.5)));
        shine += mirror * around * (front * part.x + part.y);
    }
    return (matte + shine) * open * material.map.x + material.emission.rgb;
}

// A checkerboard of eight squares to the unit, tinted red along u and green
// along v so that a unit and its direction show.
fn checker(uv: vec2f) -> vec3f {
    let square = floor(uv * 8.0);
    let odd = abs(square.x + square.y) % 2.0;
    return mix(0.45, 1.0, odd) * mix(vec3f(1.0), vec3f(fract(uv), 0.4), 0.45);
}

// The least distance that means something at p. Positions are coarser the
// farther they are from the origin, so a fixed one would either round off the
// edges of a small model or be lost in the rounding of a large one.
fn grain(p: vec3f) -> f32 {
    let q = abs(p);
    return 1e-6 + 1e-5 * max(q.x, max(q.y, q.z));
}

// e is how far apart the samples are. Far from the eye a pixel is wide and
// positions are coarse, so the samples spread with the distance.
// The distance at p is d, so at the samples it is less than `within`.
fn normal_at(p: vec3f, d: f32, spread: f32) -> vec3f {
    let e = vec2f(spread, 0.0);
    let within = max(d, 0.0) + 2.0 * spread;
    return normalize(vec3f(
        distance_within(p + e.xyy, within) - distance_within(p - e.xyy, within),
        distance_within(p + e.yxy, within) - distance_within(p - e.yxy, within),
        distance_within(p + e.yyx, within) - distance_within(p - e.yyx, within)
    ));
}

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    // Oversized fullscreen triangle. No vertex buffer.
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4f(2.0 * x - 1.0, 2.0 * y - 1.0, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let uv = (pixel.xy * 2.0 - frame.view.xy) / min(frame.view.x, frame.view.y);
    // Untilted and unturned, the camera sits on -z and looks along +z at
    // its target: +x right, +y up.
    let forward = vec3f(0.0, 0.0, 1.0);
    let right = vec3f(1.0, 0.0, 0.0);
    let up = vec3f(0.0, 1.0, 0.0);
    let eye = frame.look_at.xyz + orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let ray = orbit(normalize(2.45 * forward + uv.x * right - uv.y * up));
    records = vec2u(0u, the_volumes().records.x); // volume
    var behind = frame.rays.w; // volume

    // March only the part of the ray inside the model's bounding box.
    // The interpreter never runs for a ray that misses it.
    var t = 0.0;
    // How far a ray goes.
    var end = frame.rays.w;
    if frame.centre.w > 0.0 {
        // Seen from the box, so that its faces are axis planes.
        let origin = unrotate(eye, frame.angles.xyz) - frame.centre.xyz;
        let along = not_zero(unrotate(ray, frame.angles.xyz));
        let hit = through(origin, along, frame.half_size.xyz);
        if hit.y >= max(hit.x, 0.0) {
            t = max(hit.x, 0.0);
            end = min(end, hit.y);
        } else {
            end = -1.0;
        }
    }
    var color = vec3f(0.0);
    if frame.look.w > 0.5 { color = backdrop(ray); }
    // What is behind a card is hidden, so the ray ends there.
    let card = textureLoad(card_layer, vec2i(pixel.xy), 0); // cards
    if card.w > 0.0 { end = min(end, card.w); color = card.rgb; } // cards
    if card.w > 0.0 { behind = card.w; } // cards volume
    // The surface is nearer than this to the next sample. The interpreter
    // passes over every part of the model that is farther away.
    var within = FAR;
    for (var step_idx = 0; step_idx < most_steps() && t <= end; step_idx++) {
        var p = eye + ray * t;
        held_back = 1.0; // displace
        let d = distance_within(p, within);
        // Near enough to count as a hit: a fraction of a pixel. A ray that
        // skims along a floor gets nearer ever more slowly, so on its last
        // step two pixels will do.
        let last = step_idx == most_steps() - 1;
        let enough = max(0.5 * grain(p), select(0.00015, 0.002, last) * t);
        if d < enough { // plain
        if d * held_back < enough { // displace
            behind = t; // volume
            let light = frame.light.xyz;
            let spread = max(grain(p), 0.0003 * t);
            var normal = normal_at(p, d, spread);
            // Onto the surface, for its paint.
            if last { p -= d * normal; }
            let lit = max(dot(normal, light), 0.0);
            let open = openness_at(p, normal);
            let surface = surface_within(p, max(d, 0.0) + spread);
            if frame.view.z > 0.5 {
                color = daylight(normal, lit) * open * checker(surface.place.xy);
            } else {
                let material = material_at(surface, p, normal, 3.0 * spread);
                normal = leaning(normal, ray); // fields
                let shone = max(dot(normal, light), 0.0);
                color = finished(material, normal, light, -ray, shone, open);
            }
            break;
        }
        t += d;
        // A step of d brings a surface that is d away to at most 2 d. The
        // rest is for rounding.
        within = 2.002 * d + 0.00001 * t;
        // This limit must not pass for a hit when d was held back.
        within = max(within, max(grain(p), 0.0003 * t)); // displace
    }
    if frame.view.z < 0.5 { color = seen_through(eye, ray, behind, color, pixel.xy); } // volume
    return vec4f(color, 1.0);
}

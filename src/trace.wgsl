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
    // Toward the sun. w: 1 when there is a shadow map.
    sun: vec4f,
    // The middle of what the shadow map covers. w: half its depth.
    light_centre: vec4f,
    // Half the width and height of the map in the world, and 1 to draw the
    // sky behind the model.
    light_size: vec4f,
}
@group(0) @binding(1) var<uniform> frame: Frame;
// What one material is made of.
struct Material {
    // Red, green and blue, and -1. For a textured material, the point of the
    // image that it starts at, and in w the layer of the image in `images`.
    colour: vec4f,
    // Roughness and metalness, each from 0 to 1, how many units wide and
    // high the image is on the surface, and 1 for a triplanar image.
    finish: vec4f,
    // The red, green and blue light that the surface gives off by itself.
    emission: vec4f,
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
// How far each ray from the sun went: sunlight.wgsl.
@group(0) @binding(9) var shadows: texture_2d<f32>;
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

// What the surface is made of there: its materials, mixed by their weights.
// An image is as many units wide and high as its material's scale says,
// tiles, and has its top up where v grows. Its offset is the point of it that
// is where u and v are 0. p is where that is in the world.
// Lines marked triplanar are only there for a model with such a material: the
// tracer takes a third longer with them, even where nothing uses them.
fn material_at(surface: Surface, p: vec3f, normal: vec3f) -> Material {
    let at = vec2f(surface.place.x, -surface.place.y);
    var ids = surface.paint[0];
    var weights = surface.paint[1];
    var colour = vec4f(0.0);
    var finish = vec4f(0.0);
    var emission = vec4f(0.0);
    for (var i = 0u; i < 4u; i++) {
        if weights[i] <= 0.0 { continue; }
        let material = materials[u32(ids[i])];
        var own = vec4f(material.colour.rgb, 1.0);
        if material.colour.w >= 0.0 && material.finish.w > 0.5 { // triplanar
            own = triplanar(i32(material.colour.w), p / material.finish.z, material.colour.xy, normal); // triplanar
        } else // triplanar
        if material.colour.w >= 0.0 {
            own = textureSampleLevel(images, tiling, at / material.finish.z + material.colour.xy, i32(material.colour.w), 0.0);
        }
        colour += weights[i] * own;
        finish += weights[i] * material.finish;
        emission += weights[i] * material.emission;
    }
    let all = max(painted_share(surface.paint), 0.000001);
    return Material(colour / all, finish / all, emission / all);
}

// How much of the sky's reflection a surface shows: a factor for its colour
// seen from the front, and what the edge adds. Karis's fit of the GGX
// integral.
fn sheen(roughness: f32, facing: f32) -> vec2f {
    let r = roughness * vec4f(-1.0, -0.0275, -0.572, 0.022) + vec4f(1.0, 0.0425, 1.04, -0.04);
    let edge = min(r.x * r.x, exp2(-9.28 * facing)) * r.x + r.y;
    return vec2f(-1.04, 1.04) * edge + r.zw;
}

// Keeps colours as they are up to 0.8 and rolls brighter ones off towards
// white. The Khronos PBR Neutral tone mapper.
fn on_screen(light: vec3f) -> vec3f {
    let least = min(light.r, min(light.g, light.b));
    let lifted = light - select(0.04, least - 6.25 * least * least, least < 0.08);
    let peak = max(lifted.r, max(lifted.g, lifted.b));
    let start = 0.76;
    if peak < start { return lifted; }
    let room = 1.0 - start;
    let lowered = 1.0 - room * room / (peak + room - start);
    let faded = 1.0 - 1.0 / (0.15 * (peak - lowered) + 1.0);
    return mix(lifted * lowered / peak, vec3f(lowered), faded);
}

// The light that reaches a surface from everywhere, as a part of what the sun
// gives one that faces it. Raise it for brighter shadows.
const AMBIENT = 0.065;

fn brightened(lit: f32) -> f32 {
    return AMBIENT + (1.0 - AMBIENT) * lit;
}

// To the right for someone who looks from the sun, level with the ground.
fn sun_right() -> vec3f {
    return normalize(vec3f(frame.sun.z, 0.0, -frame.sun.x));
}

// How much of the sun reaches a place on the surface, from 0 to 1.
fn sunlit(p: vec3f, normal: vec3f) -> f32 {
    if frame.sun.w < 0.5 { return 1.0; }
    let size = vec2f(textureDimensions(shadows));
    let half = frame.light_size.xy;
    let texel = 2.0 * half.x / size.x;
    let sun = frame.sun.xyz;
    let right = sun_right();
    // Off the surface by more than a texel, so that it does not shade itself.
    let q = p + 1.5 * texel * normal - frame.light_centre.xyz;
    let depth = frame.light_centre.w - dot(q, sun) - 0.5 * texel;
    let at = (vec2f(dot(q, right), -dot(q, cross(sun, right))) / half * 0.5 + 0.5) * size - 0.5;
    // The average over three texels each way, moving smoothly between them.
    let corner = floor(at);
    let part = at - corner;
    let x = vec4f(1.0 - part.x, 1.0, 1.0, part.x) / 3.0;
    let y = vec4f(1.0 - part.y, 1.0, 1.0, part.y) / 3.0;
    var sum = 0.0;
    for (var j = 0; j < 4; j++) {
        for (var i = 0; i < 4; i++) {
            let texel_at = clamp(vec2i(corner) + vec2i(i, j) - 1, vec2i(0), vec2i(size) - 1);
            sum += x[i] * y[j] * step(depth, textureLoad(shadows, texel_at, 0).x);
        }
    }
    return sum;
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
// light falls on it, 0 in a shadow. A rough surface spreads its highlight wide
// and faint. A smooth one and a metal reflect the sky instead, which has the
// sun in it, and a metal does so in its own colour and shows little else.
fn finished(material: Material, normal: vec3f, light: vec3f, to_eye: vec3f, lit: f32) -> vec3f {
    let base = material.colour.rgb;
    let roughness = clamp(material.finish.x, 0.08, 1.0);
    let metal = clamp(material.finish.y, 0.0, 1.0);
    let sharpness = 2.0 / pow(roughness, 4.0) - 2.0 + 0.001;
    let halfway = normalize(light + to_eye);
    let glint = pow(max(dot(normal, halfway), 0.0001), sharpness) * (sharpness + 2.0) / 8.0 * lit;
    let matte = base * brightened(lit) * (1.0 - 0.95 * metal) + material.emission.rgb;
    let mirror = max(metal, 1.0 - smoothstep(0.3, 0.6, roughness));
    let front = mix(vec3f(0.04), base, metal);
    var shine = (1.0 - mirror) * front * min(glint, 8.0);
    if mirror > 0.0 {
        let part = sheen(roughness, clamp(dot(normal, to_eye), 0.0, 1.0));
        let blur = roughness * f32(textureNumLevels(sky_blurred) - 1u);
        let sky = textureSampleLevel(sky_blurred, sky_evenly, sky_uv(reflect(-to_eye, normal)), blur).rgb;
        // No sun in a shadow.
        shine += mirror * min(sky, vec3f(select(1.0, 1000.0, lit > 0.0))) * (front * part.x + part.y);
    }
    return matte + shine;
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

    // March only the part of the ray inside the model's bounding box.
    // The interpreter never runs for a ray that misses it.
    var t = 0.0;
    // How far a ray goes.
    var end = 4000.0;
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
    if frame.light_size.z > 0.5 { color = backdrop(ray); }
    // What is behind a card is hidden, so the ray ends there.
    let card = textureLoad(card_layer, vec2i(pixel.xy), 0); // cards
    if card.w > 0.0 { end = min(end, card.w); color = card.rgb; } // cards
    // The surface is nearer than this to the next sample. The interpreter
    // passes over every part of the model that is farther away.
    var within = FAR;
    for (var step_idx = 0; step_idx < MOST_STEPS && t <= end; step_idx++) {
        let p = eye + ray * t;
        held_back = 1.0; // displace
        let d = distance_within(p, within);
        // Near enough to count as a hit: a fraction of a pixel.
        if d < max(0.5 * grain(p), 0.00015 * t) { // plain
        if d * held_back < max(0.5 * grain(p), 0.00015 * t) { // displace
            let light = frame.sun.xyz;
            let spread = max(grain(p), 0.0003 * t);
            let normal = normal_at(p, d, spread);
            var lit = max(dot(normal, light), 0.0);
            if lit > 0.0 { lit *= sunlit(p, normal); }
            let surface = surface_within(p, max(d, 0.0) + spread);
            if frame.view.z > 0.5 {
                color = brightened(lit) * checker(surface.place.xy);
            } else {
                color = finished(material_at(surface, p, normal), normal, light, -ray, lit);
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
    return vec4f(color, 1.0);
}
// One instruction = four words: an opcode and three operands.
@group(0) @binding(0) var<storage, read> code: array<vec4<u32>>;
struct Frame {
    // Width, height, 1 to draw a checkerboard of the texture coordinates or
    // 2 to colour the material slots, number of outlines to draw.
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
}
@group(0) @binding(1) var<uniform> frame: Frame;
// A box to draw: its centre and its three half axes, in world space.
struct Outline {
    centre: vec4f,
    x: vec4f,
    y: vec4f,
    z: vec4f,
}
@group(0) @binding(2) var<storage, read> outlines: array<Outline>;
const STACK_SIZE = 16;

fn operands(op: vec4u) -> vec3f {
    return bitcast<vec3f>(op.yzw);
}

fn corner(q: vec2f) -> f32 {
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0);
}

// Nearest point on any edge, signed by the even-odd crossing rule.
fn polygon(p: vec2f, start: u32, count: u32) -> f32 {
    var a = operands(code[start + count - 1u]).xy;
    var closest = dot(p - a, p - a);
    var inside = false;
    for (var i = 0u; i < count; i++) {
        let b = operands(code[start + i]).xy;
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

// Undoes an object rotation, in reverse order.
fn unrotate(p: vec3f, angles: vec3f) -> vec3f {
    let xy = turn(p.xy, -angles.z);
    let zx = turn(vec2f(p.z, xy.x), -angles.y);
    let yz = turn(vec2f(xy.y, zx.x), -angles.x);
    return vec3f(zx.y, yz);
}

// Signed distance to a box. q is the offset from its centre, less its half size.
fn box(q: vec3f) -> f32 {
    return length(max(q, vec3f(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
}

// 1 where a point on the box's surface is near one of its twelve edges.
fn on_edge(q: vec3f, width: f32) -> f32 {
    let near = step(vec3f(-width), q);
    return step(1.5, near.x + near.y + near.z);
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

// The edges of the listed boxes along a ray: their colour, and in w how
// strongly they show.
fn outline_at(eye: vec3f, ray: vec3f) -> vec4f {
    var strength = 0.0;
    var colour = vec3f(0.0);
    let count = min(u32(frame.view.w), arrayLength(&outlines));
    for (var i = 0u; i < count; i++) {
        let b = outlines[i];
        let half_size = max(vec3f(length(b.x.xyz), length(b.y.xyz), length(b.z.xyz)), vec3f(1e-9));
        let axes = mat3x3f(b.x.xyz / half_size.x, b.y.xyz / half_size.y, b.z.xyz / half_size.z);
        // Seen from the box, so that its faces are axis planes.
        let origin = (eye - b.centre.xyz) * axes;
        let along = not_zero(ray * axes);
        let hit = through(origin, along, half_size);
        if hit.y < max(hit.x, 0.0) { continue; }
        // Where the ray enters and leaves, it is on a face.
        let front = abs(origin + along * hit.x) - half_size;
        let back = abs(origin + along * hit.y) - half_size;
        let width = 0.003;
        let here = 0.8 * max(
            on_edge(front, width * hit.x) * step(0.0, hit.x),
            0.5 * on_edge(back, width * hit.y)
        );
        // Where edges cross, the outer box wins: it comes first in the list.
        if here > strength {
            strength = here;
            colour = level_colour(b.centre.w);
        }
    }
    return vec4f(colour, strength);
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
    var a = operands(code[start + count - 1u]).xy;
    var closest = 1e30;
    var walked = 0.0;
    var at = 0.0;
    for (var i = 0u; i < count; i++) {
        let b = operands(code[start + i]).xy;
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

// The weights under a smooth union, blended as the places are.
fn blend_paint(a: vec4f, b: vec4f, a_nearer: bool, h: f32) -> vec4f {
    let other = 0.5 * h * h;
    if a_nearer { return mix(a, b, other); }
    return mix(b, a, other);
}

// Gives the slot the weight that no paint has claimed yet.
fn painted(weights: vec4f, slot: f32) -> vec4f {
    let missing = max(1.0 - dot(weights, vec4f(1.0)), 0.0);
    var out = weights;
    out[u32(slot)] += missing;
    return out;
}

// What surface_at finds: the texture coordinates in place.xy, the distance,
// and the weight of each material slot. The weights add up to 1.
struct Surface {
    place: vec3f,
    distance: f32,
    paint: vec4f,
}

// A colour for each material slot, mixed by the weights: pale grey, orange,
// blue and green.
fn palette(weights: vec4f) -> vec3f {
    return weights.x * vec3f(0.82, 0.82, 0.8) + weights.y * vec3f(0.95, 0.45, 0.15)
        + weights.z * vec3f(0.2, 0.5, 0.95) + weights.w * vec3f(0.3, 0.8, 0.35);
}

// A checkerboard of eight squares to the unit, tinted red along u and green
// along v so that a unit and its direction show.
fn checker(uv: vec2f) -> vec3f {
    let square = floor(uv * 8.0);
    let odd = abs(square.x + square.y) % 2.0;
    return mix(0.45, 1.0, odd) * mix(vec3f(1.0), vec3f(fract(uv), 0.4), 0.45);
}

fn normal_at(p: vec3f) -> vec3f {
    let e = vec2f(0.0007, 0.0);
    return normalize(vec3f(
        distance_at(p + e.xyy) - distance_at(p - e.xyy),
        distance_at(p + e.yxy) - distance_at(p - e.yxy),
        distance_at(p + e.yyx) - distance_at(p - e.yyx)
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
    var end = 100.0;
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
    let outline = outline_at(eye, ray);

    var color = vec3f(0.0);
    for (var step_idx = 0; step_idx < 96 && t <= end; step_idx++) {
        let p = eye + ray * t;
        let d = distance_at(p);
        if d < 0.00035 {
            let light = orbit(normalize(vec3f(-0.45, 1.0, -0.62)));
            color = vec3f(0.065 + 0.935 * max(dot(normal_at(p), light), 0.0));
            if frame.view.z > 1.5 {
                color *= palette(surface_at(p).paint);
            } else if frame.view.z > 0.5 {
                color *= checker(surface_at(p).place.xy);
            }
            break;
        }
        t += d;
    }
    return vec4f(mix(color, outline.rgb, outline.a), 1.0);
}

// One instruction = four words: an opcode and three operands.
@group(0) @binding(0) var<storage, read> code: array<vec4<u32>>;
struct Frame {
    // Width, height, 1 to draw a checkerboard of the texture coordinates
    // instead of the materials, number of outlines to draw.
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
// What one material is made of.
struct Material {
    // Red, green and blue. A textured material is white here. w: the layer
    // of its image in `images`, or -1 without one.
    colour: vec4f,
    // Roughness and metalness, each from 0 to 1, and how many units wide
    // and high the image is on the surface.
    finish: vec4f,
}
// Every material of the model. PAINT names one by its place in this list.
@group(0) @binding(4) var<storage, read> materials: array<Material>;
// The images of the textured materials, all of one size, a layer each.
@group(0) @binding(5) var images: texture_2d_array<f32>;
@group(0) @binding(6) var tiling: sampler;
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
    var a = operands(code[start]).xy;
    var closest = 1e30;
    var walked = 0.0;
    var at = 0.0;
    for (var i = 1u; i < count; i++) {
        let b = operands(code[start + i]).xy;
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
    var a = operands(code[start]);
    var closest = 1e30;
    var past = 1e30;
    var walked = 0.0;
    var out = vec4f(0.0);
    for (var i = 1u; i < count; i += 2u) {
        let side = operands(code[start + i]);
        let b = operands(code[start + i + 1u]);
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

// The round ends of a capsule go on where its wall stops.
fn capsule_uv(p: vec3f, radius: f32, half: f32) -> vec3f {
    let end = clamp(p.y, -half, half);
    let q = vec3f(p.x, p.y - end, p.z);
    return sphere_uv(q, radius) + vec3f(0.0, end, 0.0);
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

// What surface_at finds: the texture coordinates in place.xy, the distance,
// and up to four materials with their weights. The weights add up to 1.
struct Surface {
    place: vec3f,
    distance: f32,
    paint: mat2x4f,
}

// What the surface is made of there: its materials, mixed by their weights.
// An image is as many units wide and high as its material's scale says,
// tiles, and has its top up where v grows.
fn material_at(surface: Surface) -> Material {
    let at = vec2f(surface.place.x, -surface.place.y);
    var ids = surface.paint[0];
    var weights = surface.paint[1];
    var colour = vec4f(0.0);
    var finish = vec4f(0.0);
    for (var i = 0u; i < 4u; i++) {
        if weights[i] <= 0.0 { continue; }
        let material = materials[u32(ids[i])];
        var own = vec4f(material.colour.rgb, 1.0);
        if material.colour.w >= 0.0 {
            own *= textureSampleLevel(images, tiling, at / material.finish.z, i32(material.colour.w), 0.0);
        }
        colour += weights[i] * own;
        finish += weights[i] * material.finish;
    }
    let all = max(painted_share(surface.paint), 0.000001);
    return Material(colour / all, finish / all);
}

// The colour of a material under the one light. lit is how directly the
// light falls on it. A rough surface spreads its highlight wide and faint,
// and a metal gives the highlight its own colour and little else.
fn finished(material: Material, normal: vec3f, light: vec3f, to_eye: vec3f, lit: f32) -> vec3f {
    let base = material.colour.rgb;
    let roughness = clamp(material.finish.x, 0.08, 1.0);
    let metal = clamp(material.finish.y, 0.0, 1.0);
    let sharpness = 2.0 / pow(roughness, 4.0) - 2.0 + 0.001;
    let halfway = normalize(light + to_eye);
    let glint = pow(max(dot(normal, halfway), 0.0001), sharpness) * (sharpness + 2.0) / 8.0 * lit;
    let matte = base * (0.065 + 0.935 * lit) * (1.0 - 0.6 * metal);
    return matte + mix(vec3f(0.04), base, metal) * min(glint, 8.0);
}

// A checkerboard of eight squares to the unit, tinted red along u and green
// along v so that a unit and its direction show.
fn checker(uv: vec2f) -> vec3f {
    let square = floor(uv * 8.0);
    let odd = abs(square.x + square.y) % 2.0;
    return mix(0.45, 1.0, odd) * mix(vec3f(1.0), vec3f(fract(uv), 0.4), 0.45);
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
    let outline = outline_at(eye, ray);
    // The boxes are drawn by themselves, without the surface.
    if frame.view.w > 0.5 { end = -1.0; }

    var color = vec3f(0.0);
    // The surface is nearer than this to the next sample. The interpreter
    // passes over every part of the model that is farther away.
    var within = FAR;
    for (var step_idx = 0; step_idx < 256 && t <= end; step_idx++) {
        let p = eye + ray * t;
        let d = distance_within(p, within);
        // Near enough to count as a hit: a fraction of a pixel.
        if d < max(0.00035, 0.00015 * t) {
            let light = orbit(normalize(vec3f(-0.45, 1.0, -0.62)));
            let spread = max(0.0007, 0.0003 * t);
            let normal = normal_at(p, d, spread);
            let lit = max(dot(normal, light), 0.0);
            let surface = surface_within(p, max(d, 0.0) + spread);
            if frame.view.z > 0.5 {
                color = (0.065 + 0.935 * lit) * checker(surface.place.xy);
            } else {
                color = finished(material_at(surface), normal, light, -ray, lit);
            }
            break;
        }
        t += d;
        // A step of d brings a surface that is d away to at most 2 d. The
        // rest is for rounding.
        within = 2.002 * d + 0.00001 * t;
    }
    return vec4f(mix(color, outline.rgb, outline.a), 1.0);
}

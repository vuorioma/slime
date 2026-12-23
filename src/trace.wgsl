// One instruction = four words. Bits 8..10 mark uniform slot indices.
@group(0) @binding(0) var<storage, read> code: array<vec4<u32>>;
struct Frame {
    view: vec4f,
    values: array<vec4f, 64>,
}
@group(0) @binding(1) var<uniform> frame: Frame;
const STACK_SIZE = 16;

fn param(i: u32) -> f32 {
    return frame.values[i >> 2u][i & 3u];
}

fn operands(op: vec4u) -> vec3f {
    var args = bitcast<vec3f>(op.yzw);
    if (op.x & 256u) != 0u { args.x = param(op.y); }
    if (op.x & 512u) != 0u { args.y = param(op.z); }
    if (op.x & 1024u) != 0u { args.z = param(op.w); }
    return args;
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

fn distance_at(world: vec3f) -> f32 {
    var p = world;
    // Rust checks both high-water marks and stack balance before upload.
    var positions: array<vec3f, STACK_SIZE>;
    var distances: array<f32, STACK_SIZE>;
    var sp = 0u;
    var sd = 0u;
    for (var pc = 0u; pc < arrayLength(&code); pc++) {
        let inst = code[pc];
        let args = operands(inst);
        switch (inst.x & 255u) {
            case 1u: { // ROTATE: undo object rotation in reverse order.
                let xy = turn(p.xy, -args.z);
                let zx = turn(vec2f(p.z, xy.x), -args.y);
                let yz = turn(vec2f(xy.y, zx.x), -args.x);
                p = vec3f(zx.y, yz);
            }
            case 2u: { // BOX: half extents
                let q = abs(p) - args;
                distances[sd] = length(max(q, vec3f(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
                sd++;
            }
            case 3u: { // SPHERE: radius
                distances[sd] = length(p) - args.x;
                sd++;
            }
            case 4u: { // TRANSLATE
                p -= args;
            }
            case 5u: { // PUSH_POSITION
                positions[sp] = p;
                sp++;
            }
            case 6u: { // POP_POSITION
                sp--;
                p = positions[sp];
            }
            case 7u: { // UNION
                sd--;
                distances[sd - 1u] = min(distances[sd - 1u], distances[sd]);
            }
            case 8u: { // INTERSECTION
                sd--;
                distances[sd - 1u] = max(distances[sd - 1u], distances[sd]);
            }
            case 9u: { // DIFFERENCE
                sd--;
                distances[sd - 1u] = max(distances[sd - 1u], -distances[sd]);
            }
            case 10u: { // SMOOTH UNION
                sd--;
                let a = distances[sd - 1u];
                let b = distances[sd];
                let h = max(args.x - abs(a - b), 0.0);
                distances[sd - 1u] = min(a,b) - 0.25 * h * (h / args.x);
            }
            case 11u: { distances[sd - 1u] -= args.x; } // OFFSET
            case 12u: { distances[sd - 1u] = abs(distances[sd - 1u]) - 0.5 * args.x; } // SHELL
            case 13u: { p /= args.x; } // SCALE
            case 14u: { distances[sd - 1u] *= args.x; } // SCALE_DISTANCE
            case 15u: { // CIRCLE
                distances[sd] = length(p.xy) - args.x;
                sd++;
            }
            case 16u: { // RECTANGLE
                distances[sd] = corner(abs(p.xy) - args.xy);
                sd++;
            }
            case 17u: { // POLYGON followed by vertex records (18)
                distances[sd] = polygon(p.xy, pc + 1u, inst.y);
                sd++;
                pc += inst.y;
            }
            case 19u: { // SLAB
                distances[sd] = abs(p.z) - 0.5 * args.x;
                sd++;
            }
            case 20u: { // EXTRUDE
                sd--;
                distances[sd - 1u] = corner(vec2f(distances[sd - 1u], distances[sd]));
            }
            case 21u: { // REVOLVE around Y
                p = vec3f(length(p.xz), p.y, 0.0);
            }
            default: { return 100.0; }
        }
    }
    return distances[0];
}

fn normal_at(p: vec3f) -> vec3f {
    let e = vec2f(0.0007 * frame.view.w, 0.0);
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
    let eye = vec3f(0.0, 1.5, 3.8) * frame.view.w;
    let forward = normalize(-eye);
    let right = vec3f(1.0, 0.0, 0.0);
    let up = cross(right, forward);
    let ray = normalize(2.45 * forward + uv.x * right - uv.y * up);

    var t = 0.0;
    for (var step_idx = 0; step_idx < 96; step_idx++) {
        let p = eye + ray * t;
        let d = distance_at(p);
        if d < 0.00035 * frame.view.w {
            let light = normalize(vec3f(-0.45, 1.0, 0.62));
            let shade = 0.065 + 0.935 * max(dot(normal_at(p), light), 0.0);
            return vec4f(vec3f(shade), 1.0);
        }
        t += d;
        if t > 8.0 * frame.view.w { break; }
    }
    return vec4f(0.0, 0.0, 0.0, 1.0);
}

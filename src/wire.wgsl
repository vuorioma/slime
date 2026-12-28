// What a WIRE needs. Only a model with one gets this. src/slime/wire.rs is the
// same in Rust, and says how it works: change both together.

struct Wire {
    away: f32,
    // Where on the piece the sample is, and which record that starts at.
    along: f32,
    piece: u32,
}

// The GPU's own sine and arctangent lose all precision at small angles, and a
// nearly straight arc has no others.
fn wire_sin(x: f32) -> f32 {
    let q = x * x;
    return select(sin(x), x * (1.0 - q / 6.0 * (1.0 - q / 20.0 * (1.0 - q / 42.0))), q < 0.1);
}
fn wire_angle(y: f32, x: f32) -> f32 {
    let t = y / x;
    let q = t * t;
    let small = t * (1.0 - q * (1.0 / 3.0 - q * (0.2 - q / 7.0)));
    return select(atan2(y, x), small, x > 0.0 && q < 0.01);
}

// How far a point of an arc is, how fast that grows on the way, and how fast
// this grows. `seen` is where the nearest point of the circle is, how far the
// sample is from its centre, where 1 is on the circle, and the square of how
// far from the circle.
fn wire_away(seen: vec3f, turning: f32, s: f32) -> vec3f {
    let half = 0.5 * turning * (s - seen.x);
    let chord = 2.0 * wire_sin(half) / turning;
    let away = max(sqrt(seen.z + seen.y * chord * chord), 1e-12);
    let grows = seen.y * chord * cos(half) / away;
    return vec3f(away, grows, (seen.y * cos(2.0 * half) - grows * grows) / away);
}

fn wire(p: vec3f, start: u32, count: u32) -> Wire {
    var out = Wire(1e30, 0.0, start);
    var a = bitcast<vec4f>(code[start]);
    for (var i = 1u; i < count; i += 2u) {
        let onward = bitcast<vec4f>(code[start + i]);
        let b = bitcast<vec4f>(code[start + i + 1u]);
        let size = length(onward.xyz);
        let first = a;
        a = b;
        let bend = ((b.w - first.w) / size - onward.w) / size;
        // A ball around the middle of the chord holds the whole piece.
        let around = p - 0.5 * (first.xyz + b.xyz);
        let holds = 0.5 * size + max(first.w, b.w) + 0.25 * abs(bend) * size * size;
        let nearest = max(out.away, 0.0) + holds;
        if dot(around, around) > nearest * nearest { continue; }
        let way = onward.xyz / size;
        let chord = b.xyz - first.xyz;
        let across = 2.0 * (chord - way * dot(chord, way)) / dot(chord, chord);
        var turning = length(across);
        var inward = across / max(turning, 1e-30);
        if turning * size <= 1e-5 {
            turning = 1e-6 / size;
            inward = vec3f(0.0);
        }
        let v = p - first.xyz;
        let x = dot(v, way);
        let rest = v - way * x;
        let y = dot(rest, inward);
        let side = rest - inward * y;
        let near = length(vec2f(turning * x, 1.0 - turning * y));
        let off = (2.0 * y - turning * (x * x + y * y)) / (1.0 + near);
        var angle = wire_angle(turning * x, 1.0 - turning * y + 1e-30);
        if angle < 0.5 * turning * size - 3.14159265 { angle += 6.2831853; }
        let seen = vec3f(angle / turning, near, off * off + dot(side, side));
        var s = clamp(seen.x, 0.0, size);
        var away: f32;
        if onward.w == 0.0 && bend * size == 0.0 {
            away = wire_away(seen, turning, s).x - first.w;
        } else {
            let m = onward.w + 2.0 * bend * s;
            let lean = sqrt(max(near * (near - m * m), 1e-3));
            s = clamp(seen.x + m * sqrt(seen.z) / lean, 0.0, size);
            var found: vec3f;
            for (var round = 0; round < 3; round++) {
                found = wire_away(seen, turning, s);
                found -= vec3f(first.w + s * (onward.w + s * bend), onward.w + 2.0 * bend * s, 2.0 * bend);
                if round == 2 { break; }
                if found.z > 0.0 {
                    s = clamp(s - found.y / found.z, 0.0, size);
                } else {
                    s = select(size, 0.0, found.y > 0.0);
                }
            }
            var less = abs(found.y) * select(size - s, s, found.y > 0.0);
            if found.z > 0.0 { less = min(less, found.y * found.y / found.z); }
            away = found.x - less;
            let low = wire_away(seen, turning, 0.0).x - first.w;
            let high = wire_away(seen, turning, size).x - b.w;
            if low < away { away = low; s = 0.0; }
            if high < away { away = high; s = size; }
        }
        if away < out.away { out = Wire(away, s, start + i - 1u); }
    }
    return out;
}

// Turns a direction across one way to be across the next, and no more than that.
fn wire_carry(side: vec3f, before: vec3f, after: vec3f) -> vec3f {
    let both = before + after;
    return side - both * (dot(side, after) / max(1.0 + dot(before, after), 1e-4));
}

// Texture coordinates on a wire: along it and around it.
fn wire_uv(p: vec3f, start: u32, found: Wire) -> vec3f {
    var way = normalize(data(code[start + 1u]));
    // A side that is level at the start, as that of a sweep.
    var side = vec3f(way.z, 0.0, -way.x);
    if length(side) < 1e-6 { side = vec3f(1.0, 0.0, 0.0); }
    side = normalize(side);
    var walked = 0.0;
    for (var i = start; i <= found.piece; i += 2u) {
        let a = bitcast<vec4f>(code[i]);
        let onward = bitcast<vec4f>(code[i + 1u]);
        let b = bitcast<vec4f>(code[i + 2u]);
        let size = length(onward.xyz);
        let next = onward.xyz / size;
        side = wire_carry(side, way, next);
        way = next;
        let chord = normalize(b.xyz - a.xyz);
        if i < found.piece {
            let end = 2.0 * dot(way, chord) * chord - way;
            side = wire_carry(side, way, end);
            way = end;
            walked += size;
            continue;
        }
        let across = 2.0 * (chord - way * dot(chord, way)) / length(b.xyz - a.xyz);
        let turning = length(across);
        let s = found.along;
        var at = a.xyz + way * s;
        var here = way;
        if turning * size > 1e-5 {
            let half = 0.5 * turning * s;
            let on = 2.0 * wire_sin(half) / turning;
            at = a.xyz + on * (way * cos(half) + across / turning * sin(half));
            here = way * cos(2.0 * half) + across / turning * sin(2.0 * half);
        }
        side = wire_carry(side, way, here);
        let bend = ((b.w - a.w) / size - onward.w) / size;
        let radius = a.w + s * (onward.w + s * bend);
        let v = p - at;
        let round = vec2f(dot(v, side), dot(v, cross(here, side)));
        // It goes on over the round ends.
        let over = atan2(dot(v, here), length(round)) * radius;
        return vec3f(walked + s + over, atan2(round.y, round.x) * radius, 0.0);
    }
    return vec3f(0.0);
}

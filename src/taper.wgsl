// What a TAPERED needs. Only a model with one gets this.

struct Tapered {
    across: vec2f,
    walked: f32,
    beyond: f32,
    wide: f32,
}

// As swept in trace.wgsl, for a path along which the profile changes its width. Each piece
// is a solid of its own between the mitres at its ends. The nearest one counts,
// taking the profile for a disc of this extent. The nearest line would not do:
// where a path curls up, a thick part would be cut off halfway to a thin one.
// The width goes from mitre to mitre, so two pieces agree on it all over the
// one they share.
fn swept_taper(p: vec3f, start: u32, count: u32, gained: f32, extent: f32) -> Tapered {
    var a = operands(code[start]);
    var b = operands(code[start + 2u]);
    var size = length(b - a);
    var way = (b - a) / size;
    var before = way;
    var closest = 1e30;
    var walked = 0.0;
    // The walls slant, so they are nearer than they are straight across.
    let slant = 1.0 / length(vec2f(1.0, gained * extent));
    var out = Tapered(vec2f(0.0), 0.0, 0.0, 1.0);
    for (var i = 1u; i < count; i += 2u) {
        let last = i + 2u >= count;
        var c = b;
        var next_size = 1.0;
        var next = way;
        if !last {
            c = operands(code[start + i + 3u]);
            next_size = length(c - b);
            next = (c - b) / next_size;
        }
        let offset = p - a;
        let along = dot(offset, way);
        // How far inside the two mitres the sample is, along the piece.
        let low = before + way;
        let high = way + next;
        let lean = vec2f(dot(way, low), dot(way, high));
        let within = vec2f(dot(offset, low), dot(b - p, high)) / lean;
        let part = max(within, vec2f(0.0));
        let wide = 1.0 + gained * (walked + size * part.x / max(part.x + part.y, 1e-3 * size));
        // Straight out from the mitres.
        let out_of = -within * sqrt(0.5 * lean);
        let beyond = max(out_of.x, out_of.y);
        let away = corner(vec2f(beyond, (length(offset - way * along) - extent * wide) * slant));
        if away < closest {
            closest = away;
            // Between its mitres a piece ends only where the path does.
            var end = -1e10;
            if i == 1u { end = out_of.x; }
            if last { end = max(end, out_of.y); }
            if beyond > 0.0 { end = beyond; }
            let side = operands(code[start + i]);
            let across = vec2f(dot(offset, side), dot(offset, cross(way, side)));
            out = Tapered(across, walked + along, end, wide);
        }
        walked += size;
        before = way;
        a = b;
        b = c;
        size = next_size;
        way = next;
    }
    return out;
}

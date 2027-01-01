// What a TAPERED needs. Only a model with one gets this.

struct Tapered {
    across: vec2f,
    walked: f32,
    beyond: f32,
    wide: f32,
    // How much nearer the wall is than it is straight across, for a circle.
    slope: f32,
    // Nearest is where two pieces meet, and not an end of the path.
    joint: bool,
}

// As swept in trace.wgsl, for a path along which the profile changes its width. Each piece
// is a solid of its own between the mitres at its ends. The nearest one counts,
// taking the profile for a disc of this extent. The nearest line would not do:
// where a path curls up, a thick part would be cut off halfway to a thin one.
// The width goes from mitre to mitre, so two pieces agree on it all over the
// one they share. The width where a piece starts is the length of its side, and
// `end_wide` is the one at the end of the path.
fn swept_taper(p: vec3f, start: u32, count: u32, end_wide: f32, extent: f32) -> Tapered {
    var a = data(code[start]);
    var b = data(code[start + 2u]);
    var size = length(b - a);
    var way = (b - a) / size;
    var before = way;
    var closest = 1e30;
    // From inside one piece, how near the walls of the others are, and its own
    // straight across.
    var others = 1e30;
    var depth = 0.0;
    var walked = 0.0;
    var side = data(code[start + 1u]);
    var here = length(side);
    var out = Tapered(vec2f(0.0), 0.0, 0.0, 1.0, 1.0, false);
    for (var i = 1u; i < count; i += 2u) {
        let last = i + 2u >= count;
        var c = b;
        var next_size = 1.0;
        var next = way;
        var next_side = side;
        var there = end_wide;
        if !last {
            c = data(code[start + i + 3u]);
            next_size = length(c - b);
            next = (c - b) / next_size;
            next_side = data(code[start + i + 2u]);
            there = length(next_side);
        }
        let offset = p - a;
        let along = dot(offset, way);
        // How far inside the two mitres the sample is, along the piece.
        let low = before + way;
        let high = way + next;
        let lean = vec2f(dot(way, low), dot(way, high));
        let within = vec2f(dot(offset, low), dot(b - p, high)) / lean;
        let part = max(within, vec2f(0.0));
        var wide = mix(here, there, part.x / max(part.x + part.y, 1e-3 * size));
        // Straight out from the mitres.
        let out_of = -within * sqrt(0.5 * lean);
        var end = max(out_of.x, out_of.y);
        // The wall if it went on past the mitres, and how far the sample is from it.
        let rise = (there - here) / size * extent;
        let on = wide + rise / extent * (min(within.x, 0.0) - min(within.y, 0.0));
        let line = length(offset - way * along);
        let outside = line - extent * on;
        var slope = 1.0 / length(vec2f(1.0, rise));
        var away = outside * slope;
        // The nearest point of the wall is this much farther along.
        let farther = away * slope * rise;
        let left = within + vec2f(farther, -farther);
        let on_wall = min(left.x, left.y) >= 0.0;
        let inside = end <= 0.0 && outside <= 0.0;
        var tip = false;
        var joint = false;
        if inside {
            // Between its mitres a piece ends only where the path does.
            end = -1e10;
            if i == 1u { end = out_of.x; }
            if last { end = max(end, out_of.y); }
        } else {
            if on_wall { others = min(others, abs(away)); }
            if outside > 0.0 && on_wall {
                wide = on;
                end = -1e10;
                // Beyond a tip there is no profile to measure.
                tip = on < 1e-3;
                if tip {
                    wide = 1e-3;
                    end = away;
                }
            } else {
                // It is past a mitre, so the edge there is the nearest.
                let first = select(within.x < within.y, left.x < left.y, outside > 0.0);
                wide = select(there, here, first);
                end = abs(select(out_of.y, out_of.x, first));
                slope = 1.0;
                joint = select(!last, i != 1u, first);
                let edge = vec2f(end, line - extent * wide);
                away = corner(edge);
                others = min(others, length(edge));
            }
        }
        if away < closest {
            closest = away;
            depth = select(0.0, -outside, inside);
            var across = vec2f(dot(offset, side), dot(offset, cross(way, side))) / length(side);
            if tip { across = vec2f(0.0); }
            out = Tapered(across, walked + along, end, wide, slope, joint);
        }
        walked += size;
        before = way;
        a = b;
        b = c;
        size = next_size;
        way = next;
        side = next_side;
        here = there;
    }
    if depth > 0.0 { out.slope = min(out.slope, others / depth); }
    return out;
}

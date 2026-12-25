// Appended to the interpreter instead of the tracer's own fs: the model as the
// sun sees it, along parallel rays. Each texel is how far its ray went from the
// plane where all of them start.

@fragment
fn fs(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let half = frame.light_size.xy;
    let at = (pixel.xy / frame.view.xy * 2.0 - 1.0) * half;
    let sun = frame.sun.xyz;
    let right = sun_right();
    let start = frame.light_centre.xyz + frame.light_centre.w * sun + at.x * right - at.y * cross(sun, right);
    // As in trace.wgsl.
    let origin = unrotate(start, frame.angles.xyz) - frame.centre.xyz;
    let hit = through(origin, not_zero(unrotate(-sun, frame.angles.xyz)), frame.half_size.xyz);
    if hit.y < max(hit.x, 0.0) { return vec4f(FAR); }
    var t = max(hit.x, 0.0);
    // A part of a texel is near enough.
    let near = 0.2 * half.x / frame.view.x;
    var within = FAR;
    for (var step_idx = 0; step_idx < MOST_STEPS && t <= hit.y; step_idx++) {
        let p = start - sun * t;
        held_back = 1.0; // displace
        let d = distance_within(p, within);
        if d < max(0.5 * grain(p), near) { // plain
        if d * held_back < max(0.5 * grain(p), near) { // displace
            return vec4f(t);
        }
        t += d;
        within = 2.002 * d + 0.00001 * t;
        within = max(within, max(grain(p), 2.0 * near)); // displace
    }
    return vec4f(FAR);
}

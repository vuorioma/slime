// Appended to the interpreter instead of the tracer's own fs, for the benchmark:
// the shape in every pixel, without materials or light.

fn facing(normal: vec3f, away: f32) -> vec4f {
    return vec4f(
        dot(normal, orbit(vec3f(1.0, 0.0, 0.0))),
        dot(normal, orbit(vec3f(0.0, 1.0, 0.0))),
        dot(normal, orbit(vec3f(0.0, 0.0, 1.0))),
        away
    );
}

// Where the surface faces, seen from the camera: x right, y up, z away from
// it. w: how far in front of the camera it is. All 0 where there is nothing.
@fragment
fn fs(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let uv = (pixel.xy * 2.0 - frame.view.xy) / min(frame.view.x, frame.view.y);
    // As in trace.wgsl.
    let seen = normalize(vec3f(uv.x, -uv.y, 2.45));
    let eye = frame.look_at.xyz + orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let ray = orbit(seen);
    var t = 0.0;
    var end = frame.rays.w;
    var nothing = vec4f(0.0);
    let card = textureLoad(card_layer, vec2i(pixel.xy), 0); // cards
    if card.w > 0.0 { // cards
        end = card.w; // cards
        nothing = facing(card.xyz, card.w * seen.z); // cards
    } // cards
    var within = FAR;
    for (var step_idx = 0; step_idx < most_steps() && t <= end; step_idx++) {
        let p = eye + ray * t;
        held_back = 1.0; // displace
        let d = distance_within(p, within);
        if d < max(0.5 * grain(p), 0.00015 * t) { // plain
        if d * held_back < max(0.5 * grain(p), 0.00015 * t) { // displace
            let normal = normal_at(p, d, max(grain(p), 0.0003 * t));
            return facing(normal, t * seen.z);
        }
        t += d;
        within = 2.002 * d + 0.00001 * t;
        within = max(within, max(grain(p), 0.0003 * t)); // displace
    }
    return nothing;
}

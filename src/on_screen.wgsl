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

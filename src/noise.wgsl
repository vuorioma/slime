// Noise in space, for the fields of a material. Added to the shader only for a model that
// has a material with fields.

// A direction and a steepness that belong to a corner of the grid. From Jarzynski and
// Olano's pcg3d.
fn slope_at(corner: vec3i) -> vec3f {
    var v = bitcast<vec3u>(corner) * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> vec3u(16u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return vec3f(v >> vec3u(8u)) / 8388608.0 - 1.0;
}

// Perlin's noise, with one lump or so to the unit. Mostly between -0.5 and 0.5.
fn lumps(p: vec3f) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let c = vec3i(clamp(cell, vec3f(-1e9), vec3f(1e9)));
    var along: array<f32, 4>;
    for (var k = 0; k < 4; k++) {
        let near = vec3i(0, k & 1, k >> 1u);
        let far = vec3i(1, k & 1, k >> 1u);
        along[k] = mix(dot(slope_at(c + near), f - vec3f(near)), dot(slope_at(c + far), f - vec3f(far)), u.x);
    }
    return mix(mix(along[0], along[1], u.y), mix(along[2], along[3], u.y), u.z);
}

// From 0 to 1, and 0.5 on average. Each further time it has half the size and strength.
fn noise(p: vec3f, detail: i32) -> f32 {
    var q = p;
    var strength = 1.0;
    var sum = 0.0;
    var squares = 0.0;
    for (var i = 0; i < detail; i++) {
        sum += strength * lumps(q);
        squares += strength * strength;
        strength *= 0.5;
        // Moved, so that the grids do not meet at the origin.
        q = 2.0 * q + vec3f(17.3, 9.1, 31.7);
    }
    return clamp(0.5 + 0.9 * sum / sqrt(squares), 0.0, 1.0);
}

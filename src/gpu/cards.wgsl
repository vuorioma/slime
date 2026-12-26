// Appended to the interpreter for its frame data, camera and light. Draws the
// cards of a model on a layer of its own, which the tracer then reads. Each
// texel is what the card there shows, and in w how far it is from the eye
// along the ray, or 0 without a card.

struct Card {
    // The middle of the lower edge. w: the layer of its image.
    at: vec4f,
    // Half the width, to the right, and the height, up.
    across: vec4f,
    up: vec4f,
}
@group(0) @binding(10) var<storage, read> cards: array<Card>;
@group(0) @binding(11) var card_images: texture_2d_array<f32>;
@group(0) @binding(12) var card_smoothly: sampler;

struct Seen {
    @builtin(position) clip: vec4f,
    @location(0) world: vec3f,
    @location(1) uv: vec2f,
    @location(2) @interpolate(flat) normal: vec3f,
    @location(3) @interpolate(flat) image: u32,
}

@vertex
fn vs_card(@builtin(vertex_index) i: u32, @builtin(instance_index) n: u32) -> Seen {
    // Two triangles: x from -1 to 1, y from 0 to 1.
    let right = i == 1u || i == 4u || i == 5u;
    let top = i == 2u || i == 3u || i == 5u;
    let corner = vec2f(select(-1.0, 1.0, right), select(0.0, 1.0, top));
    let card = cards[n];
    let world = card.at.xyz + corner.x * card.across.xyz + corner.y * card.up.xyz;
    // As in vs_mesh.
    let from_eye = world - frame.look_at.xyz - orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let seen = vec3f(
        dot(from_eye, orbit(vec3f(1.0, 0.0, 0.0))),
        dot(from_eye, orbit(vec3f(0.0, 1.0, 0.0))),
        dot(from_eye, orbit(vec3f(0.0, 0.0, 1.0)))
    );
    let focal = 2.45 * min(frame.view.x, frame.view.y) / frame.view.xy;
    let near = 0.02;
    let far = 5000.0;
    return Seen(
        vec4f(seen.xy * focal, (seen.z - near) * far / (far - near), seen.z),
        world,
        vec2f(0.5 + 0.5 * corner.x, 1.0 - corner.y),
        cross(card.across.xyz, card.up.xyz),
        u32(card.at.w)
    );
}

// The colour of the card, once its alpha has cut it out.
fn cut(seen: Seen) -> vec3f {
    let own = textureSample(card_images, card_smoothly, seen.uv, seen.image);
    if own.a < 0.5 { discard; }
    return own.rgb;
}

@fragment
fn fs_card(seen: Seen) -> @location(0) vec4f {
    let colour = cut(seen);
    let eye = frame.look_at.xyz + orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let to_eye = eye - seen.world;
    let light = frame.light.xyz;
    let normal = normalize(seen.normal);
    // A card is thin: half the light that falls on its back comes through.
    let facing = dot(normal, light) * sign(dot(normal, to_eye));
    let lit = max(facing, -0.5 * facing);
    return vec4f(colour * daylight(normal * sign(dot(normal, to_eye)), lit), length(to_eye));
}

// Which way the card faces, toward the eye, instead of its colour.
@fragment
fn fs_shape(seen: Seen) -> @location(0) vec4f {
    let colour = cut(seen);
    let eye = frame.look_at.xyz + orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let to_eye = eye - seen.world;
    let normal = normalize(seen.normal);
    return vec4f(normal * sign(dot(normal, to_eye)), length(to_eye));
}

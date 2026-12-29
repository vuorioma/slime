// What DISPLACE needs, added to the shader only for a model that has one.
// Reading an image makes the interpreter slower even where it never does.

// The most steps of a ray. One that passes low over a ridge takes many.
const MOST_STEPS = 2048;
// Marks a DISPLACE that only subtracts the height. A CALM comes later.
const RAW = 0x80000000u;

// The height maps, as heights.rs lays them out. First, for each of them,
// where it starts.
@group(0) @binding(3) var<storage, read> heights: array<u32>;

fn height_number(i: u32) -> f32 {
    return bitcast<f32>(heights[i]);
}

// The image and its cells repeat in every direction. `at` is a whole number.
// Not with %, which Vulkan leaves undefined for negative integers.
fn repeated(at: vec2f, count: vec2u) -> vec2u {
    let n = vec2f(count);
    return vec2u(clamp(at - n * floor(at / n), vec2f(0.0), n - 1.0));
}

// The height at a place in pixels, blended from the nine nearest so that the
// slope has no jumps. It is never above the highest of them or below the
// lowest, and never steeper than they are.
fn height_at(map: u32, size: vec2u, at: vec2f) -> f32 {
    let nearest = floor(at);
    let f = at - nearest - 0.5;
    let x = vec3f(0.5 * (0.5 - f.x) * (0.5 - f.x), 0.75 - f.x * f.x, 0.5 * (0.5 + f.x) * (0.5 + f.x));
    let y = vec3f(0.5 * (0.5 - f.y) * (0.5 - f.y), 0.75 - f.y * f.y, 0.5 * (0.5 + f.y) * (0.5 + f.y));
    let low = repeated(nearest - 1.0, size);
    let middle = repeated(nearest, size);
    let high = repeated(nearest + 1.0, size);
    let columns = vec3u(low.x, middle.x, high.x);
    let rows = vec3u(low.y, middle.y, high.y);
    var sum = 0.0;
    for (var j = 0u; j < 3u; j++) {
        let row = map + 32u + size.x * rows[j];
        sum += y[j] * dot(x, vec3f(
            height_number(row + columns.x), height_number(row + columns.y), height_number(row + columns.z)
        ));
    }
    return sum;
}

// The most that the height changes in a pixel within half a cell of a place,
// or more. It changes smoothly from cell to cell, or the normals would show
// where the cells meet.
fn steepness(cells: u32, count: vec2u, at: vec2f) -> f32 {
    let first = floor(at - 0.5);
    let f = at - 0.5 - first;
    let a = repeated(first, count);
    let b = repeated(first + 1.0, count);
    let upper = mix(
        height_number(cells + 3u * (a.x + count.x * a.y) + 2u),
        height_number(cells + 3u * (b.x + count.x * a.y) + 2u), f.x);
    let lower = mix(
        height_number(cells + 3u * (a.x + count.x * b.y) + 2u),
        height_number(cells + 3u * (b.x + count.x * b.y) + 2u), f.x);
    return mix(upper, lower, f.y);
}

// How much faster than a distance the raw ones may change that went into the
// distance on the stack: y, for as far around the sample as x, in the units
// of the shape. One for each level of cells.
const LEVELS = 6u;
var<private> steep: array<vec2f, 6> = array<vec2f, 6>(
    vec2f(FAR, 1.0), vec2f(FAR, 1.0), vec2f(FAR, 1.0), vec2f(FAR, 1.0), vec2f(FAR, 1.0), vec2f(FAR, 1.0)
);

// Subtracts the height and does nothing else, except to add to `steep`.
fn raw_displaced(d: f32, map: u32, size: vec2u, at: vec2f, height: f32, pixel: f32) -> f32 {
    for (var i = 0u; i < LEVELS; i++) {
        // A small image has fewer levels.
        let head = map + 4u + 3u * min(i, heights[map + 2u] - 1u);
        let count = vec2u(heights[head + 1u], heights[head + 2u]);
        let cell = vec2f(size) / vec2f(count);
        let cells = map + heights[head];
        var reach = min(cell.x, cell.y) * pixel;
        var most = 0.0;
        if i == 0u {
            most = steepness(cells, count, at / cell);
            reach *= 0.5;
        } else {
            let here = repeated(floor(at / cell), count);
            most = height_number(cells + 3u * (here.x + count.x * here.y) + 2u);
        }
        steep[i] = vec2f(min(steep[i].x, reach), steep[i].y * (1.0 + height / pixel * most));
    }
    return d - height * height_at(map, size, at);
}

// How many times larger than the distance a CALM gave the one was that it
// got, the most since this was set to 1. Next to a cliff a sample can get a
// tiny distance though the surface is not near, and must not count as a hit.
var<private> held_back: f32 = 1.0;

// Above 0 while something asks how much room there is, and not how far a ray can go. The
// gap above the height counts then, times this: 1 over how fast it grows straight away
// from the surface. The safe distance is far less on a slope, and jumps between cells.
var<private> roomy: f32 = 0.0;

// Sets that for the surface at p, from how the gap grows along a way out of it.
fn make_roomy(p: vec3f, way: vec3f, facing: f32, small: f32) {
    roomy = 1.0;
    let more = distance_within(p + small * way, 4.0 * small) - distance_within(p, 4.0 * small);
    roomy = clamp(small * facing / max(more, 1e-9), 0.05, 1.0);
}

// Makes a distance safe that raw ones went into. height is how far they push
// the surface out at most, and scale the smallest that one is drawn at.
fn calmed(d: f32, height: f32, scale: f32) -> f32 {
    if roomy > 0.0 { return d * roomy; }
    var safe = abs(d) - height;
    for (var i = 0u; i < LEVELS; i++) {
        safe = max(safe, min(steep[i].x * scale, abs(d) / steep[i].y));
        steep[i] = vec2f(FAR, 1.0);
    }
    held_back = max(held_back, abs(d) / max(safe, 1e-20));
    return select(safe, -safe, d < 0.0);
}

// The distance to a surface that is d away, after a height map has pushed it
// out. op is the DISPLACE: which map, the height of white, and how many units
// wide the image is. The result is never more than the true distance.
//
// Within the reach of a cell nothing is higher than its highest height, so
// the surface is at least as far as d is above that, or else out of reach.
// The large cells allow long steps, and only a sample that is near the
// surface goes down to the small ones.
fn displaced(p: vec3f, d: f32, op: vec4u) -> f32 {
    let map = heights[op.y & ~RAW];
    let height = bitcast<f32>(op.z);
    let size = vec2u(heights[map], heights[map + 1u]);
    let pixel = bitcast<f32>(op.w) / f32(size.x);
    // Seen from above with x to the right, the top of the image is at +z.
    let at = vec2f(p.x, -p.z) / pixel + 0.5 * vec2f(size);
    if roomy > 0.0 {
        let gap = d - height * height_at(map, size, at);
        return select(gap * roomy, gap, (op.y & RAW) != 0u);
    }
    if (op.y & RAW) != 0u { return raw_displaced(d, map, size, at, height, pixel); }
    // How far the sample is outside of the surface or inside, at least.
    var outside = d - height;
    var inside = -d;
    var level = heights[map + 2u] - 1u;
    var head = map + 4u + 3u * level;
    var count = vec2u(heights[head + 1u], heights[head + 2u]);
    var cell = vec2f(size) / vec2f(count);
    var reach = min(cell.x, cell.y) * pixel;
    if outside >= reach { return outside; }
    if inside >= reach { return d; }

    let gap = d - height * height_at(map, size, at);
    let slope = height / pixel;
    loop {
        let here = repeated(floor(at / cell), count);
        let numbers = map + heights[head] + 3u * (here.x + count.x * here.y);
        outside = max(outside, min(reach, d - height * height_number(numbers)));
        inside = max(inside, min(reach, height * height_number(numbers + 1u) - d));
        if level == 0u { break; }
        let safe = min(reach, abs(gap) / (1.0 + slope * height_number(numbers + 2u)));
        if gap > 0.0 { outside = max(outside, safe); } else { inside = max(inside, safe); }

        level--;
        head -= 3u;
        count = vec2u(heights[head + 1u], heights[head + 2u]);
        cell = vec2f(size) / vec2f(count);
        reach = min(cell.x, cell.y) * pixel;
        if outside >= reach { return outside; }
        if inside >= reach { return -inside; }
    }
    let steep = steepness(map + heights[head], count, at / cell);
    let near = clamp(gap / (1.0 + slope * steep), -0.5 * reach, 0.5 * reach);
    // Right at the surface only this one counts, since it has no jumps.
    if outside > 0.25 * pixel { return max(outside, near); }
    if inside > 0.25 * pixel { return min(-inside, near); }
    return near;
}

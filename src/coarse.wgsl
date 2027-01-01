// How near the model is, looked up instead of worked out. coarse.rs fills a grid with
// the distance at the middle of every cell, once for each picture of a model. Nothing is
// nearer to a place than that distance less the way from there to the middle, so a ray
// can go that far at once. It only runs the program where it comes near a surface, and
// that surface stays as fine as it is.
struct Coarse {
    // The lowest corner, and the side of a cell in w.
    low: vec4f,
    // How many cells there are along each axis. None if there is no grid.
    counts: vec4f,
}
// The solids, or those that are opaque, then what is clear, and then the volumes.
const OF_SOLIDS = 0u;
const OF_GLASS = 1u;
const OF_VOLUMES = 2u;
// And how dense those can be in each cell.
const OF_DENSITY = 3u;
@group(1) @binding(6) var<uniform> coarse: array<Coarse, 4>;
@group(1) @binding(7) var solids_near: texture_3d<f32>;
@group(1) @binding(8) var glass_near: texture_3d<f32>;
@group(1) @binding(9) var volumes_near: texture_3d<f32>;
@group(1) @binding(10) var density_near: texture_3d<f32>; // volume

// No less than x and no more than y is the distance at p.
fn about(p: vec3f, which: u32) -> vec2f {
    let grid = coarse[which];
    let at = (p - grid.low.xyz) / grid.low.w;
    let cell = floor(at);
    if any(at < vec3f(0.0)) || any(cell >= grid.counts.xyz) { return vec2f(0.0, FAR); }
    let i = vec3i(cell);
    var middle = 0.0;
    switch which {
        case OF_SOLIDS: { middle = textureLoad(solids_near, i, 0).x; }
        case OF_GLASS: { middle = textureLoad(glass_near, i, 0).x; }
        default: { middle = textureLoad(volumes_near, i, 0).x; }
    }
    // A little more, for the rounding.
    let off = 1.001 * length(at - cell - 0.5) * grid.low.w + 4.0 * grain(p);
    return vec2f(middle - off, middle + off);
}

// The most lookups between two runs of the program.
const LEAPS = 64;

// Goes on from t for as long as the grid says that nothing is near, and gives back how
// far that is. In y is a distance that the surface is nearer than there, if it was
// nearer than `within` at t.
fn leap(start: vec3f, way: vec3f, from_t: f32, end: f32, within: f32, which: u32) -> vec2f {
    var t = from_t;
    var limit = within;
    let least = 0.25 * coarse[which].low.w;
    for (var i = 0; i < LEAPS && t <= end; i++) {
        let near = about(start + way * t, which);
        limit = min(limit, max(near.y, 0.0));
        if near.x < least { break; }
        t += near.x;
        limit += near.x;
    }
    return vec2f(t, limit);
}

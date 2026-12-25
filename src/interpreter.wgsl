// The interpreter. Rust makes two functions from this text, in `shader` in
// gpu.rs. distance_within leaves out every line marked uv at its end. The tracer
// and the grid sampler call it. surface_within leaves out every line marked
// distance, and also finds where on its primitive the nearest surface is.
// Lines marked displace are only there for a model with a DISPLACE, which also
// gets the functions in displace.wgsl. Those marked taper, or taper uv, are for
// a model with a TAPERED, and taper.wgsl goes with them.
// src/slime/measure.rs is distance_within in Rust: change both together.
//
// Beside each distance, surface_within keeps a place of three numbers:
//   solid    u and v, the texture coordinates, in units of length.
//   profile  the distance walked around the outline.
//   SLAB     the sample itself, which EXTRUDE puts on a wall or a cap.
// It also keeps the paint: up to four materials and the weight of each.
// A primitive has none: nothing has painted it. PAINT gives its material
// the weight that is still missing, so paint that is already there stays.
// A hard operation keeps the place and the weights of the operand that gave
// the distance. A smooth union blends the two. Lengths repeat: a texture one unit wide
// tiles along u and v, and u jumps where a turn closes.
//
// The first distance on the stack is the limit: the caller knows that the
// surface is nearer than that, and shapes beyond it are skipped. The model is
// merged into it.
fn distance_within(world: vec3f, limit: f32) -> f32 { // distance
fn surface_within(world: vec3f, limit: f32) -> Surface { // uv
    var p = world;
    // Rust checks both high-water marks and stack balance before upload.
    var positions: array<vec3f, STACK_SIZE>;
    var distances: array<f32, STACK_SIZE>;
    var places: array<vec3f, STACK_SIZE>; // uv
    var paints: array<mat2x4f, STACK_SIZE>; // uv
    var around = 0.0; // uv
    var stretched = 0.0; // uv
    var sp = 0u;
    var sd = 1u;
    distances[0] = limit;
    places[0] = vec3f(0.0); // uv
    paints[0] = NO_PAINT; // uv
    for (var pc = 0u; pc < arrayLength(&code); pc++) {
        let inst = code[pc];
        let args = operands(inst);
        switch inst.x {
            case 1u: { // ROTATE
                p = unrotate(p, args);
            }
            case 2u: { // BOX: half extents
                distances[sd] = box(abs(p) - args);
                places[sd] = box_uv(p, args); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 3u: { // SPHERE: radius, and 1 in a capsule, whose wall goes on in v
                distances[sd] = length(p) - args.x;
                places[sd] = sphere_uv(p, args.x); // uv
                places[sd].y += args.y * stretched; // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 4u: { // TRANSLATE
                p -= args;
            }
            case 5u: { // PUSH_POSITION
                positions[sp] = p;
                sp++;
            }
            case 6u: { // POP_POSITION
                sp--;
                p = positions[sp];
            }
            case 7u: { // UNION
                sd--;
                if distances[sd] < distances[sd - 1u] { places[sd - 1u] = places[sd]; paints[sd - 1u] = paints[sd]; } // uv
                distances[sd - 1u] = min(distances[sd - 1u], distances[sd]);
            }
            case 8u: { // INTERSECTION
                sd--;
                if distances[sd] > distances[sd - 1u] { places[sd - 1u] = places[sd]; paints[sd - 1u] = paints[sd]; } // uv
                distances[sd - 1u] = max(distances[sd - 1u], distances[sd]);
            }
            case 9u: { // DIFFERENCE
                sd--;
                if -distances[sd] > distances[sd - 1u] { places[sd - 1u] = places[sd]; paints[sd - 1u] = paints[sd]; } // uv
                distances[sd - 1u] = max(distances[sd - 1u], -distances[sd]);
            }
            case 10u: { // SMOOTH UNION
                sd--;
                let a = distances[sd - 1u];
                let b = distances[sd];
                let h = max(args.x - abs(a - b), 0.0);
                places[sd - 1u] = blend_uv(places[sd - 1u], places[sd], a < b, h / args.x); // uv
                paints[sd - 1u] = blend_paint(paints[sd - 1u], paints[sd], a < b, h / args.x); // uv
                distances[sd - 1u] = min(a,b) - 0.25 * h * (h / args.x);
            }
            case 11u: { distances[sd - 1u] -= args.x; } // OFFSET
            case 12u: { distances[sd - 1u] = abs(distances[sd - 1u]) - 0.5 * args.x; } // SHELL
            case 13u: { p /= args.x; } // SCALE
            case 14u: { // SCALE_DISTANCE
                distances[sd - 1u] *= args.x;
                places[sd - 1u] *= args.x; // uv
            }
            case 15u: { // CIRCLE
                distances[sd] = length(p.xy) - args.x;
                places[sd] = vec3f(atan2(p.y, p.x) * args.x, 0.0, 0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 16u: { // RECTANGLE
                distances[sd] = corner(abs(p.xy) - args.xy);
                places[sd] = vec3f(rectangle_walk(p.xy, args.xy), 0.0, 0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 17u: { // POLYGON: count, 1 with arcs. Then the vertex records (18).
                if inst.z == 1u {
                    distances[sd] = polygon_bent(p.xy, pc + 1u, inst.y);
                    places[sd] = vec3f(polygon_walk_bent(p.xy, pc + 1u, inst.y), 0.0, 0.0); // uv
                } else {
                    distances[sd] = polygon(p.xy, pc + 1u, inst.y);
                    places[sd] = vec3f(polygon_walk(p.xy, pc + 1u, inst.y), 0.0, 0.0); // uv
                }
                paints[sd] = NO_PAINT; // uv
                sd++;
                pc += inst.y;
            }
            case 19u: { // SLAB: height. For a taper, the width per unit of z and at z = 0.
                distances[sd] = abs(p.z) - 0.5 * args.x;
                places[sd] = p; // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
                if args.z > 0.0 {
                    let wide = args.z + args.y * clamp(p.z, -0.5 * args.x, 0.5 * args.x);
                    p = vec3f(p.xy / wide, p.z);
                }
            }
            case 20u: { // EXTRUDE. For a taper, what the slant takes off, then the widths of its SLAB.
                sd--;
                if args.z > 0.0 {
                    // The SLAB left how far the sample is beyond half its height.
                    let half = abs(p.z) - distances[sd - 1u];
                    let wide = args.z + args.y * clamp(p.z, -half, half);
                    distances[sd] *= wide * args.x;
                    places[sd].x *= wide; // uv
                }
                // A TAPERED left the width in z.
                if args.z < 0.0 { distances[sd] *= p.z * args.x; } // taper
                if args.z < 0.0 { places[sd].x *= p.z; } // taper uv
                places[sd - 1u] = extrude_uv(places[sd - 1u], places[sd].x, distances[sd - 1u], distances[sd]); // uv
                distances[sd - 1u] = corner(vec2f(distances[sd - 1u], distances[sd]));
            }
            case 21u: { // REVOLVE around Y: the radius that a turn is measured at
                around = atan2(p.x, -p.z) * args.x; // uv
                p = vec3f(length(p.xz), p.y, 0.0);
            }
            case 22u: { // SKIP: count, sign, margin. Then a box: CENTRE and HALF_SIZE.
                // The records ahead combine what is inside this box with the
                // distance on top of the stack, and leave that as it is when
                // the box is farther away than this.
                let centre = bitcast<vec3f>(code[pc + 1u].yzw);
                let half_size = bitcast<vec3f>(code[pc + 2u].yzw);
                let away = box(abs(p - centre) - half_size);
                pc += 2u;
                if away > args.y * distances[sd - 1u] + args.z { pc += inst.y; }
            }
            case 25u: { // REVOLVED: the profile under a REVOLVE is finished
                places[sd - 1u] = vec3f(around, places[sd - 1u].x, 0.0); // uv
            }
            case 27u: { // ARRAY: count, which copy, the shape's middle. Then a STEP.
                // Moves the sample into the first copy's place, as seen
                // from the copy it is nearest to or from the next nearest.
                let step = operands(code[pc + 1u]);
                pc += 1u;
                let t = dot(p, step) / dot(step, step) - args.z;
                let last = args.x - 1.0;
                var k = clamp(round(t), 0.0, last);
                if args.y > 0.5 { k = clamp(k + select(-1.0, 1.0, t > k), 0.0, last); }
                p -= step * k;
            }
            case 29u: { // SEED: the top of the stack once more, larger by this part of it
                distances[sd] = distances[sd - 1u] + args.x * abs(distances[sd - 1u]);
                places[sd] = vec3f(0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 30u: { // CYLINDER: radius, half height
                distances[sd] = corner(vec2f(length(p.xz) - args.x, abs(p.y) - args.y));
                places[sd] = cylinder_uv(p, args.x, args.y); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 31u: { // CONE: bottom radius, top radius, half height
                distances[sd] = cone(p, args);
                places[sd] = cone_uv(p, args); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 32u: { // TORUS: radius of the ring and of the tube
                distances[sd] = length(vec2f(length(p.xz) - args.x, p.y)) - args.y;
                places[sd] = torus_uv(p, args.x, args.y); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 33u: { // ELONGATE: half lengths
                stretched = clamp(p.y, -args.y, args.y); // uv
                p -= clamp(p, -args, args);
            }
            case 34u: { // STROKE: count, half width, 1 with arcs. Then the vertex records.
                var line: vec2f;
                if inst.w == 1u {
                    line = stroke_bent(p.xy, pc + 1u, inst.y);
                } else {
                    line = stroke(p.xy, pc + 1u, inst.y);
                }
                distances[sd] = line.x - args.y;
                places[sd] = vec3f(line.y, 0.0, 0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
                pc += inst.y;
            }
            case 35u: { // SWEEP: count, closed. Then the records of the path.
                // As a SLAB does, this leaves the distance beyond the ends
                // for the EXTRUDE that follows the profile.
                let at = swept(p, pc + 1u, inst.y, inst.z == 1u);
                p = vec3f(at.xy, 0.0);
                distances[sd] = at.w;
                places[sd] = at.xyz; // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
                pc += inst.y;
            }
            // 44 is TAPERED: count, width per unit of the path, extent. Then the path.
            case 44u: { // taper
                let at = swept_taper(p, pc + 1u, inst.y, args.y, args.z); // taper
                p = vec3f(at.across / at.wide, at.wide); // taper
                distances[sd] = at.beyond; // taper
                places[sd] = vec3f(at.across, at.walked); // taper uv
                paints[sd] = NO_PAINT; // taper uv
                sd++; // taper
                pc += inst.y; // taper
            } // taper
            case 37u, 38u: { // RING around y, or around z for a profile:
                // count, which copy, the angle of the shape's middle.
                let slice = 6.2831853 / args.x;
                let flat = inst.x == 38u;
                let from_middle = select(atan2(p.x, p.z), atan2(p.y, p.x), flat) - args.z;
                let copy = from_middle / slice;
                var k = round(copy);
                if args.y > 0.5 { k += select(-1.0, 1.0, copy > k); }
                if flat {
                    p = vec3f(turn(p.xy, -slice * k), p.z);
                } else {
                    let zx = turn(p.zx, -slice * k);
                    p = vec3f(zx.y, p.y, zx.x);
                }
            }
            case 39u: { p -= 2.0 * dot(p, args) * args; } // REFLECT: normal
            case 40u: { p -= 2.0 * min(dot(p, args), 0.0) * args; } // MIRROR: normal
            case 41u: { distances[sd - 1u] = displaced(p, distances[sd - 1u], inst); } // displace
            case 42u: { distances[sd - 1u] = calmed(distances[sd - 1u], args.x, args.y); } // displace
            case 45u: { // REGION: count, how far the paint fades beyond the region
                // The records ahead measure a region where the sample is, and
                // end in the PAINT that needs to know. The surface does not.
                pc += inst.y; // distance
                distances[sd] = args.y; // uv
                places[sd] = vec3f(0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++; // uv
            }
            case 26u: { // PAINT: the number of the material. After a REGION also how far it fades, and 1.
                var share = 1.0; // uv
                if args.z > 0.5 { // uv
                    sd--; // uv
                    share = region_share(distances[sd], args.y); // uv
                } // uv
                paints[sd - 1u] = painted_part(paints[sd - 1u], args.x, share); // uv
            }
            default: { return 100.0; } // distance
            default: { return Surface(vec3f(0.0), 100.0, painted(NO_PAINT, 0.0)); } // uv
        }
    }
    return distances[0]; // distance
    // What nothing painted is the default material, number 0.
    return Surface(places[0], distances[0], painted(paints[0], 0.0)); // uv
}

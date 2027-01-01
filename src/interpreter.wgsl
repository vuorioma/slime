// The interpreter. Rust makes two functions from this text, in `shader` in
// gpu.rs. distance_within leaves out every line marked uv at its end. The tracer
// and the grid sampler call it. surface_within leaves out every line marked
// distance, and also finds where on its primitive the nearest surface is.
// Lines marked displace are only there for a model with a DISPLACE, which also
// gets the functions in displace.wgsl. Those marked taper, or taper uv, are for
// a model with a TAPERED, and taper.wgsl goes with them. Those marked morph, or
// morph uv, are for a model with a MORPH, and those marked wire, or wire uv, for
// one with a WIRE, which also gets wire.wgsl. Those marked cut are for a model with a
// CHAMFER_BOX, CHAMFER_CONE or TRIM, and those marked sharp for one without. With taper
// behind it, such a line also needs a TAPERED.
// src/slime/measure.rs is distance_within in Rust: change both together.
// INSTRUCT.md explains the records.
//
// Beside each distance, surface_within keeps a place of three numbers:
//   solid    u and v, the texture coordinates, in units of length.
//   profile  the distance walked around the outline.
//   SLAB     the sample itself, which EXTRUDE puts on a wall or a cap.
// It also keeps the paint: up to four materials and the weight of each.
// A primitive has none: nothing has painted it. Paint gives its material
// the weight that is still missing, so paint that is already there stays.
// A hard operation keeps the place and the weights of the operand that gave
// the distance. A smooth one blends the two. Lengths repeat: a texture one unit wide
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
    var slope = 1.0; // taper
    // For the next EXTRUDE, from a TRIM: how round its edges are, or below 0 how // cut
    // much is cut off, and how safe that is. And for beyond_ends. // cut
    var rim = vec2f(0.0, 1.0); // cut
    var ends = NO_ENDS; // cut
    var sp = 0u;
    var sd = 1u;
    distances[0] = limit;
    places[0] = vec3f(0.0); // uv
    paints[0] = NO_PAINT; // uv
    for (var pc = 0u; pc < arrayLength(&code); pc++) {
        let inst = code[pc];
        let args = operands(inst);
        let number = inst.x & 63u;
        if number == SKIP_ADD || number == SKIP_CUT {
            // A margin and a box: its centre and half size. The records ahead
            // combine what is in this box with the distance on top of the
            // stack, and leave that as it is when the box is farther away.
            let more = code[pc + 1u];
            let centre = bitcast<vec3f>(vec3u(inst.zw, more.x));
            let away = box(abs(p - centre) - bitcast<vec3f>(more.yzw));
            let best = distances[sd - 1u];
            pc += 1u;
            if away > select(best, -best, number == SKIP_CUT) + args.x { pc += inst.x >> 6u; }
            continue;
        }
        if (inst.x & PUSH) != 0u {
            positions[sp] = p;
            sp++;
        }
        // Where a shape sees the sample. Only a MOVE keeps it there.
        var q = p;
        if (inst.x & (POSITION | ROTATION)) != 0u {
            if number == MOVE { q -= args; }
            if (inst.x & POSITION) != 0u {
                pc++;
                q -= data(code[pc]);
            }
            if (inst.x & ROTATION) != 0u {
                pc++;
                q = unturned(q, bitcast<vec4f>(code[pc]));
            }
        }
        var share = 1.0; // uv
        switch number {
            case 1u: { // BOX: half extents
                distances[sd] = box(abs(q) - args);
                places[sd] = box_uv(q, args); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 2u: { // SPHERE: radius, and half the length of a capsule's wall, which goes on in v
                let along = clamp(q.y, -args.y, args.y);
                q.y -= along;
                distances[sd] = length(q) - args.x;
                places[sd] = sphere_uv(q, args.x); // uv
                places[sd].y += along; // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 3u: { // CYLINDER: radius, half height, and how round its rims are
                distances[sd] = corner(vec2f(length(q.xz) - args.x, abs(q.y) - args.y) + args.z) - args.z;
                places[sd] = cylinder_uv(q, args.x, args.y); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 4u: { // CONE: bottom radius, top radius, half height
                distances[sd] = cone(q, args);
                places[sd] = cone_uv(q, args); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 5u: { // TORUS: radius of the ring and of the tube
                distances[sd] = length(vec2f(length(q.xz) - args.x, q.y)) - args.y;
                places[sd] = torus_uv(q, args.x, args.y); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 6u: { // CIRCLE
                distances[sd] = length(q.xy) - args.x;
                places[sd] = vec3f(atan2(q.y, q.x) * args.x, 0.0, 0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 7u: { // RECTANGLE: half extents, and how round its corners are, or below 0 how much is cut off
                distances[sd] = cut_corner(abs(q.xy) - args.xy, args.z, select(1.0, 0.70710678, args.z < 0.0));
                places[sd] = vec3f(rectangle_walk(q.xy, args.xy), 0.0, 0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 8u: { // POLYGON: count, 1 with arcs. Then the corners.
                if inst.z == 1u {
                    distances[sd] = polygon_bent(q.xy, pc + 1u, inst.y);
                    places[sd] = vec3f(polygon_walk_bent(q.xy, pc + 1u, inst.y), 0.0, 0.0); // uv
                    pc += inst.y;
                } else {
                    distances[sd] = polygon(q.xy, pc + 1u, inst.y);
                    places[sd] = vec3f(polygon_walk(q.xy, pc + 1u, inst.y), 0.0, 0.0); // uv
                    pc += (inst.y + 1u) / 2u;
                }
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 9u: { // STROKE: count, half width, 1 with arcs. Then the corners.
                var line: vec2f;
                if inst.w == 1u {
                    line = stroke_bent(q.xy, pc + 1u, inst.y);
                    pc += inst.y;
                } else {
                    line = stroke(q.xy, pc + 1u, inst.y);
                    pc += (inst.y + 1u) / 2u;
                }
                distances[sd] = line.x - args.y;
                places[sd] = vec3f(line.y, 0.0, 0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 10u: { // SLAB: height. For a taper, the width per unit of z and at z = 0.
                distances[sd] = abs(p.z) - 0.5 * args.x;
                places[sd] = p; // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
                if args.z > 0.0 {
                    let wide = args.z + args.y * clamp(p.z, -0.5 * args.x, 0.5 * args.x);
                    p = vec3f(p.xy / wide, p.z);
                }
            }
            case 11u: { // EXTRUDE. For a taper, what the slant takes off, then the widths of its SLAB.
                sd--;
                if args.z > 0.0 {
                    // The SLAB left how far the sample is beyond half its height.
                    let half = abs(p.z) - distances[sd - 1u];
                    let wide = args.z + args.y * clamp(p.z, -half, half);
                    distances[sd] *= wide * args.x;
                    places[sd].x *= wide; // uv
                }
                // A TAPERED left the width in z.
                if args.z < 0.0 { distances[sd] *= p.z * max(args.x, args.y * slope); } // taper
                if args.z < 0.0 { places[sd].x *= p.z; } // taper uv
                places[sd - 1u] = extrude_uv(places[sd - 1u], places[sd].x, distances[sd - 1u], distances[sd]); // uv
                distances[sd - 1u] = cut_corner(vec2f(distances[sd - 1u], distances[sd]), rim.x, rim.y); // cut
                distances[sd - 1u] = corner(vec2f(distances[sd - 1u], distances[sd])); // sharp
                rim = vec2f(0.0, 1.0); // cut
                ends = NO_ENDS; // cut
            }
            case 12u: { // REVOLVE around Y: the radius that a turn is measured at
                around = atan2(p.x, -p.z) * args.x; // uv
                p = vec3f(length(p.xz), p.y, 0.0);
            }
            case 13u: { // REVOLVED: the profile under a REVOLVE is finished
                places[sd - 1u] = vec3f(around, places[sd - 1u].x, 0.0); // uv
            }
            case 14u: { // SWEEP: count, closed. Then the records of the path.
                // As a SLAB does, this leaves the distance beyond the ends
                // for the EXTRUDE that follows the profile.
                let at = swept(p, pc + 1u, inst.y, inst.z == 1u);
                p = vec3f(at.xy, 0.0);
                distances[sd] = max(at.w, beyond_ends(ends, at.z)); // cut
                distances[sd] = at.w; // sharp
                places[sd] = at.xyz; // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
                pc += inst.y;
            }
            // 15 is TAPERED: count, width at the end, extent. Then the path.
            case 15u: { // taper
                let at = swept_taper(p, pc + 1u, inst.y, args.y, args.z); // taper
                p = vec3f(at.across / at.wide, at.wide); // taper
                distances[sd] = max(at.beyond, min(beyond_ends(ends, at.walked), 0.0)); // cut taper
                distances[sd] = at.beyond; // sharp taper
                slope = at.slope; // taper
                if at.joint { rim.x = 0.0; } // cut taper
                places[sd] = vec3f(at.across, at.walked); // taper uv
                paints[sd] = NO_PAINT; // taper uv
                sd++; // taper
                pc += inst.y; // taper
            } // taper
            case 16u: { // MOVE: where the origin goes
                p = select(p - args, q, (inst.x & ROTATION) != 0u);
            }
            case 17u: { p /= args.x; } // SCALE
            case 18u: { p -= clamp(p, -args, args); } // ELONGATE: half lengths
            case 19u: { p -= 2.0 * dot(p, args) * args; } // REFLECT: normal
            case 20u: { p -= 2.0 * min(dot(p, args), 0.0) * args; } // MIRROR: normal
            case 21u: { // ARRAY: count, which copy, the shape's middle. Then the step.
                // Moves the sample into the first copy's place, as seen
                // from the copy it is nearest to or from the next nearest.
                let step = data(code[pc + 1u]);
                pc += 1u;
                let t = dot(p, step) / dot(step, step) - args.z;
                let last = args.x - 1.0;
                var k = clamp(round(t), 0.0, last);
                if args.y > 0.5 { k = clamp(k + select(-1.0, 1.0, t > k), 0.0, last); }
                p -= step * k;
            }
            case 22u, 23u: { // RING around y, or around z for a profile:
                // count, which copy, the angle of the shape's middle.
                let slice = 6.2831853 / args.x;
                let flat = number == 23u;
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
            case 24u: { // OFFSET: distance, and 1 for a shell
                let d = distances[sd - 1u];
                distances[sd - 1u] = select(d, abs(d), inst.z == 1u) - args.x;
            }
            case 25u: { // SCALE_DISTANCE
                distances[sd - 1u] *= args.x;
                places[sd - 1u] *= args.x; // uv
            }
            case 26u: { distances[sd - 1u] = displaced(p, distances[sd - 1u], inst); } // displace
            case 27u: { distances[sd - 1u] = calmed(distances[sd - 1u], args.x, args.y); } // displace
            case 28u: { // SMOOTH: width, and 1 or -1 to turn each operand inside out
                // As it is a union. With both turned it is an intersection,
                // and with only the first a difference. A width below 0 is that of a
                // bevel: the plane where both distances add up to the width.
                sd--;
                let a = args.y * distances[sd - 1u];
                let b = args.z * distances[sd];
                let width = abs(args.x);
                let h = max(width - abs(a - b), 0.0);
                places[sd - 1u] = blend_uv(places[sd - 1u], places[sd], a < b, h / width); // uv
                paints[sd - 1u] = blend_paint(paints[sd - 1u], paints[sd], a < b, h / width); // uv
                distances[sd - 1u] = args.y * (min(a, b) - select(0.25 * h * (h / width), 0.5 * h, args.x < 0.0));
            }
            case 29u: { // SEED: the top of the stack once more, larger by this part of it
                distances[sd] = distances[sd - 1u] + args.x * abs(distances[sd - 1u]);
                places[sd] = vec3f(0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 30u: { // REGION: count, how far the paint fades beyond the region
                // The records ahead measure a region where the sample is, and
                // end in the NOTHING that needs to know. The surface does not.
                pc += inst.y; // distance
                distances[sd] = args.y; // uv
                places[sd] = vec3f(0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++; // uv
            }
            case 33u: { // NOTHING. At the end of a REGION how far its paint fades, and 1.
                if inst.z == 1u { // uv
                    sd--; // uv
                    share = region_share(distances[sd], args.x); // uv
                } // uv
            }
            case 34u: { // morph
                // MORPH: how much the upper operand counts, from 0 to 1
                sd--; // morph
                distances[sd - 1u] = mix(distances[sd - 1u], distances[sd], args.x); // morph
                places[sd - 1u] = mix(places[sd - 1u], places[sd], args.x); // morph uv
                let h = sqrt(2.0 * min(args.x, 1.0 - args.x)); // morph uv
                paints[sd - 1u] = blend_paint(paints[sd - 1u], paints[sd], args.x < 0.5, h); // morph uv
            } // morph
            // 35 is WIRE: count. Then the points and the arcs between them.
            case 35u: { // wire
                let at = wire(q, pc + 1u, inst.y); // wire
                distances[sd] = at.away; // wire
                places[sd] = wire_uv(q, pc + 1u, at); // wire uv
                paints[sd] = NO_PAINT; // wire uv
                sd++; // wire
                pc += inst.y; // wire
            } // wire
            case 36u: { // CHAMFER_BOX: the most that x and y, y and z, and z and x add up to // cut
                let out = abs(p) + abs(p.yzx) - args; // cut
                distances[sd - 1u] = max(distances[sd - 1u], max(out.x, max(out.y, out.z)) * 0.70710678); // cut
            } // cut
            case 37u: { // CHAMFER_CONE: m, the most of r + m y, and of m r - y // cut
                let r = length(p.xz); // cut
                let out = max(r + args.x * p.y - args.y, args.x * r - p.y - args.z); // cut
                distances[sd - 1u] = max(distances[sd - 1u], out / length(vec2f(1.0, args.x))); // cut
            } // cut
            case 38u: { // TRIM: what the next EXTRUDE does to the edges around its ends, // cut
                // as a RECTANGLE, a safety factor, and 0. For a path 3: the planes of its // cut
                // ends, and up to and from which place along it each of them counts. // cut
                rim = args.xy; // cut
                if inst.w != 0u { // cut
                    let here = vec4f(p, 1.0); // cut
                    let first = dot(here, bitcast<vec4f>(code[pc + 1u])); // cut
                    let last = dot(here, bitcast<vec4f>(code[pc + 2u])); // cut
                    ends = vec4f(first, last, bitcast<vec2f>(code[pc + 3u].xy)); // cut
                    pc += 3u; // cut
                } // cut
            } // cut
            default: { return 100.0; } // distance
            default: { return Surface(vec3f(0.0), 100.0, painted(NO_PAINT, 0.0)); } // uv
        }
        let material = (inst.x >> 6u) & 4095u; // uv
        if material != 0u { // uv
            paints[sd - 1u] = painted_part(paints[sd - 1u], f32(material - 1u), share); // uv
        } // uv
        let combine = (inst.x >> 18u) & 3u;
        if combine != 0u { // 1 union, 2 intersection, 3 difference
            sd--;
            let a = distances[sd - 1u];
            let b = select(distances[sd], -distances[sd], combine == 3u);
            if select(b > a, b < a, combine == 1u) { // uv
                places[sd - 1u] = places[sd]; // uv
                paints[sd - 1u] = paints[sd]; // uv
            } // uv
            distances[sd - 1u] = select(max(a, b), min(a, b), combine == 1u);
        }
        if (inst.x & POP) != 0u {
            sp--;
            p = positions[sp];
        }
    }
    return distances[0]; // distance
    // What nothing painted is the default material, number 0.
    return Surface(places[0], distances[0], painted(paints[0], 0.0)); // uv
}

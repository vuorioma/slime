// The interpreter. Rust makes two functions from this text, in `shader` in
// gpu.rs. distance_at leaves out every line marked uv at its end. The tracer
// and the grid sampler call it. surface_at leaves out every line marked
// distance, and also finds where on its primitive the nearest surface is.
//
// Beside each distance, surface_at keeps a place of three numbers:
//   solid    u and v, the texture coordinates, in units of length.
//   profile  the distance walked around the outline.
//   SLAB     the sample itself, which EXTRUDE puts on a wall or a cap.
// It also keeps the paint: up to four materials and the weight of each.
// A primitive has none: nothing has painted it. PAINT gives its material
// the weight that is still missing, so paint that is already there stays.
// A hard operation keeps the place and the weights of the operand that gave
// the distance. A smooth union blends the two. Lengths repeat: a texture one unit wide
// tiles along u and v, and u jumps where a turn closes.
fn distance_at(world: vec3f) -> f32 { // distance
fn surface_at(world: vec3f) -> Surface { // uv
    var p = world;
    // Rust checks both high-water marks and stack balance before upload.
    var positions: array<vec3f, STACK_SIZE>;
    var distances: array<f32, STACK_SIZE>;
    var places: array<vec3f, STACK_SIZE>; // uv
    var paints: array<mat2x4f, STACK_SIZE>; // uv
    var around = 0.0; // uv
    var sp = 0u;
    var sd = 0u;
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
            case 3u: { // SPHERE: radius
                distances[sd] = length(p) - args.x;
                places[sd] = sphere_uv(p, args.x); // uv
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
            case 17u: { // POLYGON followed by vertex records (18)
                distances[sd] = polygon(p.xy, pc + 1u, inst.y);
                places[sd] = vec3f(polygon_walk(p.xy, pc + 1u, inst.y), 0.0, 0.0); // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
                pc += inst.y;
            }
            case 19u: { // SLAB
                distances[sd] = abs(p.z) - 0.5 * args.x;
                places[sd] = p; // uv
                paints[sd] = NO_PAINT; // uv
                sd++;
            }
            case 20u: { // EXTRUDE
                sd--;
                places[sd - 1u] = extrude_uv(places[sd - 1u], places[sd].x, distances[sd - 1u], distances[sd]); // uv
                distances[sd - 1u] = corner(vec2f(distances[sd - 1u], distances[sd]));
            }
            case 21u: { // REVOLVE around Y: the radius that a turn is measured at
                around = atan2(p.x, -p.z) * args.x; // uv
                p = vec3f(length(p.xz), p.y, 0.0);
            }
            case 22u: { // SKIP: count, leave. Then a box: CENTRE and HALF_SIZE.
                // The records ahead draw a shape inside this box, and a hard
                // union will merge it into the distance on top of the stack.
                // When that distance is already nearer than the box, the
                // shape cannot change it.
                let centre = bitcast<vec3f>(code[pc + 1u].yzw);
                let half_size = bitcast<vec3f>(code[pc + 2u].yzw);
                let away = box(abs(p - centre) - half_size);
                pc += 2u;
                if away > distances[sd - 1u] {
                    // The jump either includes the UNION or stands in for
                    // the shape with the box's distance, which loses to it.
                    if inst.z == 1u {
                        distances[sd] = away;
                        places[sd] = vec3f(0.0); // uv
                        paints[sd] = NO_PAINT; // uv
                        sd++;
                    }
                    pc += inst.y;
                }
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
            case 26u: { // PAINT: the number of the material
                paints[sd - 1u] = painted(paints[sd - 1u], args.x); // uv
            }
            default: { return 100.0; } // distance
            default: { return Surface(vec3f(0.0), 100.0, painted(NO_PAINT, 0.0)); } // uv
        }
    }
    return distances[0]; // distance
    // What nothing painted is the default material, number 0.
    return Surface(places[0], distances[0], painted(paints[0], 0.0)); // uv
}

//! Bounding boxes for culling, aligned to each shape's local axes.
use super::*;

/// Half the depth given to a flat profile's box: large enough never to
/// limit a test, small enough to survive arithmetic.
pub const FLAT: f32 = 1e30;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

const AXES: [usize; 3] = [0, 1, 2];

impl Aabb {
    fn symmetric(half: [f32; 3]) -> Self {
        Self {
            min: half.map(|x| -x),
            max: half,
        }
    }
    /// A box that holds anything within `reach` of the origin.
    pub fn cube(dim: u8, reach: f32) -> Self {
        Self::symmetric([reach, reach, if dim == 2 { FLAT } else { reach }])
    }
    pub fn centre(&self) -> [f32; 3] {
        AXES.map(|i| (self.min[i] + self.max[i]) / 2.0)
    }
    pub fn half(&self) -> [f32; 3] {
        AXES.map(|i| (self.max[i] - self.min[i]) / 2.0)
    }
    pub fn grow(self, by: f32) -> Self {
        Self {
            min: self.min.map(|x| x - by),
            max: self.max.map(|x| x + by),
        }
    }
    pub fn join(self, other: Self) -> Self {
        Self {
            min: AXES.map(|i| self.min[i].min(other.min[i])),
            max: AXES.map(|i| self.max[i].max(other.max[i])),
        }
    }
    /// Volume of a solid's box, area of a profile's.
    pub fn size(&self, dim: u8) -> f32 {
        self.half()[..dim as usize].iter().product()
    }
    /// In proportion to the surface of a solid's box, or the outline of a
    /// profile's: how likely a passing ray comes near it.
    pub fn surface(&self, dim: u8) -> f32 {
        let [x, y, z] = self.half();
        if dim == 2 {
            x + y
        } else {
            x * y + y * z + z * x
        }
    }
    /// How far the box reaches from the z axis.
    pub fn reach(&self) -> f32 {
        let side = |i: usize| self.min[i].abs().max(self.max[i].abs());
        side(0).hypot(side(1))
    }
    /// How far the box reaches along a direction, lowest and highest. A
    /// profile's box is endless along z, where a direction for it is zero.
    pub fn along(&self, direction: [f32; 3]) -> [f32; 2] {
        let mut ends = [0.0; 2];
        for i in AXES.into_iter().filter(|i| direction[*i] != 0.0) {
            let (a, b) = (self.min[i] * direction[i], self.max[i] * direction[i]);
            ends = [ends[0] + a.min(b), ends[1] + a.max(b)];
        }
        ends
    }
    pub fn corners(&self) -> [[f32; 3]; 8] {
        let pick = |n: usize, i: usize| {
            if n >> i & 1 == 0 {
                self.min[i]
            } else {
                self.max[i]
            }
        };
        [0, 1, 2, 3, 4, 5, 6, 7].map(|n| AXES.map(|i| pick(n, i)))
    }
    fn around(points: impl Iterator<Item = [f32; 3]>) -> Self {
        let none = Self {
            min: [f32::MAX; 3],
            max: [f32::MIN; 3],
        };
        points.fold(none, |all, p| all.join(Self { min: p, max: p }))
    }
}

/// The pieces of a POLYGON or a STROKE: where each starts, and the corner
/// that it ends in. A stroke has none that ends in its first corner, so that
/// one stands for itself.
fn pieces<'a>(
    op: &Instruction,
    points: &'a [Instruction],
) -> impl Iterator<Item = ([f32; 2], curve::Knot)> + 'a {
    let knot = |p: &Instruction| [number(p, 1), number(p, 2), number(p, 3)];
    let before = if op[0] == STROKE { 0 } else { points.len() - 1 };
    let mut from = knot(&points[before]);
    points.iter().map(move |p| {
        let to = knot(p);
        let piece = ([from[0], from[1]], to);
        from = to;
        piece
    })
}

fn number(op: &Instruction, i: usize) -> f32 {
    f32::from_bits(op[i])
}

/// Turns the pair by `angle`, the same way as `turn` in the shader.
fn turn(a: f32, b: f32, angle: f32) -> (f32, f32) {
    let (s, c) = angle.sin_cos();
    (c * a - s * b, c * b + s * a)
}

/// Where a ROTATE by these angles puts a local point in its parent's space.
/// The shader runs the three turns backwards to bring a sample into local
/// space.
pub fn rotated(q: [f32; 3], angles: [f32; 3]) -> [f32; 3] {
    let (y, z) = turn(q[1], q[2], angles[0]);
    let (z, x) = turn(z, q[0], angles[1]);
    let (x, y) = turn(x, y, angles[2]);
    [x, y, z]
}

/// The mirror image of a point across the plane through the origin with
/// this normal.
pub fn reflected(p: [f32; 3], normal: [f32; 3]) -> [f32; 3] {
    let off: f32 = AXES.iter().map(|i| p[*i] * normal[*i]).sum();
    AXES.map(|i| p[i] - 2.0 * off * normal[i])
}

/// How far from the z axis any surface in a profile is, also one that is cut
/// away or only cuts.
pub fn extent(kind: &Kind) -> f32 {
    let n = number;
    let size = |op: &Instruction| n(op, 1).hypot(n(op, 2));
    match kind {
        Kind::Leaf(op) if op[0] == CIRCLE => n(op, 1),
        Kind::Leaf(_) | Kind::Points(..) => of(2, 0.0, kind, true).reach(),
        Kind::Transform(op, s) => match op[0] {
            TRANSLATE | ELONGATE => s.extent + size(op),
            SCALE => s.extent * n(op, 1),
            _ => s.extent,
        },
        Kind::Modifier(op, s) => match op[0] {
            OFFSET => s.extent + n(op, 1).abs(),
            SHELL => s.extent + n(op, 1) / 2.0,
            _ => s.extent,
        },
        Kind::Copies(fold, s) if fold[0][0] == ARRAY => {
            s.extent + (n(&fold[0], 1) - 1.0) * size(&fold[1])
        }
        Kind::Extrude(_, s) | Kind::Sweep(_, _, s) | Kind::Copies(_, s) => s.extent,
        Kind::Region(_, _, s) => s.extent,
        Kind::Fold(op, shapes) => {
            let blend = if blends(op) && op[0] != MORPH {
                n(op, 1)
            } else {
                0.0
            };
            shapes.iter().map(|s| s.extent).fold(0.0, f32::max) + blend
        }
    }
}

/// The box around `kind`. `radius` is the reach that construction worked
/// out, used where nothing better is known.
///
/// There are two. The `tight` one holds the surface and no more than it can
/// help. The other is never farther from a sample than the distance that the
/// shape itself gives there. They differ where shapes intersect: a sample can
/// be nearer to each of two shapes than to their overlap.
pub fn of(dim: u8, radius: f32, kind: &Kind, tight: bool) -> Aabb {
    let bound = |s: &Shape| s.boxed(tight);
    let n = number;
    let loose = Aabb::cube(dim, radius);
    match kind {
        Kind::Leaf(op) => match op[0] {
            BOX => Aabb::symmetric([n(op, 1), n(op, 2), n(op, 3)]),
            RECTANGLE => Aabb::symmetric([n(op, 1), n(op, 2), FLAT]),
            SPHERE | CIRCLE => Aabb::cube(dim, n(op, 1)),
            CYLINDER => Aabb::symmetric([n(op, 1), n(op, 2), n(op, 1)]),
            CONE => {
                let r = n(op, 1).max(n(op, 2));
                Aabb::symmetric([r, n(op, 3), r])
            }
            TORUS => {
                let r = n(op, 1) + n(op, 2);
                Aabb::symmetric([r, n(op, 2), r])
            }
            _ => loose,
        },
        Kind::Points(op, points) if op[0] == WIRE => {
            let balls = wire::balls(points).into_iter();
            let boxes = balls.map(|(at, r)| Aabb { min: at, max: at }.grow(r));
            boxes.reduce(Aabb::join).unwrap_or(loose)
        }
        Kind::Points(op, points) => {
            let flat = pieces(op, points).map(|(a, b)| {
                let [x, y] = [[1.0, 0.0], [0.0, 1.0]].map(|way| curve::reach(a, b, way));
                Aabb {
                    min: [x[0], y[0], 0.0],
                    max: [x[1], y[1], 0.0],
                }
            });
            let flat = flat.reduce(Aabb::join).unwrap_or(loose);
            let flat = flat.grow(if op[0] == STROKE { n(op, 2) } else { 0.0 });
            Aabb {
                min: [flat.min[0], flat.min[1], -FLAT],
                max: [flat.max[0], flat.max[1], FLAT],
            }
        }
        Kind::Transform(op, s) => {
            let inner = bound(s);
            match op[0] {
                TRANSLATE => Aabb {
                    min: AXES.map(|i| inner.min[i] + n(op, 1 + i)),
                    max: AXES.map(|i| inner.max[i] + n(op, 1 + i)),
                },
                SCALE => Aabb {
                    min: inner.min.map(|x| x * n(op, 1)),
                    max: inner.max.map(|x| x * n(op, 1)),
                },
                // A part that does not reach the origin only moves, but the
                // box starts there, or it would be farther than the part.
                ELONGATE => Aabb {
                    min: AXES.map(|i| inner.min[i] - n(op, 1 + i)),
                    max: AXES.map(|i| inner.max[i] + n(op, 1 + i)),
                },
                // A box around a turned box is loose, and one more around that is
                // looser. This looks at the parts where they end up.
                ROTATE | REFLECT | MIRROR => {
                    let turned = Placement::WORLD.child(op);
                    let image = placed(s, &turned, tight, &mut 512);
                    if op[0] == MIRROR {
                        inner.join(image)
                    } else {
                        image
                    }
                }
                REVOLVE => {
                    let reach = inner.min[0].abs().max(inner.max[0].abs());
                    Aabb {
                        min: [-reach, inner.min[1], -reach],
                        max: [reach, inner.max[1], reach],
                    }
                }
                _ => loose,
            }
        }
        Kind::Modifier(op, s) => match op[0] {
            OFFSET => bound(s).grow(n(op, 1).max(0.0)),
            SHELL => bound(s).grow(n(op, 1) / 2.0),
            PAINT | CHAMFER_BOX | CHAMFER_CONE | TRIM => bound(s),
            DISPLACE if tight => bound(s).grow(n(op, 2)),
            // How far the shape is says little about the distance, so no box
            // is sure to be nearer.
            DISPLACE => Aabb::cube(3, FLAT),
            _ => loose,
        },
        Kind::Region(_, _, s) => bound(s),
        Kind::Sweep(op, path, s) => {
            // The profile's own reach, and more at a corner: there the two
            // sides meet in a mitre, which sticks out farther.
            let point = |i: usize| [1, 2, 3].map(|k| n(&path[i], k));
            let ends = (path.len() - 1) / 2;
            let direction = |i: usize| {
                let (a, b) = (point(2 * i), point(2 * i + 2));
                let v = AXES.map(|k| b[k] - a[k]);
                let size = v[0].hypot(v[1]).hypot(v[2]);
                v.map(|x| x / size)
            };
            let mut stretch = 1.0f32;
            for i in 0..ends {
                let (u, v) = (direction(i), direction((i + 1) % ends));
                let cosine: f32 = AXES.iter().map(|k| u[*k] * v[*k]).sum();
                // An open path has no corner between its ends.
                if i + 1 < ends || point(0) == point(2 * ends) {
                    stretch = stretch.max(1.0 / ((1.0 + cosine) / 2.0).max(1e-4).sqrt());
                }
            }
            let reach = bound(s).reach() * stretch;
            if op[0] != TAPERED {
                let line = Aabb::around((0..=ends).map(|i| point(2 * i)));
                return line.grow(reach);
            }
            // Each point has the width that the path has there.
            let around = widths(op, path).into_iter().enumerate().map(|(i, wide)| {
                let at = point(2 * i);
                Aabb { min: at, max: at }.grow(reach * wide)
            });
            around.reduce(Aabb::join).unwrap_or(loose)
        }
        Kind::Copies(fold, s) if fold[0][0] != ARRAY => {
            let count = n(&fold[0], 1);
            let flat = fold[0][0] == RING_FLAT;
            if count <= 64.0 {
                let copies = (0..count as u32).map(|k| {
                    let op = ring_turn(k, count, flat);
                    placed(s, &Placement::WORLD.child(&op), tight, &mut 128)
                });
                return copies.reduce(Aabb::join).unwrap_or(loose);
            }
            let other = if flat { 1 } else { 2 };
            let inner = bound(s);
            let side = |i: usize| inner.min[i].abs().max(inner.max[i].abs());
            let reach = side(0).hypot(side(other));
            let mut all = inner;
            for i in [0, other] {
                (all.min[i], all.max[i]) = (-reach, reach);
            }
            all
        }
        Kind::Copies(fold, s) => {
            let (fold, step) = (&fold[0], &fold[1]);
            let inner = bound(s);
            // From the first copy to the last.
            let last = n(fold, 1) - 1.0;
            let moved = Aabb {
                min: AXES.map(|i| inner.min[i] + last * n(step, 1 + i)),
                max: AXES.map(|i| inner.max[i] + last * n(step, 1 + i)),
            };
            inner.join(moved)
        }
        Kind::Extrude(slab, s) => {
            let (mut inner, half) = (bound(s), n(slab, 1) / 2.0);
            // A taper scales the profile around its origin, more at one end.
            if slab[3] != 0 {
                let ends = [-half, half].map(|z| n(slab, 3) + n(slab, 2) * z);
                let scaled = |x: f32| ends.map(|width| x * width);
                inner.min = inner.min.map(|x| scaled(x)[0].min(scaled(x)[1]));
                inner.max = inner.max.map(|x| scaled(x)[0].max(scaled(x)[1]));
            }
            Aabb {
                min: [inner.min[0], inner.min[1], -half],
                max: [inner.max[0], inner.max[1], half],
            }
        }
        Kind::Fold(op, ss) => {
            let mut boxes = ss.iter().map(bound);
            let all = |boxes: &mut dyn Iterator<Item = Aabb>| boxes.reduce(Aabb::join);
            let whole = match op[0] {
                // What is in a morph is in one of its shapes.
                UNION | MORPH => all(&mut boxes),
                SMOOTH => all(&mut boxes).map(|b| b.grow(n(op, 1) * bulge(ss.len(), bevels(op)))),
                DIFFERENCE => boxes.next(),
                _ => overlap(boxes, dim, tight),
            };
            whole.unwrap_or(loose)
        }
    }
}

/// How far a smooth union of this many shapes can bulge past them all, as a
/// part of its width. Two add a quarter, or a half with a bevel. Each one more
/// adds to the bulge of those before it, most where all of them are equally
/// far away.
pub fn bulge(shapes: usize, bevel: bool) -> f32 {
    (1..shapes).fold(0.0, |b: f32, _| {
        let left = 1.0 - b;
        b + if bevel { 0.5 * left } else { 0.25 * left * left }
    })
}

/// The box of an intersection from those of its shapes: what they share, or
/// where that may be too far away, the smallest of them.
fn overlap(boxes: impl Iterator<Item = Aabb> + Clone, dim: u8, tight: bool) -> Option<Aabb> {
    let smallest = boxes
        .clone()
        .min_by(|a, b| a.size(dim).total_cmp(&b.size(dim)))?;
    let shared = boxes.reduce(|a, b| Aabb {
        min: AXES.map(|i| a.min[i].max(b.min[i])),
        max: AXES.map(|i| a.max[i].min(b.max[i])),
    })?;
    // Shapes that do not meet leave nothing, which has no box.
    let some = AXES.iter().all(|i| shared.min[*i] < shared.max[*i]);
    Some(if tight && some { shared } else { smallest })
}

/// What turns the first copy of a ring to where copy `k` is.
pub fn ring_turn(k: u32, count: f32, flat: bool) -> Instruction {
    let angle = std::f32::consts::TAU * k as f32 / count;
    let turn = if flat {
        [0.0, 0.0, angle]
    } else {
        [0.0, angle, 0.0]
    };
    instruction(ROTATE, &turn)
}

/// The box, on the world's axes, around a shape that is placed there. It
/// goes down to the shape's parts, and looks at no more than `budget` of
/// them. After that it takes the box that a part already has.
pub fn placed(s: &Shape, at: &Placement, tight: bool, budget: &mut usize) -> Aabb {
    let n = number;
    let row = |i: usize| [at.m[0][i], at.m[1][i], at.m[2][i]];
    let size = |v: [f32; 3]| v[0].hypot(v[1]).hypot(v[2]);
    // From the middle of something and how far it goes along each axis.
    let around = |middle: [f32; 3], reach: &dyn Fn([f32; 3]) -> f32| {
        let moved = at.direction(middle);
        let reach = AXES.map(|i| reach(row(i)));
        Aabb {
            min: AXES.map(|i| moved[i] + at.t[i] - reach[i]),
            max: AXES.map(|i| moved[i] + at.t[i] + reach[i]),
        }
    };
    let boxed = |half: [f32; 3]| {
        move |r: [f32; 3]| -> f32 { AXES.iter().map(|i| r[*i].abs() * half[*i]).sum() }
    };
    let own = s.boxed(tight);
    let whole = around(own.centre(), &boxed(own.half()));
    if *budget == 0 {
        return whole;
    }
    *budget -= 1;
    // What a cone reaches, or a cylinder when both radii are the same.
    let round = |low: f32, high: f32, bottom: f32, top: f32| {
        let rim = |y: f32, radius: f32| around([0.0, y, 0.0], &|r| radius * r[0].hypot(r[2]));
        rim(low, bottom).join(rim(high, top))
    };
    let mut down = |s: &Shape, at: &Placement| placed(s, at, tight, budget);
    let found = match &s.kind {
        Kind::Leaf(op) => match op[0] {
            SPHERE => around([0.0; 3], &|r| n(op, 1) * size(r)),
            CIRCLE => around([0.0; 3], &|r| {
                n(op, 1) * r[0].hypot(r[1]) + r[2].abs() * FLAT
            }),
            CYLINDER => round(-n(op, 2), n(op, 2), n(op, 1), n(op, 1)),
            CONE => round(-n(op, 3), n(op, 3), n(op, 1), n(op, 2)),
            TORUS => around([0.0; 3], &|r| {
                n(op, 1) * r[0].hypot(r[2]) + n(op, 2) * size(r)
            }),
            _ => return whole,
        },
        Kind::Points(op, points) if op[0] == WIRE => {
            let balls = wire::balls(points).into_iter();
            let boxes = balls.map(|(ball, radius)| around(ball, &|r| radius * size(r)));
            boxes.reduce(Aabb::join).unwrap_or(whole)
        }
        Kind::Points(op, points) => {
            let wide = if op[0] == STROKE { n(op, 2) } else { 0.0 };
            let piece = |(a, b): ([f32; 2], curve::Knot)| {
                let ends = AXES.map(|i| {
                    let r = row(i);
                    let [low, high] = curve::reach(a, b, [r[0], r[1]]);
                    let more = wide * r[0].hypot(r[1]) + r[2].abs() * FLAT;
                    [at.t[i] + low - more, at.t[i] + high + more]
                });
                Aabb {
                    min: ends.map(|x| x[0]),
                    max: ends.map(|x| x[1]),
                }
            };
            let pieces = pieces(op, points).map(piece);
            pieces.reduce(Aabb::join).unwrap_or(whole)
        }
        Kind::Transform(op, child) => match op[0] {
            TRANSLATE | ROTATE | REFLECT => down(child, &at.child(op)),
            SCALE if s.dim == 3 => down(child, &at.child(op)),
            MIRROR => {
                let image = down(child, &at.child(op));
                down(child, at).join(image)
            }
            ELONGATE => {
                let inner = down(child, at);
                let more = AXES.map(|i| boxed([n(op, 1), n(op, 2), n(op, 3)])(row(i)));
                Aabb {
                    min: AXES.map(|i| inner.min[i] - more[i]),
                    max: AXES.map(|i| inner.max[i] + more[i]),
                }
            }
            REVOLVE => {
                let profile = child.boxed(tight);
                let far = profile.min[0].abs().max(profile.max[0].abs());
                round(profile.min[1], profile.max[1], far, far)
            }
            _ => return whole,
        },
        Kind::Modifier(op, _) if op[0] == DISPLACE && !tight => return whole,
        Kind::Modifier(op, child) => {
            let by = match op[0] {
                OFFSET => n(op, 1).max(0.0),
                SHELL => n(op, 1) / 2.0,
                DISPLACE => n(op, 2),
                _ => 0.0,
            };
            // As much along each axis as a ball of that size.
            let more = AXES.map(|i| by * size(row(i)));
            let inner = down(child, at);
            Aabb {
                min: AXES.map(|i| inner.min[i] - more[i]),
                max: AXES.map(|i| inner.max[i] + more[i]),
            }
        }
        Kind::Region(_, _, child) => down(child, at),
        Kind::Copies(fold, child) if fold[0][0] == ARRAY => {
            let last = n(&fold[0], 1) - 1.0;
            let step = [1, 2, 3].map(|i| n(&fold[1], i) * last);
            let far = at.child(&instruction(TRANSLATE, &step));
            let end = down(child, &far);
            down(child, at).join(end)
        }
        Kind::Fold(op, shapes) => {
            let parts: Vec<Aabb> = shapes
                .iter()
                .take(if op[0] == DIFFERENCE { 1 } else { shapes.len() })
                .map(|s| down(s, at))
                .collect();
            let blend = match op[0] {
                SMOOTH => n(op, 1) * bulge(shapes.len(), bevels(op)),
                _ => 0.0,
            };
            let more = AXES.map(|i| blend * size(row(i)));
            let all = if op[0] == INTERSECTION {
                overlap(parts.into_iter(), s.dim, tight)
            } else {
                parts.into_iter().reduce(Aabb::join)
            };
            all.map_or(whole, |b| Aabb {
                min: AXES.map(|i| b.min[i] - more[i]),
                max: AXES.map(|i| b.max[i] + more[i]),
            })
        }
        Kind::Copies(fold, child) => {
            let count = n(&fold[0], 1);
            if count > 64.0 {
                return whole;
            }
            let flat = fold[0][0] == RING_FLAT;
            let copies =
                (0..count as u32).map(|k| down(child, &at.child(&ring_turn(k, count, flat))));
            copies.reduce(Aabb::join).unwrap_or(whole)
        }
        Kind::Extrude(..) | Kind::Sweep(..) => return whole,
    };
    // Both hold the shape.
    overlap([found, whole].into_iter(), 3, tight).unwrap_or(whole)
}

/// Where a shape's local space sits in the world: world = m * local + t.
#[derive(Clone, Copy)]
pub struct Placement {
    /// Columns: the images of the local axes.
    m: [[f32; 3]; 3],
    pub t: [f32; 3],
}

impl Placement {
    pub const WORLD: Self = Self {
        m: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        t: [0.; 3],
    };
    pub fn direction(&self, v: [f32; 3]) -> [f32; 3] {
        AXES.map(|row| AXES.iter().map(|col| self.m[*col][row] * v[*col]).sum())
    }
    /// How far a box with this half size reaches along the world's axes.
    pub fn reach(&self, half: [f32; 3]) -> [f32; 3] {
        AXES.map(|row| {
            let sides = AXES.iter().map(|col| self.m[*col][row].abs() * half[*col]);
            sides.sum()
        })
    }
    /// The placement of what is inside this ROTATE, TRANSLATE or SCALE, or the
    /// mirror image that a REFLECT or MIRROR adds.
    pub fn child(&self, op: &Instruction) -> Self {
        if !matches!(op[0], REFLECT | MIRROR) {
            return self.under(op).unwrap_or(*self);
        }
        let normal = [1, 2, 3].map(|i| number(op, i));
        let unit = |i: usize| AXES.map(|j| (i == j) as u8 as f32);
        Self {
            m: AXES.map(|i| self.direction(reflected(unit(i), normal))),
            t: self.t,
        }
    }
    /// The box as the Box view draws it: a centre and three half axes.
    /// `level` rides along with the centre and picks the colour.
    pub fn outline(&self, b: &Aabb, level: u32) -> [[f32; 4]; 4] {
        let (c, half) = (self.direction(b.centre()), b.half());
        let row = |v: [f32; 3]| [v[0], v[1], v[2], 0.0];
        let axis = |i: usize| row(self.m[i].map(|x| x * half[i]));
        let [x, y, z] = AXES.map(|i| c[i] + self.t[i]);
        [[x, y, z, level as f32], axis(0), axis(1), axis(2)]
    }
    /// The placement of a transform's child, or None for a transform that
    /// does not keep straight lines straight.
    pub fn under(&self, op: &Instruction) -> Option<Self> {
        let v = [1, 2, 3].map(|i| number(op, i));
        let mut next = *self;
        match op[0] {
            TRANSLATE => {
                let moved = self.direction(v);
                next.t = AXES.map(|i| self.t[i] + moved[i]);
            }
            SCALE => next.m = self.m.map(|col| col.map(|x| x * v[0])),
            ROTATE => {
                let unit = |i: usize| AXES.map(|j| (i == j) as u8 as f32);
                next.m = AXES.map(|i| self.direction(rotated(unit(i), v)));
            }
            // The half that is not a mirror image.
            MIRROR => {}
            _ => return None,
        }
        Some(next)
    }
}

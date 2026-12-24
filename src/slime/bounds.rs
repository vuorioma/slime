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
    fn map(&self, place: impl Fn([f32; 3]) -> [f32; 3]) -> Self {
        Self::around(self.corners().into_iter().map(place))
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

/// The box around `kind`. `radius` is the reach that construction worked
/// out, used where nothing better is known.
pub fn of(dim: u8, radius: f32, kind: &Kind) -> Aabb {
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
            CAPSULE => Aabb::symmetric([n(op, 1), n(op, 1) + n(op, 2), n(op, 1)]),
            _ => loose,
        },
        Kind::Points(op, points) => {
            let flat = Aabb::around(points.iter().map(|p| [n(p, 1), n(p, 2), 0.0]));
            let flat = flat.grow(if op[0] == STROKE { n(op, 2) } else { 0.0 });
            Aabb {
                min: [flat.min[0], flat.min[1], -FLAT],
                max: [flat.max[0], flat.max[1], FLAT],
            }
        }
        Kind::Transform(op, s) => {
            let inner = s.bound;
            match op[0] {
                TRANSLATE => Aabb {
                    min: AXES.map(|i| inner.min[i] + n(op, 1 + i)),
                    max: AXES.map(|i| inner.max[i] + n(op, 1 + i)),
                },
                SCALE => Aabb {
                    min: inner.min.map(|x| x * n(op, 1)),
                    max: inner.max.map(|x| x * n(op, 1)),
                },
                ROTATE => {
                    let angles = [n(op, 1), n(op, 2), n(op, 3)];
                    inner.map(|c| rotated(c, angles))
                }
                REFLECT | MIRROR => {
                    let image = inner.map(|c| reflected(c, [n(op, 1), n(op, 2), n(op, 3)]));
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
            OFFSET => s.bound.grow(n(op, 1).max(0.0)),
            SHELL => s.bound.grow(n(op, 1) / 2.0),
            PAINT => s.bound,
            _ => loose,
        },
        Kind::Sweep(_, path, s) => {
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
            let line = Aabb::around((0..=ends).map(|i| point(2 * i)));
            line.grow(s.bound.reach() * stretch)
        }
        Kind::Copies(fold, s) if fold[0][0] != ARRAY => {
            let count = n(&fold[0], 1);
            let flat = fold[0][0] == RING_FLAT;
            if count <= 64.0 {
                let copies = (0..count as u32).map(|k| {
                    let angle = std::f32::consts::TAU * k as f32 / count;
                    let turn = if flat {
                        [0.0, 0.0, angle]
                    } else {
                        [0.0, angle, 0.0]
                    };
                    s.bound.map(|c| rotated(c, turn))
                });
                return copies.reduce(Aabb::join).unwrap_or(loose);
            }
            let other = if flat { 1 } else { 2 };
            let side = |i: usize| s.bound.min[i].abs().max(s.bound.max[i].abs());
            let reach = side(0).hypot(side(other));
            let mut all = s.bound;
            for i in [0, other] {
                (all.min[i], all.max[i]) = (-reach, reach);
            }
            all
        }
        Kind::Copies(fold, s) => {
            let (fold, step) = (&fold[0], &fold[1]);
            // From the first copy to the last.
            let last = n(fold, 1) - 1.0;
            let moved = Aabb {
                min: AXES.map(|i| s.bound.min[i] + last * n(step, 1 + i)),
                max: AXES.map(|i| s.bound.max[i] + last * n(step, 1 + i)),
            };
            s.bound.join(moved)
        }
        Kind::Extrude(slab, s) => {
            let (inner, half) = (s.bound, n(slab, 1) / 2.0);
            Aabb {
                min: [inner.min[0], inner.min[1], -half],
                max: [inner.max[0], inner.max[1], half],
            }
        }
        Kind::Fold(op, ss) => {
            let mut boxes = ss.iter().map(|s| s.bound);
            let all = |boxes: &mut dyn Iterator<Item = Aabb>| boxes.reduce(Aabb::join);
            let bound = match op[0] {
                UNION => all(&mut boxes),
                // A blend bulges past both operands by at most a quarter of its width.
                SMOOTH => all(&mut boxes).map(|b| b.grow(n(op, 1) / 4.0)),
                DIFFERENCE => boxes.next(),
                // The overlap of the boxes would be tighter, but a sample can be
                // nearer to two operands than to their overlap, and SKIP needs
                // the distance to the box never to exceed the operand's own.
                _ => boxes.min_by(|a, b| a.size(dim).total_cmp(&b.size(dim))),
            };
            bound.unwrap_or(loose)
        }
    }
}

/// Where a shape's local space sits in the world: world = m * local + t.
#[derive(Clone, Copy)]
pub struct Placement {
    /// Columns: the images of the local axes.
    m: [[f32; 3]; 3],
    t: [f32; 3],
}

impl Placement {
    pub const WORLD: Self = Self {
        m: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        t: [0.; 3],
    };
    fn direction(&self, v: [f32; 3]) -> [f32; 3] {
        AXES.map(|row| AXES.iter().map(|col| self.m[*col][row] * v[*col]).sum())
    }
    /// The box as the sphere tracer draws it: a centre and three half axes.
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

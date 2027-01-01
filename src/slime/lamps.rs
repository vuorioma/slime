//! Lamps: the boxes around what a model has in a material with emission. The
//! render mode aims rays at them. A lamp that is missing here, or a box that is
//! too large, only makes its pictures noisier.
use super::*;

/// The most lamps that rays are aimed at. Each point looks at all of them.
const MOST: usize = 256;
/// Of more copies than this, one box holds all.
const MOST_COPIES: f32 = 256.0;
/// Where the search gives up on more.
const ENOUGH: usize = 4096;

/// A box around something that glows.
#[derive(Clone, Copy)]
struct Lamp {
    centre: [f32; 3],
    /// From there to the middle of three of its sides.
    sides: [[f32; 3]; 3],
    /// Its material.
    slot: usize,
}

impl Lamp {
    fn new(b: &Aabb, slot: usize) -> Self {
        let half = b.half();
        let side = |i: usize| [0, 1, 2].map(|j| if i == j { half[i] } else { 0.0 });
        Self {
            centre: b.centre(),
            sides: [0, 1, 2].map(side),
            slot,
        }
    }
    fn moved(self, at: &Placement) -> Self {
        let centre = at.direction(self.centre);
        Self {
            centre: [0, 1, 2].map(|i| centre[i] + at.t[i]),
            sides: self.sides.map(|side| at.direction(side)),
            ..self
        }
    }
    /// A box on the axes around it, `more` larger on each side, and only what
    /// lies in `bound`. None if nothing does.
    fn within(&self, more: [f32; 3], bound: &Aabb) -> Option<Aabb> {
        let half = [0, 1, 2].map(|i| more[i] + self.sides.iter().map(|s| s[i].abs()).sum::<f32>());
        let b = Aabb {
            min: [0, 1, 2].map(|i| (self.centre[i] - half[i]).max(bound.min[i])),
            max: [0, 1, 2].map(|i| (self.centre[i] + half[i]).min(bound.max[i])),
        };
        (0..3).all(|i| b.min[i] <= b.max[i]).then_some(b)
    }
    fn surface(&self) -> f32 {
        let [x, y, z] = self.sides.map(|[x, y, z]| x.hypot(y).hypot(z));
        x * y + y * z + z * x
    }
}

struct Search<'a> {
    materials: &'a [Material],
    /// Whether there is a glowing paint in a shape.
    known: HashMap<*const Node, bool>,
}

fn slot(paint: &Instruction) -> usize {
    f32::from_bits(paint[1]) as usize
}

impl Search<'_> {
    fn glows(&self, slot: usize) -> bool {
        self.materials[slot].emission != [0.0; 3]
    }

    fn holds(&mut self, shape: &Shape) -> bool {
        if let Some(known) = self.known.get(&Rc::as_ptr(shape)) {
            return *known;
        }
        let holds = match &shape.kind {
            Kind::Modifier(op, s) => (op[0] == PAINT && self.glows(slot(op))) || self.holds(s),
            Kind::Region(op, _, s) => self.glows(slot(op)) || self.holds(s),
            Kind::Transform(_, s) | Kind::Copies(_, s) => self.holds(s),
            Kind::Fold(_, shapes) => shapes.iter().any(|s| self.holds(s)),
            // What these are made of is flat, and has no paint.
            Kind::Leaf(_) | Kind::Points(..) | Kind::Extrude(..) | Kind::Sweep(..) => false,
        };
        self.known.insert(Rc::as_ptr(shape), holds);
        holds
    }

    /// The lamps in a shape, on its own axes. `paint` is the material of what
    /// has no paint of its own there.
    fn lamps(&mut self, shape: &Shape, paint: usize) -> Vec<Lamp> {
        let glows = self.glows(paint);
        if !glows && !self.holds(shape) {
            return Vec::new();
        }
        let whole = || vec![Lamp::new(&shape.bound, paint)];
        let mut found = match &shape.kind {
            Kind::Modifier(op, s) if op[0] == PAINT => self.lamps(s, slot(op)),
            Kind::Region(op, region, s) => {
                let mut found = self.lamps(s, paint);
                if self.glows(slot(op)) {
                    let part = Lamp::new(&region.bound, slot(op)).within([0.0; 3], &s.bound);
                    found.extend(part.map(|b| Lamp::new(&b, slot(op))));
                }
                found
            }
            Kind::Fold(op, shapes) if op[0] == UNION => {
                shapes.iter().flat_map(|s| self.lamps(s, paint)).collect()
            }
            Kind::Transform(op, s) if op[0] != ELONGATE => {
                let inner = self.lamps(s, paint);
                let at = Placement::WORLD.child(op);
                let moved = inner.iter().map(|lamp| lamp.moved(&at));
                // A MIRROR is the shape and its image.
                let own = inner.iter().filter(|_| op[0] == MIRROR).copied();
                own.chain(moved).collect()
            }
            Kind::Copies(fold, s) => {
                let count = f32::from_bits(fold[0][1]);
                let inner = self.lamps(s, paint);
                if count > MOST_COPIES {
                    let slot = inner.first().map_or(paint, |lamp| lamp.slot);
                    vec![Lamp::new(&shape.bound, slot)]
                } else {
                    let turn = |k: u32| {
                        if fold[0][0] == ARRAY {
                            let step = [1, 2, 3].map(|i| f32::from_bits(fold[1][i]) * k as f32);
                            instruction(TRANSLATE, &step)
                        } else {
                            bounds::ring_turn(k, count, false)
                        }
                    };
                    let copies = (0..count as u32).map(|k| Placement::WORLD.child(&turn(k)));
                    copies
                        .flat_map(|at| inner.iter().map(move |lamp| lamp.moved(&at)))
                        .take(ENOUGH)
                        .collect()
                }
            }
            _ if glows => whole(),
            // A cutter can be far larger than the cut that it paints.
            Kind::Fold(_, shapes) => {
                let inner: Vec<Lamp> = shapes.iter().flat_map(|s| self.lamps(s, paint)).collect();
                let cut = inner.into_iter().filter_map(|lamp| {
                    let less = Lamp::new(&lamp.within([0.0; 3], &shape.bound)?, lamp.slot);
                    Some(if less.surface() < 0.7 * lamp.surface() {
                        less
                    } else {
                        lamp
                    })
                });
                cut.collect()
            }
            Kind::Modifier(op, s) | Kind::Transform(op, s) => {
                let more = match op[0] {
                    ELONGATE => [1, 2, 3].map(|i| f32::from_bits(op[i]).abs()),
                    DISPLACE => [f32::from_bits(op[2]).abs(); 3],
                    _ => [f32::from_bits(op[1]).abs(); 3],
                };
                let inner = self.lamps(s, paint);
                let grown = inner.iter().filter_map(|lamp| {
                    Some(Lamp::new(&lamp.within(more, &shape.bound)?, lamp.slot))
                });
                grown.collect()
            }
            Kind::Leaf(_) | Kind::Points(..) | Kind::Extrude(..) | Kind::Sweep(..) => Vec::new(),
        };
        found.truncate(ENOUGH);
        found
    }
}

/// The lamps of a model as path.wgsl reads them, those that give the most light first: the
/// centre and how much light it gives, and then for each side of the box its direction
/// and how far away it is.
pub(super) fn find(shape: &Shape, materials: &[Material]) -> Vec<[[f32; 4]; 4]> {
    let mut search = Search {
        materials,
        known: HashMap::new(),
    };
    let mut lamps: Vec<[[f32; 4]; 4]> = Vec::new();
    for lamp in search.lamps(shape, 0) {
        let lengths = lamp.sides.map(|[x, y, z]| x.hypot(y).hypot(z));
        // Flat to nothing along an axis, it has no direction there.
        if !lengths
            .iter()
            .all(|length| *length > 0.0 && length.is_finite())
        {
            continue;
        }
        let [r, g, b] = materials[lamp.slot].emission;
        let power = (r + g + b) / 3.0 * lamp.surface();
        let [x, y, z] = lamp.centre;
        let side = |i: usize| {
            let [x, y, z] = lamp.sides[i].map(|x| x / lengths[i]);
            // A little wider, so that no surface lies on it.
            [x, y, z, lengths[i] * 1.001 + 1e-4]
        };
        lamps.push([[x, y, z, power], side(0), side(1), side(2)]);
    }
    sort(&mut lamps);
    lamps
}

/// Those that give the most light first, and no more than rays are aimed at.
pub(super) fn sort(lamps: &mut Vec<[[f32; 4]; 4]>) {
    lamps.sort_by(|a, b| b[0][3].total_cmp(&a[0][3]));
    lamps.truncate(MOST);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The centre and the half size of each lamp, to a hundredth.
    fn lamps(shape: &str) -> Vec<[[i32; 3]; 2]> {
        let source = format!(
            "(def lit (material :emission [2 2 2])) (def dull (material)) (defn f [] {shape})"
        );
        let mut program = encode_with(&source, "f", &[], Path::new("")).unwrap();
        program.light().unwrap();
        let near = |x: f32| (x * 100.0).round() as i32;
        let mut found: Vec<_> = program
            .lamps
            .iter()
            .map(|[at, a, b, c]| {
                [
                    [at[0], at[1], at[2]].map(near),
                    [a[3], b[3], c[3]].map(near),
                ]
            })
            .collect();
        found.sort();
        found
    }

    #[test]
    fn lamps_stand_where_what_glows_does() {
        assert!(lamps("(paint dull (box))").is_empty());
        // The inner paint wins, and parts of a union are lamps of their own.
        assert!(lamps("(paint lit (paint dull (box)))").is_empty());
        let two = "(paint lit (union (box :size 1) (paint dull (box)) (translate [3 0 0] (box :size [2 1 1]))))";
        assert_eq!(
            lamps(two),
            [[[0; 3], [50; 3]], [[300, 0, 0], [100, 50, 50]]]
        );
        // Every copy counts, and a turned box stays as tight.
        let lamp = "(translate [2 0 0] (paint lit (box :size [2 0.2 0.2])))";
        let half = [100, 10, 10];
        assert_eq!(
            lamps(&format!("(array :count 3 :axis [0 5 0] {lamp})")),
            [
                [[200, 0, 0], half],
                [[200, 500, 0], half],
                [[200, 1000, 0], half]
            ]
        );
        assert_eq!(
            lamps(&format!("(ring 4 {lamp})")),
            [
                [[-200, 0, 0], half],
                [[0, 0, -200], half],
                [[0, 0, 200], half],
                [[200, 0, 0], half]
            ]
        );
        assert_eq!(
            lamps(&format!("(mirror [1 0 0] {lamp})")),
            [[[-200, 0, 0], half], [[200, 0, 0], half]]
        );
        assert_eq!(
            lamps(&format!(
                "(scale 2 (rotate [0 0 0.7] (translate [-2 0 0] {lamp})))"
            )),
            [[[0; 3], [200, 20, 20]]]
        );
        // Of a cutter only what is in the shape, and of a region what is painted.
        let cut = "(difference (paint dull (box :size 2)) (paint lit (box :size [1 1 9])))";
        assert_eq!(lamps(cut), [[[0; 3], [50, 50, 100]]]);
        let part = "(paint lit :region (translate [1 0 0] (box :size 1)) (box :size 2))";
        assert_eq!(lamps(part), [[[75, 0, 0], [25, 50, 50]]]);
    }

    #[test]
    fn only_so_many_lamps_are_kept() {
        let many = "(for [i (range 300)] (translate [(* 3 i) 0 0] (paint lit (box :size (+ 1 (/ i 300))))))";
        let source = format!("(def lit (material :emission [1 1 1])) (defn f [] (union {many}))");
        let mut program = encode_with(&source, "f", &[], Path::new("")).unwrap();
        program.light().unwrap();
        assert_eq!(program.lamps.len(), MOST);
        // The largest first.
        assert!(program.lamps.is_sorted_by(|a, b| a[0][3] >= b[0][3]));
    }
}

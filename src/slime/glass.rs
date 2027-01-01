//! Parts a model into what is opaque and what lets light through. In one shape
//! together a union would hide the surface of whatever is inside the glass, so the
//! render mode follows its rays through each by itself.
use super::*;

/// How many different indices of refraction a model can have, as in path.wgsl.
pub const MOST_PIECES: usize = 8;

/// What the render mode reads in place of the program of a model with glass.
#[derive(Debug, Clone)]
pub struct Glass {
    /// The records of what is opaque, and then of what is clear.
    pub ops: Vec<Instruction>,
    /// Where those of the clear part start.
    pub first: usize,
    /// The centre and the half size of a box around that part.
    pub centre: [f32; 3],
    pub half: [f32; 3],
    /// The records of each part that bends light by an amount of its own, and that
    /// index of refraction.
    pub pieces: Vec<(std::ops::Range<usize>, f32)>,
}

struct Parting {
    /// Which of the materials let light through.
    clear: Vec<bool>,
    known: HashMap<(*const Node, bool), [bool; 2]>,
}

fn both(a: [bool; 2], b: [bool; 2]) -> [bool; 2] {
    [a[0] || b[0], a[1] || b[1]]
}

impl Parting {
    fn paints(&self, paint: &Instruction) -> bool {
        self.clear[f32::from_bits(paint[1]) as usize]
    }

    /// Whether anything in a shape is opaque, and whether anything is clear. `paint`
    /// says whether what has no paint of its own there is clear.
    fn kinds(&mut self, shape: &Shape, paint: bool) -> [bool; 2] {
        let key = (Rc::as_ptr(shape), paint);
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        let kinds = match &shape.kind {
            Kind::Modifier(op, s) if op[0] == PAINT => self.kinds(s, self.paints(op)),
            Kind::Region(op, _, s) => {
                let own = self.paints(op);
                both([!own, own], self.kinds(s, paint))
            }
            Kind::Modifier(_, s) | Kind::Transform(_, s) | Kind::Copies(_, s) => {
                self.kinds(s, paint)
            }
            Kind::Fold(_, shapes) => shapes
                .iter()
                .fold([false; 2], |all, s| both(all, self.kinds(s, paint))),
            // What these are made of is flat, and has no paint.
            Kind::Leaf(_) | Kind::Points(..) | Kind::Extrude(..) | Kind::Sweep(..) => {
                [!paint, paint]
            }
        };
        self.known.insert(key, kinds);
        kinds
    }

    /// The opaque and the clear solids of a shape. One that is partly clear counts
    /// as clear, and its other surfaces let nothing through.
    fn part(&mut self, shape: &Shape, paint: bool) -> Result<[Option<Shape>; 2]> {
        match self.kinds(shape, paint) {
            [_, false] => return Ok([Some(shape.clone()), None]),
            [false, true] => return Ok([None, Some(shape.clone())]),
            _ => {}
        }
        let whole = Ok([None, Some(shape.clone())]);
        let wrapped = |parts: [Option<Shape>; 2], kind: &dyn Fn(Shape) -> Kind| {
            let [opaque, clear] = parts.map(|s| {
                s.map(|s| Node::new(shape.dim, shape.radius, kind(s)))
                    .transpose()
            });
            Ok([opaque?, clear?])
        };
        match &shape.kind {
            Kind::Modifier(op, s) => match op[0] {
                PAINT => wrapped(self.part(s, self.paints(op))?, &|s| Kind::Modifier(*op, s)),
                OFFSET | DISPLACE => wrapped(self.part(s, paint)?, &|s| Kind::Modifier(*op, s)),
                _ => whole,
            },
            Kind::Region(op, region, s) if !self.paints(op) => {
                let parts = self.part(s, paint)?;
                wrapped(parts, &|s| Kind::Region(*op, region.clone(), s))
            }
            Kind::Transform(op, s) => wrapped(self.part(s, paint)?, &|s| Kind::Transform(*op, s)),
            Kind::Copies(fold, s) => {
                wrapped(self.part(s, paint)?, &|s| Kind::Copies(fold.clone(), s))
            }
            Kind::Fold(op, shapes) if op[0] == UNION => {
                let mut parts = [Vec::new(), Vec::new()];
                for shape in shapes {
                    for (all, one) in parts.iter_mut().zip(self.part(shape, paint)?) {
                        all.extend(one);
                    }
                }
                let [opaque, clear] = parts.map(|mut shapes: Vec<Shape>| match shapes.len() {
                    0 | 1 => Ok(shapes.pop()),
                    _ => Node::new(shape.dim, shape.radius, Kind::Fold(*op, shapes)).map(Some),
                });
                Ok([opaque?, clear?])
            }
            // What is cut, by the same cutters.
            Kind::Fold(op, shapes) if matches!(op[0], DIFFERENCE | INTERSECTION) => {
                let (first, rest) = (&shapes[0], &shapes[1..]);
                if rest.iter().any(|s| self.kinds(s, paint)[1]) {
                    return whole;
                }
                wrapped(self.part(first, paint)?, &|s| {
                    Kind::Fold(*op, [&[s], rest].concat())
                })
            }
            _ => whole,
        }
    }
}

/// Parts a shape by whether its materials are of one kind, `these`. None if a part of it is
/// of both kinds and cannot be taken apart.
pub(super) fn part_by(shape: &Shape, these: Vec<bool>) -> Result<Option<[Option<Shape>; 2]>> {
    let mut parting = Parting {
        clear: these,
        known: HashMap::new(),
    };
    let parts = parting.part(shape, false)?;
    let whole = parts[1].as_ref().is_none_or(|s| !parting.kinds(s, false)[0]);
    Ok(whole.then_some(parts))
}

/// None for a model without glass.
pub(super) fn find(shape: &Shape, materials: &[Material]) -> Result<Option<Glass>> {
    let parted = |shape: &Shape, clear: &dyn Fn(&Material) -> bool| {
        let clear = materials.iter().map(|m| m.transmission > 0.0 && clear(m));
        let mut parting = Parting {
            clear: clear.collect(),
            known: HashMap::new(),
        };
        parting.part(shape, false)
    };
    let [opaque, Some(clear)] = parted(shape, &|_| true)? else {
        return Ok(None);
    };
    let mut ops = opaque.map_or_else(cards::nothing, Ok)?.program()?;
    stack_depths(&ops)?;
    let first = ops.len();
    let mut iors: Vec<f32> = Vec::new();
    for m in materials.iter().filter(|m| m.transmission > 0.0) {
        if !iors.contains(&m.ior) {
            iors.push(m.ior);
        }
    }
    if iors.len() > MOST_PIECES {
        return Err(format!(
            "the render mode takes {MOST_PIECES} different values of :ior, not {}",
            iors.len()
        ));
    }
    let mut pieces = Vec::new();
    let mut left = Some(clear.clone());
    for (i, ior) in iors.iter().enumerate() {
        let Some(whole) = left else { break };
        // The last one takes what is left, also what is not clear by itself.
        let [rest, piece] = if i + 1 == iors.len() {
            [None, Some(whole)]
        } else {
            parted(&whole, &|m| m.ior == *ior)?
        };
        if let Some(piece) = piece {
            let start = ops.len();
            let more = piece.program()?;
            stack_depths(&more)?;
            ops.extend(more);
            pieces.push((start..ops.len(), *ior));
        }
        left = rest;
    }
    Ok(Some(Glass {
        ops,
        first,
        centre: clear.bound.centre(),
        half: clear.bound.half().map(|h| h * 1.001 + 1e-3),
        pieces,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many materials of each kind the two parts of a model paint with.
    fn parts(shape: &str) -> Option<[Vec<u32>; 2]> {
        let source = format!(
            "(def pane (material :transmission 1)) (def wall (material :color [1 0 0])) (defn f [] {shape})"
        );
        let mut program = encode_with(&source, "f", &[], Path::new("")).unwrap();
        program.light().unwrap();
        let glass = program.glass?;
        let clear = |slot: u32| program.materials[slot as usize].transmission > 0.0;
        let paints = |ops: &[Instruction]| {
            let slots = instructions(ops).filter_map(|(_, op)| Word(op[0]).material());
            slots.map(|slot| clear(slot) as u32).collect::<Vec<_>>()
        };
        let (opaque, clear) = glass.ops.split_at(glass.first);
        Some([paints(opaque), paints(clear)])
    }

    #[test]
    fn glass_is_parted_from_the_rest() {
        assert!(parts("(paint wall (box))").is_none());
        let pond = "(union (paint wall (sphere :radius 0.2)) (paint pane (box)))";
        assert_eq!(parts(pond), Some([vec![0], vec![1]]));
        for around in [
            format!("(translate [1 0 0] {pond})"),
            format!("(offset 0.1 {pond})"),
            format!("(difference {pond} (cylinder :radius 0.1))"),
            format!("(array :count 3 :axis [4 0 0] {pond})"),
            format!("(mirror [1 0 0] (translate [2 0 0] {pond}))"),
        ] {
            let [opaque, clear] = parts(&around).unwrap();
            assert!(
                opaque.iter().all(|c| *c == 0) && !opaque.is_empty(),
                "{around}"
            );
            assert!(clear.contains(&1) && !clear.contains(&0), "{around}");
        }
        // The outer paint is for what has none, and stays with both.
        let [opaque, clear] = parts("(paint pane (union (paint wall (sphere)) (box)))").unwrap();
        assert!(opaque.contains(&0) && clear.contains(&1) && !clear.contains(&0));
        // A blend and a label cannot be parted.
        let blend = "(union :smooth 0.1 (paint wall (sphere)) (paint pane (box)))";
        let label = "(paint pane (paint wall :region (box :size 0.5) (sphere)))";
        for one in [blend, label] {
            let [opaque, clear] = parts(one).unwrap();
            assert!(
                opaque.is_empty() && clear.contains(&0) && clear.contains(&1),
                "{one}"
            );
        }
    }

    #[test]
    fn glass_that_bends_light_differently_is_apart() {
        let pieces = |iors: &[f32]| {
            let balls = iors.iter().map(|ior| {
                format!("(paint (material :transmission 1 :ior {ior}) (translate [{ior} 0 0] (sphere)))")
            });
            let source = format!("(defn f [] (union {}))", balls.collect::<String>());
            let mut program = encode_with(&source, "f", &[], Path::new("")).unwrap();
            program.light()?;
            let glass = program.glass.unwrap();
            let mut end = glass.first;
            for (records, ior) in &glass.pieces {
                assert_eq!(records.start, end);
                end = records.end;
                for (_, op) in instructions(&glass.ops[records.clone()]) {
                    if let Some(slot) = Word(op[0]).material() {
                        assert_eq!(program.materials[slot as usize].ior, *ior);
                    }
                }
            }
            assert_eq!(end, glass.ops.len());
            Ok::<_, String>(glass.pieces.len())
        };
        assert_eq!(pieces(&[1.5, 1.5]), Ok(1));
        assert_eq!(pieces(&[1.5, 1.33, 1.5, 2.4]), Ok(3));
        let many: Vec<f32> = (0..9).map(|i| 1.1 + 0.1 * i as f32).collect();
        assert_eq!(pieces(&many[..8]), Ok(8));
        assert!(pieces(&many).is_err());
    }

    /// How deep a shape says that points in it are, as a part of how deep they are:
    /// the most, and the average.
    fn depths(shape: &str) -> [f32; 2] {
        let source = format!("(defn f [] {shape})");
        let program = encode_with(&source, "f", &[], Path::new("")).unwrap();
        let [low, high] = program.span;
        let point = |seed: u32| {
            [0, 1, 2]
                .map(|i| low[i] + (high[i] - low[i]) * params::random(&[seed as f32, i as f32]))
        };
        let points: Vec<_> = (0..4000).map(point).collect();
        let inside = measure::distances(&program, &points);
        let inside = points
            .iter()
            .zip(inside)
            .filter(|(_, d)| *d < -1e-3)
            .take(300);
        // Evenly spread over a ball.
        let ways: Vec<[f32; 3]> = (0..400)
            .map(|i| {
                let y = 1.0 - (2 * i + 1) as f32 / 400.0;
                let (s, c) = (i as f32 * 2.399_963).sin_cos();
                let r = (1.0 - y * y).sqrt();
                [r * c, y, r * s]
            })
            .collect();
        let (mut worst, mut sum, mut count) = (0.0f32, 0.0, 0.0);
        for (p, d) in inside {
            let leaves = |part: f32| {
                let around: Vec<_> = ways
                    .iter()
                    .map(|way| [0, 1, 2].map(|i| p[i] - part * d * way[i]))
                    .collect();
                let there = measure::distances(&program, &around);
                there.into_iter().any(|d| d > 1e-4)
            };
            // How many times as large a ball can be until it reaches out.
            let (mut fits, mut not) = (0.0, 8.0);
            for _ in 0..7 {
                let part = 0.5 * (fits + not);
                *(if leaves(part) { &mut not } else { &mut fits }) = part;
            }
            let real = 0.5 * (fits + not);
            worst = worst.max(1.0 / real);
            sum += 1.0 / real;
            count += 1.0;
        }
        [worst, sum / count]
    }

    #[test]
    fn shapes_are_no_deeper_than_they_say() {
        for (name, shape) in [
            ("ball", "(sphere)"),
            ("box", "(box :size [1 2 0.4])"),
            ("round box", "(offset 0.1 (box))"),
            ("cylinder", "(cylinder)"),
            ("cone", "(cone :radius 0.6 :top 0.2)"),
            ("torus", "(torus)"),
            ("capsule", "(capsule)"),
            ("extrude", "(extrude 1 (polygon [[0 0] [1 0] [0.3 0.3] [0 1]]))"),
            ("taper", "(extrude 1 :taper 0.3 (rectangle))"),
            ("revolve", "(revolve (fill (join (polyline [[-0.01 0] [0.2 0]]) (bezier [0.2 0] [0.9 0.4] [0.1 1]) (polyline [[0.1 1] [-0.01 1]]))))"),
            ("sweep", "(sweep (arc [0 0 0] [2 0 0] :through [1 1 0]) (circle :radius 0.2))"),
            ("wire", "(wire :radius [[0 0.1] [0.4 0.3] [1 0.05]] (path [[0 0 0] [0.3 1 0.1] [0 2 0]]))"),
            ("elongate", "(elongate [1 0 0] (torus))"),
            ("scale turn", "(scale 2 (rotate [0.4 0.2 1] (box :size [1 2 0.4])))"),
            ("union", "(union (box) (translate [0.7 0.7 0] (sphere)))"),
            ("side by side", "(union (box :size 1) (translate [1 0 0] (box :size 1)))"),
            ("intersection", "(intersection (box) (sphere))"),
            ("difference", "(difference (box) (cylinder :radius 0.3 :height 2))"),
            ("shell", "(shell 0.1 (sphere))"),
            ("ring", "(ring 6 (translate [2 0 0] (sphere :radius 0.4)))"),
            ("array", "(array :count 4 :axis [1.5 0 0] (sphere :radius 0.6))"),
            ("mirror", "(mirror [1 0 0] (translate [0.4 0 0] (sphere)))"),
            ("smooth union", "(union :smooth 0.4 (box) (translate [0.7 0.7 0] (sphere)))"),
            ("smooth cut", "(difference :smooth 0.3 (box) (cylinder :radius 0.3 :height 2))"),
            ("smooth both", "(intersection :smooth 0.3 (box) (sphere))"),
            ("morph", "(interpolate [[0 (box)] [1 (sphere)]] 0.5)"),
        ] {
            let [worst, mean] = depths(shape);
            // Rays in glass step by the depth. In a sweep they can step too far.
            let most = if name == "sweep" { 1.7 } else { 1.0 };
            assert!(worst <= most && mean > 0.8, "{name}: {worst} {mean}");
        }
    }
}

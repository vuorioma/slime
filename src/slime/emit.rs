//! Writes a shape tree as the records that the interpreter runs.
//!
//! The interpreter starts with one distance on its stack: the limit, which is
//! farther than the surface can be from the sample. The model is merged into
//! it as another operand of a hard union would be. So wherever only hard
//! unions, moves and paint are around a shape, the top of the stack is the
//! nearest surface known so far, and a SKIP can jump over whatever has its
//! box farther away than that.
use super::*;

/// A run of records shorter than this is cheaper to execute than to test.
const MIN_SKIPPED: usize = 8;
/// A shape with fewer records than this is measured by itself and then
/// merged. A larger one starts from a copy of the best distance so far.
const MIN_SEEDED: usize = 16;
/// A rotation gets its own test when the box around the turned shape
/// is this many times larger than the shape's own box.
const LOOSE: f32 = 1.5;
/// By what part of itself the best distance grows on its way into a scaled
/// shape, so that rounding never makes the copy win against the original.
const SEED_SLACK: f32 = 1e-5;

/// Starts a SKIP for the records that follow and returns where they begin.
/// They will be combined with the top of the stack by `op`.
fn guard(ops: &mut Vec<Instruction>, bound: &Aabb, op: &Instruction) -> usize {
    // What is farther than the top of the stack loses to it in a hard union.
    // In a smooth one it does so beyond the width of the blend. A cutter
    // only counts where it reaches deeper than the surface is away.
    let (sign, margin) = match op[0] {
        DIFFERENCE => (-1.0, 0.0),
        SMOOTH => (1.0, f32::from_bits(op[1])),
        _ => (1.0_f32, 0.0),
    };
    ops.push([SKIP, 0, sign.to_bits(), margin.to_bits()]);
    let [x, y, z] = bound.centre().map(f32::to_bits);
    ops.push([CENTRE, x, y, z]);
    // Padded so rounding never skips a shape that touches its box.
    let [x, y, z] = bound.half().map(|h| (h * 1.0001 + 1e-5).to_bits());
    ops.push([HALF_SIZE, x, y, z]);
    ops.len()
}

/// Finishes the SKIP that `guard` started, or removes it when the run it
/// would jump over turned out too short to be worth a test.
fn close(ops: &mut Vec<Instruction>, start: usize) {
    let run = ops.len() - start;
    if run < MIN_SKIPPED {
        ops.drain(start - 3..start);
    } else {
        ops[start - 3][1] = run as u32;
    }
}

/// Where to cut a run of shapes in two so that the two boxes are tight. The
/// order stays, since the first of two equal distances gives the paint.
fn cut(shapes: &[Shape]) -> usize {
    let count = shapes.len();
    // The box around the shapes from each one to the last.
    let mut after: Vec<Aabb> = shapes.iter().map(|s| s.bound).collect();
    for i in (0..count - 1).rev() {
        after[i] = after[i].join(after[i + 1]);
    }
    let dim = shapes[0].dim;
    let total: usize = shapes.iter().map(|s| s.records).sum();
    let mut best = (f32::INFINITY, count / 2);
    let (mut before, mut records) = (shapes[0].bound, shapes[0].records);
    // A long run is never cut very unevenly, which bounds the depth.
    let margin = if count > 16 { count / 8 } else { 1 };
    for i in 1..count {
        let cost =
            before.surface(dim) * records as f32 + after[i].surface(dim) * (total - records) as f32;
        if (margin..=count - margin).contains(&i) && cost < best.0 {
            best = (cost, i);
        }
        before = before.join(shapes[i].bound);
        records += shapes[i].records;
    }
    best.1
}

/// Combines each shape with the top of the stack by `op`, in order. Boxes
/// around ever shorter runs of the shapes let the interpreter pass over many
/// of them with one test. `boxed` says that the box around all of them has
/// been tested already. `strict` says that the distance goes into a blend or an
/// offset, where it counts beyond its sign.
#[allow(clippy::too_many_arguments)]
fn combine(
    ops: &mut Vec<Instruction>,
    shapes: &[Shape],
    op: &Instruction,
    preserve: bool,
    boxed: bool,
    strict: bool,
) -> Result<()> {
    let strict = strict || op[0] == SMOOTH;
    let bounds = shapes.iter().map(|s| s.boxed(!strict));
    let Some(bound) = bounds.reduce(Aabb::join) else {
        return Ok(());
    };
    // Every operand of an intersection counts, however far away it is.
    let cull = !boxed && op[0] != INTERSECTION && CULL.load(Ordering::Relaxed);
    let start = cull.then(|| guard(ops, &bound, op));
    match shapes {
        [shape] if op[0] == UNION => shape.merge(ops, preserve, true, strict)?,
        [shape] => {
            shape.emit(ops, preserve, strict)?;
            ops.push(*op);
        }
        _ => {
            let (left, right) = shapes.split_at(cut(shapes));
            combine(ops, left, op, true, false, strict)?;
            combine(ops, right, op, preserve, false, strict)?;
        }
    }
    if let Some(start) = start {
        close(ops, start);
    }
    Ok(())
}

impl Node {
    /// The records of a whole model.
    pub(super) fn program(&self) -> Result<Vec<Instruction>> {
        let mut ops = Vec::new();
        self.merge(&mut ops, false, true, false)?;
        Ok(ops)
    }

    fn room(ops: &[Instruction]) -> Result<()> {
        if ops.len() >= MAX_WORDS {
            return Err(format!("expanded program exceeds {MAX_WORDS} records"));
        }
        Ok(())
    }

    /// Whether the records of this shape can use the best distance so far.
    fn branches(&self) -> bool {
        self.records >= MIN_SEEDED
            && match &self.kind {
                Kind::Copies(..) => true,
                Kind::Fold(op, _) if op[0] == UNION => true,
                Kind::Fold(op, shapes) if op[0] == DIFFERENCE => shapes[0].branches(),
                Kind::Transform(op, s) => op[0] != REVOLVE && s.branches(),
                Kind::Modifier(op, s) => op[0] == PAINT && s.branches(),
                Kind::Region(_, _, s) => s.branches(),
                _ => false,
            }
    }

    /// Runs `write` between the records that save and restore the position.
    fn saved(
        ops: &mut Vec<Instruction>,
        preserve: bool,
        write: impl FnOnce(&mut Vec<Instruction>) -> Result<()>,
    ) -> Result<()> {
        if preserve {
            ops.push(simple(PUSH_POSITION));
        }
        write(ops)?;
        if preserve {
            ops.push(simple(POP_POSITION));
        }
        Ok(())
    }

    /// Writes records that merge this shape into the top of the stack, as a
    /// hard union does. `preserve` restores the position afterwards, and
    /// `boxed` says that a SKIP has just tested the box of this shape.
    fn merge(
        &self,
        ops: &mut Vec<Instruction>,
        preserve: bool,
        boxed: bool,
        strict: bool,
    ) -> Result<()> {
        Self::room(ops)?;
        match &self.kind {
            Kind::Fold(op, shapes) if op[0] == UNION => {
                combine(ops, shapes, op, preserve, boxed, strict)?
            }
            // Moving, turning, mirroring or elongating leaves distances as
            // they are, so the top of the stack still holds for the child.
            Kind::Transform(op, child)
                if matches!(op[0], TRANSLATE | ROTATE | REFLECT | MIRROR | ELONGATE) =>
            {
                // A box around a turned shape is mostly empty when the shape
                // is long. Past the ROTATE the shape is back on its own axes,
                // where its box fits.
                let tight = CULL.load(Ordering::Relaxed)
                    && op[0] == ROTATE
                    && self.bound.size(self.dim) > LOOSE * child.bound.size(child.dim);
                Self::saved(ops, preserve, |ops| {
                    ops.push(*op);
                    let start = tight.then(|| guard(ops, &child.boxed(!strict), &simple(UNION)));
                    child.merge(ops, false, tight || boxed && op[0] != MIRROR, strict)?;
                    if let Some(start) = start {
                        close(ops, start);
                    }
                    Ok(())
                })?;
            }
            Kind::Copies(fold, child) => self.copies(ops, preserve, fold, strict, |ops| {
                child.merge(ops, false, false, strict)
            })?,
            // The rest works on a copy of the best distance, which loses to
            // the original if nothing in the shape is nearer.
            Kind::Transform(op, child) if op[0] == SCALE && child.branches() => {
                let factor = f32::from_bits(op[1]);
                ops.push(instruction(SEED, &[SEED_SLACK]));
                Self::saved(ops, preserve, |ops| {
                    ops.push(*op);
                    ops.push(instruction(SCALE_DISTANCE, &[1.0 / factor]));
                    child.merge(ops, false, boxed, strict)
                })?;
                ops.push(instruction(SCALE_DISTANCE, &[factor]));
                ops.push(simple(UNION));
            }
            Kind::Modifier(op, child) if op[0] == PAINT && child.branches() => {
                ops.push(simple(SEED));
                child.merge(ops, preserve, boxed, strict)?;
                ops.push(*op);
                ops.push(simple(UNION));
            }
            Kind::Region(op, region, child) if child.branches() => {
                ops.push(simple(SEED));
                child.merge(ops, true, boxed, strict)?;
                region.weigh(ops, preserve, op)?;
                ops.push(simple(UNION));
            }
            Kind::Fold(op, shapes) if op[0] == DIFFERENCE && shapes[0].branches() => {
                ops.push(simple(SEED));
                shapes[0].merge(ops, true, boxed, strict)?;
                combine(ops, &shapes[1..], op, preserve, false, strict)?;
                ops.push(simple(UNION));
            }
            _ => {
                self.emit(ops, preserve, strict)?;
                ops.push(simple(UNION));
            }
        }
        Ok(())
    }

    /// Writes records that measure this region and give the shape on top of the
    /// stack its `paint`. Beyond where that fades, the distance is not needed.
    fn weigh(&self, ops: &mut Vec<Instruction>, preserve: bool, paint: &Instruction) -> Result<()> {
        let start = ops.len();
        ops.push([REGION, 0, paint[2], 0]);
        self.merge(ops, preserve, false, true)?;
        ops.push(*paint);
        ops[start][1] = (ops.len() - start - 1) as u32;
        Ok(())
    }

    /// Writes records that push this shape's own distance.
    fn emit(&self, ops: &mut Vec<Instruction>, preserve: bool, strict: bool) -> Result<()> {
        Self::room(ops)?;
        match &self.kind {
            Kind::Leaf(op) => ops.push(*op),
            Kind::Points(op, points) => {
                ops.push(*op);
                ops.extend(points);
            }
            Kind::Transform(op, child) => Self::saved(ops, preserve, |ops| {
                ops.push(*op);
                child.emit(ops, false, strict)?;
                match op[0] {
                    SCALE => ops.push([SCALE_DISTANCE, op[1], op[2], op[3]]),
                    REVOLVE => ops.push(simple(REVOLVED)),
                    _ => {}
                }
                Ok(())
            })?,
            Kind::Modifier(op, child) => {
                // DISPLACE reads its image where the shape was sampled.
                let preserve = preserve || op[0] == DISPLACE;
                child.emit(ops, preserve, strict || op[0] != PAINT)?;
                let mut op = *op;
                if op[0] == DISPLACE && (strict || child.displaced) {
                    op[1] |= RAW;
                }
                ops.push(op);
                if !strict && op[0] != PAINT && child.displaced {
                    ops.push(instruction(CALM, &self.raised()));
                }
            }
            Kind::Copies(fold, child) => self.copies(ops, preserve, fold, strict, |ops| {
                child.emit(ops, false, strict)
            })?,
            Kind::Region(op, region, child) => {
                child.emit(ops, true, strict)?;
                region.weigh(ops, preserve, op)?;
            }
            // A taper moves the sample. EXTRUDE needs it where it was.
            Kind::Extrude(slab, child) if slab[3] != 0 => {
                Self::saved(ops, true, |ops| {
                    ops.push(*slab);
                    child.emit(ops, false, strict)
                })?;
                // The slanted walls make the distance grow too fast by this.
                let slant = (f32::from_bits(slab[2]) * child.extent).hypot(1.0);
                ops.push([EXTRUDE, (1.0 / slant).to_bits(), slab[2], slab[3]]);
            }
            Kind::Extrude(slab, child) => {
                // Sample Z before any local profile transforms can change the point.
                ops.push(*slab);
                child.emit(ops, preserve, strict)?;
                ops.push(simple(EXTRUDE));
            }
            // This leaves the width in z, which the profile may change.
            Kind::Sweep(op, points, child) if op[0] == TAPERED => {
                Self::saved(ops, preserve, |ops| {
                    ops.push(*op);
                    ops.extend(points);
                    Self::saved(ops, true, |ops| child.emit(ops, false, strict))?;
                    let corners = points.iter().step_by(2);
                    let corners: Vec<_> = corners
                        .map(|p| [1, 2, 3].map(|i| f32::from_bits(p[i])))
                        .collect();
                    // The slanted walls make the distance grow too fast by this.
                    let slant = curve::slant(&corners, f32::from_bits(op[2]), child.extent);
                    ops.push(instruction(EXTRUDE, &[1.0 / slant, 0.0, -1.0]));
                    Ok(())
                })?;
            }
            Kind::Sweep(op, points, child) => {
                Self::saved(ops, preserve, |ops| {
                    ops.push(*op);
                    ops.extend(points);
                    child.emit(ops, false, strict)
                })?;
                ops.push(simple(EXTRUDE));
            }
            Kind::Fold(op, shapes) => {
                let inner = strict || op[0] == SMOOTH;
                shapes[0].emit(ops, preserve || shapes.len() > 1, inner)?;
                combine(ops, &shapes[1..], op, preserve, false, inner)?;
                if inner && !strict && self.displaced {
                    ops.push(instruction(CALM, &self.raised()));
                }
            }
        }
        Ok(())
    }

    /// How far the DISPLACEs in this shape push its surface out at most, and
    /// the smallest scale that one of them is drawn at.
    fn raised(&self) -> [f32; 2] {
        let none = [0.0, f32::INFINITY];
        if !self.displaced {
            return none;
        }
        let number = |x: u32| f32::from_bits(x);
        match &self.kind {
            Kind::Leaf(_) | Kind::Points(..) => none,
            Kind::Modifier(op, s) if op[0] == DISPLACE => {
                let [height, scale] = s.raised();
                [height + number(op[2]), scale.min(1.0)]
            }
            Kind::Transform(op, s) if op[0] == SCALE => s.raised().map(|x| x * number(op[1])),
            Kind::Transform(_, s) | Kind::Modifier(_, s) | Kind::Extrude(_, s) => s.raised(),
            Kind::Sweep(_, _, s) | Kind::Copies(_, s) | Kind::Region(_, _, s) => s.raised(),
            Kind::Fold(_, shapes) => shapes
                .iter()
                .map(|s| s.raised())
                .fold(none, |a, b| [a[0].max(b[0]), a[1].min(b[1])]),
        }
    }

    /// The nearest surface is on the copy that the sample is nearest to or
    /// on the next one, so the shape is measured in those two and no others,
    /// however many copies there are. `first` writes the nearest.
    fn copies(
        &self,
        ops: &mut Vec<Instruction>,
        preserve: bool,
        fold: &[Instruction],
        strict: bool,
        first: impl FnOnce(&mut Vec<Instruction>) -> Result<()>,
    ) -> Result<()> {
        let Kind::Copies(_, child) = &self.kind else {
            unreachable!("only copies are folded")
        };
        Self::saved(ops, true, |ops| {
            ops.extend(fold);
            first(ops)
        })?;
        Self::saved(ops, preserve, |ops| {
            let start = ops.len();
            ops.extend(fold);
            ops[start][2] = 1f32.to_bits();
            child.merge(ops, false, false, strict)
        })
    }
}

//! Writes a shape tree as the records that the interpreter runs.
//!
//! The interpreter starts with one distance on its stack: the limit, which is
//! farther than the surface can be from the sample. The model is merged into
//! it as another operand of a hard union would be. So wherever only hard
//! unions, moves and paint are around a shape, the top of the stack is the
//! nearest surface known so far, and a SKIP can jump over whatever has its
//! box farther away than that.
use super::*;

/// A shape with fewer records than this is measured by itself and then
/// merged. A larger one starts from a copy of the best distance so far.
const MIN_SEEDED: usize = 16;
/// The records of a shape with fewer than this are not kept for the next build.
const MIN_KEPT: usize = 128;
/// A rotation gets its own test when the box around the turned shape
/// is this many times larger than the shape's own box.
const LOOSE: f32 = 1.5;
/// By what part of itself the best distance grows on its way into a scaled
/// shape, so that rounding never makes the copy win against the original.
const SEED_SLACK: f32 = 1e-5;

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
    ops: &mut Writer,
    shapes: &[Shape],
    op: &Instruction,
    preserve: bool,
    boxed: bool,
    strict: bool,
) -> Result<()> {
    let strict = strict || blends(op);
    let bounds = shapes.iter().map(|s| s.boxed(!strict));
    let Some(bound) = bounds.reduce(Aabb::join) else {
        return Ok(());
    };
    // Every operand of an intersection counts, however far away it is, and
    // so do both of a morph.
    let cull = !boxed && !matches!(op[0], INTERSECTION | MORPH) && CULL.load(Ordering::Relaxed);
    let key = match shapes {
        [shape] if cull && op[0] == UNION && shape.records >= MIN_KEPT => {
            Some((Rc::as_ptr(shape) as usize, preserve, strict))
        }
        _ => None,
    };
    if key.is_some_and(|key| ops.again(&key)) {
        return Node::room(ops);
    }
    let before = ops.blocks();
    let start = cull.then(|| ops.guard(&bound, op));
    match shapes {
        [shape] if op[0] == UNION => shape.merge(ops, preserve, true, strict)?,
        [shape] => {
            shape.emit(ops, preserve, strict)?;
            ops.step(op, &[]);
        }
        _ => {
            let (left, right) = shapes.split_at(cut(shapes));
            combine(ops, left, op, true, false, strict)?;
            combine(ops, right, op, preserve, false, strict)?;
        }
    }
    if let Some(start) = start {
        let stays = ops.close(start);
        if let (true, Some(key)) = (stays, key) {
            ops.keep(key, &shapes[0], start, before);
        }
    }
    Ok(())
}

/// How much faster the distance to the wall of a TAPERED grows than straight
/// across, as curve::slant has it.
fn slanted(op: &Instruction, points: &[Instruction], profile: &Node) -> [f32; 2] {
    curve::slant(&corners(points), &widths(op, points), profile.extent)
}

/// The points of the path of a SWEEP or TAPERED, without the sides between.
fn corners(points: &[Instruction]) -> Vec<[f32; 3]> {
    let corners = points.iter().step_by(2);
    corners
        .map(|p| [1, 2, 3].map(|i| f32::from_bits(p[i])))
        .collect()
}

/// A primitive that is only moved, turned, scaled, painted or offset. It
/// takes one instruction, which leaves the sample where it is.
struct Single<'a> {
    op: Instruction,
    points: Vec<Instruction>,
    place: Place,
    /// What is done to its distance, the last first.
    after: Vec<&'a Instruction>,
    /// How large each of those is drawn.
    sizes: Vec<f64>,
}

/// An instruction with these of its numbers so many times as large.
fn larger(op: &Instruction, which: &[usize], size: f64) -> Instruction {
    let mut op = *op;
    for i in which {
        op[*i] = ((f32::from_bits(op[*i]) as f64 * size) as f32).to_bits();
    }
    op
}

impl Single<'_> {
    fn write(self, ops: &mut Writer) {
        ops.shape(&self.op, &self.points, &self.place);
        for (op, size) in self.after.iter().zip(&self.sizes).rev() {
            match op[0] {
                PAINT => ops.step(op, &[]),
                _ => ops.step(&larger(op, &[1], *size), &[]),
            }
        }
    }
}

impl Node {
    /// The records of a whole model.
    pub(super) fn program(&self) -> Result<Vec<Instruction>> {
        Ok(self.program_after(None)?.0)
    }

    /// The same, but copies what it can from the last build. Also returns what
    /// the next one can copy from this.
    pub(super) fn program_after(
        &self,
        old: Option<&Written>,
    ) -> Result<(Vec<Instruction>, Vec<Block>)> {
        let mut ops = Writer::new(old);
        self.merge(&mut ops, false, true, false)?;
        Ok(ops.finish())
    }

    fn room(ops: &Writer) -> Result<()> {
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

    /// This shape as one instruction, if it can be.
    fn single(&self) -> Option<Single<'_>> {
        let (mut place, mut size) = (Place::HERE, 1.0);
        let (mut after, mut sizes) = (Vec::new(), Vec::new());
        let mut kind = &self.kind;
        let (op, points) = loop {
            match kind {
                Kind::Transform(op, child) => {
                    match (op[0], &child.kind) {
                        (TRANSLATE | ROTATE, _) => place.then(op, size),
                        (SCALE, _) => size *= f32::from_bits(op[1]) as f64,
                        // A capsule: a ball whose texture goes on up the wall.
                        (ELONGATE, Kind::Leaf(ball)) if ball[0] == SPHERE && ball[2] != 0 => {
                            break ([SPHERE, ball[1], op[2], 0], Vec::new());
                        }
                        _ => return None,
                    }
                    kind = &child.kind;
                }
                Kind::Modifier(op, child) if matches!(op[0], OFFSET | SHELL | PAINT) => {
                    after.push(op);
                    sizes.push(size);
                    kind = &child.kind;
                }
                Kind::Leaf(op) => break (*op, Vec::new()),
                Kind::Points(op, points) => {
                    let lengths = |i: usize| -> &[usize] {
                        match op[0] {
                            // How fast its radius grows stays the same.
                            WIRE if i % 2 == 1 => &[0, 1, 2],
                            WIRE => &[0, 1, 2, 3],
                            _ => &[1, 2],
                        }
                    };
                    let points = points.iter().enumerate();
                    let points = points.map(|(i, p)| larger(p, lengths(i), size));
                    break (*op, points.collect());
                }
                _ => return None,
            }
        };
        let lengths: &[usize] = match op[0] {
            // Its first number is a count, and the third may be a flag.
            POLYGON | WIRE => &[],
            STROKE => &[2],
            _ => &[1, 2, 3],
        };
        Some(Single {
            op: larger(&op, lengths, size),
            points,
            place,
            after,
            sizes,
        })
    }

    /// Runs `write` between the records that save and restore the position.
    fn saved(
        ops: &mut Writer,
        preserve: bool,
        write: impl FnOnce(&mut Writer) -> Result<()>,
    ) -> Result<()> {
        if preserve {
            ops.push();
        }
        write(ops)?;
        if preserve {
            ops.pop();
        }
        Ok(())
    }

    /// The moves and turns around this shape as one, and the shape in them.
    /// With `boxes`, stops early at a turned shape that needs its own, and says so: a
    /// box around it is mostly empty when it is long. Past the turn it is back
    /// on its own axes, where its box fits.
    fn placed(&self, boxes: bool) -> (Place, &Node, bool) {
        let mut place = Place::HERE;
        let mut shape = self;
        while let Kind::Transform(op, child) = &shape.kind {
            if !matches!(op[0], TRANSLATE | ROTATE) {
                break;
            }
            place.then(op, 1.0);
            let tight = boxes
                && op[0] == ROTATE
                && shape.bound.size(shape.dim) > LOOSE * child.bound.size(child.dim);
            shape = child;
            if tight {
                return (place, shape, true);
            }
        }
        (place, shape, false)
    }

    /// Writes records that merge this shape into the top of the stack, as a
    /// hard union does. `preserve` restores the position afterwards, and
    /// `boxed` says that a SKIP has just tested the box of this shape.
    fn merge(&self, ops: &mut Writer, preserve: bool, boxed: bool, strict: bool) -> Result<()> {
        Self::room(ops)?;
        if let Some(single) = self.single() {
            single.write(ops);
            ops.step(&simple(UNION), &[]);
            return Ok(());
        }
        match &self.kind {
            Kind::Fold(op, shapes) if op[0] == UNION => {
                combine(ops, shapes, op, preserve, boxed, strict)?
            }
            // Moving, turning, mirroring or elongating leaves distances as
            // they are, so the top of the stack still holds for the child.
            Kind::Transform(op, child) if matches!(op[0], REFLECT | MIRROR | ELONGATE) => {
                Self::saved(ops, preserve, |ops| {
                    ops.step(op, &[]);
                    child.merge(ops, false, boxed && op[0] != MIRROR, strict)
                })?;
            }
            Kind::Transform(op, _) if matches!(op[0], TRANSLATE | ROTATE) => {
                Self::saved(ops, preserve, |ops| {
                    let (place, child, tight) = self.placed(CULL.load(Ordering::Relaxed));
                    ops.moved(&place);
                    let start = tight.then(|| ops.guard(&child.boxed(!strict), &simple(UNION)));
                    child.merge(ops, false, tight || boxed, strict)?;
                    if let Some(start) = start {
                        ops.close(start);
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
                ops.step(&instruction(SEED, &[SEED_SLACK]), &[]);
                Self::saved(ops, preserve, |ops| {
                    ops.step(op, &[]);
                    ops.step(&instruction(SCALE_DISTANCE, &[1.0 / factor]), &[]);
                    child.merge(ops, false, boxed, strict)
                })?;
                ops.step(&instruction(SCALE_DISTANCE, &[factor]), &[]);
                ops.step(&simple(UNION), &[]);
            }
            Kind::Modifier(op, child) if op[0] == PAINT && child.branches() => {
                ops.step(&simple(SEED), &[]);
                child.merge(ops, preserve, boxed, strict)?;
                ops.step(op, &[]);
                ops.step(&simple(UNION), &[]);
            }
            Kind::Region(op, region, child) if child.branches() => {
                ops.step(&simple(SEED), &[]);
                child.merge(ops, true, boxed, strict)?;
                region.weigh(ops, preserve, op)?;
                ops.step(&simple(UNION), &[]);
            }
            // With a DISPLACE in a blend, only emit makes the distance safe.
            Kind::Fold(op, shapes)
                if op[0] == DIFFERENCE
                    && shapes[0].branches()
                    && !(blends(op) && self.displaced) =>
            {
                let inner = strict || blends(op);
                ops.step(&simple(SEED), &[]);
                shapes[0].merge(ops, true, boxed, inner)?;
                combine(ops, &shapes[1..], op, preserve, false, inner)?;
                ops.step(&simple(UNION), &[]);
            }
            _ => {
                self.emit(ops, preserve, strict)?;
                ops.step(&simple(UNION), &[]);
            }
        }
        Ok(())
    }

    /// Writes records that measure this region and give the shape on top of the
    /// stack its `paint`. Beyond where that fades, the distance is not needed.
    fn weigh(&self, ops: &mut Writer, preserve: bool, paint: &Instruction) -> Result<()> {
        let start = ops.region(paint);
        self.merge(ops, preserve, false, true)?;
        ops.close_region(start, paint);
        Ok(())
    }

    /// Writes records that push this shape's own distance.
    fn emit(&self, ops: &mut Writer, preserve: bool, strict: bool) -> Result<()> {
        Self::room(ops)?;
        if let Some(single) = self.single() {
            single.write(ops);
            return Ok(());
        }
        match &self.kind {
            Kind::Leaf(_) | Kind::Points(..) => unreachable!("one instruction"),
            Kind::Transform(op, _) if matches!(op[0], TRANSLATE | ROTATE) => {
                Self::saved(ops, preserve, |ops| {
                    let (place, child, _) = self.placed(false);
                    ops.moved(&place);
                    child.emit(ops, false, strict)
                })?;
            }
            Kind::Transform(op, child) => Self::saved(ops, preserve, |ops| {
                ops.step(op, &[]);
                child.emit(ops, false, strict)?;
                match op[0] {
                    SCALE => ops.step(&[SCALE_DISTANCE, op[1], op[2], op[3]], &[]),
                    REVOLVE => ops.step(&simple(REVOLVED), &[]),
                    _ => {}
                }
                Ok(())
            })?,
            Kind::Modifier(op, child) if op[0] == TRIM => {
                // How fast the two distances can grow together. Walls that lean,
                // or a path that bends, can face almost the same way as an end.
                let width = f32::from_bits(op[1]);
                let (steep, turn, ends) = match &child.kind {
                    Kind::Extrude(slab, s) if slab[3] != 0 => {
                        let steep = (f32::from_bits(slab[2]) * s.extent).hypot(1.0);
                        (steep, 0.0, Vec::new())
                    }
                    Kind::Sweep(op, points, s) => {
                        let (steep, widths) = match op[0] {
                            TAPERED => (slanted(op, points, s)[0], widths(op, points)),
                            _ => (1.0, vec![1.0; points.len() / 2 + 1]),
                        };
                        let points = corners(points);
                        let (ends, turn) = curve::ends(&points, &widths, s.extent, width.abs());
                        (steep, turn, ends.map(|end| end.map(f32::to_bits)).to_vec())
                    }
                    _ => (1.0, 0.0, Vec::new()),
                };
                let most = (1.0 / steep).acos() + turn.asin();
                let same = most.min(std::f32::consts::FRAC_PI_2).sin();
                let grows = if width < 0.0 { 2.0 + 2.0 * same } else { 1.0 + same };
                let mut rim = instruction(TRIM, &[width, 1.0 / grows.sqrt()]);
                rim[3] = ends.len() as u32;
                ops.step(&rim, &ends);
                child.emit(ops, preserve, true)?;
            }
            Kind::Modifier(op, child) => {
                // These look at the sample where the shape did.
                let preserve =
                    preserve || matches!(op[0], DISPLACE | CHAMFER_BOX | CHAMFER_CONE);
                child.emit(ops, preserve, strict || op[0] != PAINT)?;
                let mut op = *op;
                if op[0] == DISPLACE && (strict || child.displaced) {
                    op[1] |= RAW;
                }
                ops.step(&op, &[]);
                if !strict && op[0] != PAINT && child.displaced {
                    ops.step(&instruction(CALM, &self.raised()), &[]);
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
                    ops.step(slab, &[]);
                    child.emit(ops, false, strict)
                })?;
                // The slanted walls make the distance grow too fast by this.
                let slant = (f32::from_bits(slab[2]) * child.extent).hypot(1.0);
                ops.step(&[EXTRUDE, (1.0 / slant).to_bits(), slab[2], slab[3]], &[]);
            }
            Kind::Extrude(slab, child) => {
                // Sample Z before any local profile transforms can change the point.
                ops.step(slab, &[]);
                child.emit(ops, preserve, strict)?;
                ops.step(&simple(EXTRUDE), &[]);
            }
            // This leaves the width in z, which the profile may change.
            Kind::Sweep(op, points, child) if op[0] == TAPERED => {
                Self::saved(ops, preserve, |ops| {
                    ops.step(op, points);
                    Self::saved(ops, true, |ops| child.emit(ops, false, strict))?;
                    // The slanted walls make the distance grow too fast by this.
                    let [most, bends] = slanted(op, points, child);
                    // A slope is known piece by piece, but only holds for a circle.
                    let circle = matches!(&child.kind, Kind::Leaf(op) if op[0] == CIRCLE);
                    let known = if circle { 1.0 / bends } else { 0.0 };
                    ops.step(&instruction(EXTRUDE, &[1.0 / most, known, -1.0]), &[]);
                    Ok(())
                })?;
            }
            Kind::Sweep(op, points, child) => {
                Self::saved(ops, preserve, |ops| {
                    ops.step(op, points);
                    child.emit(ops, false, strict)
                })?;
                ops.step(&simple(EXTRUDE), &[]);
            }
            Kind::Fold(op, shapes) => {
                let inner = strict || blends(op);
                shapes[0].emit(ops, preserve || shapes.len() > 1, inner)?;
                combine(ops, &shapes[1..], op, preserve, false, inner)?;
                if inner && !strict && self.displaced {
                    ops.step(&instruction(CALM, &self.raised()), &[]);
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
        ops: &mut Writer,
        preserve: bool,
        fold: &[Instruction],
        strict: bool,
        first: impl FnOnce(&mut Writer) -> Result<()>,
    ) -> Result<()> {
        let Kind::Copies(_, child) = &self.kind else {
            unreachable!("only copies are folded")
        };
        Self::saved(ops, true, |ops| {
            ops.step(&fold[0], &fold[1..]);
            first(ops)
        })?;
        Self::saved(ops, preserve, |ops| {
            let mut second = fold[0];
            second[2] = 1f32.to_bits();
            ops.step(&second, &fold[1..]);
            child.merge(ops, false, false, strict)
        })
    }
}

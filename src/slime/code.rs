//! The records that the interpreter runs, as INSTRUCTION.md lays them out,
//! and the writer that packs several steps into one of them.
use super::eval::Quickly;
use super::*;

// The instructions of the interpreter: 38 in total.
//   Solids:           BOX, SPHERE, CYLINDER, CONE, TORUS, WIRE
//   Profiles:         CIRCLE, RECTANGLE, POLYGON, STROKE
//   Profile to solid: SLAB, EXTRUDE, REVOLVE, REVOLVED, SWEEP, TAPERED
//   Move the sample:  MOVE, SCALE, ELONGATE, REFLECT, MIRROR
//   Repeat:           ARRAY, RING, RING_FLAT
//   Change distance:  OFFSET, SCALE_DISTANCE, DISPLACE, CALM, CHAMFER_BOX, CHAMFER_CONE, TRIM
//   The rest:         SMOOTH, MORPH, SEED, REGION, SKIP_ADD, SKIP_CUT, NOTHING
pub const BOX: u32 = 1; // half extents
pub const SPHERE: u32 = 2; // radius, half length along y; in the tree 1 for the ends of a capsule
pub const CYLINDER: u32 = 3; // radius, half height, along y; how round its rims are
pub const CONE: u32 = 4; // bottom radius, top radius, half height, along y
pub const TORUS: u32 = 5; // ring radius around y, tube radius
pub const CIRCLE: u32 = 6;
pub const RECTANGLE: u32 = 7; // half extents; how round its corners are, or below 0 how much is cut off
pub const POLYGON: u32 = 8; // corner count, 1 with arcs
pub const STROKE: u32 = 9; // corner count, half width, 1 with arcs
pub const SLAB: u32 = 10; // height; with a taper also the width gained per unit of z, and at z = 0
pub const EXTRUDE: u32 = 11; // joins SLAB or SWEEP and profile; for a taper, a safety factor and SLAB's widths, or one for a circle's known slope and -1 after a TAPERED
pub const REVOLVE: u32 = 12;
pub const REVOLVED: u32 = 13; // ends a REVOLVE profile, finishes its texture coordinates
pub const SWEEP: u32 = 14; // path record count, 1 if closed; then points with a side between
pub const TAPERED: u32 = 15; // SWEEP that changes its width: path record count, width at the end, profile's extent
pub const MOVE: u32 = 16; // where the origin goes; can have a rotation
pub const SCALE: u32 = 17;
pub const ELONGATE: u32 = 18; // pulls space apart at the origin by these half lengths
pub const REFLECT: u32 = 19; // reflects the sample in the plane through the origin with this normal
pub const MIRROR: u32 = 20; // REFLECT, but only for a sample behind the plane
pub const ARRAY: u32 = 21; // count, 0 nearest or 1 second nearest copy, middle in steps; then the step between copies
pub const RING: u32 = 22; // ARRAY around y: count, 0 or 1 as in ARRAY, angle of the shape's middle
pub const RING_FLAT: u32 = 23; // RING in the plane of a profile, around the origin
pub const OFFSET: u32 = 24; // distance, 1 for a shell
pub const SCALE_DISTANCE: u32 = 25;
pub const DISPLACE: u32 = 26; // which height map, the height of white, how many units wide the image is
pub const CALM: u32 = 27; // makes a distance safe that RAW ones went into: how high they reach, their smallest scale
pub const SMOOTH: u32 = 28; // width, below 0 for a bevel, 1 or -1 for each operand; in the tree only a union, with its width and 1 for a bevel
pub const SEED: u32 = 29; // pushes the top distance again, can grow it slightly
pub const REGION: u32 = 30; // how many records measure a region, its NOTHING included; how far its paint fades
pub const SKIP_ADD: u32 = 31;
pub const SKIP_CUT: u32 = 32;
pub const NOTHING: u32 = 33; // only its bits; at the end of a REGION how far the paint fades, and 1
pub const MORPH: u32 = 34; // between two shapes: how much the second one counts, from 0 to 1
pub const WIRE: u32 = 35; // record count; then points with their radius, and an arc between
pub const CHAMFER_BOX: u32 = 36; // cuts the edges off a box: the most that x and y, y and z, and z and x can add up to
pub const CHAMFER_CONE: u32 = 37; // cuts the rims off a cylinder or cone: m, the most of r + m y, and of m r - y
pub const TRIM: u32 = 38; // for the next EXTRUDE: how round the edges around its ends are, or below 0 how much is cut off; a safety factor; 3 for a path: the planes of its ends, and where along it each counts

// Steps of the shape tree that no record is made of. They become bits of an
// instruction, or data that follows it.
pub const TRANSLATE: u32 = 64;
pub const ROTATE: u32 = 65;
pub const UNION: u32 = 66;
pub const INTERSECTION: u32 = 67; // width of the blend, 0 for a hard one, and 1 for a bevel
pub const DIFFERENCE: u32 = 68; // the same
pub const PAINT: u32 = 69; // which material; for a region also how far it fades, and 1
pub const SHELL: u32 = 70; // thickness
pub const VERTEX: u32 = 71;
pub const SIDE: u32 = 72; // direction of the profile's x along one SWEEP piece; after a TAPERED as long as the profile is wide where the piece starts
pub const STEP: u32 = 73; // vector from one ARRAY copy to the next
/// Which image, height. Cards leave the tree before it is written.
pub const CARD: u32 = 74;

/// Added to the height map's number in a DISPLACE whose distance goes into a
/// blend, an offset or another DISPLACE. The usual one jumps where the
/// interpreter knows more or less about the image, which would show there. A
/// raw one does not, but is too large next to a slope.
pub const RAW: u32 = 1 << 31;

// The first word of an instruction: its number, then what happens around it.
const NUMBER: u32 = 63;
const MATERIAL: u32 = 0xfff << 6;
const COMBINE: u32 = 3 << 18;
const PUSH: u32 = 1 << 20;
const POP: u32 = 1 << 21;
const POSITION: u32 = 1 << 22;
const ROTATION: u32 = 1 << 23;
/// The longest jump of a SKIP, which has the 26 bits above its number.
const MAX_JUMP: usize = (1 << 26) - 1;
/// A run of records shorter than this is cheaper to execute than to test.
/// From 3 to 6 the scenes in `benchmark` draw equally fast, and 8 is slower.
const MIN_SKIPPED: usize = 5;

/// An instruction, taken apart.
pub struct Word(pub u32);

impl Word {
    pub fn number(&self) -> u32 {
        self.0 & NUMBER
    }
    pub fn skips(&self) -> bool {
        matches!(self.number(), SKIP_ADD | SKIP_CUT)
    }
    /// How many records a SKIP jumps over.
    pub fn jump(&self) -> usize {
        (self.0 >> 6) as usize
    }
    fn has(&self, bits: u32) -> bool {
        !self.skips() && self.0 & bits != 0
    }
    pub fn pushes(&self) -> bool {
        self.has(PUSH)
    }
    pub fn pops(&self) -> bool {
        self.has(POP)
    }
    pub fn positioned(&self) -> bool {
        self.has(POSITION)
    }
    pub fn rotated(&self) -> bool {
        self.has(ROTATION)
    }
    /// The material that it paints with.
    pub fn material(&self) -> Option<u32> {
        self.has(MATERIAL).then(|| ((self.0 & MATERIAL) >> 6) - 1)
    }
    /// UNION, INTERSECTION or DIFFERENCE.
    pub fn combines(&self) -> Option<u32> {
        self.has(COMBINE)
            .then(|| UNION - 1 + ((self.0 & COMBINE) >> 18))
    }
}

/// Whether this NOTHING ends a REGION.
pub fn ends_region(op: &Instruction) -> bool {
    Word(op[0]).number() == NOTHING && op[2] != 0
}

/// How many records of corners follow a POLYGON or a STROKE.
pub fn corners(op: &Instruction) -> usize {
    let arcs = op[if Word(op[0]).number() == STROKE { 3 } else { 2 }] != 0;
    let count = op[1] as usize;
    if arcs {
        count
    } else {
        count.div_ceil(2)
    }
}

/// How many records an instruction takes, with the data that follows it.
pub fn length(op: &Instruction) -> usize {
    let word = Word(op[0]);
    let own = match word.number() {
        POLYGON | STROKE => corners(op),
        SWEEP | TAPERED | WIRE => op[1] as usize,
        ARRAY | SKIP_ADD | SKIP_CUT => 1,
        TRIM => op[3] as usize,
        _ => 0,
    };
    1 + word.positioned() as usize + word.rotated() as usize + own
}

/// The instructions of a program and where each one is. The records between
/// them are data.
pub fn instructions(ops: &[Instruction]) -> impl Iterator<Item = (usize, &Instruction)> {
    let mut next = 0;
    std::iter::from_fn(move || {
        let at = next;
        let op = ops.get(at)?;
        next += length(op);
        Some((at, op))
    })
}

/// Checks that the stacks balance, and returns how deep each one gets. The
/// distance that the interpreter starts with is on the stack from the start.
pub fn stack_depths(ops: &[Instruction]) -> Result<(usize, usize)> {
    if ops.len() > MAX_WORDS {
        return Err(format!("expanded program exceeds {MAX_WORDS} records"));
    }
    let broken = || String::from("invalid instruction or stack underflow");
    let (mut p, mut d) = (0usize, 1usize);
    let (mut positions, mut distances) = (0, 1);
    let mut end = 0;
    for (at, op) in instructions(ops) {
        end = at + length(op);
        let word = Word(op[0]);
        // SKIP reads the distance below it and jumps over a balanced run.
        if word.skips() {
            continue;
        }
        p += word.pushes() as usize;
        positions = positions.max(p);
        let taken = match word.number() {
            BOX..=SLAB | SWEEP | TAPERED | WIRE | SEED | REGION => {
                d += 1;
                0
            }
            EXTRUDE | SMOOTH | MORPH => 1,
            NOTHING => ends_region(op) as usize,
            REVOLVE..=REVOLVED | MOVE..=CALM | CHAMFER_BOX..=TRIM => 0,
            _ => return Err(broken()),
        };
        distances = distances.max(d);
        let taken = taken + word.combines().is_some() as usize;
        d = d.checked_sub(taken).filter(|d| *d > 0).ok_or_else(broken)?;
        p = p.checked_sub(word.pops() as usize).ok_or_else(broken)?;
    }
    if p != 0 || d != 1 || end != ops.len() {
        return Err("unbalanced program stacks".into());
    }
    if positions > STACK_SIZE || distances > STACK_SIZE {
        return Err(format!(
            "need {positions} positions and {distances} distances, limit {STACK_SIZE} each"
        ));
    }
    Ok((positions, distances))
}

/// Whether this step of the tree combines shapes with a blend between them,
/// and so needs their distances also where they are not the nearest.
pub fn blends(op: &Instruction) -> bool {
    op[0] == MORPH
        || matches!(op[0], SMOOTH | INTERSECTION | DIFFERENCE) && f32::from_bits(op[1]) > 0.0
}

/// Whether that blend is a flat bevel. Only for a step of the tree.
pub fn bevels(op: &Instruction) -> bool {
    matches!(op[0], SMOOTH | INTERSECTION | DIFFERENCE) && op[2] != 0
}

/// Where a shape's own space is in the one around it: turned about the
/// origin, and then moved.
#[derive(Clone, Copy)]
pub struct Place {
    at: [f64; 3],
    /// A quaternion: x, y, z, w.
    turn: [f64; 4],
}

impl Place {
    pub const HERE: Self = Self {
        at: [0.0; 3],
        turn: [0.0, 0.0, 0.0, 1.0],
    };
    /// Where this puts a TRANSLATE or a ROTATE of a shape drawn at `size`.
    pub fn then(&mut self, op: &Instruction, size: f64) {
        let v = [1, 2, 3].map(|i| f32::from_bits(op[i]) as f64);
        if op[0] == ROTATE {
            // About x first, then y, then z.
            for axis in [2, 1, 0] {
                let (sin, cos) = (v[axis] / 2.0).sin_cos();
                let mut turn = [0.0, 0.0, 0.0, cos];
                turn[axis] = sin;
                self.turn = product(self.turn, turn);
            }
        } else {
            let [x, y, z, w] = self.turn;
            let cross = |a: [f64; 3], b: [f64; 3]| {
                [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ]
            };
            let t = cross([x, y, z], v).map(|a| 2.0 * a);
            let more = cross([x, y, z], t);
            self.at = [0, 1, 2].map(|i| self.at[i] + size * (v[i] + w * t[i] + more[i]));
        }
    }
    fn position(&self) -> Option<Instruction> {
        let [x, y, z] = self.at.map(|x| (x as f32).to_bits());
        (self.at != [0.0; 3]).then_some([x, y, z, 0])
    }
    fn rotation(&self) -> Option<Instruction> {
        let turned = self.turn[..3] != [0.0; 3];
        turned.then(|| self.turn.map(|x| (x as f32).to_bits()))
    }
}

/// How wide the profile of a TAPERED is at each point of its path.
pub fn widths(op: &Instruction, path: &[Instruction]) -> Vec<f32> {
    let sides = path.iter().skip(1).step_by(2);
    let long = |side: &Instruction| {
        let [x, y, z] = [1, 2, 3].map(|i| f32::from_bits(side[i]));
        x.hypot(y).hypot(z)
    };
    let end = f32::from_bits(op[2]);
    sides.map(long).chain([end]).collect()
}

/// The turn `b` and then the turn `a`.
fn product(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// What the records of a shape in a SKIP depend on: its address, whether they
/// restore the position, and whether its distance counts beyond its sign.
pub type Key = (usize, bool, bool);

/// A shape's SKIP and all that it jumps over. Neither what is before nor what
/// comes after it changes these records, and all jumps in them are relative,
/// so they can be copied to another place.
#[derive(Clone)]
pub struct Block {
    key: Key,
    /// Its address must not be used for anything else.
    _shape: Shape,
    start: usize,
    len: usize,
    /// How many of the blocks right before this one are inside it.
    inside: usize,
}

/// A program and where its shapes are in it, for the next build to copy.
pub struct Written {
    ops: Arc<Vec<Instruction>>,
    /// In the order that they end.
    blocks: Vec<Block>,
    places: Quickly<Key, usize>,
}

impl Written {
    pub fn new(ops: Arc<Vec<Instruction>>, blocks: Vec<Block>) -> Self {
        let places = blocks.iter().enumerate().map(|(i, b)| (b.key, i));
        let places = places.collect();
        Self {
            ops,
            blocks,
            places,
        }
    }
}

/// Packs steps into records while they are written. A push waits for the
/// next instruction. Paint, a combine and a pop go into the last one, or into
/// a NOTHING if that has no place for them.
#[derive(Default)]
pub struct Writer<'a> {
    ops: Vec<Instruction>,
    push: bool,
    /// The last instruction, unless something can jump over it that may not
    /// jump over the next step.
    last: Option<usize>,
    /// What the last build wrote, and the parts of this one to keep.
    old: Option<&'a Written>,
    blocks: Vec<Block>,
}

impl<'a> Writer<'a> {
    pub fn new(old: Option<&'a Written>) -> Self {
        // A little more than last time, so that it rarely has to grow.
        let room = old.map_or(0, |old| old.ops.len() + old.ops.len() / 64);
        Self {
            ops: Vec::with_capacity(room),
            old,
            ..Self::default()
        }
    }
    pub fn finish(mut self) -> (Vec<Instruction>, Vec<Block>) {
        self.flush();
        (self.ops, self.blocks)
    }
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// Writes one step. The records of a shape or a path come with it.
    pub fn step(&mut self, op: &Instruction, data: &[Instruction]) {
        match op[0] {
            MORPH => self.start(*op),
            _ if blends(op) => {
                // One smooth minimum does all three: max(a, b) = -min(-a, -b).
                let [a, b] = match op[0] {
                    INTERSECTION => [-1f32, -1.0],
                    DIFFERENCE => [-1.0, 1.0],
                    _ => [1.0, 1.0],
                };
                let width = f32::from_bits(op[1]);
                let width = if bevels(op) { -width } else { width };
                self.start(instruction(SMOOTH, &[width, a, b]));
            }
            UNION | INTERSECTION | DIFFERENCE => {
                let combine = (op[0] - UNION + 1) << 18;
                self.tail(COMBINE, combine);
            }
            // The first paint of a whole shape leaves nothing for the next.
            PAINT => {
                let painted = self.last.map(|at| self.ops[at][0]);
                if painted.is_none_or(|w| w & MATERIAL == 0 || w & COMBINE != 0) {
                    self.tail(MATERIAL | COMBINE, material(op));
                }
            }
            SHELL => {
                let half = 0.5 * f32::from_bits(op[1]);
                self.start([OFFSET, half.to_bits(), 1, 0]);
            }
            _ => {
                self.start(*op);
                self.data(op, data);
            }
        }
    }

    /// Writes a shape that stands somewhere, without moving the sample.
    pub fn shape(&mut self, op: &Instruction, data: &[Instruction], place: &Place) {
        let (position, rotation) = (place.position(), place.rotation());
        let mut placed = *op;
        placed[0] |= if position.is_some() { POSITION } else { 0 };
        placed[0] |= if rotation.is_some() { ROTATION } else { 0 };
        self.start(placed);
        self.ops.extend(position);
        self.ops.extend(rotation);
        self.data(op, data);
    }

    /// Moves the sample into the space of what follows.
    pub fn moved(&mut self, place: &Place) {
        let (position, rotation) = (place.position(), place.rotation());
        if position.is_none() && rotation.is_none() {
            return;
        }
        let [x, y, z, _] = position.unwrap_or_default();
        let turned = if rotation.is_some() { ROTATION } else { 0 };
        self.start([MOVE | turned, x, y, z]);
        self.ops.extend(rotation);
    }

    pub fn push(&mut self) {
        self.flush();
        self.push = true;
    }
    pub fn pop(&mut self) {
        if !std::mem::take(&mut self.push) {
            self.tail(POP, POP);
        }
    }

    /// Starts a SKIP for the records that follow and returns where they
    /// begin. They will be combined with the top of the stack by `op`.
    pub fn guard(&mut self, bound: &Aabb, op: &Instruction) -> usize {
        self.flush();
        // What is farther than the top of the stack loses to it in a hard
        // union. In a smooth one it does so beyond the width of the blend. A
        // cutter only counts where it reaches deeper than the surface is away,
        // or almost as deep when it is smooth.
        let (skip, margin) = match op[0] {
            DIFFERENCE => (SKIP_CUT, op[1]),
            SMOOTH => (SKIP_ADD, op[1]),
            _ => (SKIP_ADD, 0),
        };
        let [x, y, z] = bound.centre().map(f32::to_bits);
        // Padded so rounding never skips a shape that touches its box.
        let half = bound.half().map(|h| (h * 1.0001 + 1e-5).to_bits());
        self.ops.push([skip, margin, x, y]);
        self.ops.push([z, half[0], half[1], half[2]]);
        self.last = None;
        self.ops.len()
    }

    /// Finishes the SKIP that `guard` started, or removes it when the run it
    /// would jump over turned out too short to be worth a test. Says whether
    /// it stays.
    pub fn close(&mut self, start: usize) -> bool {
        self.flush();
        let run = self.ops.len() - start;
        if (MIN_SKIPPED..=MAX_JUMP).contains(&run) {
            self.ops[start - 2][0] |= (run as u32) << 6;
            // What comes next is not part of the run.
            self.last = None;
            true
        } else {
            self.ops.drain(start - 2..start);
            self.last = self.last.map(|at| at - 2);
            let inside = |block: &&mut Block| block.start >= start;
            for block in self.blocks.iter_mut().rev().take_while(inside) {
                block.start -= 2;
            }
            false
        }
    }

    /// Copies what the last build wrote for this shape, its SKIP included.
    /// False if there is nothing to copy.
    pub fn again(&mut self, key: &Key) -> bool {
        let Some((old, at)) = self.old.and_then(|old| Some((old, *old.places.get(key)?))) else {
            return false;
        };
        self.flush();
        let block = &old.blocks[at];
        let start = self.ops.len();
        self.ops
            .extend_from_slice(&old.ops[block.start..block.start + block.len]);
        self.last = None;
        // The next build may need only a part of it.
        let inside = old.blocks[at - block.inside..=at].iter();
        self.blocks.extend(inside.map(|inner| Block {
            start: inner.start - block.start + start,
            ..inner.clone()
        }));
        true
    }
    /// How many blocks there are so far.
    pub fn blocks(&self) -> usize {
        self.blocks.len()
    }
    /// Remembers the SKIP that has just been closed and all it jumps over.
    /// `before` is how many blocks there were when it started.
    pub fn keep(&mut self, key: Key, shape: &Shape, start: usize, before: usize) {
        self.blocks.push(Block {
            key,
            _shape: shape.clone(),
            start: start - 2,
            len: self.ops.len() + 2 - start,
            inside: self.blocks.len() - before,
        });
    }

    /// Starts the records that measure a region for this paint.
    pub fn region(&mut self, paint: &Instruction) -> usize {
        self.flush();
        self.ops.push([REGION, 0, paint[2], 0]);
        self.last = None;
        self.ops.len()
    }
    pub fn close_region(&mut self, start: usize, paint: &Instruction) {
        self.start([NOTHING | material(paint), paint[2], 1, 0]);
        self.ops[start - 1][1] = (self.ops.len() - start) as u32;
        // Where only the distance counts, the paint is jumped over too.
        self.last = None;
    }

    fn start(&mut self, mut op: Instruction) {
        if std::mem::take(&mut self.push) {
            op[0] |= PUSH;
        }
        self.last = Some(self.ops.len());
        self.ops.push(op);
    }
    /// Sets `bits` in the last instruction if it has none of `taken`.
    fn tail(&mut self, taken: u32, bits: u32) {
        match self.last {
            Some(at) if self.ops[at][0] & taken == 0 => self.ops[at][0] |= bits,
            _ => self.start([NOTHING | bits, 0, 0, 0]),
        }
    }
    /// A push that nothing took goes on its own.
    fn flush(&mut self) {
        if self.push {
            self.start([NOTHING, 0, 0, 0]);
        }
    }
    /// The tree has a number in front of each point, but not in a WIRE.
    /// Records have none.
    fn data(&mut self, op: &Instruction, data: &[Instruction]) {
        if matches!(op[0], POLYGON | STROKE) && corners(op) < data.len() {
            let pair = |two: &[Instruction]| {
                let [x, y] = two.get(1).map_or([0; 2], |p| [p[1], p[2]]);
                [two[0][1], two[0][2], x, y]
            };
            self.ops.extend(data.chunks(2).map(pair));
        } else if matches!(op[0], WIRE | TRIM) {
            self.ops.extend(data);
        } else {
            self.ops.extend(data.iter().map(|p| [p[1], p[2], p[3], 0]));
        }
    }
}

/// The bits of a PAINT's material.
fn material(paint: &Instruction) -> u32 {
    (f32::from_bits(paint[1]) as u32 + 1) << 6
}

/// The same program without its SKIPs.
#[cfg(test)]
pub fn without_skips(ops: &[Instruction]) -> Vec<Instruction> {
    let skipped = |op: &Instruction| Word(op[0]).skips();
    // How many records are left of those before each one.
    let mut before = vec![0; ops.len() + 1];
    for (at, op) in instructions(ops) {
        for k in at..at + length(op) {
            before[k + 1] = before[k] + !skipped(op) as usize;
        }
    }
    let mut left: Vec<Instruction> = Vec::new();
    for (at, op) in instructions(ops).filter(|(_, op)| !skipped(op)) {
        let start = left.len();
        left.extend(&ops[at..at + length(op)]);
        if Word(op[0]).number() == REGION {
            let end = at + 1 + op[1] as usize;
            left[start][1] = (before[end] - before[at + 1]) as u32;
        }
    }
    left
}

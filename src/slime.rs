//! Construction produces typed shape trees. Emission visits them in sample order.
mod bounds;
mod dump;
mod eval;
mod params;
mod syntax;
#[cfg(test)]
mod tests;

use crate::texture::Image;
use bounds::{Aabb, Placement};
pub use params::Frame;
pub use params::Parameter;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
type Result<T> = std::result::Result<T, String>;
pub type Instruction = [u32; 4];

const ROTATE: u32 = 1;
const BOX: u32 = 2;
const SPHERE: u32 = 3;
const TRANSLATE: u32 = 4;
const PUSH_POSITION: u32 = 5;
const POP_POSITION: u32 = 6;
const UNION: u32 = 7;
const INTERSECTION: u32 = 8;
const DIFFERENCE: u32 = 9;
const SMOOTH: u32 = 10;
const OFFSET: u32 = 11;
const SHELL: u32 = 12;
const SCALE: u32 = 13;
const SCALE_DISTANCE: u32 = 14;
const CIRCLE: u32 = 15;
const RECTANGLE: u32 = 16;
const POLYGON: u32 = 17;
const VERTEX: u32 = 18;
const SLAB: u32 = 19;
const EXTRUDE: u32 = 20;
const REVOLVE: u32 = 21;
const SKIP: u32 = 22;
const CENTRE: u32 = 23;
const HALF_SIZE: u32 = 24;
/// Follows the profile of a REVOLVE, to finish its texture coordinates.
const REVOLVED: u32 = 25;
/// Gives a material the weight that no paint inside has claimed.
const PAINT: u32 = 26;
/// How many materials a model can have, the default one included. `paint`
/// turns every material into its number in the list, and the interpreter
/// keeps the four that weigh most at each point of the surface.
pub const MAX_MATERIALS: usize = 256;
/// Folds space onto one copy of what follows: the count, 0 for the nearest
/// copy or 1 for the second nearest, and where the shape's middle is along
/// the step, in steps. A STEP follows it.
const ARRAY: u32 = 27;
/// The vector from one copy of an ARRAY to the next.
const STEP: u32 = 28;

/// What a painted surface is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub color: Color,
    /// From 0, a mirror, to 1, matte.
    pub roughness: f32,
    /// From 0, not a metal, to 1, a metal.
    pub metallic: f32,
    /// How many units wide and high the image of a texture is.
    pub scale: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Color {
    /// Red, green and blue from 0 to 1.
    Rgb([f32; 3]),
    /// The path of an image, from the folder of the .slime file.
    Texture(String),
}

/// The material of what nothing painted: slot 0.
impl Default for Material {
    fn default() -> Self {
        Self {
            color: Color::Rgb([0.8; 3]),
            roughness: 0.5,
            metallic: 0.0,
            scale: 1.0,
        }
    }
}
/// A run of records shorter than this is cheaper to execute than to test.
const MIN_SKIPPED: usize = 8;
/// A rotation gets its own test when the box around the turned shape
/// is this many times larger than the shape's own box.
const LOOSE: f32 = 1.5;
/// Cleared by --no-cull: emit no SKIP and give the program no bound, to
/// compare a culled picture with the plain one.
pub static CULL: AtomicBool = AtomicBool::new(true);
const STACK_SIZE: usize = 16;
const MAX_NESTING: usize = 96;
const MAX_WORDS: usize = 1 << 20;
/// The most boxes that the viewer draws.
const MAX_OUTLINES: usize = 256;

#[derive(Debug)]
pub struct Program {
    pub ops: Vec<Instruction>,
    pub positions: usize,
    pub distances: usize,
    /// A box around the whole model. None without culling.
    pub bound: Option<Bound>,
    /// Boxes to draw: the whole model's, then every hard union's. Each is a
    /// centre and three half axes in world space. The centre's fourth number
    /// is how deeply the union is nested: 0 for the whole model, 1 for an
    /// outermost union.
    pub outlines: Vec<[[f32; 4]; 4]>,
    /// The numeric inputs of the entry function. Their values are written into the
    /// records, so call `refresh` after changing one.
    pub params: Vec<Parameter>,
    /// The lowest and highest corner of a box around the model on the
    /// world's axes. Meshing samples this box.
    pub span: [[f32; 3]; 2],
    /// Every material that the model uses. PAINT names one by its place
    /// here. The first is the default material, for what nothing painted.
    pub materials: Vec<Material>,
    /// The image of each material that has a texture for its colour.
    pub images: Vec<Option<Image>>,
    /// The parts that an export writes as objects of their own. Empty when
    /// the model is one object.
    pub objects: Vec<Object>,
    /// The name of the function that was built.
    pub entry: String,
    source: String,
    /// Where the paths of textures start: the folder of the source file.
    folder: PathBuf,
}

/// A part of the model that stands by itself: an operand of the model's
/// outermost union, or what an array repeats.
#[derive(Debug)]
pub struct Object {
    /// The part where its first copy stands. Only what meshing needs of a
    /// program is filled in.
    pub program: Program,
    /// The rows of an array around the part, outermost last: how many
    /// copies, and the step from one to the next in the world.
    pub rows: Vec<(u32, [f32; 3])>,
}

/// The most copies of one object that an export writes.
const MAX_COPIES: usize = 100_000;

impl Object {
    /// Where each copy stands, from the first.
    pub fn offsets(&self) -> Result<Vec<[f32; 3]>> {
        let copies: usize = self.rows.iter().map(|(count, _)| *count as usize).product();
        if copies > MAX_COPIES {
            return Err(format!(
                "an array makes {copies} copies, and an export holds {MAX_COPIES} of one object"
            ));
        }
        let mut offsets = vec![[0.0; 3]];
        for (count, step) in &self.rows {
            let row = |k: u32| step.map(|x| x * k as f32);
            let at =
                |from: &[f32; 3], by: [f32; 3]| [from[0] + by[0], from[1] + by[1], from[2] + by[2]];
            offsets = (0..*count)
                .flat_map(|k| offsets.iter().map(move |from| at(from, row(k))))
                .collect();
        }
        Ok(offsets)
    }
}

/// A part on its way to becoming an Object.
struct Part {
    shape: Shape,
    rows: Vec<(u32, [f32; 3])>,
}

/// Splits a solid into the parts that stand by themselves. Moving, turning,
/// scaling and painting a union is the same as doing it to each operand, and
/// an array is its shape in a row, so the split looks through those for the
/// outermost union and takes its operands. `whole` says no union has been
/// split yet: the operands of the one that is split stay whole.
fn split(shape: &Shape, whole: bool) -> Result<Vec<Part>> {
    let number = |op: &Instruction| [1, 2, 3].map(|i| f32::from_bits(op[i]));
    let rewrap = |inner: Vec<Part>, kind: &dyn Fn(Shape) -> Kind| -> Result<Vec<Part>> {
        let wrapped = |part: Part| {
            Ok(Part {
                shape: Node::new(shape.dim, shape.radius, kind(part.shape))?,
                rows: part.rows,
            })
        };
        inner.into_iter().map(wrapped).collect()
    };
    match &shape.kind {
        Kind::Fold(op, operands) if op[0] == UNION && whole => {
            let mut parts = Vec::new();
            for operand in operands {
                parts.extend(split(operand, false)?);
            }
            Ok(parts)
        }
        Kind::Transform(op, child) if matches!(op[0], TRANSLATE | ROTATE | SCALE) => {
            let mut parts = rewrap(split(child, whole)?, &|s| Kind::Transform(*op, s))?;
            // A step inside the transform, as the world has it.
            for (_, step) in parts.iter_mut().flat_map(|part| &mut part.rows) {
                *step = match op[0] {
                    ROTATE => bounds::rotated(*step, number(op)),
                    SCALE => step.map(|x| x * number(op)[0]),
                    _ => *step,
                };
            }
            Ok(parts)
        }
        Kind::Modifier(op, child) if op[0] == PAINT => {
            rewrap(split(child, whole)?, &|s| Kind::Modifier(*op, s))
        }
        Kind::Array(fold, step, child) if shape.dim == 3 => {
            let mut parts = split(child, whole)?;
            for part in &mut parts {
                part.rows
                    .push((f32::from_bits(fold[1]) as u32, number(step)));
            }
            Ok(parts)
        }
        _ => Ok(vec![Part {
            shape: shape.clone(),
            rows: Vec::new(),
        }]),
    }
}

/// The box that the sphere tracer clips rays to.
#[derive(Debug, Clone, Copy)]
pub struct Bound {
    pub centre: [f32; 3],
    pub half: [f32; 3],
    /// The angles of the rotation that turns the box with the model.
    pub turn: [f32; 3],
}

impl Program {
    /// The uniform data for one frame: the viewport and the bounding box.
    pub fn frame(&self, width: u32, height: u32, show_bounds: bool) -> Frame {
        let outlines = if show_bounds { self.outlines.len() } else { 0 };
        let mut frame: Frame = Default::default();
        frame[0] = [width as f32, height as f32, 0.0, outlines as f32];
        if let Some(bound) = &self.bound {
            let [x, y, z] = bound.centre;
            frame[1] = [x, y, z, 1.0];
            let [x, y, z] = bound.half;
            frame[2] = [x, y, z, 0.0];
            let [x, y, z] = bound.turn;
            frame[3] = [x, y, z, 0.0];
        }
        frame
    }

    /// Encodes the source again with the parameters' current values. On an
    /// error the program is left as it was.
    pub fn refresh(&mut self) -> Result<()> {
        *self = build(&self.source, &self.entry, &self.params, &self.folder)?;
        Ok(())
    }
}

type Shape = Rc<Node>;
struct Node {
    dim: u8,
    /// Reach from the local origin, the bound of last resort.
    radius: f32,
    /// A box on the local axes that encloses the shape.
    bound: Aabb,
    depth: usize,
    kind: Kind,
}

enum Kind {
    Leaf(Instruction),
    Polygon(Vec<Instruction>),
    Transform(Instruction, Shape),
    Modifier(Instruction, Shape),
    Extrude(Instruction, Shape),
    /// Copies in a row: the ARRAY and STEP records, and the shape.
    Array(Instruction, Instruction, Shape),
    Fold(Instruction, Vec<Shape>),
}

fn simple(code: u32) -> Instruction {
    [code, 0, 0, 0]
}
fn instruction(code: u32, args: &[f32]) -> Instruction {
    let mut op = simple(code);
    for (i, x) in args.iter().enumerate() {
        op[1 + i] = x.to_bits();
    }
    op
}

impl Node {
    fn new(dim: u8, radius: f32, kind: Kind) -> Result<Shape> {
        let depth = match &kind {
            Kind::Leaf(_) | Kind::Polygon(_) => 0,
            Kind::Transform(_, s) | Kind::Modifier(_, s) | Kind::Extrude(_, s) => s.depth + 1,
            Kind::Array(_, _, s) => s.depth + 1,
            Kind::Fold(_, ss) => 1 + ss.iter().map(|s| s.depth).max().unwrap_or(0),
        };
        if depth > MAX_NESTING {
            return Err("shape nesting limit exceeded".into());
        }
        if !(radius * 8.0).is_finite() {
            return Err("shape size is not finite".into());
        }
        Ok(Rc::new(Node {
            dim,
            bound: bounds::of(dim, radius, &kind),
            radius,
            depth,
            kind,
        }))
    }
    /// Collects the box of every hard union of solids, placed in the world.
    /// `level` counts the unions around this shape, starting at 1.
    fn outline(&self, at: Placement, level: u32, out: &mut Vec<[[f32; 4]; 4]>) {
        if out.len() >= MAX_OUTLINES {
            return;
        }
        match &self.kind {
            Kind::Fold(op, ss) => {
                if op[0] == UNION {
                    out.push(at.outline(&self.bound, level));
                }
                let below = level + (op[0] == UNION) as u32;
                ss.iter().for_each(|s| s.outline(at, below, out));
            }
            Kind::Transform(op, s) => {
                if let Some(at) = at.under(op) {
                    s.outline(at, level, out)
                }
            }
            // The boxes of the first copy.
            Kind::Modifier(_, s) | Kind::Array(_, _, s) => s.outline(at, level, out),
            // Profiles are flat and their boxes have no depth to draw.
            Kind::Leaf(_) | Kind::Polygon(_) | Kind::Extrude(..) => {}
        }
    }
    /// Starts a SKIP for the records that follow and returns where they begin.
    fn guard(ops: &mut Vec<Instruction>, bound: &Aabb, leave_distance: bool) -> usize {
        ops.push([SKIP, 0, leave_distance as u32, 0]);
        let [x, y, z] = bound.centre().map(f32::to_bits);
        ops.push([CENTRE, x, y, z]);
        // Padded so rounding never skips a shape that touches its box.
        let [x, y, z] = bound.half().map(|h| (h * 1.0001 + 1e-5).to_bits());
        ops.push([HALF_SIZE, x, y, z]);
        ops.len()
    }
    /// Finishes the SKIP that `guard` started, or removes it when the run
    /// it would jump over turned out too short to be worth a test.
    fn close(ops: &mut Vec<Instruction>, start: usize, run: usize) {
        if run < MIN_SKIPPED {
            ops.drain(start - 3..start);
        } else {
            ops[start - 3][1] = (ops.len() - start) as u32;
        }
    }
    // Positions are live only until the last sibling. Distances are reduced eagerly.
    //
    // `guarded` says the distance on top of the stack when this shape starts
    // is a hard union's result so far, and that this shape's own distance
    // will be merged into it by that union. Only then may a SKIP compare
    // against the top of the stack.
    fn emit(&self, ops: &mut Vec<Instruction>, preserve: bool, guarded: bool) -> Result<()> {
        if ops.len() >= MAX_WORDS {
            return Err(format!("expanded program exceeds {MAX_WORDS} records"));
        }
        let cull = CULL.load(Ordering::Relaxed);
        match &self.kind {
            Kind::Leaf(op) => ops.push(*op),
            Kind::Polygon(points) => {
                ops.push([POLYGON, points.len() as u32, 0, 0]);
                ops.extend(points);
            }
            Kind::Transform(op, child) => {
                if preserve {
                    ops.push(simple(PUSH_POSITION))
                }
                ops.push(*op);
                let code = op[0];
                // Moving or turning the sample leaves distances as they are,
                // so the union's result is still on top for the child.
                let guarded = guarded && matches!(code, TRANSLATE | ROTATE);
                // A box around a turned shape is mostly empty when the shape
                // is long. Past the ROTATE the shape is back on its own axes,
                // where its box fits. This SKIP leaves the box distance in the
                // shape's place for the union that follows.
                let tight = cull
                    && guarded
                    && code == ROTATE
                    && self.bound.size(self.dim) > LOOSE * child.bound.size(child.dim);
                let start = tight.then(|| Self::guard(ops, &child.bound, true));
                child.emit(ops, false, guarded)?;
                if let Some(start) = start {
                    Self::close(ops, start, ops.len() - start);
                }
                if code == SCALE {
                    ops.push([SCALE_DISTANCE, op[1], op[2], op[3]]);
                }
                if code == REVOLVE {
                    ops.push(simple(REVOLVED));
                }
                if preserve {
                    ops.push(simple(POP_POSITION))
                }
            }
            Kind::Modifier(op, child) => {
                child.emit(ops, preserve, false)?;
                ops.push(*op);
            }
            Kind::Array(fold, step, child) => {
                // The nearest surface is on the copy the sample is nearest
                // to or on the next one, so the shape is measured in those
                // two and no others, however many copies there are.
                if f32::from_bits(fold[1]) < 1.5 {
                    return child.emit(ops, preserve, false);
                }
                ops.push(simple(PUSH_POSITION));
                ops.extend([*fold, *step]);
                child.emit(ops, false, false)?;
                ops.push(simple(POP_POSITION));
                if preserve {
                    ops.push(simple(PUSH_POSITION))
                }
                ops.extend([[fold[0], fold[1], 1f32.to_bits(), fold[3]], *step]);
                child.emit(ops, false, false)?;
                ops.push(simple(UNION));
                if preserve {
                    ops.push(simple(POP_POSITION))
                }
            }
            Kind::Extrude(slab, child) => {
                // Sample Z before any local profile transforms can change the point.
                ops.push(*slab);
                child.emit(ops, preserve, false)?;
                ops.push(simple(EXTRUDE));
            }
            Kind::Fold(op, children) => {
                let hard = op[0] == UNION;
                for (i, child) in children.iter().enumerate() {
                    // A later operand of a hard union cannot lower the result
                    // while the sample is farther from the operand's box than
                    // from the surface found so far. SKIP makes that test and
                    // jumps over the operand and its UNION.
                    let skip = cull && hard && i > 0;
                    let start = skip.then(|| Self::guard(ops, &child.bound, false));
                    // The first operand of a guarded union starts with the
                    // outer union's result on top, as the union itself does.
                    let guarded = hard && (i > 0 || guarded);
                    child.emit(ops, preserve || i + 1 < children.len(), guarded)?;
                    if i > 0 {
                        ops.push(*op)
                    }
                    if let Some(start) = start {
                        Self::close(ops, start, ops.len() - start - 1);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Checks that the stacks balance, and returns how deep each one gets.
fn stack_depths(ops: &[Instruction]) -> Result<(usize, usize)> {
    if ops.len() > MAX_WORDS {
        return Err(format!("expanded program exceeds {MAX_WORDS} records"));
    }
    let (mut p, mut d) = (0usize, 0usize);
    let (mut positions, mut distances) = (0, 0);
    for op in ops {
        match op[0] {
            PUSH_POSITION => p += 1,
            POP_POSITION if p > 0 => p -= 1,
            BOX | SPHERE | CIRCLE | RECTANGLE | POLYGON | SLAB => d += 1,
            UNION | INTERSECTION | DIFFERENCE | SMOOTH | EXTRUDE if d >= 2 => d -= 1,
            OFFSET | SHELL | SCALE_DISTANCE | REVOLVED | PAINT if d > 0 => {}
            ROTATE | TRANSLATE | SCALE | REVOLVE | VERTEX | CENTRE | HALF_SIZE | ARRAY | STEP => {}
            // SKIP reads the distance below it and jumps over a balanced run.
            SKIP if d > 0 => {}
            _ => return Err("invalid instruction or stack underflow".into()),
        }
        positions = positions.max(p);
        distances = distances.max(d);
    }
    if p != 0 || d != 1 {
        return Err("unbalanced program stacks".into());
    }
    if positions > STACK_SIZE || distances > STACK_SIZE {
        return Err(format!(
            "need {positions} positions and {distances} distances, limit {STACK_SIZE} each"
        ));
    }
    Ok((positions, distances))
}

/// Tests call their entry function `myshape`.
#[cfg(test)]
pub fn encode(source: &str) -> Result<Program> {
    build(source, "myshape", &[], Path::new(""))
}

/// Encodes the solid that the function named `entry` returns. A parameter
/// of that function takes its value from the one in `chosen` that has its
/// name, if there is one. The paths of textures start at `folder`.
pub fn encode_with(
    source: &str,
    entry: &str,
    chosen: &[Parameter],
    folder: &Path,
) -> Result<Program> {
    build(source, entry, chosen, folder)
}

fn build(source: &str, entry: &str, chosen: &[Parameter], folder: &Path) -> Result<Program> {
    let forms = syntax::parse(source)?;
    let (shape, params, materials) = eval::construct(&forms, entry, chosen)?;
    let image = |material: &Material| match &material.color {
        Color::Texture(path) => crate::texture::read(&folder.join(path)).map(Some),
        Color::Rgb(_) => Ok(None),
    };
    let images = materials.iter().map(image).collect::<Result<Vec<_>>>()?;
    if shape.dim != 3 {
        return Err(format!(
            "{entry} returns a profile. Use extrude or revolve to make a solid"
        ));
    }
    let mut ops = Vec::new();
    shape.emit(&mut ops, false, false)?;
    let (positions, distances) = stack_depths(&ops)?;
    let mut objects = Vec::new();
    let parts = split(&shape, true)?;
    if parts.len() > 1 || parts.iter().any(|part| !part.rows.is_empty()) {
        for part in parts {
            let mut ops = Vec::new();
            part.shape.emit(&mut ops, false, false)?;
            let (positions, distances) = stack_depths(&ops)?;
            let program = Program {
                ops,
                positions,
                distances,
                bound: None,
                outlines: Vec::new(),
                params: Vec::new(),
                span: [part.shape.bound.min, part.shape.bound.max],
                materials: Vec::new(),
                images: Vec::new(),
                objects: Vec::new(),
                entry: entry.to_owned(),
                source: String::new(),
                folder: PathBuf::new(),
            };
            objects.push(Object {
                program,
                rows: part.rows,
            });
        }
    }
    let cull = CULL.load(Ordering::Relaxed);
    // Under a rotation of the whole model, the box of what is turned fits
    // better than a box around the turned shape.
    let (inner, turn) = match &shape.kind {
        Kind::Transform(op, child) if op[0] == ROTATE => {
            (child.bound, [1, 2, 3].map(|i| f32::from_bits(op[i])))
        }
        _ => (shape.bound, [0.0; 3]),
    };
    // Padded so that surfaces touching the box stay inside it.
    let half = inner.half().map(|h| h * 1.001 + 1e-4);
    let centre = inner.centre();
    let mut outlines = Vec::new();
    if cull {
        let unit = |i: usize| [0, 1, 2].map(|j| (i == j) as u8 as f32 * half[i]);
        let c = bounds::rotated(centre, turn);
        let axis = |i: usize| {
            let [x, y, z] = bounds::rotated(unit(i), turn);
            [x, y, z, 0.0]
        };
        outlines.push([[c[0], c[1], c[2], 0.0], axis(0), axis(1), axis(2)]);
        shape.outline(Placement::WORLD, 1, &mut outlines);
    }
    Ok(Program {
        ops,
        positions,
        distances,
        bound: cull.then_some(Bound { centre, half, turn }),
        outlines,
        params,
        span: [shape.bound.min, shape.bound.max],
        materials,
        images,
        objects,
        entry: entry.to_owned(),
        source: source.to_owned(),
        folder: folder.to_owned(),
    })
}

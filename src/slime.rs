//! Construction produces typed shape trees. Emission visits them in sample order.
mod bounds;
mod boxes;
mod cards;
mod curve;
mod dump;
mod emit;
mod eval;
#[cfg(test)]
pub mod measure;
#[cfg(not(test))]
mod measure;
mod params;
mod syntax;
#[cfg(test)]
mod tests;

use crate::heights::{self, HeightMap};
use crate::texture::Image;
use bounds::{Aabb, Placement};
pub use boxes::boxes;
pub use cards::Card;
pub use params::Frame;
pub use params::Parameter;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
type Result<T> = std::result::Result<T, String>;
pub type Instruction = [u32; 4];

/// How many materials a model can have, the default one included. The
/// interpreter keeps the four that weigh most at each point of the surface.
pub const MAX_MATERIALS: usize = 256;

// The instructions of the interpreter: 44 in total.
//   Solids:           BOX, SPHERE, CYLINDER, CONE, TORUS
//   Profiles:         CIRCLE, RECTANGLE, POLYGON, STROKE
//   Profile to solid: SLAB, EXTRUDE, REVOLVE, REVOLVED, SWEEP, TAPERED
//   Move the sample:  ROTATE, TRANSLATE, SCALE, ELONGATE, REFLECT, MIRROR
//   Repeat:           ARRAY, RING, RING_FLAT
//   Combine:          UNION, INTERSECTION, DIFFERENCE, SMOOTH
//   Change distance:  OFFSET, SHELL, SCALE_DISTANCE, DISPLACE, CALM
//   Material:         PAINT, REGION
//   Stack:            PUSH_POSITION, POP_POSITION, SEED
//   Culling:          SKIP
//   Data for others:  VERTEX, STEP, SIDE, CENTRE, HALF_SIZE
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
const POLYGON: u32 = 17; // VERTEX count, 1 with arcs
const VERTEX: u32 = 18;
const SLAB: u32 = 19; // height; with a taper also the width gained per unit of z, and at z = 0
const EXTRUDE: u32 = 20; // joins SLAB or SWEEP and profile; for a taper, a safety factor and SLAB's widths, or 0 and -1 after a TAPERED
const REVOLVE: u32 = 21;
const SKIP: u32 = 22;
const CENTRE: u32 = 23;
const HALF_SIZE: u32 = 24;
const REVOLVED: u32 = 25; // ends a REVOLVE profile, finishes its texture coordinates
const PAINT: u32 = 26; // gives a material the weight no paint inside has claimed; after a REGION, how far it fades and 1
const ARRAY: u32 = 27; // count, 0 nearest or 1 second nearest copy, middle in steps; then a STEP
const STEP: u32 = 28; // vector from one ARRAY copy to the next
const SEED: u32 = 29; // pushes the top distance again, can grow it slightly
const CYLINDER: u32 = 30; // radius, half height, along y
const CONE: u32 = 31; // bottom radius, top radius, half height, along y
const TORUS: u32 = 32; // ring radius around y, tube radius
const ELONGATE: u32 = 33; // pulls space apart at the origin by these half lengths
const STROKE: u32 = 34; // VERTEX count, half width, 1 with arcs
const SWEEP: u32 = 35; // path record count, 1 if closed; then VERTEX records with a SIDE between
const SIDE: u32 = 36; // direction of the profile's x along one SWEEP piece
const RING: u32 = 37; // ARRAY around y: count, 0 or 1 as in ARRAY, angle of the shape's middle
const RING_FLAT: u32 = 38; // RING in the plane of a profile, around the origin
const REFLECT: u32 = 39; // reflects the sample in the plane through the origin with this normal
const MIRROR: u32 = 40; // REFLECT, but only for a sample behind the plane
const DISPLACE: u32 = 41; // which height map, the height of white, how many units wide the image is
const CALM: u32 = 42; // makes a distance safe that RAW ones went into: how high they reach, their smallest scale
const REGION: u32 = 45; // how many records measure a region, PAINT included; how far its paint fades
const TAPERED: u32 = 44; // SWEEP that narrows: path record count, width gained per unit of the path, profile's extent
/// Which image, height. Only in the tree: cards leave it before emission.
const CARD: u32 = 43;
/// Added to the height map's number in a DISPLACE whose distance goes into a
/// blend, an offset or another DISPLACE. The usual one jumps where the
/// interpreter knows more or less about the image, which would show there. A
/// raw one does not, but is too large next to a slope.
const RAW: u32 = 1 << 31;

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
    /// Whether the image is laid through the world along the three axes,
    /// instead of by the texture coordinates of the shape.
    pub triplanar: bool,
    /// The light that the surface gives off by itself: red, green and blue
    /// from 0 to 1.
    pub emission: [f32; 3],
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
            triplanar: false,
            emission: [0.0; 3],
        }
    }
}
/// Cleared by --no-cull: emit no SKIP and give the program no bound, to
/// compare a culled picture with the plain one.
pub static CULL: AtomicBool = AtomicBool::new(true);
/// The distance that the interpreter starts with takes one place.
const STACK_SIZE: usize = 16;
const MAX_NESTING: usize = 96;
/// The most records of a program: 2 GiB of them. That is eight times as large as
/// wgpu's default limits let a buffer be, and sixteen times what they let a shader
/// read, so the GPU is asked for more. One that cannot do that takes shorter programs.
/// Twice as many would not fit the 32 bits that wgpu has for the size.
pub const MAX_WORDS: usize = 1 << 27;
/// How many boxes the Box view starts with at most.
const FEW_BOXES: usize = 5000;

#[derive(Debug, Clone)]
pub struct Program {
    pub ops: Vec<Instruction>,
    pub positions: usize,
    pub distances: usize,
    /// A box around the whole model. None without culling.
    pub bound: Option<Bound>,
    /// Boxes to draw: the whole model's, then every hard union's. Each is a
    /// centre and three half axes in world space. The centre's fourth number
    /// is how deeply the union is nested: 0 for the whole model, 1 for an
    /// outermost union. The least nested come first.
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
    pub images: Vec<Option<Arc<Image>>>,
    /// The height maps of the model. DISPLACE names one by its place here.
    pub heights: Vec<Arc<HeightMap>>,
    /// The cards, which the renderer draws beside the records, and the
    /// images that they name by place.
    pub cards: Vec<Card>,
    pub card_images: Vec<Arc<Image>>,
    /// The parts that an export writes as objects of their own. Empty when
    /// the model is one object.
    pub objects: Vec<Object>,
    /// The name of the function that was built.
    pub entry: String,
    source: String,
    /// Where the paths of textures start: the folder of the source file.
    folder: PathBuf,
}

impl Program {
    /// Whether it has a TAPERED.
    pub fn tapered(&self) -> bool {
        self.ops.iter().any(|op| op[0] == TAPERED)
    }
    /// Whether it has a PAINT that fades at the edge of its region.
    pub fn fades(&self) -> bool {
        self.ops.iter().any(|op| op[0] == PAINT && op[2] != 0)
    }
}

/// A part of the model that stands by itself: an operand of the model's
/// outermost union, or what an array repeats.
#[derive(Debug, Clone)]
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
        // The region paints each part where that stands. In a row it would
        // paint every copy like the first, so a row stays whole.
        Kind::Region(op, region, child) => {
            let parts = split(child, whole)?;
            if parts.iter().any(|part| !part.rows.is_empty()) {
                return Ok(vec![Part {
                    shape: shape.clone(),
                    rows: Vec::new(),
                }]);
            }
            rewrap(parts, &|s| Kind::Region(*op, region.clone(), s))
        }
        Kind::Copies(fold, child) if shape.dim == 3 && fold[0][0] == ARRAY => {
            let mut parts = split(child, whole)?;
            for part in &mut parts {
                part.rows
                    .push((f32::from_bits(fold[0][1]) as u32, number(&fold[1])));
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
    pub fn frame(&self, width: u32, height: u32) -> Frame {
        let mut frame: Frame = Default::default();
        frame[0] = [width as f32, height as f32, 0.0, 0.0];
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

    /// How many of the boxes are nested no deeper than this.
    pub fn boxes_to(&self, depth: u32) -> usize {
        self.outlines
            .partition_point(|outline| outline[0][3] <= depth as f32)
    }

    /// How deeply the most nested box is.
    pub fn deepest(&self) -> u32 {
        self.outlines
            .last()
            .map_or(0, |outline| outline[0][3] as u32)
    }

    /// The depth down to which there are few enough boxes to see through.
    pub fn clear_depth(&self) -> u32 {
        let mut depths = (1..=self.deepest()).rev();
        depths
            .find(|depth| self.boxes_to(*depth) <= FEW_BOXES)
            .unwrap_or(1)
    }

    /// Encodes the source again with the parameters' current values. On an
    /// error the program is left as it was.
    pub fn refresh(&mut self) -> Result<()> {
        *self = build(&self.source, &self.entry, &self.params, &self.folder)?;
        Ok(())
    }

    /// The source with the parameters' current values as their defaults.
    /// Only the defaults that differ are written, and nothing else changes.
    pub fn with_defaults(&self, source: &str) -> Result<String> {
        let places = syntax::defaults(source, &self.entry);
        let mut changes = Vec::new();
        for p in self.params.iter().filter(|p| p.value != p.default) {
            let place = places.iter().find(|(name, _)| *name == p.name);
            let Some((_, place)) = place else {
                return Err(format!(
                    "the file has no default for {} in {}",
                    p.name, self.entry
                ));
            };
            changes.push((place.clone(), p.value));
        }
        // From the end, so that the places before stay right.
        changes.sort_by_key(|(place, _)| std::cmp::Reverse(place.start));
        let mut saved = source.to_owned();
        for (place, value) in changes {
            saved.replace_range(place, &value.to_string());
        }
        Ok(saved)
    }

    /// Takes over what `with_defaults` made of `source`, if that is what
    /// this program was built from.
    pub fn settle(&mut self, source: &str, saved: String) -> bool {
        if self.source != source {
            return false;
        }
        self.source = saved;
        for p in &mut self.params {
            p.default = p.value;
        }
        true
    }
}

type Shape = Rc<Node>;
#[derive(Clone)]
struct Node {
    dim: u8,
    /// Reach from the local origin, the bound of last resort.
    radius: f32,
    /// A box on the local axes that encloses the shape.
    bound: Aabb,
    /// A larger one, for where distances count beyond their sign: no sample
    /// is farther from it than from the shape.
    safe: Aabb,
    /// How far any surface in a profile is from the origin, that of a cutter
    /// included. A taper needs it to keep distances safe.
    extent: f32,
    depth: usize,
    /// About how many records the shape takes.
    records: usize,
    /// Whether there is a DISPLACE in it.
    displaced: bool,
    /// Whether there is a card in it.
    carded: bool,
    /// Whether there is nothing but cards in it.
    only_cards: bool,
    /// The call that made it, and whether it or a shape in it has one. Only
    /// --boxes asks for tags.
    tag: Option<Rc<boxes::Tag>>,
    tagged: bool,
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    Leaf(Instruction),
    /// A POLYGON or STROKE and its VERTEX records.
    Points(Instruction, Vec<Instruction>),
    Transform(Instruction, Shape),
    Modifier(Instruction, Shape),
    Extrude(Instruction, Shape),
    /// The SWEEP or TAPERED, the records of its path, and the profile.
    Sweep(Instruction, Vec<Instruction>, Shape),
    /// Equal copies: the records that fold space onto the nearest one, an
    /// ARRAY and its STEP or a RING, and the shape.
    Copies(Vec<Instruction>, Shape),
    Fold(Instruction, Vec<Shape>),
    /// A PAINT for the part of the shape that is in a region: the region, and
    /// the shape.
    Region(Instruction, Shape, Shape),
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
        let (depth, records) = match &kind {
            Kind::Leaf(_) => (0, 1),
            Kind::Points(_, points) => (0, 1 + points.len()),
            Kind::Transform(_, s) | Kind::Modifier(_, s) | Kind::Extrude(_, s) => {
                (s.depth + 1, s.records + 1)
            }
            Kind::Sweep(_, path, s) => (s.depth + 1, s.records + path.len() + 2),
            Kind::Copies(_, s) => (s.depth + 1, 2 * s.records),
            Kind::Region(_, region, s) => (
                1 + s.depth.max(region.depth),
                s.records + region.records + 2,
            ),
            Kind::Fold(_, ss) => (
                1 + ss.iter().map(|s| s.depth).max().unwrap_or(0),
                ss.iter().map(|s| s.records + 1).sum(),
            ),
        };
        if depth > MAX_NESTING {
            return Err("shape nesting limit exceeded".into());
        }
        if !(radius * 8.0).is_finite() {
            return Err("shape size is not finite".into());
        }
        let displaced = match &kind {
            Kind::Leaf(_) | Kind::Points(..) => false,
            Kind::Modifier(op, s) => op[0] == DISPLACE || s.displaced,
            Kind::Transform(_, s) | Kind::Extrude(_, s) | Kind::Sweep(_, _, s) => s.displaced,
            Kind::Copies(_, s) | Kind::Region(_, _, s) => s.displaced,
            Kind::Fold(_, shapes) => shapes.iter().any(|s| s.displaced),
        };
        let tagged = match &kind {
            Kind::Leaf(_) | Kind::Points(..) => false,
            Kind::Transform(_, s) | Kind::Modifier(_, s) | Kind::Copies(_, s) => s.tagged,
            Kind::Region(_, _, s) => s.tagged,
            Kind::Extrude(..) | Kind::Sweep(..) => false,
            Kind::Fold(_, shapes) => shapes.iter().any(|s| s.tagged),
        };
        Ok(Rc::new(Node {
            tag: None,
            tagged,
            carded: cards::within(&kind)?,
            only_cards: cards::only(&kind),
            displaced,
            dim,
            bound: bounds::of(dim, radius, &kind, true),
            safe: bounds::of(dim, radius, &kind, false),
            extent: bounds::extent(&kind),
            radius,
            depth,
            records,
            kind,
        }))
    }
    fn boxed(&self, tight: bool) -> Aabb {
        if tight {
            self.bound
        } else {
            self.safe
        }
    }
    /// Collects the box of every hard union of solids, placed in the world.
    /// `level` counts the unions around this shape, starting at 1.
    fn outline(&self, at: Placement, level: u32, out: &mut Vec<[[f32; 4]; 4]>) {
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
            Kind::Modifier(_, s) | Kind::Copies(_, s) | Kind::Region(_, _, s) => {
                s.outline(at, level, out)
            }
            // Profiles are flat and their boxes have no depth to draw.
            Kind::Leaf(_) | Kind::Points(..) | Kind::Extrude(..) | Kind::Sweep(..) => {}
        }
    }
}

/// Checks that the stacks balance, and returns how deep each one gets. The
/// distance that the interpreter starts with is on the stack from the start.
fn stack_depths(ops: &[Instruction]) -> Result<(usize, usize)> {
    if ops.len() > MAX_WORDS {
        return Err(format!("expanded program exceeds {MAX_WORDS} records"));
    }
    let (mut p, mut d) = (0usize, 1usize);
    let (mut positions, mut distances) = (0, 1);
    for op in ops {
        match op[0] {
            PUSH_POSITION => p += 1,
            POP_POSITION if p > 0 => p -= 1,
            BOX | SPHERE | CIRCLE | RECTANGLE | POLYGON | SLAB => d += 1,
            CYLINDER | CONE | TORUS | STROKE | SWEEP | TAPERED => d += 1,
            SEED if d > 0 => d += 1,
            UNION | INTERSECTION | DIFFERENCE | SMOOTH | EXTRUDE if d >= 2 => d -= 1,
            REGION if d > 0 => d += 1,
            PAINT if op[3] != 0 && d >= 2 => d -= 1,
            OFFSET | SHELL | SCALE_DISTANCE | REVOLVED | PAINT | DISPLACE | CALM if d > 0 => {}
            ROTATE | TRANSLATE | SCALE | REVOLVE | VERTEX | CENTRE | HALF_SIZE | ARRAY | STEP => {}
            SIDE | RING | RING_FLAT | REFLECT | MIRROR | ELONGATE => {}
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
    // What construction has read stays in memory until it is read again below.
    let (whole, params, materials, maps, pictures, _read) =
        eval::construct(&forms, entry, chosen, folder, None)?;
    let image = |material: &Material| match &material.color {
        Color::Texture(path) => crate::texture::shared(&folder.join(path)).map(Some),
        Color::Rgb(_) => Ok(None),
    };
    let images = materials.iter().map(image).collect::<Result<Vec<_>>>()?;
    let maps = maps
        .iter()
        .map(|path| heights::shared(&folder.join(&**path)));
    let heights = maps.collect::<Result<Vec<_>>>()?;
    let pixels = |map: &Arc<HeightMap>| map.width as usize * map.height as usize;
    if heights.iter().map(pixels).sum::<usize>() > heights::MAX_PIXELS {
        return Err(format!(
            "the height maps have more than {} pixels together",
            heights::MAX_PIXELS
        ));
    }
    if whole.dim != 3 {
        return Err(format!(
            "{entry} returns a profile. Use extrude or revolve to make a solid"
        ));
    }
    let pictures = pictures
        .iter()
        .map(|path| crate::texture::shared(&folder.join(&**path)));
    let card_images = pictures.collect::<Result<Vec<_>>>()?;
    let aspect = |image: &Arc<Image>| image.width as f32 / image.height as f32;
    let aspects: Vec<f32> = card_images.iter().map(aspect).collect();
    let mut cards = Vec::new();
    cards::collect(&whole, Placement::WORLD, &aspects, &mut cards)?;
    let solid = cards::solids(&whole)?;
    let shape = solid.map_or_else(cards::nothing, Ok)?;
    let ops = shape.program()?;
    let (positions, distances) = stack_depths(&ops)?;
    let mut objects = Vec::new();
    let parts = split(&shape, true)?;
    if parts.len() > 1 || parts.iter().any(|part| !part.rows.is_empty()) {
        for part in parts {
            let ops = part.shape.program()?;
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
                heights: heights.clone(),
                cards: Vec::new(),
                card_images: Vec::new(),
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
        outlines.sort_by(|a, b| a[0][3].total_cmp(&b[0][3]));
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
        heights,
        cards,
        card_images,
        objects,
        entry: entry.to_owned(),
        source: source.to_owned(),
        folder: folder.to_owned(),
    })
}

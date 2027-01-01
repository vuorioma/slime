//! Construction produces typed shape trees. Emission visits them in sample order.
mod bounds;
mod boxes;
mod cards;
mod code;
mod contact;
mod curve;
mod dump;
mod emit;
mod eval;
mod fields;
mod glass;
mod lamps;
#[cfg(test)]
pub mod measure;
#[cfg(not(test))]
mod measure;
mod memory;
mod painted;
mod params;
mod reach;
mod syntax;
mod volumes;
#[cfg(test)]
mod tests;
mod wire;

use crate::heights::{self, HeightMap};
use crate::texture::Image;
use bounds::{Aabb, Placement};
pub use boxes::boxes;
pub use cards::Card;
pub use contact::{floaters, overlaps};
pub use fields::Fields;
pub use glass::{Glass, MOST_PIECES};
pub use volumes::Volumes;
#[cfg(test)]
pub use code::without_skips;
use code::*;
use memory::Memory;
pub use params::Frame;
pub use params::{known, Parameter};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
type Result<T> = std::result::Result<T, String>;
pub type Instruction = [u32; 4];

/// How many materials a model can have, the default one included: as many as
/// the 12 bits of an instruction can name beside none. The
/// interpreter keeps the four that weigh most at each point of the surface.
pub const MAX_MATERIALS: usize = 4095;
/// How far a ray goes, its most steps, and how many times a path of the render mode goes
/// on from a surface, unless they are told otherwise.
pub const DISTANCE: f32 = 1000.0;
pub const STEPS: u32 = 512;
pub const BOUNCES: u32 = 2;
/// How many different images they can have: the layers that wgpu's default
/// limits let an image have. Materials with the same image share it.
const MAX_IMAGES: usize = 256;

/// What a painted surface is made of.
#[derive(Debug, Clone, PartialEq)]
pub struct Material {
    pub color: Color,
    /// From 0, a mirror, to 1, matte.
    pub roughness: f32,
    /// From 0, not a metal, to 1, a metal.
    pub metallic: f32,
    /// The path of an ORM map: an image with the occlusion in red, roughness in
    /// green and metalness in blue. The two numbers above are factors for it.
    pub orm: Option<String>,
    /// How many units wide and high the image of a texture is.
    pub scale: f32,
    /// The point of the image that goes where its upper left corner would be,
    /// from 0 to 1 to the right and down.
    pub offset: [f32; 2],
    /// Whether the image is laid through the world along the three axes,
    /// instead of by the texture coordinates of the shape.
    pub triplanar: bool,
    /// The light that the surface gives off by itself: red, green and blue
    /// from 0. More than 1 is brighter than a screen shows.
    pub emission: [f32; 3],
    /// How much of the light that it does not reflect goes through it.
    pub transmission: f32,
    /// The index of refraction: how much that light bends.
    pub ior: f32,
    /// How dense it is, if it fills a shape instead of being on its surface. The emission
    /// is then for each unit of depth and of density.
    pub density: Option<f32>,
    /// What works it out from point to point, if it differs over the surface. The rest is
    /// then what the mesh shows.
    pub fields: Option<Arc<Fields>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Color {
    /// Red, green and blue from 0 to 1.
    Rgb([f32; 3]),
    /// The path of an image, from the folder of the .slime file.
    Texture(String),
}

/// The material of slot 0: of what a cutter without paint has cut, if nothing around
/// it is painted either.
impl Default for Material {
    fn default() -> Self {
        Self {
            color: Color::Rgb([0.8; 3]),
            roughness: 0.5,
            metallic: 0.0,
            orm: None,
            scale: 1.0,
            offset: [0.0; 2],
            triplanar: false,
            emission: [0.0; 3],
            transmission: 0.0,
            ior: 1.5,
            density: None,
            fields: None,
        }
    }
}
impl Material {
    /// What a surface gets when an image of its material is not there: slime.
    fn missing() -> Self {
        Self {
            color: Color::Rgb([0.08, 0.95, 0.03]),
            roughness: 0.25,
            ..Self::default()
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
    /// Shared with the memory of the last build, which copies from it.
    pub ops: Arc<Vec<Instruction>>,
    pub positions: usize,
    pub distances: usize,
    /// A box around the whole model. None without culling.
    pub bound: Option<Bound>,
    /// Boxes to draw: the whole model's, then every hard union's. Each is a
    /// centre and three half axes in world space. The centre's fourth number
    /// is how deeply the union is nested: 0 for the whole model, 1 for an
    /// outermost union. The least nested come first. Only the Box view needs
    /// them, so they are empty until `outline`.
    pub outlines: Vec<[[f32; 4]; 4]>,
    /// Boxes around what glows, for the render mode to aim at. Empty until `light`.
    pub lamps: Vec<[[f32; 4]; 4]>,
    /// The model parted into what is opaque and what is clear, also for the render
    /// mode and by `light`. None without glass.
    pub glass: Option<Glass>,
    /// What is filled with a volume. It is not in `ops`.
    pub volumes: Option<Volumes>,
    /// Whether `light` has looked for both.
    lit: bool,
    /// The numeric inputs of the entry function. Their values are written into the
    /// records, so call `refresh` after changing one.
    pub params: Vec<Parameter>,
    /// The lowest and highest corner of a box around the model on the
    /// world's axes. Meshing samples this box.
    pub span: [[f32; 3]; 2],
    /// Every material that the model uses. PAINT names one by its place
    /// here. The first is the default material.
    pub materials: Vec<Material>,
    /// The image of each material that has a texture for its colour.
    pub images: Vec<Option<Arc<Image>>>,
    /// The ORM map of each material that has one.
    pub maps: Vec<Option<Arc<Image>>>,
    /// The height maps of the model. DISPLACE names one by its place here.
    pub heights: Vec<Arc<HeightMap>>,
    /// The cards, which the renderer draws beside the records, and the
    /// images that they name by place.
    pub cards: Vec<Card>,
    pub card_images: Vec<Arc<Image>>,
    /// The images that are not there, as the source names them. What they were
    /// for is green.
    pub missing: Vec<String>,
    /// The name of the function that was built.
    pub entry: String,
    /// Tells the programs apart that this run has built.
    number: u64,
    /// Whether what nothing has painted is drawn too. Only tests ask for that.
    bare: bool,
    source: String,
    /// Where the paths of textures start: the folder of the source file.
    folder: PathBuf,
}

impl Program {
    /// The different images of the materials, and the place among them of each
    /// material's image, and then of each one's ORM map.
    pub fn layers(&self) -> (Vec<Arc<Image>>, Vec<Option<usize>>) {
        crate::texture::layers(&[&self.images[..], &self.maps].concat())
    }

    /// Whether it has a TAPERED, a MORPH, a WIRE, and something that cuts edges.
    pub fn rare(&self) -> [bool; 4] {
        let mut found = [false; 4];
        for (_, op) in instructions(&self.ops) {
            let number = Word(op[0]).number();
            found[0] |= number == TAPERED;
            found[1] |= number == MORPH;
            found[2] |= number == WIRE;
            found[3] |= matches!(number, CHAMFER_BOX | CHAMFER_CONE | TRIM);
        }
        found
    }
    /// Whether it has paint that fades at the edge of its region.
    pub fn fades(&self) -> bool {
        instructions(&self.ops).any(|(_, op)| ends_region(op) && op[1] != 0)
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

impl Bound {
    /// Its eight corners in the world.
    pub fn corners(&self) -> [[f32; 3]; 8] {
        std::array::from_fn(|corner| {
            let own = [0, 1, 2].map(|i| {
                let side = if corner >> i & 1 == 0 { -1.0 } else { 1.0 };
                self.centre[i] + side * self.half[i]
            });
            bounds::rotated(own, self.turn)
        })
    }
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
        frame[10] = [0.0, BOUNCES as f32, STEPS as f32, DISTANCE];
        frame
    }

    /// These records of its solids, with those of its volumes after them if it has any.
    pub fn with_volumes<'a>(&self, solids: &'a [Instruction]) -> std::borrow::Cow<'a, [Instruction]> {
        match &self.volumes {
            Some(volumes) => volumes.after(solids).into(),
            None => solids.into(),
        }
    }

    /// About how many records it takes to draw a pixel, next to other programs.
    pub fn work(&self) -> usize {
        let volumes = self.volumes.as_ref();
        self.ops.len() + volumes.map_or(0, |volumes| volumes.work(&self.materials))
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

    /// Encodes the source again with the parameters' current values. Only the
    /// function calls that a changed value reaches are worked out again. On an
    /// error the program is left as it was.
    pub fn refresh(&mut self) -> Result<()> {
        let (source, entry) = (&self.source, &self.entry);
        *self = encode_as(source, entry, &self.params, &self.folder, self.bare)?;
        Ok(())
    }

    /// Finds the lamps and the glass that the render mode needs, if there are any.
    /// Once is enough for a program.
    pub fn light(&mut self) -> Result<()> {
        if self.lit {
            return Ok(());
        }
        let found = self.find_light();
        self.lit = true;
        found
    }

    fn find_light(&mut self) -> Result<()> {
        if self.materials.iter().any(|m| m.emission != [0.0; 3]) {
            let shape = self.shape()?;
            self.lamps = lamps::find(&shape, &self.materials);
            let glowing = self.volumes.iter().flat_map(|volumes| &volumes.lamps);
            self.lamps.extend(glowing);
            lamps::sort(&mut self.lamps);
        }
        if self.materials.iter().any(|m| m.transmission > 0.0) {
            let shape = self.shape()?;
            self.glass = glass::find(&shape, &self.materials)?;
        }
        Ok(())
    }

    /// The shape that this program was made from, which is made again if
    /// another one was built since.
    fn shape(&mut self) -> Result<Shape> {
        let shape = |number: u64| {
            MEMORY.with_borrow(|memory| {
                let (of, shape) = memory.as_ref()?.shape.as_ref()?;
                (*of == number).then(|| shape.clone())
            })
        };
        if let Some(shape) = shape(self.number) {
            return Ok(shape);
        }
        self.refresh()?;
        Ok(shape(self.number).ok_or("the shape is gone")?)
    }

    /// Finds the boxes to draw, if that has not been done.
    pub fn outline(&mut self) -> Result<()> {
        if !self.outlines.is_empty() || self.bound.is_none() {
            return Ok(());
        }
        let shape = self.shape()?;
        let Some(Bound { centre, half, turn }) = self.bound else {
            return Ok(());
        };
        let unit = |i: usize| [0, 1, 2].map(|j| (i == j) as u8 as f32 * half[i]);
        let c = bounds::rotated(centre, turn);
        let axis = |i: usize| {
            let [x, y, z] = bounds::rotated(unit(i), turn);
            [x, y, z, 0.0]
        };
        let mut outlines = vec![[[c[0], c[1], c[2], 0.0], axis(0), axis(1), axis(2)]];
        shape.outline(Placement::WORLD, 1, &mut outlines);
        outlines.sort_by(|a, b| a[0][3].total_cmp(&b[0][3]));
        self.outlines = outlines;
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
            changes.push((place.clone(), p.text(p.value)));
        }
        // From the end, so that the places before stay right.
        changes.sort_by_key(|(place, _)| std::cmp::Reverse(place.start));
        let mut saved = source.to_owned();
        for (place, value) in changes {
            saved.replace_range(place, &value);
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
    /// How much of it would be drawn by itself.
    painted: painted::Painted,
    /// The call that made it, and whether it or a shape in it has one. Only
    /// --boxes asks for tags.
    tag: Option<Rc<boxes::Tag>>,
    tagged: bool,
    kind: Kind,
}

#[derive(Clone)]
enum Kind {
    Leaf(Instruction),
    /// A POLYGON or STROKE and its VERTEX records, or a WIRE and its own.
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
            painted: painted::within(&kind),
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

thread_local! {
    /// What building the last program has left for `refresh`.
    static MEMORY: RefCell<Option<Memory>> = const { RefCell::new(None) };
}

/// Tests call their entry function `myshape`. Most are about forms, and see them
/// without painting them.
#[cfg(test)]
pub fn encode(source: &str) -> Result<Program> {
    encode_bare(source, "myshape", Path::new(""))
}
#[cfg(test)]
pub fn encode_bare(source: &str, entry: &str, folder: &Path) -> Result<Program> {
    encode_as(source, entry, &[], folder, true)
}

/// Forgets what building the last program has left, so that the next one is
/// built from nothing.
pub fn forget() {
    MEMORY.set(None);
}

/// Encodes the solid that the function named `entry` returns. A parameter
/// of that function takes its value from the one in `chosen` that has its
/// name, if there is one. The paths of textures start at `folder`.
/// What the last call worked out is used again as far as it still holds,
/// also when the source has been edited.
pub fn encode_with(
    source: &str,
    entry: &str,
    chosen: &[Parameter],
    folder: &Path,
) -> Result<Program> {
    encode_as(source, entry, chosen, folder, false)
}

fn encode_as(
    source: &str,
    entry: &str,
    chosen: &[Parameter],
    folder: &Path,
    bare: bool,
) -> Result<Program> {
    let mut old = MEMORY.take().filter(|m| m.folder == folder);
    if let Some(memory) = &mut old {
        match memory.edit(source) {
            Ok(true) if memory.next() => {
                if let Ok(program) = build(memory, entry, chosen, bare) {
                    MEMORY.set(old);
                    return Ok(program);
                }
            }
            // Two models at a time could be too much to have in memory.
            Ok(_) => old = None,
            Err(e) => {
                MEMORY.set(old);
                return Err(e);
            }
        }
    }
    // What is out of use can be in the way, so an error only counts if it
    // comes without a memory too.
    let built = Memory::new(source, folder).and_then(|mut memory| {
        let program = build(&mut memory, entry, chosen, bare)?;
        Ok((program, memory))
    });
    match built {
        Ok((program, memory)) => {
            MEMORY.set(Some(memory));
            Ok(program)
        }
        Err(e) => {
            MEMORY.set(old);
            Err(e)
        }
    }
}

fn build(memory: &mut Memory, entry: &str, chosen: &[Parameter], bare: bool) -> Result<Program> {
    static BUILT: AtomicU64 = AtomicU64::new(0);
    let (whole, params) = eval::construct(memory, entry, chosen, None)?;
    if whole.dim != 3 {
        return Err(format!(
            "{entry} returns a profile. Use extrude or revolve to make a solid"
        ));
    }
    let whole = if bare { Some(whole) } else { painted::only(&whole)? };
    let whole = whole.ok_or_else(|| {
        format!(
            "nothing in {entry} is painted, so there is nothing to see. \
             Paint it, as in (paint (material :color [1 0 0]) shape)"
        )
    })?;
    let [solid, volume] = match cards::solids(&whole)? {
        Some(solid) => volumes::part(&solid, &memory.materials)?,
        None => [None, None],
    };
    let filled = [solid.as_ref(), volume.as_ref()].map(|s| s.map(|s| s.bound));
    let shape = solid.map_or_else(cards::nothing, Ok)?;
    let (ops, blocks) = shape.program_after(memory.written.as_ref())?;
    let ops = Arc::new(ops);
    let (positions, distances) = stack_depths(&ops)?;
    let mut materials = memory.materials.clone();
    if memory.now > 0 {
        // Those that only earlier builds had keep their place, without images.
        let mut used = vec![false; materials.len()];
        for slot in instructions(&ops).filter_map(|(_, op)| Word(op[0]).material()) {
            used[slot as usize] = true;
        }
        if let Some(volume) = &volume {
            volumes::slots(&volume.program()?).for_each(|slot| used[slot] = true);
        }
        for (material, used) in materials.iter_mut().zip(used) {
            if !used {
                *material = Material::default();
            }
        }
    }
    let volumes = volume.map(|volume| Volumes::new(&volume, &mut materials));
    let volumes = volumes.transpose()?;
    // The materials that others are mixed from come after all of those.
    for painted in 0..materials.len() {
        if let Some(fields) = materials[painted].fields.clone() {
            materials.extend_from_slice(&fields.leaves);
        }
    }
    let folder = &memory.folder;
    // Each file is looked up once, however many materials show a part of it.
    let mut known: HashMap<String, Arc<Image>> = HashMap::new();
    let mut missing: Vec<String> = Vec::new();
    // None for one that is not there. One that cannot be read is an error.
    let mut load = |path: &str, missing: &mut Vec<String>| -> Result<Option<Arc<Image>>> {
        if let Some(image) = known.get(path) {
            return Ok(Some(image.clone()));
        }
        let file = folder.join(path);
        if !file.exists() {
            if !missing.iter().any(|known| known == path) {
                missing.push(path.to_owned());
            }
            return Ok(None);
        }
        let image = crate::texture::shared(&file)?;
        known.insert(path.to_owned(), image.clone());
        Ok(Some(image))
    };
    let mut images = Vec::with_capacity(materials.len());
    let mut orms = Vec::with_capacity(materials.len());
    for material in &mut materials {
        let image = match &material.color {
            Color::Texture(path) => load(path, &mut missing)?,
            Color::Rgb(_) => None,
        };
        let orm = match &material.orm {
            Some(path) => load(path, &mut missing)?,
            None => None,
        };
        let whole = image.is_some() == matches!(material.color, Color::Texture(_))
            && orm.is_some() == material.orm.is_some();
        if whole {
            images.push(image);
            orms.push(orm);
        } else {
            *material = Material {
                fields: material.fields.take(),
                ..Material::missing()
            };
            images.push(None);
            orms.push(None);
        }
    }
    if crate::texture::layers(&[&images[..], &orms].concat())
        .0
        .len()
        > MAX_IMAGES
    {
        return Err(format!(
            "the materials of a model can use {MAX_IMAGES} different images"
        ));
    }
    let maps = memory
        .maps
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
    let others = missing.len();
    let pictures = memory
        .pictures
        .iter()
        .map(|path| Ok(load(path, &mut missing)?.unwrap_or_else(|| Arc::new(Image::missing()))));
    let card_images = pictures.collect::<Result<Vec<_>>>()?;
    let aspect = |image: &Arc<Image>| image.width as f32 / image.height as f32;
    let aspects: Vec<f32> = card_images.iter().map(aspect).collect();
    let mut cards = Vec::new();
    cards::collect(&whole, Placement::WORLD, &aspects, &mut cards)?;
    if memory.now > 0 {
        // A card that only an earlier build had is not missed.
        let used = |path: &String| {
            cards
                .iter()
                .any(|c| *memory.pictures[c.image as usize] == **path)
        };
        let more = missing.split_off(others);
        missing.extend(more.into_iter().filter(used));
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
    // One around the volumes too, on the axes of the world.
    let (inner, turn) = match filled {
        [_, None] => (inner, turn),
        [Some(solid), Some(volume)] => (solid.join(volume), [0.0; 3]),
        [None, Some(volume)] => (volume, [0.0; 3]),
    };
    // Padded so that surfaces touching the box stay inside it.
    let half = inner.half().map(|h| h * 1.001 + 1e-4);
    let centre = inner.centre();
    let span = [shape.bound.min, shape.bound.max];
    let number = BUILT.fetch_add(1, Ordering::Relaxed);
    memory.shape = Some((number, shape));
    memory.written = Some(Written::new(ops.clone(), blocks));
    Ok(Program {
        ops,
        positions,
        distances,
        bound: cull.then_some(Bound { centre, half, turn }),
        outlines: Vec::new(),
        lamps: Vec::new(),
        glass: None,
        volumes,
        lit: false,
        params,
        span,
        materials,
        images,
        maps: orms,
        heights,
        cards,
        card_images,
        missing,
        entry: entry.to_owned(),
        number,
        bare,
        source: memory.source.clone(),
        folder: memory.folder.clone(),
    })
}

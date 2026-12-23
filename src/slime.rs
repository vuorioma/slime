//! Construction produces typed shape trees. Emission visits them in sample order.
mod dump;
mod eval;
mod params;
mod syntax;
#[cfg(test)]
mod tests;

pub use params::Frame;
use params::{Runtime, Scalar};
use std::rc::Rc;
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
const STACK_SIZE: usize = 16;
const MAX_NESTING: usize = 96;
const MAX_WORDS: usize = 8192;

#[derive(Debug)]
pub struct Program {
    pub ops: Vec<Instruction>,
    pub positions: usize,
    pub distances: usize,
    pub camera_scale: f32,
    vertical_scale: f32,
    pub runtime: Runtime,
}

impl Program {
    pub fn fit(&self, width: u32, height: u32) -> f32 {
        let aspect = (width as f32 / height.max(1) as f32).max(1.0);
        (self.camera_scale / aspect).max(self.vertical_scale)
    }
}

type Shape = Rc<Node>;
struct Node {
    dim: u8,
    radius: f32,
    depth: usize,
    kind: Kind,
}
enum Kind {
    Leaf(Instruction),
    Polygon(Vec<Instruction>),
    Transform(Instruction, Shape),
    Modifier(Instruction, Shape),
    Extrude(Instruction, Shape),
    Fold(Instruction, Vec<Shape>),
}

fn simple(code: u32) -> Instruction {
    [code, 0, 0, 0]
}
fn instruction(code: u32, args: &[Scalar]) -> Instruction {
    let mut op = simple(code);
    for (i, s) in args.iter().enumerate() {
        if let Some(slot) = s.slot {
            op[0] |= 256 << i;
            op[1 + i] = slot as u32;
        } else {
            op[1 + i] = s.value.to_bits();
        }
    }
    op
}

impl Node {
    // The camera looks along the YZ plane. A constant X translation widens
    // the scene without changing its height or depth.
    fn vertical_radius(&self) -> f32 {
        match &self.kind {
            Kind::Fold(op, children) if op[0] == UNION => children
                .iter()
                .map(|s| s.vertical_radius())
                .fold(0., f32::max),
            Kind::Transform(op, child) if op[0] == TRANSLATE => {
                f32::from_bits(op[2]).hypot(f32::from_bits(op[3])) + child.vertical_radius()
            }
            _ => self.radius,
        }
    }
    fn new(dim: u8, radius: f32, kind: Kind) -> Result<Shape> {
        let depth = match &kind {
            Kind::Leaf(_) | Kind::Polygon(_) => 0,
            Kind::Transform(_, s) | Kind::Modifier(_, s) | Kind::Extrude(_, s) => s.depth + 1,
            Kind::Fold(_, ss) => 1 + ss.iter().map(|s| s.depth).max().unwrap_or(0),
        };
        if depth > MAX_NESTING {
            return Err("shape nesting limit exceeded".into());
        }
        if !(radius * 8.0).is_finite() {
            return Err("shape exceeds the camera range".into());
        }
        Ok(Rc::new(Node {
            dim,
            radius,
            depth,
            kind,
        }))
    }
    // Positions are live only until the last sibling. Distances are reduced eagerly.
    fn emit(&self, ops: &mut Vec<Instruction>, preserve: bool) -> Result<()> {
        if ops.len() >= MAX_WORDS {
            return Err("expanded program exceeds 8192 records".into());
        }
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
                child.emit(ops, false)?;
                if op[0] & 255 == SCALE {
                    let mut distance = *op;
                    distance[0] = (op[0] & !255) | SCALE_DISTANCE;
                    ops.push(distance);
                }
                if preserve {
                    ops.push(simple(POP_POSITION))
                }
            }
            Kind::Modifier(op, child) => {
                child.emit(ops, preserve)?;
                ops.push(*op);
            }
            Kind::Extrude(slab, child) => {
                // Sample Z before any local profile transforms can change the point.
                ops.push(*slab);
                child.emit(ops, preserve)?;
                ops.push(simple(EXTRUDE));
            }
            Kind::Fold(op, children) => {
                for (i, child) in children.iter().enumerate() {
                    child.emit(ops, preserve || i + 1 < children.len())?;
                    if i > 0 {
                        ops.push(*op)
                    }
                }
            }
        }
        Ok(())
    }
}

pub fn compile(source: &str) -> Result<Program> {
    let forms = syntax::parse(source)?;
    let (shape, runtime) = eval::construct(&forms)?;
    if shape.dim != 3 {
        return Err("myshape returns a profile. Use extrude or revolve to make a solid".into());
    }
    let mut ops = Vec::new();
    shape.emit(&mut ops, false)?;
    if ops.len() > MAX_WORDS {
        return Err("expanded program exceeds 8192 records".into());
    }
    let (mut p, mut d) = (0usize, 0usize);
    let (mut positions, mut distances) = (0, 0);
    for op in &ops {
        match op[0] & 255 {
            PUSH_POSITION => p += 1,
            POP_POSITION if p > 0 => p -= 1,
            BOX | SPHERE | CIRCLE | RECTANGLE | POLYGON | SLAB => d += 1,
            UNION | INTERSECTION | DIFFERENCE | SMOOTH | EXTRUDE if d >= 2 => d -= 1,
            OFFSET | SHELL | SCALE_DISTANCE if d > 0 => {}
            ROTATE | TRANSLATE | SCALE | REVOLVE | VERTEX => {}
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
    Ok(Program {
        ops,
        positions,
        distances,
        camera_scale: (shape.radius / 1.3).max(0.01),
        vertical_scale: (shape.vertical_radius() / 1.3).max(0.01),
        runtime,
    })
}

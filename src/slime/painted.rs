//! What nothing has painted is not drawn. It is there while a model is built, to
//! scatter on, to cut with or to align to, and is taken out of the finished model here.
use super::*;

/// How much of a shape would be drawn by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Painted {
    Nothing,
    Some,
    All,
}
use Painted::{All, Nothing, Some as Part};

/// How much of a shape of this kind has a paint or is a card. What only gives
/// another shape its form, as a cutter does, does not count.
pub fn within(kind: &Kind) -> Painted {
    let together = |shapes: &[Shape]| {
        let every = |these: Painted| shapes.iter().all(|s| s.painted == these);
        match () {
            _ if every(All) => All,
            _ if every(Nothing) => Nothing,
            _ => Part,
        }
    };
    match kind {
        Kind::Leaf(op) if op[0] == CARD => All,
        Kind::Leaf(_) | Kind::Points(..) | Kind::Extrude(..) | Kind::Sweep(..) => Nothing,
        Kind::Modifier(op, _) if op[0] == PAINT => All,
        Kind::Transform(_, s) | Kind::Modifier(_, s) | Kind::Copies(_, s) => s.painted,
        Kind::Region(_, _, s) if s.painted == All => All,
        Kind::Region(..) => Part,
        Kind::Fold(op, shapes) => match op[0] {
            DIFFERENCE => shapes[0].painted,
            // Here one without paint gives the others their form.
            INTERSECTION | MORPH => match together(shapes) {
                Part if shapes.iter().all(|s| s.painted != Part) => All,
                painted => painted,
            },
            _ => together(shapes),
        },
    }
}

/// The part of a shape that is drawn.
pub fn only(shape: &Shape) -> Result<Option<Shape>> {
    Pruning::default().part(shape)
}

/// A shape can be in a model many times, and stays one shape.
#[derive(Default)]
struct Pruning(HashMap<*const Node, Shape>);

impl Pruning {
    fn part(&mut self, shape: &Shape) -> Result<Option<Shape>> {
        match shape.painted {
            All => return Ok(Some(shape.clone())),
            Nothing => return Ok(None),
            Part => {}
        }
        let key = Rc::as_ptr(shape);
        if let Some(known) = self.0.get(&key) {
            return Ok(Some(known.clone()));
        }
        let kind = match &shape.kind {
            Kind::Transform(op, s) => self.part(s)?.map(|s| Kind::Transform(*op, s)),
            Kind::Modifier(op, s) => self.part(s)?.map(|s| Kind::Modifier(*op, s)),
            Kind::Copies(fold, s) => self.part(s)?.map(|s| Kind::Copies(fold.clone(), s)),
            Kind::Region(paint, region, s) => Some(self.region(paint, region, s)?),
            Kind::Fold(op, shapes) => {
                let mut left = Vec::with_capacity(shapes.len());
                for (i, s) in shapes.iter().enumerate() {
                    let forms = match op[0] {
                        DIFFERENCE => i > 0,
                        INTERSECTION | MORPH => s.painted == Nothing,
                        _ => false,
                    };
                    left.extend(if forms { Some(s.clone()) } else { self.part(s)? });
                }
                Some(Kind::Fold(*op, left))
            }
            Kind::Leaf(_) | Kind::Points(..) | Kind::Extrude(..) | Kind::Sweep(..) => None,
        };
        let Some(kind) = kind else { return Ok(None) };
        let mut left = Node::new(shape.dim, shape.radius, kind)?;
        if shape.tag.is_some() {
            let mut node = (*left).clone();
            (node.tag, node.tagged) = (shape.tag.clone(), true);
            left = Rc::new(node);
        }
        self.0.insert(key, left.clone());
        Ok(Some(left))
    }

    /// A paint for a region of a shape that is not painted elsewhere: what was
    /// painted before, and what is in the region.
    fn region(&mut self, paint: &Instruction, region: &Shape, s: &Shape) -> Result<Kind> {
        let mut left = Vec::new();
        if let Some(before) = self.part(s)? {
            let kind = Kind::Region(*paint, region.clone(), before);
            left.push(Node::new(3, s.radius, kind)?);
        }
        if let Some(solid) = cards::solids(s)? {
            let radius = s.radius.min(region.radius);
            let both = Kind::Fold(simple(INTERSECTION), vec![solid, region.clone()]);
            let inside = Node::new(3, radius, both)?;
            left.push(Node::new(3, radius, Kind::Modifier([PAINT, paint[1], 0, 0], inside))?);
        }
        Ok(Kind::Fold(simple(UNION), left))
    }
}

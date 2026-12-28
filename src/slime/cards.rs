//! Cards: flat pictures cut out by their alpha. The interpreter never sees
//! them. They are taken out of the model here, and the renderer draws them
//! as quads.
use super::*;

/// The most cards that a model can have: 384 MiB of them on the GPU, which is
/// asked for more than wgpu's default limits. One that cannot do that takes
/// fewer. While a model is built, its cards take several times as much memory.
pub const MAX_CARDS: usize = 1 << 23;

/// A card where it stands in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    /// The middle of its lower edge.
    pub at: [f32; 3],
    /// From there to the right by half its width, and up by its height.
    pub across: [f32; 3],
    pub up: [f32; 3],
    /// Its place in the program's card images.
    pub image: u32,
}

/// Parts a solid into what the interpreter draws and its cards.
pub fn part(shape: &Shape) -> Result<[Option<Shape>; 2]> {
    if !shape.carded {
        return Ok([Some(shape.clone()), None]);
    }
    let under = |child: &Shape, kind: &dyn Fn(Shape) -> Kind| -> Result<[Option<Shape>; 2]> {
        let [solid, cards] = part(child)?;
        let wrap = |s: Option<Shape>| {
            s.map(|s| Node::new(shape.dim, shape.radius, kind(s)))
                .transpose()
        };
        Ok([wrap(solid)?, wrap(cards)?])
    };
    match &shape.kind {
        Kind::Transform(op, child) => under(child, &|s| Kind::Transform(*op, s)),
        Kind::Modifier(op, child) => under(child, &|s| Kind::Modifier(*op, s)),
        Kind::Region(op, region, child) => under(child, &|s| Kind::Region(*op, region.clone(), s)),
        Kind::Fold(op, shapes) => {
            let mut parts = [Vec::new(), Vec::new()];
            for shape in shapes {
                for (all, one) in parts.iter_mut().zip(part(shape)?) {
                    all.extend(one);
                }
            }
            let join = |mut shapes: Vec<Shape>| match shapes.len() {
                0 | 1 => Ok(shapes.pop()),
                _ => Node::new(shape.dim, shape.radius, Kind::Fold(*op, shapes)).map(Some),
            };
            let [solids, cards] = parts;
            Ok([join(solids)?, join(cards)?])
        }
        _ => Ok([None, Some(shape.clone())]),
    }
}

/// What the interpreter draws of a solid: the same as the first half of
/// `part`, without making the other one.
pub fn solids(shape: &Shape) -> Result<Option<Shape>> {
    if !shape.carded {
        return Ok(Some(shape.clone()));
    }
    if shape.only_cards {
        return Ok(None);
    }
    let kind = match &shape.kind {
        Kind::Transform(op, child) => solids(child)?.map(|s| Kind::Transform(*op, s)),
        Kind::Modifier(op, child) => solids(child)?.map(|s| Kind::Modifier(*op, s)),
        Kind::Region(op, region, child) => {
            solids(child)?.map(|s| Kind::Region(*op, region.clone(), s))
        }
        Kind::Fold(op, shapes) => {
            let mut left = Vec::new();
            for shape in shapes {
                left.extend(solids(shape)?);
            }
            if left.len() < 2 {
                return Ok(left.pop());
            }
            Some(Kind::Fold(*op, left))
        }
        _ => unreachable!("Node::new lets no other shape hold a card"),
    };
    kind.map(|kind| Node::new(shape.dim, shape.radius, kind))
        .transpose()
}

/// Adds every card in the shape, placed in the world. `aspects` has the
/// width of each image for a height of 1.
pub fn collect(shape: &Shape, at: Placement, aspects: &[f32], out: &mut Vec<Card>) -> Result<()> {
    if !shape.carded {
        return Ok(());
    }
    match &shape.kind {
        Kind::Leaf(op) => {
            if out.len() == MAX_CARDS {
                return Err(format!("a model can have {MAX_CARDS} cards"));
            }
            let height = f32::from_bits(op[2]);
            out.push(Card {
                at: at.t,
                across: at.direction([height * aspects[op[1] as usize] / 2.0, 0.0, 0.0]),
                up: at.direction([0.0, height, 0.0]),
                image: op[1],
            });
            Ok(())
        }
        Kind::Transform(op, child) => {
            // A MIRROR is the shape and its image.
            if op[0] == MIRROR {
                collect(child, at, aspects, out)?;
            }
            collect(child, at.child(op), aspects, out)
        }
        Kind::Modifier(_, child) | Kind::Region(_, _, child) => collect(child, at, aspects, out),
        Kind::Fold(_, shapes) => {
            let mut shapes = shapes.iter();
            shapes.try_for_each(|shape| collect(shape, at, aspects, out))
        }
        _ => unreachable!("Node::new lets no other shape hold a card"),
    }
}

/// Whether there is a card in a shape of this kind. An error where a card
/// cannot be, because it has no inside.
pub fn within(kind: &Kind) -> Result<bool> {
    let refuse = |name: &str| {
        Err(format!(
            "{name} needs solids, and a card is flat. Use union to put cards beside a solid"
        ))
    };
    match kind {
        Kind::Leaf(op) => Ok(op[0] == CARD),
        Kind::Transform(op, s) if s.carded => match op[0] {
            ELONGATE => refuse("elongate"),
            _ => Ok(true),
        },
        Kind::Modifier(op, s) if s.carded => match op[0] {
            OFFSET => refuse("offset"),
            SHELL => refuse("shell"),
            DISPLACE => refuse("displace"),
            _ => Ok(true),
        },
        Kind::Fold(op, shapes) if shapes.iter().any(|s| s.carded) => match op[0] {
            INTERSECTION => refuse("intersection"),
            DIFFERENCE => refuse("difference"),
            SMOOTH => refuse("a smooth union"),
            MORPH => refuse("interpolate"),
            _ => Ok(true),
        },
        Kind::Copies(_, s) if s.carded => refuse("a fold"),
        Kind::Region(_, _, s) => Ok(s.carded),
        _ => Ok(false),
    }
}

/// Whether a shape of this kind is nothing but cards.
pub fn only(kind: &Kind) -> bool {
    match kind {
        Kind::Leaf(op) => op[0] == CARD,
        Kind::Transform(_, s) | Kind::Modifier(_, s) | Kind::Region(_, _, s) => s.only_cards,
        Kind::Fold(_, shapes) => shapes.iter().all(|s| s.only_cards),
        _ => false,
    }
}

/// What the interpreter draws for a model of nothing but cards: a grain
/// farther away than any ray goes.
pub fn nothing() -> Result<Shape> {
    let far = [0.0, 1e5, 0.0];
    let grain = Node::new(3, 1e-3, Kind::Leaf(instruction(SPHERE, &[1e-3])))?;
    Node::new(3, 1e5, Kind::Transform(instruction(TRANSLATE, &far), grain))
}

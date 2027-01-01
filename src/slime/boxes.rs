//! What --boxes prints: where the parts of a model are. A part is what a call
//! of one of the file's functions made. Construction tags the shapes with
//! their calls, but only for this: a program is built without tags.
use super::bounds::{placed, ring_turn};
use super::memory::Memory;
use super::*;
use std::collections::HashMap;
use std::fmt::Write;

/// A call of one of the file's functions.
pub struct Call {
    pub name: String,
    pub line: usize,
}

/// Says that a shape is what a call made.
pub struct Tag {
    pub call: Rc<Call>,
    /// Which shape of the list that the call made, and how many it has.
    pub piece: (usize, usize),
    /// The tag that the shape had before: a call inside this one made it.
    pub inner: Option<Rc<Tag>>,
}

/// The parts to look for. Each is a name, or a path of names as in
/// bakery/lamp, for the lamps that are somewhere in a bakery. No paths means
/// every part.
pub struct Wanted(Vec<Vec<String>>);

impl Wanted {
    /// Reads names with commas between them.
    pub fn new(names: &str) -> Result<Self> {
        if names.is_empty() {
            return Ok(Self(Vec::new()));
        }
        let path = |path: &str| path.split('/').map(|name| name.trim().to_owned()).collect();
        let paths: Vec<Vec<String>> = names.split(',').map(path).collect();
        if paths.iter().flatten().any(String::is_empty) {
            return Err(format!("--boxes: a name is missing in '{names}'"));
        }
        Ok(Self(paths))
    }
    pub fn all(&self) -> bool {
        self.0.is_empty()
    }
    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.0.iter().flatten()
    }
    /// Whether the calls of this function need a tag. One that is given a
    /// shape, as (at 3 5 (lamp)) is, mostly just moves it, so it counts only
    /// if it is asked for.
    pub fn tags(&self, name: &str, given_shape: bool) -> bool {
        if self.all() {
            !given_shape
        } else {
            self.names().any(|wanted| wanted == name)
        }
    }
}

/// A shape, and what it is in from the outside in: each with the number of the
/// child that leads on.
pub(super) type Inside = (Vec<(Shape, usize)>, Shape);

pub(super) struct Part {
    call: Rc<Call>,
    pub(super) parent: Option<usize>,
    bound: Aabb,
    /// How many copies an array or a ring makes. The box is around them all.
    copies: f32,
    /// Whether it is cut away from something.
    cuts: bool,
    /// Whether it only gives another shape its form, as a cutter does.
    pub(super) shapes_others: bool,
    /// Whether its function adds a shape itself, or changes those of the
    /// functions that it calls by more than where they are.
    pub(super) own: bool,
    /// What it is made of, if `Parts::solid` asks for that.
    pub(super) solids: Vec<Inside>,
}

/// How the walk got to a shape.
#[derive(Clone)]
struct Way {
    /// Where the shape stands: more than once inside an array or a ring.
    at: Vec<Placement>,
    /// What to add on every side of a box, along the world's axes.
    more: [f32; 3],
    parent: Option<usize>,
    copies: f32,
    cuts: bool,
    shapes_others: bool,
    /// What it went through, if `Parts::solid` asks for that.
    through: Vec<(Shape, usize)>,
}

#[derive(Default)]
pub(super) struct Parts {
    pub(super) parts: Vec<Part>,
    /// Whether to keep the shapes too, and not only their boxes.
    solid: bool,
    /// The shapes that no call inside the part made, each with that part.
    pub(super) loose: Vec<(Option<usize>, Inside)>,
    /// The parts that a call has made inside a parent, and how often each
    /// shape of its list has come up there. The shapes of a list are met one by
    /// one and belong to one part.
    made: HashMap<(Option<usize>, *const Call), Vec<usize>>,
    met: HashMap<(Option<usize>, *const Call, usize), usize>,
}

fn widened(b: Aabb, more: [f32; 3]) -> Aabb {
    Aabb {
        min: [0, 1, 2].map(|i| b.min[i] - more[i]),
        max: [0, 1, 2].map(|i| b.max[i] + more[i]),
    }
}

impl Parts {
    fn enter(&mut self, tag: &Tag, shape: &Shape, way: &Way) -> usize {
        let boxes = way.at.iter().map(|at| placed(shape, at, true, &mut 512));
        let bound = boxes.reduce(Aabb::join).unwrap_or(shape.bound);
        let bound = widened(bound, way.more);
        let key = (way.parent, Rc::as_ptr(&tag.call));
        if tag.piece.1 > 1 {
            let met = self.met.entry((key.0, key.1, tag.piece.0)).or_default();
            *met += 1;
            let made = self.made.get(&key).and_then(|made| made.get(*met - 1));
            if let Some(&place) = made {
                self.parts[place].bound = self.parts[place].bound.join(bound);
                self.keep(place, shape, way);
                return place;
            }
            self.made.entry(key).or_default().push(self.parts.len());
        }
        self.parts.push(Part {
            call: tag.call.clone(),
            parent: way.parent,
            bound,
            copies: way.copies,
            cuts: way.cuts,
            shapes_others: way.shapes_others,
            own: false,
            solids: Vec::new(),
        });
        self.keep(self.parts.len() - 1, shape, way);
        self.parts.len() - 1
    }

    fn keep(&mut self, part: usize, shape: &Shape, way: &Way) {
        if self.solid {
            let solid = (way.through.clone(), shape.clone());
            self.parts[part].solids.push(solid);
        }
    }

    /// The shapes where they stand in the world, with what is cut from them.
    pub(super) fn placed(solids: &[Inside]) -> Result<Vec<Shape>> {
        let place = |(through, shape): &Inside| {
            let around = through.iter().rev();
            around.fold(Ok(shape.clone()), |inner: Result<Shape>, (outer, child)| {
                let inner = inner?;
                let kind = match &outer.kind {
                    // The shape itself has been met without the MIRROR.
                    Kind::Transform(op, _) if op[0] == MIRROR => {
                        let [_, normal @ ..] = *op;
                        let [x, y, z] = normal;
                        Kind::Transform([REFLECT, x, y, z], inner)
                    }
                    Kind::Transform(op, _) => Kind::Transform(*op, inner),
                    Kind::Modifier(op, _) => Kind::Modifier(*op, inner),
                    Kind::Region(op, region, _) => Kind::Region(*op, region.clone(), inner),
                    Kind::Copies(fold, _) => Kind::Copies(fold.clone(), inner),
                    Kind::Fold(op, shapes) if matches!(op[0], DIFFERENCE | INTERSECTION) => {
                        let mut shapes = shapes.clone();
                        shapes[*child] = inner;
                        Kind::Fold(*op, shapes)
                    }
                    _ => return Ok(inner),
                };
                Node::new(3, outer.radius, kind)
            })
        };
        solids.iter().map(place).collect()
    }

    fn walk(&mut self, shape: &Shape, mut way: Way) {
        if !shape.tagged {
            self.add_loose(shape, &way);
            return;
        }
        let mut tag = shape.tag.as_ref();
        while let Some(now) = tag {
            way.parent = Some(self.enter(now, shape, &way));
            tag = now.inner.as_ref();
        }
        if self.solid {
            let changes = match &shape.kind {
                Kind::Transform(op, _) => op[0] == ELONGATE,
                Kind::Modifier(op, _) => op[0] != PAINT,
                Kind::Fold(op, _) => op[0] != UNION || blends(op),
                _ => false,
            };
            if let Some(part) = way.parent.filter(|_| changes) {
                self.parts[part].own = true;
            }
        }
        let through = |way: &mut Way, child: usize, solid: bool| {
            if solid {
                way.through.push((shape.clone(), child));
            }
        };
        match &shape.kind {
            Kind::Transform(op, child) if op[0] == ELONGATE => {
                let half = [1, 2, 3].map(|i| f32::from_bits(op[i]));
                way.stretch(half);
                through(&mut way, 0, self.solid);
                self.walk(child, way);
            }
            Kind::Transform(op, child) => {
                if op[0] == MIRROR {
                    self.walk(child, way.clone());
                }
                way.at.iter_mut().for_each(|at| *at = at.child(op));
                through(&mut way, 0, self.solid);
                self.walk(child, way);
            }
            Kind::Modifier(_, child) | Kind::Region(_, _, child) => {
                through(&mut way, 0, self.solid);
                self.walk(child, way)
            }
            Kind::Copies(fold, child) => {
                let count = f32::from_bits(fold[0][1]);
                let turns: Vec<Instruction> = if fold[0][0] == ARRAY {
                    // The first and the last: the others are between them.
                    let step = [1, 2, 3].map(|i| f32::from_bits(fold[1][i]) * (count - 1.0));
                    vec![
                        instruction(TRANSLATE, &[0.0; 3]),
                        instruction(TRANSLATE, &step),
                    ]
                } else {
                    // Of a large ring only some, and the box a little wider.
                    let most = if way.at.len() > 64 { 8.0 } else { 64.0 };
                    let some = count.min(most);
                    if some < count {
                        let far = child.bound.corners().map(|c| c[0].hypot(c[2]));
                        let far = far.into_iter().fold(0.0, f32::max);
                        way.stretch([far * std::f32::consts::PI / some; 3]);
                    }
                    let turn = |k| ring_turn(k, some, false);
                    (0..some as u32).map(turn).collect()
                };
                let copies = |at: &Placement| {
                    let copies = turns.iter().map(|turn| at.child(turn));
                    copies.collect::<Vec<_>>()
                };
                way.at = way.at.iter().flat_map(copies).collect();
                way.copies *= count;
                through(&mut way, 0, self.solid);
                self.walk(child, way);
            }
            Kind::Fold(op, shapes) => {
                for (i, child) in shapes.iter().enumerate() {
                    let mut way = way.clone();
                    way.cuts |= op[0] == DIFFERENCE && i > 0;
                    way.shapes_others |= matches!(op[0], DIFFERENCE | INTERSECTION) && i > 0;
                    through(&mut way, i, self.solid);
                    self.walk(child, way);
                }
            }
            // What these are made of is flat, and only solids have a tag.
            Kind::Leaf(_) | Kind::Points(..) | Kind::Extrude(..) | Kind::Sweep(..) => {
                self.add_loose(shape, &way)
            }
        }
    }

    fn add_loose(&mut self, shape: &Shape, way: &Way) {
        if !self.solid || way.shapes_others {
            return;
        }
        if let Some(part) = way.parent {
            self.parts[part].own = true;
        }
        let solid = (way.through.clone(), shape.clone());
        self.loose.push((way.parent, solid));
    }

    /// The part and what it is in, from the inside out.
    pub(super) fn line_of(&self, part: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(part), |i| self.parts[*i].parent)
    }

    fn fits(&self, part: usize, path: &[String]) -> bool {
        let mut left = path.iter().rev().peekable();
        for (i, at) in self.line_of(part).enumerate() {
            let same = left.next_if(|name| **name == self.parts[at].call.name);
            if i == 0 && same.is_none() {
                return false;
            }
        }
        left.peek().is_none()
    }

    /// What each part is called: its name after that of what it is in, with a
    /// number if there are more of that name there. The model itself is in no
    /// path: `rooted` says that it is the first part.
    fn labels(&self, rooted: bool) -> Vec<String> {
        let mut same: HashMap<(Option<usize>, &str), usize> = HashMap::new();
        let key = |part: &'_ Part| part.parent;
        for part in &self.parts {
            *same.entry((key(part), &part.call.name)).or_default() += 1;
        }
        let mut count: HashMap<(Option<usize>, &str), usize> = HashMap::new();
        let mut labels: Vec<String> = Vec::with_capacity(self.parts.len());
        for part in &self.parts {
            let place = (key(part), part.call.name.as_str());
            let number = count.entry(place).or_default();
            *number += 1;
            let mut label = match part.parent {
                Some(parent) if parent > 0 || !rooted => format!("{}/", labels[parent]),
                _ => String::new(),
            };
            label += &part.call.name;
            if same[&place] > 1 {
                label += &format!("#{number}");
            }
            labels.push(label);
        }
        labels
    }
}

impl Way {
    /// Adds to every side what this much along the local axes comes to.
    fn stretch(&mut self, half: [f32; 3]) {
        let reach = self.at.iter().map(|at| at.reach(half));
        let most = reach.fold([0.0; 3], |a: [f32; 3], b| {
            [0, 1, 2].map(|i: usize| a[i].max(b[i]))
        });
        self.more = [0, 1, 2].map(|i| self.more[i] + most[i]);
    }
}

/// Closer than this, or this deep into each other, boxes only touch.
pub(super) const TOUCH: f32 = 5e-4;
/// Up to this many pairs are all printed.
const FEW_PAIRS: usize = 45;
/// The most parts that are compared with each other.
const MAX_COMPARED: usize = 5000;

/// How far two boxes are apart, below zero if they overlap, and that in words.
fn between(a: &Aabb, b: &Aabb) -> (f32, String) {
    let shared = [0, 1, 2].map(|i| a.max[i].min(b.max[i]) - a.min[i].max(b.min[i]));
    let least = shared.into_iter().fold(f32::MAX, f32::min);
    if least > TOUCH {
        let [x, y, z] = shared.map(dump::short);
        return (-least, format!("overlap {x} x {y} x {z}"));
    }
    let [x, y, z] = shared.map(|x| (-x).max(0.0));
    let gap = x.hypot(y).hypot(z);
    if gap <= TOUCH {
        return (0.0, "touch".into());
    }
    (gap, format!("apart {}", dump::short(gap)))
}

/// Rows with their columns below each other.
pub(super) fn table(rows: &[Vec<String>], out: &mut String) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widest = |i: usize| {
        rows.iter()
            .filter_map(|r| r.get(i))
            .map(|t| t.chars().count())
            .max()
    };
    let widths: Vec<usize> = (0..columns).map(|i| widest(i).unwrap_or(0)).collect();
    for row in rows {
        let mut line = String::new();
        for (text, width) in row.iter().zip(&widths) {
            let _ = write!(line, "{text:<width$}  ");
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
}

/// The parts of a model, and which of them are wanted.
pub(super) struct Found {
    pub(super) wanted: Wanted,
    pub(super) memory: Memory,
    pub(super) parts: Parts,
    pub(super) labels: Vec<String>,
    pub(super) shown: Vec<usize>,
}

pub(super) fn find(
    source: &str,
    entry: &str,
    chosen: &[Parameter],
    folder: &Path,
    names: &str,
    solid: bool,
) -> Result<Found> {
    let wanted = Wanted::new(names)?;
    let mut memory = Memory::new(source, folder)?;
    let (whole, params) = eval::construct(&mut memory, entry, chosen, Some(&wanted))?;
    known(entry, &params, chosen)?;
    if whole.dim != 3 {
        return Err(format!(
            "{entry} returns a profile. Use extrude or revolve to make a solid"
        ));
    }
    // What is not drawn is no part. Without any paint, all of it is meant.
    let whole = painted::only(&whole)?.unwrap_or(whole);
    let mut found = Parts {
        solid,
        ..Parts::default()
    };
    let start = Way {
        at: vec![Placement::WORLD],
        more: [0.0; 3],
        parent: None,
        copies: 1.0,
        cuts: false,
        shapes_others: false,
        through: Vec::new(),
    };
    found.walk(&whole, start);
    for path in &wanted.0 {
        if !(0..found.parts.len()).any(|i| found.fits(i, path)) {
            return Err(format!(
                "--boxes: {entry} has no part {}. Nothing in it calls that, it makes no solid, \
                 or that is not painted",
                path.join("/")
            ));
        }
    }
    let labels = found.labels(wanted.tags(entry, false));
    let shown: Vec<usize> = (0..found.parts.len())
        .filter(|i| wanted.all() || wanted.0.iter().any(|path| found.fits(*i, path)))
        .collect();
    Ok(Found {
        wanted,
        memory,
        parts: found,
        labels,
        shown,
    })
}

/// The boxes of the parts that are wanted, on the axes of the function that
/// is drawn, and for parts asked for by name how they lie to each other.
pub fn boxes(
    source: &str,
    entry: &str,
    chosen: &[Parameter],
    folder: &Path,
    names: &str,
) -> Result<String> {
    let Found {
        wanted,
        parts: found,
        labels,
        shown,
        ..
    } = find(source, entry, chosen, folder, names, false)?;

    let mut rows = vec![["part", "line", "x", "y", "z"].map(String::from).to_vec()];
    for &i in &shown {
        let part = &found.parts[i];
        let mut row = vec![labels[i].clone(), part.call.line.to_string()];
        let side = |k: usize| {
            [part.bound.min[k], part.bound.max[k]]
                .map(dump::short)
                .join(" to ")
        };
        row.extend([0, 1, 2].map(side));
        let mut notes = Vec::new();
        if part.copies > 1.0 {
            notes.push(format!("{} copies", part.copies));
        }
        if part.cuts {
            notes.push("cuts".to_owned());
        }
        if !notes.is_empty() {
            row.push(notes.join(", "));
        }
        rows.push(row);
    }
    let mut out = String::new();
    table(&rows, &mut out);
    if wanted.all() || shown.len() < 2 {
        return Ok(out);
    }
    if shown.len() > MAX_COMPARED {
        let _ = writeln!(out, "\n{} parts are too many to compare", shown.len());
        return Ok(out);
    }

    // A part is always inside what it is in, so that pair says nothing.
    let inside = |a: usize, b: usize| found.line_of(a).any(|i| i == b);
    let few = shown.len() * (shown.len() - 1) / 2 <= FEW_PAIRS;
    let mut nearest: Vec<Option<(f32, usize)>> = vec![None; shown.len()];
    let mut pairs = Vec::new();
    for (i, &a) in shown.iter().enumerate() {
        for (j, &b) in shown.iter().enumerate().skip(i + 1) {
            if inside(a, b) || inside(b, a) {
                continue;
            }
            let (gap, _) = between(&found.parts[a].bound, &found.parts[b].bound);
            for (one, other) in [(i, j), (j, i)] {
                if nearest[one].is_none_or(|(least, _)| gap < least) {
                    nearest[one] = Some((gap, other));
                }
            }
            if few || gap <= 0.0 {
                pairs.push((i, j));
            }
        }
    }
    if !few {
        let near = nearest.iter().enumerate();
        pairs.extend(near.filter_map(|(i, n)| n.map(|(_, j)| (i.min(j), i.max(j)))));
        pairs.sort_unstable();
        pairs.dedup();
        let _ = writeln!(
            out,
            "\nOnly pairs that overlap or touch, and the nearest of each part:"
        );
    } else if !pairs.is_empty() {
        out.push('\n');
    }
    let rows: Vec<Vec<String>> = pairs
        .into_iter()
        .map(|(i, j)| {
            let (a, b) = (shown[i], shown[j]);
            let (_, how) = between(&found.parts[a].bound, &found.parts[b].bound);
            vec![labels[a].clone(), labels[b].clone(), how]
        })
        .collect();
    table(&rows, &mut out);
    Ok(out)
}

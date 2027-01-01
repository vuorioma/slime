use super::curve::{self, Bend, Knot, Many, Segment};
use super::fields::{combined, Field, DEPTH, Layer, Layers, Term};
use super::memory::{Known, Memory, Part};
use super::params::{apply, positive, random, Parameter};
use super::syntax::{Expr, Form};
use super::*;
use std::collections::{HashMap, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};

#[derive(Clone)]
pub enum Value {
    Num(f32),
    Bool(bool),
    Text(Rc<str>),
    List(Rc<Vec<Value>>),
    Shape(Shape),
    Material(Rc<Layers>),
    Curve(Rc<Curve>),
    Field(Rc<Field>),
    Function(Rc<Closure>),
}

/// What `fn` makes. It outlives the build, so it says where its text is
/// instead of borrowing it.
pub struct Closure {
    /// The address of its form.
    form: usize,
    /// The definition that it is written in, as `Eval::home` has it.
    home: usize,
    /// The local names that it uses, by their place in `Lambda::words`, and
    /// what they were where it was made.
    captured: Vec<(usize, Value)>,
}

/// What `arc`, `bezier` and `join` make. A file cannot read it as a list.
pub struct Curve {
    /// Points along it, for what goes along a curve in short lines.
    points: Vec<Value>,
    /// The same with its arcs, for an outline. A curve in 3D has none.
    knots: Vec<Knot>,
    /// What it was made from, for `join` to make it again as a part of a
    /// longer one.
    start: Vec<f32>,
    segments: Vec<Rc<Segment>>,
    tolerance: Option<f32>,
}

impl Value {
    fn num(x: f32) -> Self {
        Self::Num(x)
    }
    fn list(v: Vec<Value>) -> Self {
        Self::List(Rc::new(v))
    }
    fn scalar(&self) -> Result<f32> {
        if let Self::Num(x) = self {
            Ok(*x)
        } else if let Self::Text(text) = self {
            Err(format!("expected a scalar, got string {text:?}"))
        } else if let Self::Bool(x) = self {
            Err(format!("expected a scalar, got {x}"))
        } else if let Self::Field(_) = self {
            Err("expected a scalar, got a field, which differs over a surface. \
                 Only :color, :roughness and :metallic of a material take one"
                .into())
        } else if let Self::Function(_) = self {
            Err("expected a scalar, got a function. Call it, as in (f 1)".into())
        } else {
            Err("expected a scalar".into())
        }
    }
    /// What `if`, `and`, `or` and `not` decide by.
    fn truth(&self) -> Result<bool> {
        match self {
            Self::Bool(x) => Ok(*x),
            Self::Num(x) => Err(format!(
                "expected true or false, got the number {x}. Compare it, as in (> x 0)"
            )),
            _ => Err(format!("expected true or false, got a {}", self.kind())),
        }
    }
    fn kind(&self) -> &'static str {
        match self {
            Self::Num(_) => "number",
            Self::Bool(_) => "boolean",
            Self::Text(_) => "string",
            Self::List(_) => "list",
            Self::Shape(_) => "shape",
            Self::Material(_) => "material",
            Self::Curve(_) => "curve",
            Self::Field(_) => "field",
            Self::Function(_) => "function",
        }
    }
    /// Whether the two are equal, also all through a list. Values of two
    /// kinds never are, so comparing them is a mistake.
    fn equals(&self, other: &Self) -> Result<bool> {
        match (self, other) {
            (Self::Num(a), Self::Num(b)) => Ok(a == b),
            (Self::Bool(a), Self::Bool(b)) => Ok(a == b),
            (Self::Text(a), Self::Text(b)) => Ok(a == b),
            (Self::List(a), Self::List(b)) => {
                let mut same = a.len() == b.len();
                for (a, b) in a.iter().zip(&**b) {
                    same &= a.equals(b)?;
                }
                Ok(same)
            }
            (a, b) if a.kind() == b.kind() => Err(format!("= cannot compare a {}", a.kind())),
            (a, b) => Err(format!(
                "= compares two values of one kind, not a {} and a {}",
                a.kind(),
                b.kind()
            )),
        }
    }
    /// Adds words to `key` that no other value has: the value itself, or the
    /// address of what is shared and never changes.
    fn identify(&self, key: &mut Vec<usize>) {
        match self {
            Self::Num(x) => key.extend([0, x.to_bits() as usize]),
            Self::Text(text) => {
                key.extend([1, text.len()]);
                key.extend(text.bytes().map(usize::from));
            }
            Self::List(items) => {
                key.extend([2, items.len()]);
                items.iter().for_each(|item| item.identify(key));
            }
            Self::Shape(shape) => key.extend([3, Rc::as_ptr(shape) as usize]),
            Self::Material(material) => key.extend([4, Rc::as_ptr(material) as usize]),
            Self::Curve(curve) => key.extend([5, Rc::as_ptr(curve) as usize]),
            Self::Bool(x) => key.extend([6, *x as usize]),
            Self::Field(field) => key.extend([7, Rc::as_ptr(field) as usize]),
            Self::Function(function) => key.extend([8, Rc::as_ptr(function) as usize]),
        }
    }
    /// A number, or a field.
    fn term(&self) -> Result<Term> {
        match self {
            Self::Field(field) => Ok(Term::Field(field.clone())),
            _ => self.scalar().map(Term::Number),
        }
    }
    /// Whether it is a field or a list with one in it.
    fn has_field(&self) -> bool {
        match self {
            Self::Field(_) => true,
            Self::List(items) => items.iter().any(Self::has_field),
            _ => false,
        }
    }
    /// Whether it is a shape or a list with one in it.
    fn has_shape(&self) -> bool {
        match self {
            Self::Shape(_) => true,
            Self::List(items) => items.iter().any(Self::has_shape),
            _ => false,
        }
    }
    /// Whether it is a number or a list with one in it.
    fn has_number(&self) -> bool {
        match self {
            Self::Num(_) | Self::Field(_) => true,
            Self::List(items) => items.iter().any(Self::has_number),
            _ => false,
        }
    }
    /// How many lists are inside each other: 0 for a number, 1 for a vector
    /// and 2 for a list of vectors.
    fn depth(&self) -> usize {
        match self {
            Self::List(items) => 1 + items.iter().map(Self::depth).max().unwrap_or(0),
            _ => 0,
        }
    }
    fn items(&self) -> Result<&[Value]> {
        match self {
            Self::List(v) => Ok(v),
            Self::Curve(_) => Err("expected a list, and a curve is not one".into()),
            _ => Err("expected a vector or list".into()),
        }
    }
    /// Numbers, as many as there are.
    fn numbers(&self) -> Result<Vec<f32>> {
        self.items()?.iter().map(Value::scalar).collect()
    }
    fn vector(&self, n: usize) -> Result<Vec<f32>> {
        let v = self.items()?;
        if v.len() != n {
            return Err(format!("expected {n} vector components"));
        }
        v.iter().map(Value::scalar).collect()
    }
}

/// The value with a tag on each of its solids that says which call made it.
fn tagged(name: &str, line: usize, value: Value) -> Value {
    fn solids(value: &Value) -> usize {
        match value {
            Value::Shape(s) => (s.dim == 3) as usize,
            Value::List(items) => items.iter().map(solids).sum(),
            _ => 0,
        }
    }
    fn tag(value: Value, call: &Rc<boxes::Call>, piece: &mut (usize, usize)) -> Value {
        match value {
            Value::Shape(s) if s.dim == 3 => {
                let mut node = (*s).clone();
                node.tag = Some(Rc::new(boxes::Tag {
                    call: call.clone(),
                    piece: *piece,
                    inner: node.tag.take(),
                }));
                node.tagged = true;
                piece.0 += 1;
                Value::Shape(Rc::new(node))
            }
            Value::List(items) => {
                let items = items.iter().cloned();
                Value::list(items.map(|item| tag(item, call, piece)).collect())
            }
            other => other,
        }
    }
    let count = solids(&value);
    if count == 0 {
        return value;
    }
    let name = name.to_owned();
    tag(value, &Rc::new(boxes::Call { name, line }), &mut (0, count))
}

#[derive(Default)]
struct Args<'a> {
    pos: VecDeque<Value>,
    named: Vec<(&'a str, Value)>,
}
impl Args<'_> {
    fn has(&self, key: &str) -> bool {
        self.named.iter().any(|(name, _)| *name == key)
    }
    fn take(&mut self, keys: &str) -> Option<Value> {
        self.option(keys).or_else(|| self.pos.pop_front())
    }
    fn need(&mut self, keys: &str) -> Result<Value> {
        self.take(keys)
            .ok_or_else(|| format!("missing argument {}", keys.split('|').next().unwrap()))
    }
    /// The points that a shape goes from and to, if it was given any.
    fn between(&mut self) -> Result<Option<[[f32; 3]; 2]>> {
        let point = |v: Value| -> Result<[f32; 3]> { Ok(v.vector(3)?.try_into().unwrap()) };
        match (self.option("from"), self.option("to")) {
            (None, None) => Ok(None),
            (Some(a), Some(b)) => {
                let (a, b) = (point(a)?, point(b)?);
                if self.has("height") {
                    return Err("the height comes from :from and :to. Leave :height out".into());
                }
                if a == b {
                    return Err(":from and :to are the same point".into());
                }
                Ok(Some([a, b]))
            }
            _ => Err(":from and :to go together".into()),
        }
    }
    /// The height of an upright shape, and the points it goes between if it
    /// was given those instead.
    fn height(&mut self) -> Result<(f32, Option<[[f32; 3]; 2]>)> {
        if let Some([a, b]) = self.between()? {
            return Ok((distance(a, b), Some([a, b])));
        }
        let h = self
            .option("height")
            .unwrap_or(Value::num(1.3))
            .scalar()?;
        positive(h, "height")?;
        Ok((h, None))
    }
    /// An argument that has a default: given by name or not at all.
    fn option(&mut self, keys: &str) -> Option<Value> {
        if self.named.is_empty() {
            return None;
        }
        let place = |key: &str| self.named.iter().position(|(name, _)| *name == key);
        let found = keys.split('|').find_map(place)?;
        Some(self.named.swap_remove(found).1)
    }
    fn finish(&self) -> Result<()> {
        if let Some((k, _)) = self.named.first() {
            let word = match *k {
                "r" => ". Write :radius",
                "h" => ". Write :height",
                _ => "",
            };
            return Err(format!("unexpected argument :{k}{word}"));
        }
        if !self.pos.is_empty() {
            return Err(
                "too many positional arguments. An argument that has a default is given by name, as :name value"
                    .into(),
            );
        }
        Ok(())
    }
}

/// Every name that `call` gives a meaning of its own. A file cannot define
/// a function with one of them.
pub(super) const BUILT_IN: &[&str] = &[
    "def",
    "defn",
    "let",
    "for",
    "fn",
    "if",
    "and",
    "or",
    "not",
    "+",
    "-",
    "*",
    "/",
    "<",
    ">",
    "<=",
    ">=",
    "=",
    "mod",
    "floor",
    "randf",
    "randn",
    "min",
    "max",
    "sqrt",
    "abs",
    "sin",
    "cos",
    "dot",
    "length",
    "normalize",
    "cross",
    "range",
    "pick",
    "x",
    "y",
    "z",
    "count",
    "interpolate",
    "reach",
    "axes",
    "arc",
    "bezier",
    "path",
    "polyline",
    "join",
    "sphere",
    "circle",
    "box",
    "rectangle",
    "polygon",
    "fill",
    "cylinder",
    "cone",
    "torus",
    "capsule",
    "card",
    "stroke",
    "sweep",
    "wire",
    "union",
    "intersection",
    "difference",
    "translate",
    "rotate",
    "scale",
    "offset",
    "shell",
    "displace",
    "extrude",
    "revolve",
    "paint",
    "material",
    "image",
    "edge",
    "cavity",
    "noise",
    "volume",
    "array",
    "ring",
    "mirror",
    "elongate",
    "look-at",
    "align",
    "populate",
    "scatter",
];

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1]).hypot(a[2] - b[2])
}

/// A vector of this many numbers made one long, with zeros to fill it up.
fn direction(value: &Value, dim: u8) -> Result<[f32; 3]> {
    let mut v = [0.0; 3];
    v[..dim as usize].copy_from_slice(&value.vector(dim as usize)?);
    let size = distance(v, [0.0; 3]);
    positive(size, "the length of the axis")?;
    Ok(v.map(|x| x / size))
}

/// The angles that turn y into `way` and keep x level.
fn from_y(way: [f32; 3]) -> [f32; 3] {
    let level = way[0].hypot(way[2]);
    [level.atan2(way[1]), way[0].atan2(way[2]), 0.0]
}

/// The angles that turn z into `way` and keep x level. Straight up and
/// straight down are the same: x stays and y becomes z, as on a floor plan.
fn from_z(way: [f32; 3]) -> [f32; 3] {
    let level = way[0].hypot(way[2]);
    if level < 1e-6 * way[1].abs() {
        return [std::f32::consts::FRAC_PI_2, 0.0, 0.0];
    }
    [(-way[1]).atan2(level), way[0].atan2(way[2]), 0.0]
}

/// The angles that turn a front, -z, toward `way` and keep y up. Straight up
/// and straight down, x stays.
fn from_front(way: [f32; 3]) -> [f32; 3] {
    let level = way[0].hypot(way[2]);
    let turn = if level < 1e-6 {
        0.0
    } else {
        (-way[0]).atan2(-way[2])
    };
    [way[1].atan2(level), turn, 0.0]
}

/// Pulls a shape apart at the origin by these half lengths. What was at the
/// origin fills the gap.
fn elongated(shape: Shape, half: [f32; 3]) -> Result<Shape> {
    if half == [0.0; 3] {
        return Ok(shape);
    }
    Node::new(
        shape.dim,
        shape.radius + distance(half, [0.0; 3]),
        Kind::Transform(instruction(ELONGATE, &half), shape),
    )
}

/// A shape in a row: how far apart the copies are, and where the shape
/// starts and ends along the row.
struct Row {
    count: f32,
    step: [f32; 3],
    apart: f32,
    low: f32,
    high: f32,
}

impl Row {
    fn new(count: f32, step: [f32; 3], s: &Shape) -> Self {
        let apart = distance(step, [0.0; 3]);
        let [low, high] = s.bound.along(step.map(|x| x / apart));
        Self {
            count,
            step,
            apart,
            low,
            high,
        }
    }
    /// The interpreter looks at two copies only, which finds the nearest
    /// surface as long as no copy reaches into the next.
    fn overlaps(&self) -> bool {
        self.high - self.low > self.apart * 1.0001
    }
    fn of(&self, s: Shape) -> Result<Shape> {
        let middle = (self.low + self.high) / 2.0 / self.apart;
        let reach = s.radius + (self.count - 1.0) * self.apart;
        let fold = instruction(ARRAY, &[self.count, 0.0, middle]);
        Node::new(
            s.dim,
            reach,
            Kind::Copies(vec![fold, instruction(STEP, &self.step)], s),
        )
    }
}

/// Turns a shape around the origin and then moves it.
fn placed(mut shape: Shape, angles: [f32; 3], at: [f32; 3]) -> Result<Shape> {
    for (op, v) in [(ROTATE, angles), (TRANSLATE, at)] {
        if v != [0.0; 3] {
            let far = if op == TRANSLATE {
                distance(v, [0.0; 3])
            } else {
                0.0
            };
            let radius = shape.radius + far;
            shape = Node::new(
                shape.dim,
                radius,
                Kind::Transform(instruction(op, &v), shape),
            )?;
        }
    }
    Ok(shape)
}

/// Orders equal copies so that those near each other are next to each other.
/// The boxes that let the interpreter pass over many shapes at once are made
/// around runs of a union, and are of no use around copies from all over.
fn gather(copies: &mut [Shape]) {
    // Cards never get to the interpreter.
    if copies.len() < 3 || copies[0].only_cards {
        return;
    }
    let mut span = [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]];
    for copy in &*copies {
        let centre = copy.bound.centre();
        span[0] = [0, 1, 2].map(|i| span[0][i].min(centre[i]));
        span[1] = [0, 1, 2].map(|i| span[1][i].max(centre[i]));
    }
    let long = |i: &usize| span[1][*i] - span[0][*i];
    let axis = (0..3).max_by(|a, b| long(a).total_cmp(&long(b)));
    let axis = axis.unwrap_or(0);
    let along = |s: &Shape| s.bound.centre()[axis];
    copies.sort_by(|a, b| along(a).total_cmp(&along(b)));
    let (left, right) = copies.split_at_mut(copies.len() / 2);
    gather(left);
    gather(right);
}

/// The shape this many times as large.
fn sized(s: Shape, factor: f32) -> Result<Shape> {
    if factor == 1.0 {
        return Ok(s);
    }
    let op = instruction(SCALE, &[factor]);
    Node::new(s.dim, s.radius * factor, Kind::Transform(op, s))
}

/// Puts an upright shape, one along y, between two points.
fn upright(shape: Shape, between: Option<[[f32; 3]; 2]>) -> Result<Shape> {
    let Some([a, b]) = between else {
        return Ok(shape);
    };
    let way = [0, 1, 2].map(|i| b[i] - a[i]);
    placed(shape, from_y(way), [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0))
}

/// The curve that a shape is made from. A list of points is not one, since it
/// does not say what goes between them.
fn curved(a: &mut Args, name: &str) -> Result<Rc<Curve>> {
    match a.need("curve")? {
        Value::Curve(curve) => Ok(curve),
        Value::List(_) => Err(format!(
            "{name} takes a curve, not a list. For straight lines between points, use (polyline \
             points)"
        )),
        _ => Err(format!(
            "{name} takes a curve, which polyline, path, arc, bezier and join make"
        )),
    }
}

/// The points along a curve, without those that repeat the one before.
fn line(curve: &Curve, dim: usize) -> Result<Vec<[f32; 3]>> {
    let mut points: Vec<[f32; 3]> = Vec::new();
    for point in &curve.points {
        let mut p = [0.0; 3];
        let xyz = point.vector(dim);
        p[..dim].copy_from_slice(&xyz.map_err(|_| format!("this needs a curve in {dim}D"))?);
        if points.last() != Some(&p) {
            points.push(p);
        }
    }
    if !(2..=1024).contains(&points.len()) {
        return Err("a line needs 2 to 1024 different points".into());
    }
    Ok(points)
}

/// A list of [part size]: parts of the way from 0 to 1, which go up, and the
/// size at each. `what` names the size and `example` shows a list.
fn graph(list: &Value, what: &str, example: &str) -> Result<Vec<(f32, f32)>> {
    let wrong =
        || format!("a {what} is a number, or a list of [part-of-the-way {what}], as {example}");
    let Value::List(items) = list else {
        return Err(wrong());
    };
    let mut stops: Vec<(f32, f32)> = Vec::new();
    for stop in items.iter() {
        let stop = stop.vector(2).map_err(|_| wrong())?;
        let (at, size) = (stop[0], stop[1]);
        if !(-1e-4..=1.0001).contains(&at) {
            return Err(format!(
                "the parts of the way go from 0 to 1, but one is {at}"
            ));
        }
        if size < 0.0 {
            return Err(format!("a {what} cannot be negative, as it is at {at}"));
        }
        match stops.last() {
            Some(last) if *last == (at, size) => continue,
            Some((last, _)) if at <= *last => {
                return Err(format!(
                    "the parts of the way go up, but {at} is after {last}"
                ));
            }
            _ => stops.push((at, size)),
        }
    }
    if stops.is_empty() {
        return Err(wrong());
    }
    Ok(stops)
}

/// The sizes of copies along a curve. One number is the size at the end, where
/// it is 1 at the start.
fn sizes(a: &mut Args) -> Result<Vec<wire::Stop>> {
    let stops = match a.option("taper") {
        None => return Ok(vec![wire::Stop::even(1.0)]),
        Some(Value::Num(end)) => vec![(0.0, 1.0), (1.0, thick(end)?)],
        Some(list) => graph(&list, "taper", "[[0 1] [0.3 1.4] [1 0.1]]")?
            .into_iter()
            .map(|(at, size)| Ok((at, thick(size)?)))
            .collect::<Result<_>>()?,
    };
    Ok(wire::smooth(&stops))
}

/// The size at the far end of a solid, where it is 1 at the near one.
fn tapering(a: &mut Args) -> Result<f32> {
    let Some(taper) = a.option("taper") else {
        return Ok(1.0);
    };
    let Value::Num(taper) = taper else {
        return Err(
            "a taper is one number, the size at the far end. For a size along the way, wire takes a \
             list as its :radius"
                .into(),
        );
    };
    thick(taper)
}

/// A size that a taper can have.
fn thick(size: f32) -> Result<f32> {
    if size < 0.0 {
        return Err("a taper cannot be negative. 0 ends in a point".into());
    }
    // Even a point keeps some width, to divide by.
    Ok(size.max(1e-3))
}

/// The records of a sweep's path: each point, and between two points the
/// direction of the profile's x there. x starts out level and turns only as
/// far as each corner makes it, so the two sides of a corner meet cleanly.
fn path(points: &[[f32; 3]]) -> Result<Vec<Instruction>> {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let ways: Vec<[f32; 3]> = points
        .windows(2)
        .map(|ends| {
            let size = distance(ends[0], ends[1]);
            [0, 1, 2].map(|i| (ends[1][i] - ends[0][i]) / size)
        })
        .collect();
    let level = ways[0][0].hypot(ways[0][2]);
    let mut side = if level < 1e-6 {
        [1.0, 0.0, 0.0]
    } else {
        [ways[0][2] / level, 0.0, -ways[0][0] / level]
    };
    let mut records = vec![instruction(VERTEX, &points[0])];
    for (i, way) in ways.iter().enumerate() {
        // The corner before this piece; a closed path has one at its start.
        let before = match i {
            0 if points[0] == *points.last().unwrap() => Some(ways[ways.len() - 1]),
            0 => None,
            _ => Some(ways[i - 1]),
        };
        if let Some(before) = before {
            let both = [0, 1, 2].map(|k| before[k] + way[k]);
            let size = dot(both, both);
            if size < 0.04 {
                return Err("the path turns straight back at a corner".into());
            }
            // Mirrored in the plane that cuts the corner in half.
            if i > 0 {
                let off = 2.0 * dot(side, both) / size;
                side = [0, 1, 2].map(|k| side[k] - off * both[k]);
            }
        }
        records.push(instruction(SIDE, &side));
        records.push(instruction(VERTEX, &points[i + 1]));
    }
    Ok(records)
}

/// The names that have a value in a function, a `let` or a `for`. They are
/// few, so looking through them is faster than hashing.
#[derive(Clone, Default)]
struct Env<'a>(Vec<(&'a str, Value)>);

impl<'a> Env<'a> {
    fn get(&self, name: &str) -> Option<&Value> {
        let mut all = self.0.iter();
        all.find(|(known, _)| *known == name).map(|(_, v)| v)
    }
    fn insert(&mut self, name: &'a str, value: Value) {
        match self.0.iter_mut().find(|(known, _)| *known == name) {
            Some((_, old)) => *old = value,
            None => self.0.push((name, value)),
        }
    }
    fn remove(&mut self, name: &str) {
        self.0.retain(|(known, _)| *known != name);
    }
}

/// A hash for keys that come from the file itself. The one that maps use
/// unless told otherwise resists chosen keys, which takes several times as
/// long.
#[derive(Default)]
pub struct Quick(u64);

impl Hasher for Quick {
    fn write(&mut self, bytes: &[u8]) {
        for part in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..part.len()].copy_from_slice(part);
            let mixed = self.0.rotate_left(5) ^ u64::from_le_bytes(word);
            self.0 = mixed.wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }
    fn finish(&self) -> u64 {
        // The map looks at the lowest bits, and the highest are mixed best.
        self.0.rotate_left(26)
    }
}

pub type Quickly<K, V> = HashMap<K, V, BuildHasherDefault<Quick>>;

/// A parameter: its name, and its default if it has one.
type Input<'a> = (&'a str, Option<&'a Form>);

struct Function<'a> {
    params: Rc<[Input<'a>]>,
    /// The parameters as the file has them.
    written: &'a [Form],
    body: &'a Form,
}
/// A `fn` of the file.
struct Lambda<'a> {
    params: Rc<[Input<'a>]>,
    body: &'a Form,
    /// Every word in it that could be a name, each once.
    words: Vec<&'a str>,
}

/// These follow the address of a definition in a key, where a call of the
/// definition itself has the kind of its first argument. No value has them.
const MAKES: usize = 100;
const CALLS: usize = 101;

struct Eval<'a> {
    parts: &'a [Part],
    /// Every `fn` that this build has come across, by the address of its form.
    lambdas: Quickly<usize, Rc<Lambda<'a>>>,
    /// The definition whose text is being evaluated: the address of its value
    /// or body. An edit forgets what was made in a definition by this.
    home: usize,
    globals: Quickly<&'a str, Value>,
    funcs: Quickly<&'a str, Function<'a>>,
    params: Vec<Parameter>,
    /// The calls of the file's functions so far, and what else outlives this
    /// build. A scene repeats a good part of its calls, too.
    memory: &'a mut Memory,
    /// The parts that --boxes looks for. None builds without tags.
    wanted: Option<&'a boxes::Wanted>,
    depth: usize,
    work: usize,
    /// The part of the work that was known.
    spared: usize,
}

fn located<T>(line: usize, r: Result<T>) -> Result<T> {
    r.map_err(|e| {
        if e.starts_with("line ") {
            e
        } else {
            format!("line {line}: {e}")
        }
    })
}

/// Builds the shape that the function named `entry` returns. A parameter
/// takes its value from `chosen` when one there has its name, and otherwise
/// its default.
/// With `wanted` the shapes of those functions get tags.
/// `memory` has the source, and gets the materials and paths that the shape
/// names by place. Shapes with tags need one of their own.
pub fn construct(
    memory: &mut Memory,
    entry: &str,
    chosen: &[Parameter],
    wanted: Option<&boxes::Wanted>,
) -> Result<(Shape, Vec<Parameter>)> {
    let parts = memory.parts.clone();
    let mut vm = Eval {
        parts: &parts,
        lambdas: Default::default(),
        home: 0,
        globals: Default::default(),
        funcs: Default::default(),
        params: Vec::new(),
        memory,
        wanted,
        depth: 0,
        work: 0,
        spared: 0,
    };
    for (key, n) in [("pi", std::f32::consts::PI), ("tau", std::f32::consts::TAU)] {
        vm.globals.insert(key, Value::num(n));
    }
    let places = |from: u8, to: u8| {
        let place = |which| Value::Field(Rc::new(Field::Place(which)));
        Value::list((from..to).map(place).collect())
    };
    for (key, place) in [("position", places(0, 3)), ("normal", places(3, 6)), ("uv", places(6, 8))] {
        vm.globals.insert(key, place);
    }
    vm.globals.insert("depth", Value::Field(Rc::new(Field::Place(DEPTH))));
    vm.globals.insert("true", Value::Bool(true));
    vm.globals.insert("false", Value::Bool(false));
    for form in parts.iter().map(|part| &part.form) {
        located(form.line, vm.define(form))?
    }
    for name in wanted.iter().flat_map(|wanted| wanted.names()) {
        if !vm.funcs.contains_key(name.as_str()) {
            return Err(format!("--boxes: the file has no function {name}"));
        }
    }
    let f = vm.funcs.get(entry).ok_or_else(|| {
        let mut names: Vec<_> = vm.funcs.keys().copied().collect();
        names.sort_unstable();
        format!(
            "missing (defn {entry} [...] ...). The file defines: {}",
            names.join(", ")
        )
    })?;
    let (params, written, body) = (f.params.clone(), f.written, f.body);
    vm.home = std::ptr::from_ref(body) as usize;
    let mut env = Env::default();
    for ((name, spec), written) in params.iter().copied().zip(written) {
        // Nothing calls this function, so nothing can give it an argument.
        let Some(form) = spec else {
            return Err(format!(
                "line {}: {entry} cannot be drawn by itself: its parameter {name} has no default. Write [{name} :default 1]",
                written.line
            ));
        };
        let default = vm.eval(form, &Env::default())?;
        let range = param_parts(written)?.2;
        let range = range.map(|form| {
            let range = vm.eval(form, &Env::default())?;
            located(form.line, slider(name, &default, &range))
        });
        let range = range.transpose()?;
        // Only numbers and booleans are adjustable in the viewer.
        let (default, switch) = match default {
            Value::Num(x) => (x, false),
            Value::Bool(x) => (x as u8 as f32, true),
            other => {
                located(written.line, callable(name, &other))?;
                env.insert(name, other);
                continue;
            }
        };
        let value = chosen
            .iter()
            // The file may have made a boolean of a number since then.
            .find(|p| p.name == name && p.switch == switch)
            .map_or(default, |p| p.value);
        vm.params.push(Parameter {
            name: name.into(),
            value,
            default,
            switch,
            range,
        });
        let value = if switch {
            Value::Bool(value != 0.0)
        } else {
            Value::Num(value)
        };
        env.insert(name, value);
    }
    let shape = vm.eval(body, &env)?;
    let mut shape = vm.solid(shape)?;
    if wanted.is_some_and(|wanted| wanted.tags(entry, false)) {
        if let Value::Shape(tagged) = tagged(entry, body.line, Value::Shape(shape.clone())) {
            shape = tagged;
        }
    }
    vm.memory.made.push((vm.memory.now, vm.work - vm.spared));
    Ok((shape, vm.params))
}

impl<'a> Eval<'a> {
    fn define(&mut self, form: &'a Form) -> Result<()> {
        let (head, args) = form.call()?;
        let name = args.first().ok_or("missing definition name")?.name()?;
        if self.globals.contains_key(name) || self.funcs.contains_key(name) {
            return Err(format!("duplicate definition {name}"));
        }
        match (head, args) {
            ("def", [_, v]) => {
                // It sees only the file, so it never changes. What is made
                // from it is known by its address, which must not either.
                self.home = std::ptr::from_ref(v) as usize;
                let key = vec![self.home];
                let value = match self.recall(&key)? {
                    Some(value) => value,
                    None => {
                        let before = self.work;
                        let value = self.eval(v, &Env::default())?;
                        self.remember(key, &value, self.work - before, Vec::new());
                        value
                    }
                };
                callable(name, &value)?;
                self.globals.insert(name, value);
            }
            ("defn", [_, params, body]) => {
                if BUILT_IN.contains(&name) {
                    return Err(format!(
                        "{name} is built in. Give the function another name"
                    ));
                }
                let written = params.vector()?;
                let function = Function {
                    params: inputs(written)?,
                    written,
                    body,
                };
                self.funcs.insert(name, function);
            }
            _ => return Err("expected (def name value) or (defn name [params] body)".into()),
        }
        Ok(())
    }
    /// What this call came to, if it has been made before.
    fn recall(&mut self, key: &[usize]) -> Result<Option<Value>> {
        let Some(known) = self.memory.known.get_mut(key) else {
            return Ok(None);
        };
        known.used = self.memory.now;
        let (result, work) = (known.result.clone(), known.work);
        // The shape is as large as if it had been made again, so it counts
        // towards the limit in the same way.
        self.spared += work;
        self.tick(work)?;
        Ok(Some(result))
    }
    fn remember(&mut self, key: Vec<usize>, result: &Value, work: usize, arguments: Vec<Value>) {
        let known = Known {
            result: result.clone(),
            work,
            _arguments: arguments,
            born: self.memory.now,
            used: self.memory.now,
        };
        self.memory.known.insert(key, known);
    }
    fn tick(&mut self, n: usize) -> Result<()> {
        self.work += n;
        if self.work > 1_000_000_000 {
            return Err("construction expansion limit exceeded".into());
        }
        Ok(())
    }
    fn eval(&mut self, form: &'a Form, env: &Env<'a>) -> Result<Value> {
        self.tick(1)?;
        if self.depth >= 128 {
            return Err("function or expression nesting limit exceeded".into());
        }
        self.depth += 1;
        let r = match &form.expr {
            Expr::Text(s) => Ok(Value::Text(Rc::from(s.as_str()))),
            Expr::Atom(s, number) => match number {
                Some(x) if x.is_finite() => Ok(Value::num(*x)),
                Some(_) => Err("expected a finite number".into()),
                None => env
                    .get(s)
                    .or_else(|| self.globals.get(s.as_str()))
                    .cloned()
                    .ok_or_else(|| format!("unknown name '{s}'")),
            },
            Expr::Vector(v) => v
                .iter()
                .map(|x| self.eval(x, env))
                .collect::<Result<Vec<_>>>()
                .map(Value::list),
            Expr::Call(_) => self.call(form, env),
        };
        self.depth -= 1;
        located(form.line, r)
    }
    fn truth(&mut self, test: &'a Form, env: &Env<'a>) -> Result<bool> {
        let value = self.eval(test, env)?;
        located(test.line, value.truth())
    }
    /// The function that `fn` makes here. The same one again if all that it
    /// uses is the same, so that calls of it are known again too.
    fn function(&mut self, form: &'a Form, env: &Env<'a>) -> Result<Value> {
        let address = std::ptr::from_ref(form) as usize;
        let lambda = match self.lambdas.get(&address) {
            Some(lambda) => lambda.clone(),
            None => self.read(form)?,
        };
        let mut key = vec![self.home, MAKES, address];
        let mut captured = Vec::new();
        for (at, word) in lambda.words.iter().enumerate() {
            if let Some(value) = env.get(word) {
                key.push(at);
                value.identify(&mut key);
                captured.push((at, value.clone()));
            }
        }
        if let Some(known) = self.recall(&key)? {
            return Ok(known);
        }
        let made = Value::Function(Rc::new(Closure {
            form: address,
            home: self.home,
            captured,
        }));
        self.remember(key, &made, 0, Vec::new());
        Ok(made)
    }
    fn read(&mut self, form: &'a Form) -> Result<Rc<Lambda<'a>>> {
        let (_, [params, body]) = form.call()? else {
            return Err("expected (fn [params] body)".into());
        };
        let params = inputs(params.vector()?)?;
        let (mut words, mut seen) = (Vec::new(), Quickly::default());
        form.words(&mut |word| {
            if seen.insert(word, ()).is_none() {
                words.push(word);
            }
        });
        let lambda = Rc::new(Lambda {
            params,
            body,
            words,
        });
        let address = std::ptr::from_ref(form) as usize;
        self.lambdas.insert(address, lambda.clone());
        Ok(lambda)
    }
    fn apply(&mut self, name: &str, f: &Rc<Closure>, args: Args<'a>) -> Result<Value> {
        let lambda = match self.lambdas.get(&f.form) {
            Some(lambda) => lambda.clone(),
            // An earlier build made it, and this one has not read it yet.
            None => {
                let home = |part: &&'a Part| {
                    let named = part.form.definition();
                    named.is_some_and(|(_, body)| std::ptr::from_ref(body) as usize == f.home)
                };
                let part = self.parts.iter().find(home);
                let form = part.and_then(|part| part.form.at(f.form));
                self.read(form.ok_or("the function is no longer in the file")?)?
            }
        };
        let mut locals = Env::default();
        for (at, value) in &f.captured {
            locals.insert(lambda.words[*at], value.clone());
        }
        let mut key = vec![f.home, CALLS, Rc::as_ptr(f) as usize];
        let from = std::mem::replace(&mut self.home, f.home);
        self.fill(name, &lambda.params, args, &mut locals, &mut key)?;
        let kept = Some(Value::Function(f.clone()));
        let result = self.result(key, lambda.body, locals, kept)?;
        self.home = from;
        Ok(result)
    }
    /// Gives each parameter its value, and adds them to the key in order.
    fn fill(
        &mut self,
        name: &str,
        params: &[Input<'a>],
        mut args: Args<'a>,
        locals: &mut Env<'a>,
        key: &mut Vec<usize>,
    ) -> Result<()> {
        for (param, spec) in params.iter().copied() {
            // A parameter without a default takes the next positional
            // argument. One with a default is given by name or left out.
            let v = match spec {
                None => args
                    .take(param)
                    .ok_or_else(|| format!("missing {param} in call to {name}"))?,
                Some(expr) => match args.option(param) {
                    Some(v) => v,
                    None => self.eval(expr, locals)?,
                },
            };
            callable(param, &v)?;
            v.identify(key);
            locals.insert(param, v);
        }
        args.finish()
    }
    /// What the body of a function comes to. `kept` is what the key has the
    /// address of besides the locals.
    fn result(
        &mut self,
        key: Vec<usize>,
        body: &'a Form,
        locals: Env<'a>,
        kept: Option<Value>,
    ) -> Result<Value> {
        if let Some(result) = self.recall(&key)? {
            return Ok(result);
        }
        let before = self.work;
        let result = self.eval(body, &locals)?;
        let arguments = locals.0.into_iter().map(|(_, v)| v).chain(kept).collect();
        self.remember(key, &result, self.work - before, arguments);
        Ok(result)
    }
    fn arguments(&mut self, forms: &'a [Form], env: &Env<'a>) -> Result<Args<'a>> {
        let mut args = Args::default();
        let mut it = forms.iter();
        while let Some(expr) = it.next() {
            if let Some(key) = expr.atom().ok().and_then(|s| s.strip_prefix(':')) {
                let value = self.eval(
                    it.next().ok_or_else(|| format!("missing :{key} value"))?,
                    env,
                )?;
                if args.has(key) {
                    return Err(format!("duplicate argument :{key}"));
                }
                args.named.push((key, value));
            } else {
                args.pos.push_back(self.eval(expr, env)?)
            }
        }
        Ok(args)
    }
    fn call(&mut self, form: &'a Form, env: &Env<'a>) -> Result<Value> {
        if let Expr::Call(items) = &form.expr {
            // The function is itself the result of a call, as in
            // ((fn [x] (* x x)) 3).
            if let Some((head @ Form { expr: Expr::Call(_), .. }, forms)) = items.split_first() {
                let f = match self.eval(head, env)? {
                    Value::Function(f) => f,
                    other => return Err(format!("cannot call a {}", other.kind())),
                };
                let args = self.arguments(forms, env)?;
                return self.apply("the function", &f, args);
            }
        }
        let (name, forms) = form.call()?;
        if name == "fn" {
            return self.function(form, env);
        }
        if name == "let" || name == "for" {
            let [bindings, body] = forms else {
                return Err(format!("expected ({name} [bindings] body)"));
            };
            let pairs = bindings.vector()?;
            if pairs.len() % 2 != 0 || pairs.len() > 128 {
                return Err("expected up to 64 binding pairs".into());
            }
            let mut local = env.clone();
            if name == "for" {
                if pairs.is_empty() {
                    return Err("for needs a binding".into());
                }
                let mut out = Vec::new();
                self.expand(pairs, body, &mut local, &mut out)?;
                return Ok(Value::list(out));
            }
            for pair in pairs.as_chunks::<2>().0 {
                let value = self.eval(&pair[1], &local)?;
                located(pair[0].line, bind(&pair[0], &value, &mut local))?;
            }
            return self.eval(body, &local);
        }
        if name == "if" {
            // Only the branch that is taken is evaluated, so a function can
            // call itself in the other one.
            let ([test, yes] | [test, yes, _]) = forms else {
                return Err("expected (if test then) or (if test then else)".into());
            };
            return if self.truth(test, env)? {
                self.eval(yes, env)
            } else if let Some(no) = forms.get(2) {
                self.eval(no, env)
            } else {
                Ok(Value::list(Vec::new()))
            };
        }
        if name == "and" || name == "or" {
            // The first test that decides it is the last to be evaluated, so
            // it can guard the ones after it.
            if forms.is_empty() {
                return Err(format!("{name} needs at least one test"));
            }
            let decides = name == "or";
            for test in forms {
                if self.truth(test, env)? == decides {
                    return Ok(Value::Bool(decides));
                }
            }
            return Ok(Value::Bool(!decides));
        }
        let mut args = self.arguments(forms, env)?;
        // A local function hides one of the file. Another value does not, and
        // no function has the name of a builtin.
        if let Some(Value::Function(f)) = env.get(name) {
            return self.apply(name, f, args);
        }
        if let Some(f) = self.funcs.get(name) {
            let (params, body) = (f.params.clone(), f.body);
            let mut locals = Env::default();
            let home = std::ptr::from_ref(body) as usize;
            let mut key = vec![home];
            let from = std::mem::replace(&mut self.home, home);
            self.fill(name, &params, args, &mut locals, &mut key)?;
            let tags = self.wanted.is_some_and(|wanted| {
                wanted.tags(name, locals.0.iter().any(|(_, v)| v.has_shape()))
            });
            let result = self.result(key, body, locals, None)?;
            self.home = from;
            return Ok(if tags {
                tagged(name, form.line, result)
            } else {
                result
            });
        }
        if let Some(Value::Function(f)) = self.globals.get(name) {
            let f = f.clone();
            return self.apply(name, &f, args);
        }
        let value = match name {
            "+" | "-" | "*" | "/" | "min" | "max" | "sqrt" | "abs" | "sin" | "cos" | "dot"
            | "length" | "normalize" | "cross" | "range" | "mod" | "floor" | "randf" | "randn" => {
                self.numeric(name, &mut args)?
            }
            "<" | ">" | "<=" | ">=" => {
                let (x, y) = (args.need("x")?, args.need("y")?);
                if x.has_field() || y.has_field() {
                    return Err(format!(
                        "{name} cannot compare a field, which differs over a surface. \
                         Use it as the number of an interpolate"
                    ));
                }
                let (Value::Num(x), Value::Num(y)) = (x, y) else {
                    return Err(format!("{name} compares two numbers"));
                };
                Value::Bool(match name {
                    "<" => x < y,
                    ">" => x > y,
                    "<=" => x <= y,
                    _ => x >= y,
                })
            }
            "=" => Value::Bool(args.need("x")?.equals(&args.need("y")?)?),
            "not" => Value::Bool(!args.need("x")?.truth()?),
            "pick" | "x" | "y" | "z" => pick(name, &mut args)?,
            "count" => match args.need("list")?.items() {
                Ok(items) => Value::num(items.len() as f32),
                Err(_) => return Err("count needs a list".into()),
            },
            // Tests compare a curve with the lines that it is cut into.
            #[cfg(test)]
            "points-of" => Value::list(curved(&mut args, "points-of")?.points.clone()),
            "interpolate" => self.interpolate(&mut args)?,
            "reach" => self.reach(&mut args)?,
            "axes" => axes(&mut args)?,
            "rotate" => self.rotate(&mut args)?,
            "arc" => self.arc(&mut args)?,
            "bezier" => self.bezier(&mut args)?,
            "path" => self.path(&mut args)?,
            "polyline" => self.polyline(&mut args)?,
            "join" => self.join(&mut args)?,
            "material" => Value::Material(Rc::new(Layers::new(vec![material(&mut args)?]))),
            "volume" => Value::Material(Rc::new(Layers::new(vec![volume(&mut args)?]))),
            "image" => image(&mut args)?,
            "noise" => self.noise(&mut args)?,
            "edge" | "cavity" => {
                let r = args.need("distance")?.scalar()?;
                positive(r, "the distance")?;
                let field = if name == "edge" { Field::Edge } else { Field::Cavity };
                Value::Field(Rc::new(field(r)))
            }
            _ => Value::Shape(self.geometry(name, &mut args)?),
        };
        args.finish()?;
        Ok(value)
    }

    fn expand(
        &mut self,
        pairs: &'a [Form],
        body: &'a Form,
        env: &mut Env<'a>,
        out: &mut Vec<Value>,
    ) -> Result<()> {
        if pairs.is_empty() {
            out.push(self.eval(body, env)?);
            return Ok(());
        }
        let mut names = Vec::new();
        located(pairs[0].line, bound_names(&pairs[0], &mut names))?;
        let seq = self.eval(&pairs[1], env)?;
        let old: Vec<_> = names.iter().map(|name| env.get(name).cloned()).collect();
        for item in seq.items()? {
            self.tick(1)?;
            located(pairs[0].line, bind(&pairs[0], item, env))?;
            self.expand(&pairs[2..], body, env, out)?;
        }
        for (name, old) in names.into_iter().zip(old) {
            if let Some(v) = old {
                env.insert(name, v);
            } else {
                env.remove(name);
            }
        }
        Ok(())
    }

    fn binary(&mut self, op: &str, a: &Value, b: &Value) -> Result<Value> {
        self.each(0, a, b, &|_, x, y| {
            if x.has_field() || y.has_field() {
                return combined(op, x.term()?, y.term()?).map(Value::Field);
            }
            apply(op, x.scalar()?, y.scalar()?).map(Value::Num)
        })
    }
    /// Calls `f` with what is `depth` lists deep in a and b: 0 for their
    /// numbers, 1 for their vectors. Lists as deep as each other go item by
    /// item. Otherwise the shallower one goes with every item of the deeper.
    fn each(
        &mut self,
        depth: usize,
        a: &Value,
        b: &Value,
        f: &dyn Fn(&mut Self, &Value, &Value) -> Result<Value>,
    ) -> Result<Value> {
        let (x, y) = (a.depth(), b.depth());
        if x.max(y) <= depth {
            return f(self, a, b);
        }
        let xs = if x >= y { Some(a.items()?) } else { None };
        let ys = if y >= x { Some(b.items()?) } else { None };
        if xs.zip(ys).is_some_and(|(xs, ys)| xs.len() != ys.len()) {
            return Err("vector or list lengths differ".into());
        }
        let len = xs.or(ys).map_or(0, <[Value]>::len);
        self.tick(len)?;
        (0..len)
            .map(|i| self.each(depth, xs.map_or(a, |v| &v[i]), ys.map_or(b, |v| &v[i]), f))
            .collect::<Result<Vec<_>>>()
            .map(Value::list)
    }
    /// A shape, a point or a list of points, turned about the origin.
    fn rotate(&mut self, a: &mut Args) -> Result<Value> {
        let angle = a.need("angle|angles|rotation")?;
        let value = a.need("shape")?;
        if value.has_number() {
            return self.each(1, &value, &value, &|_, p, _| turned(p, &angle));
        }
        let s = self.solid(value)?;
        let angles = angles(&angle, s.dim as usize)?;
        Ok(Value::Shape(Node::new(
            s.dim,
            s.radius,
            Kind::Transform(instruction(ROTATE, &angles), s),
        )?))
    }
    /// A list of points with one of them moved, and the rest bent to follow.
    fn reach(&mut self, a: &mut Args) -> Result<Value> {
        let target = a.need("target")?;
        let index = a.need("index")?.scalar()?;
        let list = a.need("points")?;
        let list = list.items()?;
        let dim = match list.first() {
            Some(Value::List(point)) if matches!(point.len(), 2 | 3) => point.len(),
            _ => return Err("reach needs a list of points, as (reach target index points)".into()),
        };
        let point = |p: &Value| -> Result<[f64; 3]> {
            let mut p = p
                .vector(dim)
                .map_err(|_| format!("reach needs a target and points of {dim} numbers each"))?;
            p.resize(3, 0.0);
            Ok([0, 1, 2].map(|i| p[i] as f64))
        };
        let points = list.iter().map(point).collect::<Result<Vec<_>>>()?;
        let last = points.len() - 1;
        if index.fract() != 0.0 || index < 1.0 || index > last as f32 {
            return Err(format!(
                "the index of reach is a whole number from 1 to {last} here, not {index}. \
                 The point at 0 stays where it is"
            ));
        }
        // About as much work as so many steps of the search.
        self.tick(points.len() * 100)?;
        let moved = reach::reach(point(&target)?, index as usize, &points)?;
        let number = |x: &f64| {
            let x = *x as f32;
            x.is_finite()
                .then_some(Value::Num(x))
                .ok_or_else(|| "reach made a number that is too large".to_string())
        };
        let vector = |p: &[f64; 3]| p[..dim].iter().map(number).collect::<Result<_>>();
        let moved = moved.iter().map(|p| vector(p).map(Value::list));
        moved.collect::<Result<_>>().map(Value::list)
    }
    /// The value at a number, from a list of numbers and the values there.
    /// Between two shapes it is a morph.
    fn interpolate(&mut self, a: &mut Args) -> Result<Value> {
        let list = a.need("list")?;
        let at = a.need("at")?.term()?;
        let smooth = match a.option("ease") {
            None => false,
            Some(Value::Text(name)) if &*name == "linear" => false,
            Some(Value::Text(name)) if &*name == "smooth" => true,
            Some(_) => return Err("ease can be \"linear\" or \"smooth\"".into()),
        };
        let shapes = list.has_shape();
        let mut stops: Vec<(f32, Value)> = Vec::new();
        for item in list.items()? {
            let Value::List(pair) = item else {
                return Err("interpolate needs a list of [number value]".into());
            };
            let [Value::Num(x), value] = &pair[..] else {
                return Err("interpolate needs a list of [number value]".into());
            };
            // All of them, or a mistake would only show at some numbers.
            let last = stops.last().map_or(*x, |(last, _)| *last);
            if *x < last {
                return Err(format!(
                    "the numbers of interpolate go up, but {x} is after {last}"
                ));
            }
            let value = if shapes {
                let shape = self.solid(value.clone());
                Value::Shape(shape.map_err(|e| format!("the value at {x}: {e}"))?)
            } else {
                value.clone()
            };
            let first = stops.first().map_or(&value, |(_, first)| first);
            let size = alike(first, &value).ok_or_else(|| {
                if shapes {
                    format!("the value at {x} cannot be a profile beside a solid")
                } else {
                    format!("the value at {x} is not made of numbers in the same way as the others")
                }
            })?;
            self.tick(size)?;
            stops.push((*x, value));
        }
        let at = match at {
            Term::Number(at) => at,
            Term::Field(_) if shapes => {
                return Err("interpolate cannot morph shapes by a field".into())
            }
            Term::Field(_) => return self.graded(&stops, at, smooth),
        };
        // How many are not past it. Where two are at the same number, the
        // value jumps to the later one.
        let past = stops.partition_point(|(x, _)| *x <= at);
        let (Some(before), Some(after)) = (
            stops.get(past.saturating_sub(1)),
            stops.get(past).or(stops.last()),
        ) else {
            return Err("interpolate needs at least one [number value]".into());
        };
        if past == 0 || past == stops.len() {
            return Ok(before.1.clone());
        }
        let u = (at - before.0) / (after.0 - before.0);
        let u = if smooth { u * u * (3.0 - 2.0 * u) } else { u };
        match (&before.1, &after.1) {
            // At a stop there is only its own shape to draw.
            (Value::Shape(_), _) if u <= 0.0 => Ok(before.1.clone()),
            (Value::Shape(_), _) if u >= 1.0 => Ok(after.1.clone()),
            (Value::Shape(a), Value::Shape(b)) => {
                fold(MORPH, u, vec![a.clone(), b.clone()]).map(Value::Shape)
            }
            (Value::Material(a), Value::Material(b)) if u > 0.0 => {
                self.mixed([(a, Value::Num(1.0 - u)), (b, Value::Num(u))])
            }
            (Value::Material(_), _) => Ok(before.1.clone()),
            (a, b) if a.has_field() || b.has_field() => {
                let way = self.binary("-", b, a)?;
                let part = self.binary("*", &way, &Value::Num(u))?;
                self.binary("+", a, &part)
            }
            (a, b) => between(a, b, u),
        }
    }
    /// (noise size :detail n :at [x y z]).
    fn noise(&mut self, a: &mut Args) -> Result<Value> {
        let size = a.need("size")?.scalar()?;
        positive(size, "the size of a noise")?;
        let detail = a.option("detail").map_or(Ok(1.0), |detail| detail.scalar())?;
        if !(1.0..=10.0).contains(&detail) || detail.fract() != 0.0 {
            return Err(format!("the :detail of a noise is a whole number from 1 to 10, not {detail}"));
        }
        let at = match a.option("at") {
            None => [0, 1, 2].map(|which| Term::Field(Rc::new(Field::Place(which)))),
            Some(at) => match at.items() {
                Ok([x, y, z]) => [x.term()?, y.term()?, z.term()?],
                _ => return Err("the :at of a noise is a place, [x y z]".into()),
            },
        };
        Ok(Value::Field(Rc::new(Field::Noise(at, size, detail as u8))))
    }
    /// `interpolate` where the number differs over the surface. There are no shapes.
    fn graded(&mut self, stops: &[(f32, Value)], at: Term, smooth: bool) -> Result<Value> {
        let Some((_, first)) = stops.first() else {
            return Err("interpolate needs at least one [number value]".into());
        };
        // How far it is from each stop to the next, from 0 to 1.
        let ramps = stops.windows(2).map(|pair| {
            let ramp = Field::Ramp(at.clone(), pair[0].0, pair[1].0, smooth);
            Value::Field(Rc::new(ramp))
        });
        let ramps: Vec<Value> = ramps.collect();
        if matches!(first, Value::Material(_)) {
            let mut parts = Vec::new();
            for (i, (_, value)) in stops.iter().enumerate() {
                let Value::Material(material) = value else {
                    return Err("interpolate cannot mix a material with something else".into());
                };
                let came = if i > 0 { ramps[i - 1].clone() } else { Value::Num(1.0) };
                let part = match ramps.get(i) {
                    Some(goes) => self.binary("-", &came, goes)?,
                    None => came,
                };
                parts.push((material, part));
            }
            return self.mixed(parts);
        }
        let mut sum = first.clone();
        for (pair, ramp) in stops.windows(2).zip(&ramps) {
            let way = self.binary("-", &pair[1].1, &pair[0].1)?;
            let part = self.binary("*", &way, ramp)?;
            sum = self.binary("+", &sum, &part)?;
        }
        Ok(sum)
    }
    /// Materials in one, each with how much of it there is.
    fn mixed<'m>(
        &mut self,
        parts: impl IntoIterator<Item = (&'m Rc<Layers>, Value)>,
    ) -> Result<Value> {
        const MOST_LAYERS: usize = 64;
        let mut layers = Vec::new();
        for (material, part) in parts {
            for layer in &material.layers {
                let own = match &layer.weight {
                    Term::Number(x) => Value::Num(*x),
                    Term::Field(field) => Value::Field(field.clone()),
                };
                let weight = match own {
                    Value::Num(1.0) => part.clone(),
                    own => self.binary("*", &own, &part)?,
                };
                layers.push(Layer {
                    weight: weight.term()?,
                    ..layer.clone()
                });
            }
        }
        if layers.len() > MOST_LAYERS {
            return Err(format!("a material is mixed from {MOST_LAYERS} at most"));
        }
        self.tick(layers.len())?;
        Ok(Value::Material(Rc::new(Layers::new(layers))))
    }
    /// The dot product of two vectors.
    fn dot(&mut self, x: &Value, y: &Value) -> Result<Value> {
        let len = x.items()?.len();
        if len == 0 || len != y.items()?.len() {
            return Err("dot requires matching nonempty vectors".into());
        }
        let mul = self.binary("*", x, y)?;
        let v = mul.items()?;
        v[1..]
            .iter()
            .try_fold(v[0].clone(), |a, b| self.binary("+", &a, b))
    }
    fn numeric(&mut self, name: &str, a: &mut Args) -> Result<Value> {
        if name == "range" {
            let ns = a
                .pos
                .drain(..)
                .map(|v| v.scalar())
                .collect::<Result<Vec<_>>>()?;
            let (start, stop, step) = match ns.as_slice() {
                [n] => (0., *n, 1.),
                [s, n] => (*s, *n, 1.),
                [s, n, d] => (*s, *n, *d),
                _ => return Err("range takes one to three arguments".into()),
            };
            if step == 0.0 {
                return Err("range step cannot be zero".into());
            }
            let mut items = Vec::new();
            loop {
                let x = start + step * items.len() as f32;
                if (step > 0.0 && x >= stop) || (step < 0.0 && x <= stop) {
                    break;
                }
                if items.len() == 4096 {
                    return Err("range exceeds 4096 elements".into());
                }
                items.push(Value::num(x));
            }
            self.tick(items.len())?;
            return Ok(Value::list(items));
        }
        if name == "randf" || name == "randn" {
            let whole = name == "randn";
            let [from, to] = if whole { ["from", "to"] } else { ["low", "high"] };
            if !whole && a.pos.len() == 1 && a.named.is_empty() {
                return Err("randf takes a low and a high end before its seed, as (randf 0 1 seed)".into());
            }
            let (low, high) = (a.need(from)?.scalar()?, a.need(to)?.scalar()?);
            let seed = match a.need("seed")? {
                Value::Num(x) => vec![x],
                Value::List(v) => v.iter().map(Value::scalar).collect::<Result<_>>()?,
                _ => return Err("a seed is a number or a list of numbers".into()),
            };
            let x = random(&seed);
            if !whole {
                return apply("+", low, apply("*", x, apply("-", high, low)?)?).map(Value::Num);
            }
            if low.fract() != 0.0 || high.fract() != 0.0 || low > high {
                return Err("randn needs two whole numbers, the lower one first".into());
            }
            return Ok(Value::num(
                (low + (x * (high - low + 1.0)).floor()).min(high),
            ));
        }
        let x = a.need("x")?;
        match name {
            "abs" | "sqrt" | "sin" | "cos" | "floor" => self.binary(name, &x, &Value::num(0.)),
            "length" | "normalize" => self.each(1, &x, &x, &|vm, x, _| {
                let dot = vm.dot(x, x)?;
                let len = vm.binary("sqrt", &dot, &Value::num(0.))?;
                if name == "length" {
                    Ok(len)
                } else {
                    vm.binary("/", x, &len)
                }
            }),
            "mod" => self.binary(name, &x, &a.need("y")?),
            "dot" => self.each(1, &x, &a.need("y")?, &Self::dot),
            "cross" => self.each(1, &x, &a.need("y")?, &|vm, x, y| {
                let (u, v) = (x.items()?, y.items()?);
                if u.len() != 3 || v.len() != 3 {
                    return Err("expected 3 vector components".into());
                }
                let mut out = Vec::new();
                for (j, k) in [(1, 2), (2, 0), (0, 1)] {
                    let p = vm.binary("*", &u[j], &v[k])?;
                    let q = vm.binary("*", &u[k], &v[j])?;
                    out.push(vm.binary("-", &p, &q)?);
                }
                Ok(Value::list(out))
            }),
            "-" if a.pos.is_empty() => self.binary("-", &Value::num(0.), &x),
            "/" if a.pos.is_empty() => self.binary("/", &Value::num(1.), &x),
            _ => a
                .pos
                .drain(..)
                .try_fold(x, |v, next| self.binary(name, &v, &next)),
        }
    }

    // Visit collections without recursing on shared or deeply nested lists.
    fn collect_shapes(
        &mut self,
        values: impl DoubleEndedIterator<Item = Value>,
    ) -> Result<Vec<Shape>> {
        let mut shapes = Vec::new();
        let mut pending: Vec<_> = values.rev().collect();
        while let Some(value) = pending.pop() {
            match value {
                Value::List(items) => {
                    self.tick(items.len())?;
                    pending.extend(items.iter().rev().cloned());
                }
                Value::Shape(s) => shapes.push(s),
                _ => return Err("expected a shape or a list of shapes".into()),
            }
        }
        Ok(shapes)
    }

    /// A curve from its start, in as many dimensions as that has.
    fn curve(
        &mut self,
        start: Vec<f32>,
        segments: Vec<Rc<Segment>>,
        tolerance: Option<f32>,
    ) -> Result<Value> {
        if !(2..=3).contains(&start.len()) {
            return Err("a curve starts at a point, [x y] or [x y z]".into());
        }
        let points = curve::flatten(&start, &segments, tolerance)?;
        self.tick(points.len())?;
        let knots = if start.len() == 2 {
            curve::knots(&start, &segments, tolerance)?
        } else {
            Vec::new()
        };
        let point = |p: Vec<f32>| Value::list(p.into_iter().map(Value::Num).collect());
        Ok(Value::Curve(Rc::new(Curve {
            points: points.into_iter().map(point).collect(),
            knots,
            start,
            segments,
            tolerance,
        })))
    }
    /// (arc start end :radius radius) or (arc start end :through point).
    fn arc(&mut self, a: &mut Args) -> Result<Value> {
        let tolerance = tolerance(a)?;
        let bend = match (a.option("radius"), a.option("through")) {
            (Some(r), None) => {
                let r = r.scalar()?;
                positive(r.abs(), "the size of the radius")?;
                Bend::Radius(r)
            }
            (None, Some(middle)) => Bend::Through(middle.numbers()?),
            _ => return Err("arc needs either :radius or :through".into()),
        };
        let start = a.need("start")?.numbers()?;
        let end = a.need("end")?.numbers()?;
        if start.len() == 3 && matches!(bend, Bend::Radius(_)) {
            return Err("an arc in 3D needs :through, a point on the way".into());
        }
        self.curve(start, vec![Rc::new(Segment::Arc { end, bend })], tolerance)
    }
    /// (bezier start control end), with one or two control points.
    fn bezier(&mut self, a: &mut Args) -> Result<Value> {
        let tolerance = tolerance(a)?;
        let points = a.pos.drain(..).map(|p| p.numbers());
        let mut points = points.collect::<Result<Vec<_>>>()?;
        if !matches!(points.len(), 3 | 4) {
            return Err("bezier needs a start, one or two control points, and an end".into());
        }
        let start = points.remove(0);
        self.curve(start, vec![Rc::new(Segment::Bezier(points))], tolerance)
    }
    /// The points that path and polyline go through, all of one dimension.
    fn through(&mut self, a: &mut Args, name: &str) -> Result<Vec<Vec<f32>>> {
        let wrong = || format!("{name} takes a list of points, as in ({name} [[0 0] [1 1] [2 0]])");
        let Value::List(items) = a.need("points")? else {
            return Err(wrong());
        };
        self.tick(items.len())?;
        let mut points = Vec::new();
        for item in items.iter() {
            points.push(item.numbers().map_err(|_| wrong())?);
        }
        let dim = points.first().map_or(0, Vec::len);
        if !(2..=3).contains(&dim) {
            return Err(wrong());
        }
        if let Some(other) = points.iter().find(|p| p.len() != dim) {
            return Err(format!(
                "the {name} starts at a point of {dim} numbers, and a later point has {}",
                other.len()
            ));
        }
        // A point that repeats the one before adds nothing.
        points.dedup();
        if points.len() < 2 {
            return Err(format!("{name} needs at least 2 different points"));
        }
        Ok(points)
    }
    /// (polyline points): straight lines from each point to the next.
    fn polyline(&mut self, a: &mut Args) -> Result<Value> {
        let mut points = self.through(a, "polyline")?;
        let rest = points.split_off(1);
        self.curve(
            points.swap_remove(0),
            vec![Rc::new(Segment::Line(rest))],
            None,
        )
    }
    /// (path points): a smooth curve through the points, as a chain of Béziers.
    fn path(&mut self, a: &mut Args) -> Result<Value> {
        let tolerance = tolerance(a)?;
        let mut points = self.through(a, "path")?;
        let pieces = curve::through(&points)?;
        let segments = pieces.into_iter().map(|p| Rc::new(Segment::Bezier(p)));
        self.curve(points.swap_remove(0), segments.collect(), tolerance)
    }
    /// (join curve ...): the curves in order, with a straight line from the
    /// end of each to the start of the next.
    fn join(&mut self, a: &mut Args) -> Result<Value> {
        let given = tolerance(a)?;
        // Without one of its own, it is as fine as its finest part.
        let mut finest: Option<f32> = None;
        let mut start = Vec::new();
        let mut segments = Vec::new();
        let mut last: Vec<f32> = Vec::new();
        // The largest coordinate so far, which rounding is measured by.
        let mut largest = 0.0f32;
        let mut pending: Vec<_> = a.pos.drain(..).rev().collect();
        while let Some(value) = pending.pop() {
            let curve = match &value {
                Value::Curve(curve) => curve,
                // What a for makes.
                Value::List(items)
                    if items
                        .iter()
                        .all(|x| matches!(x, Value::Curve(_) | Value::List(_)))
                        && !items.iter().any(|x| x.numbers().is_ok()) =>
                {
                    self.tick(items.len())?;
                    pending.extend(items.iter().rev().cloned());
                    continue;
                }
                _ => {
                    return Err(
                        "join takes curves, not points. For straight lines between points, \
                                use (polyline points)"
                            .into(),
                    )
                }
            };
            let from = curve.start.clone();
            for x in curve.points.iter().flat_map(Value::numbers).flatten() {
                largest = largest.max(x.abs());
            }
            // Two ends that only rounding keeps apart are one point. The line
            // between them would go in any direction.
            let meets = last.len() == from.len()
                && last
                    .iter()
                    .zip(&from)
                    .all(|(a, b)| (a - b).abs() <= 1e-6 * largest);
            if last.is_empty() {
                start.clone_from(&from);
            } else if !meets {
                segments.push(Rc::new(Segment::Line(vec![from])));
            }
            segments.extend(curve.segments.iter().cloned());
            if let Some(end) = curve.points.last() {
                last = end.numbers()?;
            }
            finest = match (finest, curve.tolerance) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
        }
        if start.is_empty() {
            return Err("join needs at least one curve".into());
        }
        self.curve(start, segments, given.or(finest))
    }

    /// Copies of a shape at equal distances along a path, turned to it.
    fn populate(&mut self, a: &mut Args) -> Result<Shape> {
        let many = match (a.option("count"), a.option("spacing")) {
            (Some(count), None) => {
                let count = count.scalar()?.floor();
                if !(1.0..=curve::MAX_COPIES as f32).contains(&count) {
                    return Err(format!(
                        "populate needs a count from 1 to {}, not {count}",
                        curve::MAX_COPIES
                    ));
                }
                Many::Count(count as usize)
            }
            (None, Some(apart)) => {
                let apart = apart.scalar()?;
                positive(apart, "spacing")?;
                Many::Spacing(apart)
            }
            _ => return Err("populate needs either :count or :spacing".into()),
        };
        let up = a.option("up");
        let taper = sizes(a)?;
        let mut number = |key: &str| a.option(key).map(|x| x.scalar()).transpose();
        let radius = number("radius")?.unwrap_or(0.0);
        let turn = number("turn")?;
        let spread = number("turn-spread")?;
        if spread.is_some_and(|x| x < 0.0) {
            return Err(
                "turn-spread is how far a turn is off at most, which cannot be negative".into(),
            );
        }
        let s = self.shape(a, "shape")?;
        if s.dim == 2 && (turn.is_some() || spread.is_some()) {
            return Err(":turn and :turn-spread are for solids along a 3D path".into());
        }
        let points = line(&*curved(a, "populate")?, s.dim as usize)?;
        let up = match up {
            Some(_) if s.dim == 2 => return Err(":up is for solids along a 3D path".into()),
            Some(up) => direction(&up, 3)?,
            None => [0.0, 1.0, 0.0],
        };
        let places = curve::places(&points, many)?;
        // The part of the path that a copy has behind it sets its size.
        let closed = points.len() > 2 && points[0] == points[points.len() - 1];
        let gaps = if closed {
            places.len()
        } else {
            places.len().max(2) - 1
        };
        let mut before = None;
        let mut turned = Vec::new();
        for (k, (at, way)) in places.into_iter().enumerate() {
            let (y, angles) = if s.dim == 2 {
                ([-way[1], way[0], 0.0], [0.0, 0.0, way[1].atan2(way[0])])
            } else {
                let y = curve::upright(way, up, before);
                before = Some(y);
                // Where the path starts is in the seed, so that no two
                // branches of a tree are alike.
                let [x0, y0, z0] = points[0];
                let off = 2.0 * random(&[x0, y0, z0, k as f32]) - 1.0;
                let around = turn.unwrap_or(0.0) * k as f32 + spread.unwrap_or(0.0) * off;
                let y = if around == 0.0 {
                    y
                } else {
                    curve::around(y, way, around)
                };
                (y, curve::angles(way, y))
            };
            let size = wire::radius(&taper, k as f32 / gaps as f32);
            let at = if radius == 0.0 {
                at
            } else {
                [0, 1, 2].map(|i| at[i] + radius * size * y[i])
            };
            turned.push((at, angles, size));
        }
        let even = taper.iter().all(wire::Stop::is_one);
        let alike = turn.is_none() && spread.is_none() && even;
        let gap = (points.len() == 2 && turned.len() > 2 && alike).then(|| {
            let gaps = (turned.len() - 1) as f32;
            [0, 1, 2].map(|i| (points[1][i] - points[0][i]) / gaps)
        });
        self.apart(s, &mut |vm, s| vm.stand(s, &turned, gap))
    }

    /// A solid with copies of another one at random places on its surface, each
    /// turned to it and then by a random angle.
    fn scatter(&mut self, a: &mut Args) -> Result<Shape> {
        let count = a.option("count").ok_or("scatter needs a :count")?;
        let count = count.scalar()?.floor();
        let up = a.option("up").map(|up| direction(&up, 3)).transpose()?;
        let steepest = a.option("steepest").map(|x| x.scalar()).transpose()?;
        let seed = a.option("seed").map_or(Ok(0.0), |x| x.scalar())?;
        let s = self.shape(a, "shape")?;
        let ground = self.shape(a, "solid to scatter on")?;
        if s.dim != 3 || ground.dim != 3 {
            return Err("scatter needs a solid or a card, and a solid to put it on".into());
        }
        let most = if s.only_cards {
            cards::MAX_CARDS
        } else {
            curve::MAX_COPIES
        };
        if !(1.0..=most as f32).contains(&count) {
            return Err(format!(
                "scatter needs a count from 1 to {most} here, not {count}. Cards can be {}, solids {}",
                cards::MAX_CARDS,
                curve::MAX_COPIES
            ));
        }
        let count = count as usize;
        self.tick(count)?;
        let on = cards::solids(&ground)?;
        let on = on.ok_or("scatter needs a solid to put copies on, and a card is flat")?;
        let memory = &mut *self.memory;
        for path in &memory.maps[memory.heights.len()..] {
            memory
                .heights
                .push(heights::shared(&memory.folder.join(&**path))?);
        }
        let above = up.unwrap_or([0.0, 1.0, 0.0]);
        let least = steepest.map(|angle| angle.clamp(0.0, std::f32::consts::PI).cos());
        let places = measure::places(&on, &self.memory.heights, count, seed, above, least)?;
        if places.len() < count {
            return Err(format!(
                "scatter found only {} places for {count} copies. Is :steepest too small?",
                places.len()
            ));
        }
        let copies = places.iter().enumerate().map(|(k, (at, normal))| {
            let y = up.unwrap_or(*normal);
            let angle = std::f32::consts::TAU * random(&[seed, k as f32]);
            let x = curve::around(curve::upright(y, [1.0, 0.0, 0.0], None), y, angle);
            placed(s.clone(), curve::angles(x, y), *at)
        });
        let mut copies = copies.collect::<Result<Vec<_>>>()?;
        gather(&mut copies);
        let copies = fold(UNION, 0.0, copies)?;
        fold(UNION, 0.0, vec![ground, copies])
    }

    /// Does the same to the cards of a shape and to the rest of it. What
    /// folds space then only ever gets solids.
    fn apart(
        &mut self,
        s: Shape,
        make: &mut dyn FnMut(&mut Self, Shape) -> Result<Shape>,
    ) -> Result<Shape> {
        if !s.carded {
            return make(self, s);
        }
        let mut made = Vec::new();
        for part in cards::part(&s)?.into_iter().flatten() {
            made.push(make(self, part)?);
        }
        fold(UNION, 0.0, made)
    }

    /// A copy of the shape at each of these places, angles and sizes. `step`
    /// is from one to the next where they stand in a straight row, all alike.
    fn stand(
        &mut self,
        s: Shape,
        turned: &[([f32; 3], [f32; 3], f32)],
        step: Option<[f32; 3]>,
    ) -> Result<Shape> {
        // In a straight row that leaves room, two copies do for all.
        if let Some(step) = step.filter(|_| !s.carded) {
            let (first, angles, _) = turned[0];
            let one = placed(s.clone(), angles, [0.0; 3])?;
            let row = Row::new(turned.len() as f32, step, &one);
            if !row.overlaps() {
                return placed(row.of(one)?, [0.0; 3], first);
            }
        }
        self.tick(turned.len())?;
        let copies = turned
            .iter()
            .map(|(at, angles, size)| placed(sized(s.clone(), *size)?, *angles, *at));
        fold(UNION, 0.0, copies.collect::<Result<_>>()?)
    }

    /// The radius along a wire: a number, or a list of [part radius] that it
    /// goes through smoothly.
    fn radii(&mut self, a: &mut Args) -> Result<Vec<wire::Stop>> {
        let example = "[[0 0.1] [0.3 0.14] [1 0.02]]";
        let list = match a.option("radius") {
            None => return Err("a wire needs :radius, its radius".into()),
            Some(Value::Num(r)) => {
                positive(r, "radius")?;
                return Ok(vec![wire::Stop::even(r)]);
            }
            Some(list) => graph(&list, "radius", example)?,
        };
        let largest = list.iter().map(|(_, r)| *r).fold(0.0, f32::max);
        positive(largest, "the largest radius")?;
        self.tick(list.len())?;
        Ok(wire::smooth(&list))
    }

    /// A profile that is made of corners. `wide` is how far it goes from them.
    fn outline(&mut self, mut op: Instruction, knots: &[Knot], wide: f32) -> Result<Shape> {
        // The interpreter has loops of their own for outlines with arcs.
        let bent = knots.iter().any(|p| p[2] != 0.0) as u32;
        op[if op[0] == STROKE { 3 } else { 2 }] = bent;
        self.tick(knots.len())?;
        let mut radius = 0.0f32;
        let mut from = knots[knots.len() - 1];
        for to in knots {
            radius = radius.max(curve::farthest([from[0], from[1]], *to));
            from = *to;
        }
        let vertices = knots.iter().map(|p| instruction(VERTEX, p)).collect();
        Node::new(2, radius + wide, Kind::Points(op, vertices))
    }

    /// One shape. The shapes in a list become their hard union.
    fn solid(&mut self, value: Value) -> Result<Shape> {
        let mut shapes = self.collect_shapes([value].into_iter())?;
        match shapes.len() {
            0 => Err("the list has no shapes in it".into()),
            1 => Ok(shapes.remove(0)),
            _ => fold(UNION, 0.0, shapes),
        }
    }

    fn shape(&mut self, a: &mut Args, keys: &str) -> Result<Shape> {
        let value = a.need(keys)?;
        self.solid(value)
    }

    /// A shape with this many copies of it, evenly around y, or around the
    /// origin for a profile. The first stands where the shape is.
    fn ring(&mut self, count: f32, s: Shape) -> Result<Shape> {
        // The angle of a point goes from this axis to that one.
        let (from, to, op) = if s.dim == 3 {
            (2, 0, RING)
        } else {
            (0, 1, RING_FLAT)
        };
        let step = std::f32::consts::TAU / count;
        let clear = |i: usize| s.bound.min[i] > 0.0 || s.bound.max[i] < 0.0;
        if !s.carded && (clear(from) || clear(to)) {
            // Every corner of the box is less than half a turn from its
            // centre, which the angles are taken from.
            let centre = s.bound.centre();
            let start = centre[to].atan2(centre[from]);
            let (sin, cos) = start.sin_cos();
            let angles = s.bound.corners().map(|c| {
                let (x, y) = (c[from], c[to]);
                (y * cos - x * sin).atan2(x * cos + y * sin)
            });
            let low = angles.iter().copied().fold(f32::MAX, f32::min);
            let high = angles.iter().copied().fold(f32::MIN, f32::max);
            // Two copies are enough while each stays in its own slice.
            if high - low <= step * 1.0001 {
                let fold = instruction(op, &[count, 0.0, start + (low + high) / 2.0]);
                return Node::new(s.dim, s.radius, Kind::Copies(vec![fold], s));
            }
        }
        // Otherwise every copy is a shape of its own.
        if count > 4096.0 {
            return Err(format!(
                "the {count} copies of the ring overlap. At most 4096 that do can be made"
            ));
        }
        self.tick(count as usize)?;
        let copies = (0..count as u32).map(|k| {
            let angle = step * k as f32;
            let angles = if s.dim == 3 {
                [0.0, angle, 0.0]
            } else {
                [0.0, 0.0, angle]
            };
            placed(s.clone(), angles, [0.0; 3])
        });
        fold(UNION, 0.0, copies.collect::<Result<_>>()?)
    }

    /// A shape with copies of it in a row, each `step` from the one before.
    fn array(&mut self, count: f32, step: [f32; 3], s: Shape) -> Result<Shape> {
        if s.carded {
            self.tick(count as usize)?;
            let copies =
                (0..count as u32).map(|k| placed(s.clone(), [0.0; 3], step.map(|x| x * k as f32)));
            return fold(UNION, 0.0, copies.collect::<Result<_>>()?);
        }
        let row = Row::new(count, step, &s);
        if row.overlaps() {
            return Err(format!(
                "the copies of the array overlap: the shape is {} long along the axis \
                 and the copies are {} apart",
                row.high - row.low,
                row.apart
            ));
        }
        row.of(s)
    }

    /// The part that :from and :to or an :axis have in extrude: how high,
    /// and where the solid goes.
    fn extrude(&mut self, a: &mut Args) -> Result<Shape> {
        let between = a.between()?;
        let axis = a.option("axis");
        let taper = tapering(a)?;
        let (height, angles, at, way) = match between {
            Some(_) if axis.is_some() => {
                return Err("extrude takes :axis or :from and :to, not both".into())
            }
            Some([from, to]) => {
                let way = [0, 1, 2].map(|i| to[i] - from[i]);
                let middle = [0, 1, 2].map(|i| (from[i] + to[i]) / 2.0);
                (distance(from, to), from_z(way), middle, way)
            }
            None => {
                let height = a.need("height")?.scalar()?;
                positive(height, "extrude")?;
                // A solid lies the same way along an axis and against it.
                // This way round, a profile along x has its x along z.
                let (angles, way) = match axis {
                    Some(axis) => {
                        let way = direction(&axis, 3)?;
                        let turned = if way[2] <= 0.0 { way.map(|x| -x) } else { way };
                        (from_z(turned), way)
                    }
                    None => ([0.0; 3], [0.0, 0.0, 1.0]),
                };
                (height, angles, [0.0; 3], way)
            }
        };
        let s = self.shape(a, "shape|profile")?;
        if s.dim != 2 {
            return Err("extrude needs a 2D profile".into());
        }
        let radius = (s.radius * taper.max(1.0)).hypot(height * 0.5);
        let slab = if taper == 1.0 {
            instruction(SLAB, &[height])
        } else {
            // The far end is where the solid goes, whichever way its z lies.
            let far = curve::dot(bounds::rotated([0.0, 0.0, 1.0], angles), way);
            let gained = (taper - 1.0) / height * far.signum();
            instruction(SLAB, &[height, gained, (1.0 + taper) / 2.0])
        };
        let solid = Node::new(3, radius, Kind::Extrude(slab, s))?;
        placed(solid, angles, at)
    }

    fn geometry(&mut self, name: &str, a: &mut Args) -> Result<Shape> {
        let solid = matches!(name, "box" | "sphere" | "cylinder" | "cone" | "capsule" | "torus");
        if !solid && !matches!(name, "rectangle" | "polygon" | "extrude" | "sweep") {
            return self.built(name, a);
        }
        let blend = Blend::of(a)?;
        let s = self.built(name, a)?;
        if blend.width > 0.0 {
            edged(&s, blend)
        } else {
            Ok(s)
        }
    }
    fn built(&mut self, name: &str, a: &mut Args) -> Result<Shape> {
        match name {
            "cylinder" | "capsule" => {
                let r = a.option("radius").unwrap_or(Value::num(0.5)).scalar()?;
                positive(r, "radius")?;
                let (height, between) = a.height()?;
                let mut half = height * 0.5;
                // A capsule is a sphere pulled long.
                let round = name == "capsule";
                if round {
                    // The height counts the round ends, but :from and :to
                    // are the points that they are around.
                    if between.is_none() {
                        half = (half - r).max(0.0);
                    }
                    // Then its texture goes on up the wall.
                    let wall = (half > 0.0) as u8 as f32;
                    let ball = Node::new(3, r, Kind::Leaf(instruction(SPHERE, &[r, wall])))?;
                    return upright(elongated(ball, [0.0, half, 0.0])?, between);
                }
                let wall = Kind::Leaf(instruction(CYLINDER, &[r, half]));
                upright(Node::new(3, half.hypot(r), wall)?, between)
            }
            "cone" => {
                let r = a.option("radius").unwrap_or(Value::num(0.5)).scalar()?;
                let top = a.option("top").unwrap_or(Value::num(0.0)).scalar()?;
                if r < 0.0 || top < 0.0 {
                    return Err("the radius of a cone cannot be negative".into());
                }
                positive(r.max(top), "radius")?;
                let (height, between) = a.height()?;
                let cone = instruction(CONE, &[r, top, height * 0.5]);
                let radius = r.max(top).hypot(height * 0.5);
                upright(Node::new(3, radius, Kind::Leaf(cone))?, between)
            }
            "card" => {
                let Value::Text(path) = a.need("image")? else {
                    return Err("card needs the path of a PNG image, as \"leaf.png\"".into());
                };
                let height = a.option("size").unwrap_or(Value::num(1.0)).scalar()?;
                positive(height, "size")?;
                let image = listed(&mut self.memory.pictures, path);
                let card = [CARD, image, height.to_bits(), 0];
                Node::new(3, height, Kind::Leaf(card))
            }
            "torus" => {
                let r = a.option("radius").unwrap_or(Value::num(0.6)).scalar()?;
                let tube = a.option("tube").unwrap_or(Value::num(0.2)).scalar()?;
                positive(r, "radius")?;
                positive(tube, "tube")?;
                Node::new(3, r + tube, Kind::Leaf(instruction(TORUS, &[r, tube])))
            }
            "stroke" => {
                let width = a.option("width").unwrap_or(Value::num(0.1)).scalar()?;
                positive(width, "width")?;
                let curve = curved(a, "stroke")?;
                let points = if curve.knots.len() > 1 {
                    curve.knots.clone()
                } else {
                    line(&curve, 2)?
                };
                let op = [STROKE, points.len() as u32, (width * 0.5).to_bits(), 0];
                self.outline(op, &points, width * 0.5)
            }
            "sweep" => {
                let taper = tapering(a)?;
                let points = line(&*curved(a, "sweep")?, 3)?;
                let s = self.shape(a, "profile|shape")?;
                if s.dim != 2 {
                    return Err("sweep needs a 2D profile".into());
                }
                let closed = points[0] == *points.last().unwrap();
                let (op, path) = if taper == 1.0 {
                    let path = path(&points)?;
                    ([SWEEP, path.len() as u32, closed as u32, 0], path)
                } else if closed {
                    return Err("a closed path cannot taper".into());
                } else {
                    let widths = curve::widths(&points, taper);
                    let mut path = path(&points)?;
                    // A side is as long as the profile is wide where it starts.
                    for (side, wide) in path.iter_mut().skip(1).step_by(2).zip(&widths) {
                        for x in &mut side[1..] {
                            *x = (f32::from_bits(*x) * wide).to_bits();
                        }
                    }
                    let op = [
                        TAPERED,
                        path.len() as u32,
                        taper.to_bits(),
                        s.extent.to_bits(),
                    ];
                    (op, path)
                };
                self.tick(path.len())?;
                // A corner sticks out by at most ten times the profile.
                let far = |p: &[f32; 3]| distance(*p, [0.0; 3]);
                let radius =
                    points.iter().map(far).fold(0.0, f32::max) + 10.0 * s.radius * taper.max(1.0);
                Node::new(3, radius, Kind::Sweep(op, path, s))
            }
            "wire" => {
                let stops = self.radii(a)?;
                let curve = curved(a, "wire")?;
                line(&curve, 3)?;
                let arcs = wire::arcs(&curve.start, &curve.segments, curve.tolerance)?;
                let (op, records) = wire::records(&arcs, &stops);
                self.tick(records.len())?;
                let far = |(at, r): (_, f32)| distance(at, [0.0; 3]) + r;
                let balls = wire::balls(&records).into_iter();
                let radius = balls.map(far).fold(0.0, f32::max);
                Node::new(3, radius, Kind::Points(op, records))
            }
            "ring" => {
                let count = a.need("count")?.scalar()?.floor();
                if !(1.0..=1e6).contains(&count) {
                    return Err(format!("ring needs a count from 1 to 1000000, not {count}"));
                }
                let s = self.shape(a, "shape")?;
                if count == 1.0 {
                    return Ok(s);
                }
                self.apart(s, &mut |vm, s| vm.ring(count, s))
            }
            "mirror" => {
                let axis = a.need("axis|normal")?;
                let s = self.shape(a, "shape")?;
                let normal = direction(&axis, s.dim)?;
                self.apart(s, &mut |_, s| mirrored(s, normal))
            }
            "extrude" => self.extrude(a),
            "populate" => self.populate(a),
            "scatter" => self.scatter(a),
            "elongate" => {
                let by = a.need("by")?;
                let s = self.shape(a, "shape")?;
                let mut half = [0.0; 3];
                for (half, by) in half.iter_mut().zip(by.vector(s.dim as usize)?) {
                    if by < 0.0 {
                        return Err("elongate takes lengths, which cannot be negative".into());
                    }
                    *half = by / 2.0;
                }
                elongated(s, half)
            }
            "look-at" => {
                let way = direction(&a.need("direction")?, 3)?;
                let s = self.shape(a, "shape")?;
                if s.dim != 3 {
                    return Err("look-at needs a solid. Turn a profile with rotate".into());
                }
                placed(s, from_front(way), [0.0; 3])
            }
            "align" => {
                let way = a.need("direction")?.vector(3)?;
                let target = self.shape(a, "target")?;
                let s = self.shape(a, "shape")?;
                if target.dim != 3 || s.dim != 3 {
                    return Err("align needs two solids".into());
                }
                let mut along = (0..3).filter(|i| way[*i] != 0.0);
                let (Some(axis), None) = (along.next(), along.next()) else {
                    return Err("align goes along one axis, such as [0 1 0] or [-1 0 0]".into());
                };
                let mut by = [0.0; 3];
                by[axis] = if way[axis] > 0.0 {
                    target.bound.max[axis] - s.bound.min[axis]
                } else {
                    target.bound.min[axis] - s.bound.max[axis]
                };
                placed(s, [0.0; 3], by)
            }
            "sphere" | "circle" => {
                let (dim, op) = if name == "sphere" {
                    (3, SPHERE)
                } else {
                    (2, CIRCLE)
                };
                let r = a.option("radius").unwrap_or(Value::num(0.8)).scalar()?;
                positive(r, "radius")?;
                Node::new(dim, r, Kind::Leaf(instruction(op, &[r])))
            }
            "box" | "rectangle" => {
                let (dim, op) = if name == "box" {
                    (3, BOX)
                } else {
                    (2, RECTANGLE)
                };
                let between = if name == "box" { a.between()? } else { None };
                // Two points say more than two corners: how it is turned.
                let corners = a.option("corners").filter(|_| between.is_none());
                if corners.is_some() && a.has("size") {
                    return Err("the size comes from :corners. Leave :size out".into());
                }
                let size = a.option("size").unwrap_or(Value::num(1.3));
                let (size, centre) = match corners {
                    Some(corners) => {
                        let (size, centre) = cornered(&corners, dim as usize)?;
                        (size, Some(centre))
                    }
                    None => (size, None),
                };
                let size = match (between, size) {
                    // A beam: the size is that of its cross section.
                    (Some([from, to]), size) => {
                        let [x, z] = match size {
                            Value::Num(x) => [x, x],
                            _ => size
                                .vector(2)
                                .map_err(|_| "with :from and :to, :size is [width thickness]")?
                                .try_into()
                                .unwrap(),
                        };
                        Value::list([x, distance(from, to), z].map(Value::num).to_vec())
                    }
                    (None, size) => size,
                };
                let mut half = match size {
                    Value::Num(x) => vec![x; dim as usize],
                    _ => size.vector(dim as usize)?,
                };
                let mut radius = 0.0f32;
                for x in &mut half {
                    positive(*x, "size")?;
                    *x = apply("*", *x, 0.5)?;
                    radius = radius.hypot(*x);
                }
                let s = Node::new(dim, radius, Kind::Leaf(instruction(op, &half)))?;
                match centre {
                    Some(centre) => placed(s, [0.0; 3], centre),
                    None => upright(s, between),
                }
            }
            "polygon" => {
                let wrong = "polygon takes a list of 2D points. To fill a curve, use (fill curve)";
                let Value::List(points) = a.need("points")? else {
                    return Err(wrong.into());
                };
                let mut knots = Vec::new();
                for point in points.iter() {
                    let xy = point.vector(2)?;
                    knots.push([xy[0], xy[1], 0.0]);
                }
                if !(3..=1024).contains(&knots.len()) {
                    return Err("polygon needs 3 to 1024 points".into());
                }
                self.outline([POLYGON, knots.len() as u32, 0, 0], &knots, 0.0)
            }
            "fill" => {
                let curve = curved(a, "fill")?;
                if curve.start.len() != 2 {
                    return Err("fill needs a curve in 2D".into());
                }
                let mut knots = curve.knots.clone();
                // A curve that returns to its start ends there.
                let last = knots[knots.len() - 1];
                if knots.len() > 2 && last[..2] == knots[0][..2] {
                    knots.pop();
                    knots[0][2] = last[2];
                }
                // With an arc, two are enough.
                let least = 3 - knots.iter().any(|p| p[2] != 0.0) as usize;
                if !(least..=1024).contains(&knots.len()) {
                    return Err("fill needs a curve with 3 to 1024 corners".into());
                }
                self.outline([POLYGON, knots.len() as u32, 0, 0], &knots, 0.0)
            }
            "union" | "intersection" | "difference" => {
                let blend = Blend::of(a)?;
                let opcode = match name {
                    "intersection" => INTERSECTION,
                    "difference" => DIFFERENCE,
                    _ if blend.width > 0.0 => SMOOTH,
                    _ => UNION,
                };
                let mut operands = std::mem::take(&mut a.pos);
                // What the rest is cut from is one shape, even as a list.
                if opcode == DIFFERENCE && operands.len() > 1 {
                    let first = operands.pop_front().unwrap();
                    let first = self.solid(first)?;
                    operands.push_front(Value::Shape(first));
                }
                let shapes = self.collect_shapes(operands.into_iter())?;
                if shapes.is_empty() {
                    return Err(format!("{name} needs at least one shape"));
                }
                if opcode == DIFFERENCE && shapes.len() < 2 {
                    return Err("difference needs at least two shapes".into());
                }
                blended(opcode, blend, shapes)
            }
            "translate" => {
                let v = a.need("offset")?;
                let s = self.shape(a, "shape")?;
                let xy = v.vector(s.dim as usize)?;
                let extent = xy.iter().fold(0.0_f32, |acc, x| acc.hypot(*x));
                Node::new(
                    s.dim,
                    s.radius + extent,
                    Kind::Transform(instruction(TRANSLATE, &xy), s),
                )
            }
            "scale" | "offset" | "shell" => {
                let key = match name {
                    "scale" => "factor",
                    "offset" => "amount|distance|offset",
                    _ => "thickness",
                };
                let x = a.need(key)?.scalar()?;
                let s = self.shape(a, "shape|profile")?;
                if name != "offset" {
                    positive(x, name)?
                }
                let r = s.radius;
                match name {
                    "scale" => {
                        Node::new(s.dim, r * x, Kind::Transform(instruction(SCALE, &[x]), s))
                    }
                    "offset" => Node::new(
                        s.dim,
                        r + x.max(0.),
                        Kind::Modifier(instruction(OFFSET, &[x]), s),
                    ),
                    _ => Node::new(
                        s.dim,
                        r + x * 0.5,
                        Kind::Modifier(instruction(SHELL, &[x]), s),
                    ),
                }
            }
            "displace" => {
                let Value::Text(path) = a.need("image")? else {
                    return Err("displace needs the path of a PNG image, as \"terrain.png\"".into());
                };
                let height = a.option("height").unwrap_or(Value::num(1.0)).scalar()?;
                let scale = a.option("scale").unwrap_or(Value::num(1.0)).scalar()?;
                positive(height, "height")?;
                positive(scale, "scale")?;
                let s = self.shape(a, "shape")?;
                if s.dim != 3 {
                    return Err("displace needs a solid".into());
                }
                let map = listed(&mut self.memory.maps, path);
                let op = [DISPLACE, map, height.to_bits(), scale.to_bits()];
                Node::new(3, s.radius + height, Kind::Modifier(op, s))
            }
            "paint" => {
                let material = match a.need("material")? {
                    Value::Material(material) => material,
                    Value::Num(_) => {
                        return Err("paint takes a material, not a slot number. \
                             Write (paint (material :color [1 0 0]) shape)"
                            .into())
                    }
                    _ => {
                        return Err("paint needs a material, made with \
                             (material :color [1 0 0] :roughness 0.5 :metallic 0)"
                            .into())
                    }
                };
                let region = a.option("region").map(|region| self.solid(region));
                let region = region.transpose()?;
                let blend = a.option("blend").map(|blend| blend.scalar()).transpose()?;
                if blend.is_some() && region.is_none() {
                    return Err(
                        "the :blend of a paint is how far the edge of its :region fades. \
                         Write (paint :region r :blend 0.5 material shape)"
                            .into(),
                    );
                }
                let blend = blend.unwrap_or(0.0);
                if !(blend.is_finite() && blend >= 0.0) {
                    return Err("the :blend of a paint cannot be negative".into());
                }
                let region = match region {
                    Some(region) if region.dim != 3 => {
                        return Err(
                            "the :region of a paint is a solid. Use extrude or revolve".into()
                        )
                    }
                    Some(region) => Some(
                        cards::solids(&region)?
                            .ok_or("the :region of a paint is a solid, and a card is flat")?,
                    ),
                    None => None,
                };
                let s = self.shape(a, "shape")?;
                if s.dim != 3 {
                    return Err(
                        "paint needs a solid. Paint the profile after extrude or revolve".into(),
                    );
                }
                // The interpreter knows a material by the number of its slot.
                // Painting with the same material again uses the same slot.
                let material = material.material()?;
                let taken = self.memory.materials.iter().position(|m| *m == *material);
                let slot = match taken {
                    Some(slot) => slot,
                    None if self.memory.materials.len() == MAX_MATERIALS => {
                        return Err(format!(
                            "a model can use {} materials besides the default one",
                            MAX_MATERIALS - 1
                        ))
                    }
                    None => {
                        self.memory.materials.push((*material).clone());
                        self.memory.materials.len() - 1
                    }
                };
                let kind = match region {
                    Some(region) => {
                        let paint = instruction(PAINT, &[slot as f32, blend, 1.0]);
                        Kind::Region(paint, region, s.clone())
                    }
                    None => Kind::Modifier(instruction(PAINT, &[slot as f32]), s.clone()),
                };
                Node::new(3, s.radius, kind)
            }
            "array" => {
                // A count from a slider has a fraction, which is dropped.
                let count = a.need("count")?.scalar()?.floor();
                let axis = a.need("axis")?;
                let s = self.shape(a, "shape")?;
                if !(1.0..=1e6).contains(&count) {
                    return Err(format!(
                        "array needs a count from 1 to 1000000, not {count}"
                    ));
                }
                if count == 1.0 {
                    return Ok(s);
                }
                let mut step = [0.0; 3];
                step[..s.dim as usize].copy_from_slice(&axis.vector(s.dim as usize)?);
                positive(distance(step, [0.0; 3]), "the length of the axis")?;
                self.apart(s, &mut |vm, s| vm.array(count, step, s))
            }
            "revolve" => {
                let profile = self.shape(a, "profile")?;
                if profile.dim != 2 {
                    return Err("revolve needs a 2D profile".into());
                }
                // A turn around the axis is as long in the texture as the
                // circle through the middle of the profile, or through its
                // far side when the profile reaches the axis.
                let (near, far) = (profile.bound.min[0], profile.bound.max[0]);
                let turn = if near > 0.0 {
                    (near + far) / 2.0
                } else {
                    near.abs().max(far.abs())
                };
                let revolve = instruction(REVOLVE, &[turn]);
                Node::new(3, profile.radius, Kind::Transform(revolve, profile))
            }
            _ => Err(format!("unknown function '{name}'")),
        }
    }
}

/// A shape and its mirror image across the plane through the origin that
/// faces along `normal`.
fn mirrored(s: Shape, normal: [f32; 3]) -> Result<Shape> {
    let [low, high] = s.bound.along(normal);
    let near = 1e-5 * (high - low);
    let transform = |op: u32, n: [f32; 3]| {
        Node::new(
            s.dim,
            s.radius,
            Kind::Transform(instruction(op, &n), s.clone()),
        )
    };
    // A shape on one side of the plane is measured once.
    if low >= -near {
        transform(MIRROR, normal)
    } else if high <= near {
        transform(MIRROR, normal.map(|x| -x))
    } else {
        fold(UNION, 0.0, vec![s.clone(), transform(REFLECT, normal)?])
    }
}

/// The place of a path in the list, which it joins if it is new.
fn listed(paths: &mut Vec<Rc<str>>, path: Rc<str>) -> u32 {
    let known = paths.iter().position(|known| *known == path);
    known.unwrap_or_else(|| {
        paths.push(path);
        paths.len() - 1
    }) as u32
}

/// The names that a binding gives values to: one name, or a vector of
/// bindings for the items of a list.
fn bound_names<'f>(target: &'f Form, out: &mut Vec<&'f str>) -> Result<()> {
    let Expr::Vector(items) = &target.expr else {
        out.push(target.name()?);
        return Ok(());
    };
    if items.is_empty() {
        return Err("expected names to unpack into".into());
    }
    items.iter().try_for_each(|item| bound_names(item, out))
}

/// A call by the name of a builtin always means the builtin, so a function
/// cannot have that name.
fn callable(name: &str, value: &Value) -> Result<()> {
    if matches!(value, Value::Function(_)) && BUILT_IN.contains(&name) {
        return Err(format!(
            "{name} is built in. Give the function another name"
        ));
    }
    Ok(())
}

fn bind<'a>(target: &'a Form, value: &Value, env: &mut Env<'a>) -> Result<()> {
    let Expr::Vector(names) = &target.expr else {
        let name = target.name()?;
        callable(name, value)?;
        env.insert(name, value.clone());
        return Ok(());
    };
    let items = value
        .items()
        .map_err(|_| format!("expected a list of {} items to unpack", names.len()))?;
    if items.len() != names.len() {
        return Err(format!(
            "cannot unpack a list of {} items into {} names",
            items.len(),
            names.len()
        ));
    }
    let mut pairs = names.iter().zip(items.iter());
    pairs.try_for_each(|(name, item)| bind(name, item, env))
}

/// The turns about x, y and z that an angle in this many dimensions stands for.
fn angles(angle: &Value, dim: usize) -> Result<[f32; 3]> {
    match (dim, angle) {
        (2, Value::Num(z)) => Ok([0.0, 0.0, *z]),
        (2, _) => Err("in 2D, rotate takes one angle, as (rotate 0.5 …)".into()),
        (_, Value::Num(_)) => {
            Err("in 3D, rotate takes three angles, as (rotate [0 0.5 0] …)".into())
        }
        _ => Ok(angle.vector(3)?.try_into().unwrap()),
    }
}

/// (axes direction): where look-at in this direction puts x, y and z.
fn axes(a: &mut Args) -> Result<Value> {
    let way = direction(&a.need("direction")?, 3)?;
    let up = a.option("up").map(|up| direction(&up, 3)).transpose()?;
    let x = curve::cross(way, up.unwrap_or([0.0, 1.0, 0.0]));
    let size = distance(x, [0.0; 3]);
    let x = if size >= 1e-6 {
        x.map(|x| x / size)
    } else if up.is_some() {
        return Err("the direction of axes and its :up are in one line".into());
    } else {
        // Straight up or down. A whole number, as the turns are right angles.
        bounds::rotated([1.0, 0.0, 0.0], from_front(way)).map(f32::round)
    };
    let y = curve::cross(x, way);
    // Without this, 0 would become -0.
    let z = way.map(|x| 0.0 - x);
    let vector = |v: [f32; 3]| Value::list(v.map(Value::Num).to_vec());
    Ok(Value::list([x, y, z].map(vector).to_vec()))
}

/// A point turned the way that `rotate` turns a shape.
fn turned(p: &Value, angle: &Value) -> Result<Value> {
    let (Value::List(_), Ok(mut p)) = (p, p.numbers()) else {
        return Err("rotate needs a shape, a point or a list of points".into());
    };
    let dim = p.len();
    if !matches!(dim, 2 | 3) {
        return Err(format!("rotate needs points of 2 or 3 numbers, not {dim}"));
    }
    let angles = angles(angle, dim)?;
    p.resize(3, 0.0);
    let q = bounds::rotated([p[0], p[1], p[2]], angles);
    if q.iter().any(|x| !x.is_finite()) {
        return Err("rotate made a number that is too large".into());
    }
    Ok(Value::list(
        q[..dim].iter().copied().map(Value::Num).collect(),
    ))
}

/// How many numbers are in both, if they are made of nothing else and in the
/// same way. Two shapes are alike if both are solids or both are profiles.
fn alike(a: &Value, b: &Value) -> Option<usize> {
    match (a, b) {
        (Value::Num(_) | Value::Field(_), Value::Num(_) | Value::Field(_)) => Some(1),
        (Value::Material(_), Value::Material(_)) => Some(1),
        (Value::Shape(a), Value::Shape(b)) if a.dim == b.dim => Some(1),
        (Value::List(a), Value::List(b)) if a.len() == b.len() => {
            a.iter().zip(&**b).map(|(a, b)| alike(a, b)).sum()
        }
        _ => None,
    }
}

/// From a at 0 to b at 1, for two values that are alike.
fn between(a: &Value, b: &Value, u: f32) -> Result<Value> {
    if let (Value::Num(a), Value::Num(b)) = (a, b) {
        return apply("+", *a, apply("*", apply("-", *b, *a)?, u)?).map(Value::Num);
    }
    let items = a.items()?.iter().zip(b.items()?);
    let items = items.map(|(a, b)| between(a, b, u));
    items.collect::<Result<_>>().map(Value::list)
}

/// (pick list index), from 0. An item can be anything. (x list), (y list) and
/// (z list) are the first three.
fn pick(name: &str, a: &mut Args) -> Result<Value> {
    let list = a.need("list")?;
    let index = match name {
        "x" => 0.0,
        "y" => 1.0,
        "z" => 2.0,
        _ => a.need("index")?.scalar()?,
    };
    let items = list.items()?;
    if index.fract() != 0.0 || index < 0.0 || index >= items.len() as f32 {
        return Err(format!(
            "{name} has no item {index} in a list of {}. The first is 0",
            items.len()
        ));
    }
    Ok(items[index as usize].clone())
}

/// How far the points of a curve may be off it, if that is given.
fn tolerance(a: &mut Args) -> Result<Option<f32>> {
    let Some(x) = a.option("tolerance") else {
        return Ok(None);
    };
    let x = x.scalar()?;
    positive(x, "tolerance")?;
    Ok(Some(x))
}

/// The size of a box or a rectangle between two opposite corners, in any order,
/// and where its middle is.
fn cornered(corners: &Value, dim: usize) -> Result<(Value, [f32; 3])> {
    let points = corners.items().ok().and_then(|corners| match corners {
        [a, b] => Some((a.vector(dim).ok()?, b.vector(dim).ok()?)),
        _ => None,
    });
    let Some((a, b)) = points else {
        let example = ["[[1 2] [3 4]]", "[[1 2 3] [4 5 6]]"][dim - 2];
        return Err(format!(":corners are two opposite corners, as in {example}"));
    };
    let mut centre = [0.0; 3];
    let mut size = Vec::new();
    for (i, (a, b)) in a.into_iter().zip(b).enumerate() {
        if a == b {
            return Err("the :corners are in one plane, so there is nothing between them".into());
        }
        centre[i] = (a + b) / 2.0;
        size.push(Value::num((a - b).abs()));
    }
    Ok((Value::list(size), centre))
}

/// How shapes go over into each other where their surfaces meet: over this
/// width, round or as a flat bevel. 0 is a sharp edge.
#[derive(Clone, Copy)]
struct Blend {
    width: f32,
    bevel: bool,
}

impl Blend {
    /// The :smooth or the :bevel of a call.
    fn of(a: &mut Args) -> Result<Self> {
        let (name, width, bevel) = match (a.option("smooth"), a.option("bevel")) {
            (Some(_), Some(_)) => {
                return Err(":smooth makes an edge round and :bevel makes it flat. Give one of them".into())
            }
            (None, Some(width)) => ("bevel", width.scalar()?, true),
            (width, None) => ("smooth", width.map_or(Ok(0.0), |k| k.scalar())?, false),
        };
        if width < 0.0 {
            return Err(format!("{name} cannot be negative"));
        }
        Ok(Self { width, bevel })
    }
    /// How far two surfaces in the same place come out, as a part of the width.
    fn bulge(&self) -> f32 {
        bounds::bulge(2, self.bevel)
    }
}

/// The outline of a polygon with its corners cut off or made round. Both
/// start this far from the corner on each side, and at most halfway to the next.
fn trimmed(knots: &[Knot], blend: Blend) -> Vec<Knot> {
    let between = |a: Knot, b: Knot| [b[0] - a[0], b[1] - a[1]];
    let size = |v: [f32; 2]| v[0].hypot(v[1]);
    let whole = knots.iter().map(|p| size([p[0], p[1]])).fold(0.0, f32::max);
    let same = |a: Knot, b: Knot| size(between(a, b)) <= 1e-6 * whole;
    let mut corners: Vec<Knot> = Vec::new();
    for knot in knots {
        if corners.last().is_none_or(|last| !same(*last, *knot)) {
            corners.push(*knot);
        }
    }
    while corners.len() > 1 && same(corners[0], corners[corners.len() - 1]) {
        corners.pop();
    }
    if corners.len() < 3 {
        return knots.to_vec();
    }
    let mut out: Vec<Knot> = Vec::new();
    let mut add = |knot: Knot| {
        // Two cuts that meet halfway leave nothing between them.
        if knot[2] != 0.0 || out.last().is_none_or(|last| !same(*last, knot)) {
            out.push(knot);
        }
    };
    for (i, at) in corners.iter().enumerate() {
        let before = between(corners[(i + corners.len() - 1) % corners.len()], *at);
        let after = between(*at, corners[(i + 1) % corners.len()]);
        let turn = (before[0] * after[1] - before[1] * after[0])
            .atan2(before[0] * after[0] + before[1] * after[1]);
        // A line that goes on or back has no corner.
        if turn.abs() < 1e-4 || turn.abs() > std::f32::consts::PI - 1e-3 {
            add([at[0], at[1], 0.0]);
            continue;
        }
        let w = blend.width.min(0.5 * size(before)).min(0.5 * size(after));
        let (from, to) = (w / size(before), w / size(after));
        add([at[0] - before[0] * from, at[1] - before[1] * from, 0.0]);
        // The arc is on the outside of the turn.
        let bend = if blend.bevel { 0.0 } else { -(turn / 4.0).tan() };
        add([at[0] + after[0] * to, at[1] + after[1] * to, bend]);
    }
    if out[0][2] == 0.0 && same(out[0], out[out.len() - 1]) {
        out.remove(0);
    }
    out
}

/// A shape with its edges taken off, which makes it no larger and leaves
/// its faces where they are. Both start this far from the edge, or nearer
/// where two of them would meet. What has no edges stays as it is.
fn edged(shape: &Shape, blend: Blend) -> Result<Shape> {
    let width = blend.width;
    let n = |op: &Instruction, i: usize| f32::from_bits(op[i]);
    let op = match &shape.kind {
        // Where it stands.
        Kind::Transform(op, s) => {
            return Node::new(shape.dim, shape.radius, Kind::Transform(*op, edged(s, blend)?))
        }
        Kind::Points(op, points) if op[0] == POLYGON => {
            let knots: Vec<Knot> = points.iter().map(|p| [n(p, 1), n(p, 2), 0.0]).collect();
            let knots = trimmed(&knots, blend);
            let bent = knots.iter().any(|p| p[2] != 0.0) as u32;
            let points = knots.iter().map(|p| instruction(VERTEX, p)).collect();
            let op = [POLYGON, knots.len() as u32, bent, 0];
            return Node::new(2, shape.radius, Kind::Points(op, points));
        }
        // The rims around the two ends. What is known of how thick the
        // profile is, is that it is no thicker than its box.
        Kind::Extrude(..) | Kind::Sweep(..) => {
            let (half, s) = match &shape.kind {
                Kind::Extrude(slab, s) => (0.5 * n(slab, 1), s),
                Kind::Sweep(op, path, s) => {
                    if op[0] == SWEEP && op[2] == 1 {
                        return Ok(shape.clone());
                    }
                    let point = |i: usize| [1, 2, 3].map(|k| n(&path[i], k));
                    let pieces = (2..path.len()).step_by(2);
                    let long: f32 = pieces.map(|i| distance(point(i), point(i - 2))).sum();
                    (0.5 * long, s)
                }
                _ => unreachable!("it is one of the two"),
            };
            let [x, y, _] = s.bound.half();
            let w = width.min(half).min(x).min(y);
            let rim = instruction(TRIM, &[if blend.bevel { -w } else { w }]);
            return Node::new(3, shape.radius, Kind::Modifier(rim, shape.clone()));
        }
        Kind::Leaf(op) => op,
        _ => return Ok(shape.clone()),
    };
    // A smaller one, and all that is as near to it as the edge is round.
    let round = |inner: Shape, r: f32| {
        Node::new(3, shape.radius, Kind::Modifier(instruction(OFFSET, &[r]), inner))
    };
    let cut = |op| Node::new(3, shape.radius, Kind::Modifier(op, shape.clone()));
    match op[0] {
        RECTANGLE => {
            let (x, y) = (n(op, 1), n(op, 2));
            let w = width.min(x).min(y);
            let op = instruction(RECTANGLE, &[x, y, if blend.bevel { -w } else { w }]);
            Node::new(2, shape.radius, Kind::Leaf(op))
        }
        BOX => {
            let [x, y, z] = [1, 2, 3].map(|i| n(op, i));
            let w = width.min(x).min(y).min(z);
            if blend.bevel {
                return cut(instruction(CHAMFER_BOX, &[x + y - w, y + z - w, z + x - w]));
            }
            let half = [x, y, z].map(|x| x - w);
            round(Node::new(3, shape.radius, Kind::Leaf(instruction(BOX, &half)))?, w)
        }
        CYLINDER if !blend.bevel => {
            let (r, half) = (n(op, 1), n(op, 2));
            let op = instruction(CYLINDER, &[r, half, width.min(r).min(half)]);
            Node::new(3, shape.radius, Kind::Leaf(op))
        }
        CYLINDER | CONE => {
            let (bottom, top, half) = match op[0] {
                CYLINDER => (n(op, 1), n(op, 1), n(op, 2)),
                _ => (n(op, 1), n(op, 2), n(op, 3)),
            };
            let wall = (bottom - top).hypot(2.0 * half);
            if blend.bevel {
                // Seen from the side, a cut goes through a point of the cap and
                // one of the wall, both as far from the rim. That of the
                // bottom is at a right angle to that of the top.
                let slope = (wall + bottom - top) / (2.0 * half);
                let [low, high] = [bottom, top].map(|r| r - width.min(r).min(0.5 * wall));
                // A tip has no cap, and so no rim.
                let top = if top > 0.0 { high + slope * half } else { f32::MAX };
                let bottom = if bottom > 0.0 { slope * low + half } else { f32::MAX };
                return cut(instruction(CHAMFER_CONE, &[slope, top, bottom]));
            }
            // The wall goes in by this much for each unit of the radius. Where it
            // reaches the axis there is a tip, and the round part of that is lower.
            let (lean, steep) = ((bottom - top) / (2.0 * half), wall / (2.0 * half));
            let most = half.min(bottom.max(top) / (lean.abs() + steep));
            let r = width.min(0.999 * most);
            let at = |y: f32| 0.5 * (bottom + top) - lean * y - steep * r;
            let tip = at(0.0) / lean;
            let [mut low, mut high] = [r - half, half - r];
            if at(high) < 0.0 {
                high = tip;
            }
            if at(low) < 0.0 {
                low = tip;
            }
            let ends = [at(low).max(0.0), at(high).max(0.0), 0.5 * (high - low)];
            let cone = Node::new(3, shape.radius, Kind::Leaf(instruction(CONE, &ends)))?;
            round(placed(cone, [0.0; 3], [0.0, 0.5 * (low + high), 0.0])?, r)
        }
        _ => Ok(shape.clone()),
    }
}

/// Combines shapes of one kind, at least one. `k` is how much the second of a
/// MORPH counts, and otherwise the width of a smooth blend, or 0.
fn fold(opcode: u32, k: f32, shapes: Vec<Shape>) -> Result<Shape> {
    blended(opcode, Blend { width: k, bevel: false }, shapes)
}

fn blended(opcode: u32, blend: Blend, shapes: Vec<Shape>) -> Result<Shape> {
    let dim = shapes[0].dim;
    let mut r = shapes[0].radius;
    for s in &shapes[1..] {
        if s.dim != dim {
            return Err("cannot combine a profile and a solid".into());
        }
        r = match opcode {
            DIFFERENCE => r,
            INTERSECTION => r.min(s.radius),
            SMOOTH => r.max(s.radius) + blend.width * blend.bulge(),
            _ => r.max(s.radius),
        }
    }
    let op = [opcode, blend.width.to_bits(), blend.bevel as u32, 0];
    Node::new(dim, r, Kind::Fold(op, shapes))
}

/// A number from 0 to 1 that a material is made with.
fn share(value: &Value, what: &str) -> Result<f32> {
    let x = value.scalar()?;
    if !(0.0..=1.0).contains(&x) {
        return Err(format!("{what} goes from 0 to 1, not {x}"));
    }
    Ok(x)
}

/// (image "wood.png" :scale 2 :offset [x y] :mapping w :at [u v]): its red, green and
/// blue at each point.
fn image(a: &mut Args) -> Result<Value> {
    let path = a.need("image|path")?;
    let Value::Text(_) = &path else {
        return Err("image needs the path of an image in double quotes".into());
    };
    let at = a.option("at").map(|at| match at.items() {
        Ok([u, v]) => Ok([u.term()?, v.term()?]),
        _ => Err("the :at of an image is two numbers or fields, as in [x z]".to_owned()),
    });
    let at = at.transpose()?;
    if at.is_some() && a.has("mapping") {
        return Err("an image has an :at or a :mapping, not both".into());
    }
    let mut shown = Args::default();
    shown.named.push(("color", path));
    for key in ["scale", "offset", "mapping"] {
        if let Some(value) = a.option(key) {
            shown.named.push((key, value));
        }
    }
    let shown = Rc::new(material(&mut shown)?.made);
    let part = |part| Value::Field(Rc::new(Field::Image(shown.clone(), at.clone(), part)));
    Ok(Value::list((0..3).map(part).collect()))
}

/// (material :color c :roughness r :metallic m :orm o :scale s :offset [x y]
/// :mapping w :emission e :transmission t :ior i). What is left out is as in the default material, but
/// beside an ORM map roughness and metallic are factors, and 1.
fn material(a: &mut Args) -> Result<Layer> {
    let mut material = Material::default();
    let mut fields = (None, None, None);
    if let Some(color) = a.option("color") {
        material.color = match &color {
            Value::Text(path) if path.trim().is_empty() => {
                return Err("the path of the texture is empty".into())
            }
            Value::Text(path) => Color::Texture(path.to_string()),
            _ if color.has_field() => {
                let [r, g, b] = color.items()? else {
                    return Err("color needs [r g b]".into());
                };
                fields.0 = Some([r.term()?, g.term()?, b.term()?]);
                material.color
            }
            _ => {
                let rgb = color.vector(3).map_err(|_| {
                    "color needs [r g b] or the path of an image in double quotes".to_owned()
                })?;
                let mut out = [0.0; 3];
                for (to, from) in out.iter_mut().zip(&rgb) {
                    *to = share(&Value::Num(*from), "a color component")?;
                }
                Color::Rgb(out)
            }
        };
    }
    if let Some(orm) = a.option("orm") {
        material.orm = match &orm {
            Value::Text(path) if !path.trim().is_empty() => Some(path.to_string()),
            _ => return Err("orm needs the path of an image in double quotes".into()),
        };
        (material.roughness, material.metallic) = (1.0, 1.0);
    }
    let textured = material.orm.is_some() || matches!(material.color, Color::Texture(_));
    if let Some(roughness) = a.option("roughness") {
        if let Value::Field(field) = roughness {
            fields.1 = Some(Term::Field(field));
        } else {
            material.roughness = share(&roughness, "roughness")?;
        }
    }
    if let Some(scale) = a.option("scale") {
        material.scale = scale.scalar()?;
        positive(material.scale, "scale")?;
    }
    if let Some(offset) = a.option("offset") {
        let place = offset.vector(2).map_err(|_| {
            "offset needs [x y], the point of the image to start at, from 0 to 1".to_owned()
        })?;
        material.offset = [place[0], place[1]];
        if !textured {
            return Err("offset is for a texture. Give :color the path of an image".into());
        }
    }
    if let Some(mapping) = a.option("mapping") {
        material.triplanar = match &mapping {
            Value::Text(name) if &**name == "triplanar" => true,
            _ => {
                return Err(
                    "mapping can only be \"triplanar\". Leave it out to follow the shape".into(),
                )
            }
        };
        if !textured {
            return Err("mapping is for a texture. Give :color the path of an image".into());
        }
    }
    if let Some(metallic) = a.option("metallic") {
        if let Value::Field(field) = metallic {
            fields.2 = Some(Term::Field(field));
        } else {
            material.metallic = share(&metallic, "metallic")?;
        }
    }
    if let Some(transmission) = a.option("transmission") {
        material.transmission = share(&transmission, "transmission")?;
    }
    if let Some(ior) = a.option("ior") {
        if material.transmission == 0.0 {
            return Err("ior is for a material with transmission".into());
        }
        material.ior = ior.scalar()?;
        if !(1.0..=4.0).contains(&material.ior) {
            return Err(format!("ior goes from 1 to 4, not {}", material.ior));
        }
    }
    if let Some(emission) = a.option("emission") {
        if emission.has_field() {
            return Err("emission does not take a field. Mix a material that glows with one that does not".into());
        }
        let rgb = emission
            .vector(3)
            .map_err(|_| "emission needs [r g b]".to_owned())?;
        for (to, from) in material.emission.iter_mut().zip(&rgb) {
            if *from < 0.0 {
                return Err(format!("an emission component is 0 or more, not {from}"));
            }
            *to = *from;
        }
    }
    let bump = match a.option("bump") {
        Some(bump) => Some(bump.term()?),
        None => None,
    };
    let (color, roughness, metallic) = fields;
    Ok(Layer {
        weight: Term::Number(1.0),
        made: material,
        color,
        roughness,
        metallic,
        bump,
        density: None,
        emission: None,
    })
}

/// (volume :density d :color c :emission e). Each can be a field.
fn volume(a: &mut Args) -> Result<Layer> {
    let mut made = Material {
        density: Some(1.0),
        ..Material::default()
    };
    let three = |value: &Value, name: &str| match value.items() {
        Ok([r, g, b]) => Ok([r.term()?, g.term()?, b.term()?]),
        _ => Err(format!("the {name} of a volume is [r g b]")),
    };
    let mut density = None;
    match a.option("density") {
        Some(Value::Field(field)) => density = Some(Term::Field(field)),
        Some(value) => {
            let number = value.scalar()?;
            if !(number >= 0.0 && number.is_finite()) {
                return Err(format!("the :density of a volume is 0 or more, not {number}"));
            }
            made.density = Some(number);
        }
        None => {}
    }
    let mut color = None;
    if let Some(value) = a.option("color") {
        if value.has_field() {
            color = Some(three(&value, ":color")?);
        } else {
            three(&value, ":color")?;
            let mut rgb = [0.0; 3];
            for (to, from) in rgb.iter_mut().zip(value.vector(3)?) {
                *to = share(&Value::Num(from), "a color component")?;
            }
            made.color = Color::Rgb(rgb);
        }
    }
    let mut emission = None;
    if let Some(value) = a.option("emission") {
        if value.has_field() {
            emission = Some(three(&value, ":emission")?);
        } else {
            three(&value, ":emission")?;
            for (to, from) in made.emission.iter_mut().zip(value.vector(3)?) {
                if !(from >= 0.0) {
                    return Err(format!("an emission component is 0 or more, not {from}"));
                }
                *to = from;
            }
        }
    }
    Ok(Layer {
        weight: Term::Number(1.0),
        made,
        color,
        roughness: None,
        metallic: None,
        bump: None,
        density,
        emission,
    })
}

/// A parameter's name, its default and the range of its slider: r,
/// [r :default 1] or [r :default 1 :range [0 2]].
fn param_parts(p: &Form) -> Result<(&str, Option<&Form>, Option<&Form>)> {
    let wrong =
        || "expected a parameter: name, [name :default 1] or [name :default 1 :range [0 2]]".into();
    let forms = match &p.expr {
        Expr::Vector(forms) => forms,
        // It would look like a call.
        Expr::Call(_) => {
            return Err(
                "a parameter with a default is in square brackets: [name :default 1]".into(),
            );
        }
        _ => return Ok((p.name()?, None, None)),
    };
    let (name, rest) = forms.split_first().ok_or_else(wrong)?;
    let name = name.name()?;
    let (mut default, mut range) = (None, None);
    for pair in rest.chunks(2) {
        let [key, value] = pair else {
            return Err(wrong());
        };
        let place = match key.atom() {
            Ok(":default") => &mut default,
            Ok(":range") => &mut range,
            _ => return Err(wrong()),
        };
        if place.replace(value).is_some() {
            return Err(wrong());
        }
    }
    if default.is_none() {
        return Err(wrong());
    }
    Ok((name, default, range))
}

/// The parameters of a function, each with a name of its own.
fn inputs(written: &[Form]) -> Result<Rc<[Input<'_>]>> {
    let params = written
        .iter()
        .map(|p| param_parts(p).map(|(n, d, _)| (n, d)));
    let params = params.collect::<Result<Rc<[_]>>>()?;
    for (i, (n, _)) in params.iter().enumerate() {
        if params[..i].iter().any(|(known, _)| known == n) {
            return Err(format!("duplicate parameter {n}"));
        }
    }
    Ok(params)
}

/// The two ends of a parameter's slider.
fn slider(name: &str, default: &Value, range: &Value) -> Result<[f32; 2]> {
    if !matches!(default, Value::Num(_)) {
        return Err(format!(
            "{name} has a :range, but its default is not a number"
        ));
    }
    match range.numbers().as_deref() {
        Ok([low, high]) if low < high => Ok([*low, *high]),
        _ => Err(format!(
            "the :range of {name} is two numbers, the lower one first, as in [0 5]"
        )),
    }
}

use super::curve::{self, Bend, Many, Segment};
use super::params::{apply, positive, random, Parameter};
use super::syntax::{Expr, Form};
use super::*;
use std::collections::{HashMap, VecDeque};

#[derive(Clone)]
enum Value {
    Num(f32),
    Text(Rc<str>),
    List(Rc<Vec<Value>>),
    Shape(Shape),
    Material(Rc<Material>),
    /// A piece of a path, which only `path` can use.
    Segment(Rc<Segment>),
    HalfSpace(HalfSpace),
}

/// A function call that has been worked out.
struct Known {
    result: Value,
    /// The work it took.
    work: usize,
    /// Its arguments. The key of the call holds addresses of what is in
    /// them, which must not be used for anything else.
    _arguments: Env,
}

/// Everything on the side of a plane that the normal points to. It has no
/// size, so it becomes a box when it is known what it cuts.
#[derive(Clone, Copy)]
struct HalfSpace {
    dim: u8,
    at: [f32; 3],
    normal: [f32; 3],
}

/// What a half-space does to a shape.
enum Cut {
    /// All of the shape is in it.
    Whole,
    /// None of the shape is.
    Nothing,
    /// This box does the same to the shape as the half-space.
    Box(Shape),
}

enum Operand {
    Shape(Shape),
    HalfSpace(HalfSpace),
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
        } else {
            Err("expected a scalar".into())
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
            Self::Segment(segment) => key.extend([5, Rc::as_ptr(segment) as usize]),
            Self::HalfSpace(half) => {
                key.extend([6, half.dim as usize]);
                let numbers = half.at.iter().chain(&half.normal);
                key.extend(numbers.map(|x| x.to_bits() as usize));
            }
        }
    }
    fn items(&self) -> Result<&[Value]> {
        if let Self::List(v) = self {
            Ok(v)
        } else {
            Err("expected a vector or list".into())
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

#[derive(Default)]
struct Args {
    pos: VecDeque<Value>,
    named: HashMap<String, Value>,
}
impl Args {
    fn take(&mut self, keys: &str) -> Option<Value> {
        keys.split('|')
            .find_map(|k| self.named.remove(k))
            .or_else(|| self.pos.pop_front())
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
                if self.named.contains_key("h") || self.named.contains_key("height") {
                    return Err("the height comes from :from and :to. Leave :h out".into());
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
            .option("h|height")
            .unwrap_or(Value::num(1.3))
            .scalar()?;
        positive(h, "height")?;
        Ok((h, None))
    }
    /// An argument that has a default: given by name or not at all.
    fn option(&mut self, keys: &str) -> Option<Value> {
        keys.split('|').find_map(|k| self.named.remove(k))
    }
    fn finish(&self) -> Result<()> {
        if let Some(k) = self.named.keys().next() {
            return Err(format!("unexpected argument :{k}"));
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
    "if",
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
    "vec2",
    "vec3",
    "range",
    "nth",
    "path",
    "line",
    "arc",
    "bezier",
    "sphere",
    "circle",
    "box",
    "rectangle",
    "polygon",
    "cylinder",
    "cone",
    "torus",
    "capsule",
    "stroke",
    "sweep",
    "union",
    "intersection",
    "difference",
    "smooth-union",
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
    "array",
    "ring",
    "mirror",
    "elongate",
    "look-at",
    "half-space",
    "populate",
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

impl HalfSpace {
    /// The half-space as a box around the part of a shape that is in it.
    fn cut(&self, shape: &Shape) -> Result<Cut> {
        if self.dim != shape.dim {
            return Err(
                "a half-space for a solid has a :normal [x y z], and one for a profile [x y]"
                    .into(),
            );
        }
        let dim = self.dim as usize;
        let n = self.normal;
        // The box stays on the shape's own axes when the plane does.
        let straight = n.iter().filter(|x| **x != 0.0).count() == 1;
        let angles = match (straight, dim) {
            (true, _) => [0.0; 3],
            (_, 2) => [0.0, 0.0, (-n[0]).atan2(n[1])],
            _ => from_y(n),
        };
        let unit = |i: usize| [0, 1, 2].map(|j| (i == j) as u8 as f32);
        let axes = [0, 1, 2].map(|i| bounds::rotated(unit(i), angles));
        let ends = [0, 1, 2].map(|i| {
            if i < dim {
                shape
                    .bound
                    .along(axes[i].map(|x| if x.abs() < 1e-7 { 0.0 } else { x }))
            } else {
                [0.0; 2]
            }
        });
        // The axis across the plane, and whether the kept side is up it.
        let across = if straight {
            (0..3).find(|i| n[*i] != 0.0).unwrap()
        } else {
            1
        };
        let up = curve::dot(axes[across], n) > 0.0;
        let plane = curve::dot(self.at, axes[across]);
        let [low, high] = ends[across];
        let near = 1e-5 * (high - low);
        let (inside, outside) = if up {
            (low >= plane - near, high <= plane + near)
        } else {
            (high <= plane + near, low >= plane - near)
        };
        if inside {
            return Ok(Cut::Whole);
        }
        if outside {
            return Ok(Cut::Nothing);
        }
        // Its other faces stay clear of the shape, so that only the plane
        // makes a surface.
        let clear = 0.01
            * ends
                .iter()
                .map(|[low, high]| high - low)
                .fold(0.0, f32::max);
        let mut ends = ends.map(|[low, high]| [low - clear, high + clear]);
        ends[across][!up as usize] = plane;
        let half = ends.map(|[low, high]| (high - low) / 2.0);
        let mut at = [0.0; 3];
        for i in 0..dim {
            let middle = (ends[i][0] + ends[i][1]) / 2.0;
            at = [0, 1, 2].map(|k| at[k] + middle * axes[i][k]);
        }
        let op = if dim == 3 { BOX } else { RECTANGLE };
        let radius = half[..dim].iter().fold(0.0f32, |sum, x| sum.hypot(*x));
        let part = Node::new(self.dim, radius, Kind::Leaf(instruction(op, &half[..dim])))?;
        Ok(Cut::Box(placed(part, angles, at)?))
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

/// Puts an upright shape, one along y, between two points.
fn upright(shape: Shape, between: Option<[[f32; 3]; 2]>) -> Result<Shape> {
    let Some([a, b]) = between else {
        return Ok(shape);
    };
    let way = [0, 1, 2].map(|i| b[i] - a[i]);
    placed(shape, from_y(way), [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0))
}

/// The points of a line, without those that repeat the one before.
fn line(value: &Value, dim: usize) -> Result<Vec<[f32; 3]>> {
    let mut points: Vec<[f32; 3]> = Vec::new();
    for point in value.items()? {
        let mut p = [0.0; 3];
        p[..dim].copy_from_slice(&point.vector(dim)?);
        if points.last() != Some(&p) {
            points.push(p);
        }
    }
    if !(2..=1024).contains(&points.len()) {
        return Err("a line needs 2 to 1024 different points".into());
    }
    Ok(points)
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

type Env = HashMap<String, Value>;
struct Function<'a> {
    params: &'a [Form],
    body: &'a Form,
}
#[derive(Default)]
struct Eval<'a> {
    globals: Env,
    funcs: HashMap<String, Function<'a>>,
    params: Vec<Parameter>,
    /// Every material that a paint has used so far.
    materials: Vec<Material>,
    /// The paths of the height maps, each once.
    maps: Vec<Rc<str>>,
    /// The calls of the file's functions so far. The same function with the
    /// same arguments always gives the same result, and a scene repeats a
    /// good part of its calls.
    known: HashMap<Vec<usize>, Known>,
    depth: usize,
    work: usize,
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

/// What a file describes: the shape, its parameters, its materials and the
/// paths of its height maps.
type Model = (Shape, Vec<Parameter>, Vec<Material>, Vec<Rc<str>>);

/// Builds the shape that the function named `entry` returns. A parameter
/// takes its value from `chosen` when one there has its name, and otherwise
/// its default.
pub fn construct(forms: &[Form], entry: &str, chosen: &[Parameter]) -> Result<Model> {
    let mut vm = Eval::default();
    // Slot 0 is what nothing painted.
    vm.materials.push(Material::default());
    for (key, n) in [("pi", std::f32::consts::PI), ("tau", std::f32::consts::TAU)] {
        vm.globals.insert(key.into(), Value::num(n));
    }
    for form in forms {
        located(form.line, vm.define(form))?
    }
    let f = vm.funcs.get(entry).ok_or_else(|| {
        let mut names: Vec<_> = vm.funcs.keys().map(String::as_str).collect();
        names.sort_unstable();
        format!(
            "missing (defn {entry} [...] ...). The file defines: {}",
            names.join(", ")
        )
    })?;
    let (params, body) = (f.params, f.body);
    let mut env = Env::new();
    for p in params {
        let (name, spec) = located(p.line, param_parts(p))?;
        // Nothing calls this function, so nothing can give it an argument.
        let Some(form) = spec else {
            return located(
                p.line,
                Err(format!(
                    "{entry} cannot be drawn by itself: its parameter {name} has no default. Write ({name} 1)"
                )),
            );
        };
        let default = vm.eval(form, &Env::new())?;
        // Only numbers are adjustable in the viewer.
        let Value::Num(default) = default else {
            env.insert(name.into(), default);
            continue;
        };
        let value = chosen
            .iter()
            .find(|p| p.name == name)
            .map_or(default, |p| p.value);
        vm.params.push(Parameter {
            name: name.into(),
            value,
            default,
        });
        env.insert(name.into(), Value::Num(value));
    }
    let shape = vm.eval(body, &env)?;
    let shape = vm.solid(shape)?;
    Ok((shape, vm.params, vm.materials, vm.maps))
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
                let value = self.eval(v, &Env::new())?;
                self.globals.insert(name.into(), value);
            }
            ("defn", [_, params, body]) => {
                if BUILT_IN.contains(&name) {
                    return Err(format!(
                        "{name} is built in. Give the function another name"
                    ));
                }
                let params = params.vector()?;
                let mut seen = std::collections::HashSet::new();
                for p in params {
                    let (n, _) = param_parts(p)?;
                    if !seen.insert(n) {
                        return Err(format!("duplicate parameter {n}"));
                    }
                }
                self.funcs.insert(name.into(), Function { params, body });
            }
            _ => return Err("expected (def name value) or (defn name [params] body)".into()),
        }
        Ok(())
    }
    fn tick(&mut self, n: usize) -> Result<()> {
        self.work += n;
        if self.work > 2_000_000 {
            return Err("construction expansion limit exceeded".into());
        }
        Ok(())
    }
    fn eval(&mut self, form: &Form, env: &Env) -> Result<Value> {
        self.tick(1)?;
        if self.depth >= 128 {
            return Err("function or expression nesting limit exceeded".into());
        }
        self.depth += 1;
        let r = match &form.expr {
            Expr::Text(s) => Ok(Value::Text(Rc::from(s.as_str()))),
            Expr::Atom(s) => match s.parse::<f32>() {
                Ok(x) if x.is_finite() => Ok(Value::num(x)),
                Ok(_) => Err("expected a finite number".into()),
                Err(_) => env
                    .get(s)
                    .or_else(|| self.globals.get(s))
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
    fn call(&mut self, form: &Form, env: &Env) -> Result<Value> {
        let (name, forms) = form.call()?;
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
            return if self.eval(test, env)?.scalar()? != 0.0 {
                self.eval(yes, env)
            } else if let Some(no) = forms.get(2) {
                self.eval(no, env)
            } else {
                Ok(Value::list(Vec::new()))
            };
        }
        let mut args = Args::default();
        let mut it = forms.iter();
        while let Some(expr) = it.next() {
            if let Some(key) = expr.atom().ok().and_then(|s| s.strip_prefix(':')) {
                let value = self.eval(
                    it.next().ok_or_else(|| format!("missing :{key} value"))?,
                    env,
                )?;
                if args.named.insert(key.into(), value).is_some() {
                    return Err(format!("duplicate argument :{key}"));
                }
            } else {
                args.pos.push_back(self.eval(expr, env)?)
            }
        }
        if let Some(f) = self.funcs.get(name) {
            let (params, body) = (f.params, f.body);
            let mut locals = Env::new();
            for param in params {
                let (key, spec) = param_parts(param)?;
                // A parameter without a default takes the next positional
                // argument. One with a default is given by name or left out.
                let v = match spec {
                    None => args
                        .take(key)
                        .ok_or_else(|| format!("missing {key} in call to {name}"))?,
                    Some(expr) => match args.option(key) {
                        Some(v) => v,
                        None => self.eval(expr, &locals)?,
                    },
                };
                locals.insert(key.into(), v);
            }
            args.finish()?;
            let mut key = vec![std::ptr::from_ref(body) as usize];
            for param in params {
                locals[param_parts(param)?.0].identify(&mut key);
            }
            if let Some(known) = self.known.get(&key) {
                let (result, work) = (known.result.clone(), known.work);
                // The shape is as large as if it had been made again, so it
                // counts towards the limit in the same way.
                self.tick(work)?;
                return Ok(result);
            }
            let before = self.work;
            let result = self.eval(body, &locals)?;
            let known = Known {
                result: result.clone(),
                work: self.work - before,
                _arguments: locals,
            };
            self.known.insert(key, known);
            return Ok(result);
        }
        let value = match name {
            "+" | "-" | "*" | "/" | "min" | "max" | "sqrt" | "abs" | "sin" | "cos" | "dot"
            | "length" | "normalize" | "cross" | "vec2" | "vec3" | "range" | "mod" | "floor"
            | "<" | ">" | "<=" | ">=" | "=" | "randf" | "randn" => self.numeric(name, &mut args)?,
            "nth" => nth(&mut args)?,
            "path" => self.path(&mut args)?,
            "line" | "arc" | "bezier" => Value::Segment(Rc::new(segment(name, &mut args)?)),
            "half-space" => Value::HalfSpace(half_space(&mut args)?),
            "material" => Value::Material(Rc::new(material(&mut args)?)),
            _ => Value::Shape(self.geometry(name, &mut args)?),
        };
        args.finish()?;
        Ok(value)
    }

    fn expand(
        &mut self,
        pairs: &[Form],
        body: &Form,
        env: &mut Env,
        out: &mut Vec<Value>,
    ) -> Result<()> {
        if pairs.is_empty() {
            out.push(self.eval(body, env)?);
            return Ok(());
        }
        let mut names = Vec::new();
        located(pairs[0].line, bound_names(&pairs[0], &mut names))?;
        let seq = self.eval(&pairs[1], env)?;
        let old: Vec<_> = names.iter().map(|name| env.get(*name).cloned()).collect();
        for item in seq.items()? {
            self.tick(1)?;
            located(pairs[0].line, bind(&pairs[0], item, env))?;
            self.expand(&pairs[2..], body, env, out)?;
        }
        for (name, old) in names.into_iter().zip(old) {
            if let Some(v) = old {
                env.insert(name.into(), v);
            } else {
                env.remove(name);
            }
        }
        Ok(())
    }

    fn binary(&mut self, op: &str, a: &Value, b: &Value) -> Result<Value> {
        let one = |x: &Value, y: &Value| apply(op, x.scalar()?, y.scalar()?).map(Value::Num);
        let len = match (a, b) {
            (Value::List(x), Value::List(y)) if x.len() != y.len() => {
                return Err("vector lengths differ".into())
            }
            (Value::List(v), _) | (_, Value::List(v)) => v.len(),
            _ => return one(a, b),
        };
        self.tick(len)?;
        let at = |v: &Value, i: usize| match v {
            Value::List(xs) => xs[i].clone(),
            _ => v.clone(),
        };
        (0..len)
            .map(|i| one(&at(a, i), &at(b, i)))
            .collect::<Result<Vec<_>>>()
            .map(Value::list)
    }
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
        if name == "vec2" || name == "vec3" {
            let v = Value::list(a.pos.drain(..).collect());
            v.vector(if name == "vec2" { 2 } else { 3 })?;
            return Ok(v);
        }
        if name == "randf" || name == "randn" {
            let bounds = if name == "randn" {
                Some((a.need("from")?.scalar()?, a.need("to")?.scalar()?))
            } else {
                None
            };
            let seed = match a.need("seed")? {
                Value::Num(x) => vec![x],
                Value::List(v) => v.iter().map(Value::scalar).collect::<Result<_>>()?,
                _ => return Err("a seed is a number or a list of numbers".into()),
            };
            let x = random(&seed);
            let Some((low, high)) = bounds else {
                return Ok(Value::num(x));
            };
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
            "length" | "normalize" => {
                let dot = self.dot(&x, &x)?;
                let len = self.binary("sqrt", &dot, &Value::num(0.))?;
                if name == "length" {
                    Ok(len)
                } else {
                    self.binary("/", &x, &len)
                }
            }
            "mod" | "<" | ">" | "<=" | ">=" | "=" => self.binary(name, &x, &a.need("y")?),
            "dot" => self.dot(&x, &a.need("y")?),
            "cross" => {
                let u = x.vector(3)?;
                let v = a.need("y")?.vector(3)?;
                let mut out = Vec::new();
                for (j, k) in [(1, 2), (2, 0), (0, 1)] {
                    let p = apply("*", u[j], v[k])?;
                    let q = apply("*", u[k], v[j])?;
                    out.push(Value::Num(apply("-", p, q)?));
                }
                Ok(Value::list(out))
            }
            "-" if a.pos.is_empty() => self.binary("-", &Value::num(0.), &x),
            "/" if a.pos.is_empty() => self.binary("/", &Value::num(1.), &x),
            _ => a
                .pos
                .drain(..)
                .try_fold(x, |v, next| self.binary(name, &v, &next)),
        }
    }

    fn collect_shapes(
        &mut self,
        values: impl DoubleEndedIterator<Item = Value>,
    ) -> Result<Vec<Shape>> {
        let shape = |operand| match operand {
            Operand::Shape(s) => Ok(s),
            Operand::HalfSpace(_) => {
                Err("a half-space only goes inside intersection or difference, by itself".into())
            }
        };
        self.collect(values)?.into_iter().map(shape).collect()
    }

    // Visit collections without recursing on shared or deeply nested lists.
    fn collect(&mut self, values: impl DoubleEndedIterator<Item = Value>) -> Result<Vec<Operand>> {
        let mut shapes = Vec::new();
        let mut pending: Vec<_> = values.rev().collect();
        while let Some(value) = pending.pop() {
            match value {
                Value::List(items) => {
                    self.tick(items.len())?;
                    pending.extend(items.iter().rev().cloned());
                }
                Value::Shape(s) => shapes.push(Operand::Shape(s)),
                Value::HalfSpace(h) => shapes.push(Operand::HalfSpace(h)),
                _ => return Err("expected a shape or a list of shapes".into()),
            }
        }
        Ok(shapes)
    }

    /// The operands of an intersection or a difference, each half-space as a
    /// box. One that changes nothing is left out, and then the second value is
    /// true.
    fn cut_shapes(
        &mut self,
        opcode: u32,
        values: impl DoubleEndedIterator<Item = Value>,
    ) -> Result<(Vec<Shape>, bool)> {
        let operands = self.collect(values)?;
        let mut shapes = operands.iter().filter_map(|operand| match operand {
            Operand::Shape(s) => Some(s),
            Operand::HalfSpace(_) => None,
        });
        let whole = if opcode == DIFFERENCE {
            if let Some(Operand::HalfSpace(_)) = operands.first() {
                return Err("difference cannot cut from a half-space".into());
            }
            shapes.next()
        } else {
            // The result is inside every shape, so any will do.
            shapes.min_by(|a, b| a.bound.size(a.dim).total_cmp(&b.bound.size(b.dim)))
        };
        let whole = whole.cloned();
        let mut out = Vec::new();
        let mut idle = false;
        for operand in operands {
            let half = match operand {
                Operand::Shape(s) => {
                    out.push(s);
                    continue;
                }
                Operand::HalfSpace(half) => half,
            };
            let whole = whole.as_ref().ok_or("a half-space needs a shape to cut")?;
            match (half.cut(whole)?, opcode) {
                (Cut::Box(part), _) => out.push(part),
                (Cut::Whole, INTERSECTION) | (Cut::Nothing, DIFFERENCE) => idle = true,
                _ => return Err("the half-space leaves nothing of the shape".into()),
            }
        }
        Ok((out, idle))
    }

    /// (path start segment ...): the points of a line, in as many dimensions
    /// as the start has.
    fn path(&mut self, a: &mut Args) -> Result<Value> {
        let tolerance = match a.option("tolerance") {
            Some(x) => {
                let x = x.scalar()?;
                positive(x, "tolerance")?;
                Some(x)
            }
            None => None,
        };
        let start = a.need("start")?.numbers()?;
        if !(2..=3).contains(&start.len()) {
            return Err("a path starts at a point, [x y] or [x y z]".into());
        }
        let mut segments = Vec::new();
        let mut pending: Vec<_> = a.pos.drain(..).rev().collect();
        while let Some(value) = pending.pop() {
            match value {
                Value::Segment(segment) => segments.push(segment),
                Value::List(items) => {
                    self.tick(items.len())?;
                    pending.extend(items.iter().rev().cloned());
                }
                _ => {
                    return Err(
                        "after its start, a path takes line, arc and bezier, as in (line [1 0])"
                            .into(),
                    )
                }
            }
        }
        let points = curve::flatten(&start, &segments, tolerance)?;
        self.tick(points.len())?;
        let point = |p: Vec<f32>| Value::list(p.into_iter().map(Value::Num).collect());
        Ok(Value::list(points.into_iter().map(point).collect()))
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
        let s = self.shape(a, "shape")?;
        let points = line(&a.need("path|points")?, s.dim as usize)?;
        let up = match up {
            Some(_) if s.dim == 2 => return Err(":up is for solids along a 3D path".into()),
            Some(up) => direction(&up, 3)?,
            None => [0.0, 1.0, 0.0],
        };
        let places = curve::places(&points, many)?;
        let mut before = None;
        let mut turned = Vec::new();
        for (at, way) in places {
            let angles = if s.dim == 2 {
                [0.0, 0.0, way[1].atan2(way[0])]
            } else {
                let y = curve::upright(way, up, before);
                before = Some(y);
                curve::angles(way, y)
            };
            turned.push((at, angles));
        }
        // In a straight row that leaves room, two copies do for all.
        if points.len() == 2 && turned.len() > 2 {
            let (first, angles) = turned[0];
            let gaps = (turned.len() - 1) as f32;
            let step = [0, 1, 2].map(|i| (points[1][i] - points[0][i]) / gaps);
            let one = placed(s.clone(), angles, [0.0; 3])?;
            let row = Row::new(turned.len() as f32, step, &one);
            if !row.overlaps() {
                return placed(row.of(one)?, [0.0; 3], first);
            }
        }
        self.tick(turned.len())?;
        let copies = turned
            .into_iter()
            .map(|(at, angles)| placed(s.clone(), angles, at));
        fold(UNION, 0.0, copies.collect::<Result<_>>()?)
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
        if clear(from) || clear(to) {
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

    /// The part that :from and :to or an :axis have in extrude: how high,
    /// and where the solid goes.
    fn extrude(&mut self, a: &mut Args) -> Result<Shape> {
        let between = a.between()?;
        let axis = a.option("axis");
        let taper = match a.option("taper") {
            Some(x) => x.scalar()?,
            None => 1.0,
        };
        if taper < 0.0 {
            return Err("a taper cannot be negative. 0 ends in a point".into());
        }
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
            // Even a point keeps some width, to divide by.
            let taper = taper.max(1e-3);
            let far = curve::dot(bounds::rotated([0.0, 0.0, 1.0], angles), way);
            let gained = (taper - 1.0) / height * far.signum();
            instruction(SLAB, &[height, gained, (1.0 + taper) / 2.0])
        };
        let solid = Node::new(3, radius, Kind::Extrude(slab, s))?;
        placed(solid, angles, at)
    }

    fn geometry(&mut self, name: &str, a: &mut Args) -> Result<Shape> {
        let zero = 0.0;
        match name {
            "cylinder" | "capsule" => {
                let r = a.option("r|radius").unwrap_or(Value::num(0.5)).scalar()?;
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
                let r = a.option("r|radius").unwrap_or(Value::num(0.5)).scalar()?;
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
            "torus" => {
                let r = a.option("r|radius").unwrap_or(Value::num(0.6)).scalar()?;
                let tube = a.option("tube").unwrap_or(Value::num(0.2)).scalar()?;
                positive(r, "radius")?;
                positive(tube, "tube")?;
                Node::new(3, r + tube, Kind::Leaf(instruction(TORUS, &[r, tube])))
            }
            "stroke" => {
                let width = a.option("width").unwrap_or(Value::num(0.1)).scalar()?;
                positive(width, "width")?;
                let points = line(&a.need("points")?, 2)?;
                self.tick(points.len())?;
                let radius = points.iter().map(|p| p[0].hypot(p[1])).fold(0.0, f32::max);
                let op = [STROKE, points.len() as u32, (width * 0.5).to_bits(), 0];
                let vertices = points
                    .iter()
                    .map(|p| instruction(VERTEX, &p[..2]))
                    .collect();
                Node::new(2, radius + width * 0.5, Kind::Points(op, vertices))
            }
            "sweep" => {
                let points = line(&a.need("points|path")?, 3)?;
                let s = self.shape(a, "profile|shape")?;
                if s.dim != 2 {
                    return Err("sweep needs a 2D profile".into());
                }
                let closed = points[0] == *points.last().unwrap();
                let path = path(&points)?;
                self.tick(path.len())?;
                let op = [SWEEP, path.len() as u32, closed as u32, 0];
                // A corner sticks out by at most ten times the profile.
                let far = |p: &[f32; 3]| distance(*p, [0.0; 3]);
                let radius = points.iter().map(far).fold(0.0, f32::max) + 10.0 * s.radius;
                Node::new(3, radius, Kind::Sweep(op, path, s))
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
                self.ring(count, s)
            }
            "mirror" => {
                let axis = a.need("axis|normal")?;
                let s = self.shape(a, "shape")?;
                let normal = direction(&axis, s.dim)?;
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
            "extrude" => self.extrude(a),
            "populate" => self.populate(a),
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
            "sphere" | "circle" => {
                let (dim, op) = if name == "sphere" {
                    (3, SPHERE)
                } else {
                    (2, CIRCLE)
                };
                let r = a.option("r|radius").unwrap_or(Value::num(0.8)).scalar()?;
                positive(r, "radius")?;
                Node::new(dim, r, Kind::Leaf(instruction(op, &[r])))
            }
            "box" | "rectangle" => {
                let (dim, op) = if name == "box" {
                    (3, BOX)
                } else {
                    (2, RECTANGLE)
                };
                let size = a.option("size").unwrap_or(Value::num(1.3));
                let between = if name == "box" { a.between()? } else { None };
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
                upright(
                    Node::new(dim, radius, Kind::Leaf(instruction(op, &half)))?,
                    between,
                )
            }
            "polygon" => {
                let points = a.need("points|vertices")?;
                let points = points.items()?;
                if !(3..=1024).contains(&points.len()) {
                    return Err("polygon needs 3 to 1024 vertices".into());
                }
                let mut radius = 0.0f32;
                let mut vertices = Vec::new();
                for point in points {
                    let xy = point.vector(2)?;
                    radius = radius.max(xy[0].hypot(xy[1]));
                    vertices.push(instruction(VERTEX, &xy));
                }
                self.tick(vertices.len())?;
                let op = [POLYGON, vertices.len() as u32, 0, 0];
                Node::new(2, radius, Kind::Points(op, vertices))
            }
            "union" | "intersection" | "difference" | "smooth-union" => {
                let (opcode, k) = match name {
                    "intersection" => (INTERSECTION, zero),
                    "difference" => (DIFFERENCE, zero),
                    "smooth-union" => {
                        let k = a.need("k|radius|r")?.scalar()?;
                        positive(k, "smooth radius")?;
                        (SMOOTH, k)
                    }
                    _ => (UNION, zero),
                };
                let mut operands = std::mem::take(&mut a.pos);
                // What the rest is cut from is one shape, even as a list.
                if opcode == DIFFERENCE && operands.len() > 1 {
                    let first = operands.pop_front().unwrap();
                    let first = self.solid(first)?;
                    operands.push_front(Value::Shape(first));
                }
                let (shapes, idle) = if matches!(opcode, INTERSECTION | DIFFERENCE) {
                    self.cut_shapes(opcode, operands.into_iter())?
                } else {
                    (self.collect_shapes(operands.into_iter())?, false)
                };
                if idle && shapes.len() == 1 {
                    return Ok(shapes.into_iter().next().unwrap());
                }
                if shapes.is_empty() {
                    return Err(format!("{name} needs at least one shape"));
                }
                if opcode == DIFFERENCE && shapes.len() < 2 {
                    return Err("difference needs at least two shapes".into());
                }
                fold(opcode, k, shapes)
            }
            "translate" | "rotate" => {
                let v = a.need(if name == "translate" {
                    "offset"
                } else {
                    "angle|angles|rotation"
                })?;
                let s = self.shape(a, "shape")?;
                let (op, xyz, extra) = if name == "translate" {
                    let xy = v.vector(s.dim as usize)?;
                    let extent = xy.iter().fold(0.0_f32, |acc, x| acc.hypot(*x));
                    (TRANSLATE, xy, extent)
                } else if s.dim == 2 {
                    (ROTATE, vec![zero, zero, v.scalar()?], 0.)
                } else {
                    (ROTATE, v.vector(3)?, 0.)
                };
                Node::new(
                    s.dim,
                    s.radius + extra,
                    Kind::Transform(instruction(op, &xyz), s),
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
                let known = self.maps.iter().position(|known| *known == path);
                let map = known.unwrap_or_else(|| {
                    self.maps.push(path);
                    self.maps.len() - 1
                });
                let op = [DISPLACE, map as u32, height.to_bits(), scale.to_bits()];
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
                let s = self.shape(a, "shape")?;
                if s.dim != 3 {
                    return Err(
                        "paint needs a solid. Paint the profile after extrude or revolve".into(),
                    );
                }
                // The interpreter knows a material by the number of its slot.
                // Painting with the same material again uses the same slot.
                let taken = self.materials.iter().position(|m| *m == *material);
                let slot = match taken {
                    Some(slot) => slot,
                    None if self.materials.len() == MAX_MATERIALS => {
                        return Err(format!(
                            "a model can use {} materials besides the default one",
                            MAX_MATERIALS - 1
                        ))
                    }
                    None => {
                        self.materials.push((*material).clone());
                        self.materials.len() - 1
                    }
                };
                let paint = instruction(PAINT, &[slot as f32]);
                Node::new(3, s.radius, Kind::Modifier(paint, s))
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

fn bind(target: &Form, value: &Value, env: &mut Env) -> Result<()> {
    let Expr::Vector(names) = &target.expr else {
        env.insert(target.name()?.into(), value.clone());
        return Ok(());
    };
    let Value::List(items) = value else {
        return Err(format!(
            "expected a list of {} items to unpack",
            names.len()
        ));
    };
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

/// (nth list index), from 0. An item can be anything.
fn nth(a: &mut Args) -> Result<Value> {
    let list = a.need("list")?;
    let index = a.need("index")?.scalar()?;
    let items = list.items()?;
    if index.fract() != 0.0 || index < 0.0 || index >= items.len() as f32 {
        return Err(format!(
            "nth has no item {index} in a list of {}. The first is 0",
            items.len()
        ));
    }
    Ok(items[index as usize].clone())
}

fn segment(name: &str, a: &mut Args) -> Result<Segment> {
    if name == "arc" {
        let bend = match (a.option("r|radius"), a.option("through")) {
            (Some(r), None) => {
                let r = r.scalar()?;
                positive(r.abs(), "the size of the radius")?;
                Bend::Radius(r)
            }
            (None, Some(middle)) => Bend::Through(middle.numbers()?),
            _ => return Err("arc needs either :r or :through".into()),
        };
        let end = a.need("end")?.numbers()?;
        if end.len() == 3 && matches!(bend, Bend::Radius(_)) {
            return Err("an arc in 3D needs :through, a point on the way".into());
        }
        return Ok(Segment::Arc { end, bend });
    }
    let points = a.pos.drain(..).map(|p| p.numbers());
    let points = points.collect::<Result<Vec<_>>>()?;
    match (name, points.len()) {
        ("line", 1..) => Ok(Segment::Line(points)),
        ("line", _) => Err("line needs a point to go to".into()),
        (_, 2 | 3) => Ok(Segment::Bezier(points)),
        _ => Err("bezier needs one or two control points, and then the end".into()),
    }
}

fn half_space(a: &mut Args) -> Result<HalfSpace> {
    let at = a.option("at");
    let normal = a.need("normal")?;
    let dim = normal.items()?.len();
    if !(2..=3).contains(&dim) {
        return Err("the normal of a half-space is [x y z], or [x y] for a profile".into());
    }
    let mut from = [0.0; 3];
    if let Some(at) = at {
        from[..dim].copy_from_slice(&at.vector(dim)?);
    }
    Ok(HalfSpace {
        dim: dim as u8,
        at: from,
        normal: direction(&normal, dim as u8)?,
    })
}

/// Combines shapes of one kind, at least one. `k` is the width of a smooth
/// union.
fn fold(opcode: u32, k: f32, shapes: Vec<Shape>) -> Result<Shape> {
    let dim = shapes[0].dim;
    let mut r = shapes[0].radius;
    for s in &shapes[1..] {
        if s.dim != dim {
            return Err("cannot combine a profile and a solid".into());
        }
        r = match opcode {
            DIFFERENCE => r,
            INTERSECTION => r.min(s.radius),
            SMOOTH => r.max(s.radius) + k * 0.25,
            _ => r.max(s.radius),
        }
    }
    Node::new(dim, r, Kind::Fold(instruction(opcode, &[k]), shapes))
}

/// A number from 0 to 1 that a material is made with.
fn share(value: &Value, what: &str) -> Result<f32> {
    let x = value.scalar()?;
    if !(0.0..=1.0).contains(&x) {
        return Err(format!("{what} goes from 0 to 1, not {x}"));
    }
    Ok(x)
}

/// (material :color c :roughness r :metallic m :scale s). What is left out is as in
/// the default material.
fn material(a: &mut Args) -> Result<Material> {
    let mut material = Material::default();
    if let Some(color) = a.option("color") {
        material.color = match &color {
            Value::Text(path) if path.trim().is_empty() => {
                return Err("the path of the texture is empty".into())
            }
            Value::Text(path) => Color::Texture(path.to_string()),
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
    if let Some(roughness) = a.option("roughness") {
        material.roughness = share(&roughness, "roughness")?;
    }
    if let Some(scale) = a.option("scale") {
        material.scale = scale.scalar()?;
        positive(material.scale, "scale")?;
    }
    if let Some(metallic) = a.option("metallic") {
        material.metallic = share(&metallic, "metallic")?;
    }
    Ok(material)
}

fn param_parts(p: &Form) -> Result<(&str, Option<&Form>)> {
    let Expr::Call(forms) = &p.expr else {
        return Ok((p.name()?, None));
    };
    let [name, default] = forms.as_slice() else {
        return Err("expected a parameter name or (name default)".into());
    };
    Ok((name.name()?, Some(default)))
}

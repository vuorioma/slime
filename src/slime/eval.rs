use super::params::{apply, positive, Parameter};
use super::syntax::{Expr, Form};
use super::*;
use std::collections::{HashMap, VecDeque};

#[derive(Clone)]
enum Value {
    Num(f32),
    Text(Rc<str>),
    List(Rc<Vec<Value>>),
    Shape(Shape),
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
    fn items(&self) -> Result<&[Value]> {
        if let Self::List(v) = self {
            Ok(v)
        } else {
            Err("expected a vector or list".into())
        }
    }
    fn vector(&self, n: usize) -> Result<Vec<f32>> {
        let v = self.items()?;
        if v.len() != n {
            return Err(format!("expected {n} vector components"));
        }
        v.iter().map(Value::scalar).collect()
    }
    fn shape(&self) -> Result<Shape> {
        if let Self::Shape(s) = self {
            Ok(s.clone())
        } else {
            Err("expected a shape".into())
        }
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
    "+",
    "-",
    "*",
    "/",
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
    "sphere",
    "circle",
    "box",
    "rectangle",
    "polygon",
    "union",
    "intersection",
    "difference",
    "smooth-union",
    "translate",
    "rotate",
    "scale",
    "offset",
    "shell",
    "extrude",
    "revolve",
    "paint",
];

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

/// Builds the shape that the function named `entry` returns. A parameter
/// takes its value from `chosen` when one there has its name, and otherwise
/// its default.
pub fn construct(
    forms: &[Form],
    entry: &str,
    chosen: &[Parameter],
) -> Result<(Shape, Vec<Parameter>)> {
    let mut vm = Eval::default();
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
    let shape = vm.eval(body, &env)?.shape()?;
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
        if self.work > 100_000 {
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
                local.insert(pair[0].name()?.into(), value);
            }
            return self.eval(body, &local);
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
            return self.eval(body, &locals);
        }
        let value = match name {
            "+" | "-" | "*" | "/" | "min" | "max" | "sqrt" | "abs" | "sin" | "cos" | "dot"
            | "length" | "normalize" | "cross" | "vec2" | "vec3" | "range" => {
                self.numeric(name, &mut args)?
            }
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
        let name = pairs[0].name()?;
        let seq = self.eval(&pairs[1], env)?;
        let old = env.get(name).cloned();
        for item in seq.items()? {
            self.tick(1)?;
            env.insert(name.into(), item.clone());
            self.expand(&pairs[2..], body, env, out)?;
        }
        if let Some(v) = old {
            env.insert(name.into(), v);
        } else {
            env.remove(name);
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
        let x = a.need("x")?;
        match name {
            "abs" | "sqrt" | "sin" | "cos" => self.binary(name, &x, &Value::num(0.)),
            "length" | "normalize" => {
                let dot = self.dot(&x, &x)?;
                let len = self.binary("sqrt", &dot, &Value::num(0.))?;
                if name == "length" {
                    Ok(len)
                } else {
                    self.binary("/", &x, &len)
                }
            }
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

    // Visit collections without recursing on shared or deeply nested lists.
    fn collect_shapes(&mut self, args: &mut Args) -> Result<Vec<Shape>> {
        let mut shapes = Vec::new();
        let mut pending: Vec<_> = args.pos.drain(..).rev().collect();
        while let Some(value) = pending.pop() {
            match value {
                Value::List(items) => {
                    self.tick(items.len())?;
                    pending.extend(items.iter().rev().cloned());
                }
                Value::Shape(s) => shapes.push(s),
                _ => return Err("boolean operands must be shapes".into()),
            }
        }
        Ok(shapes)
    }

    fn geometry(&mut self, name: &str, a: &mut Args) -> Result<Shape> {
        let zero = 0.0;
        match name {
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
                Node::new(dim, radius, Kind::Leaf(instruction(op, &half)))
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
                Node::new(2, radius, Kind::Polygon(vertices))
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
                let shapes = self.collect_shapes(a)?;
                let first = shapes
                    .first()
                    .ok_or_else(|| format!("{name} needs at least one shape"))?;
                if opcode == DIFFERENCE && shapes.len() < 2 {
                    return Err("difference needs at least two shapes".into());
                }
                let dim = first.dim;
                let mut r = first.radius;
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
            "translate" | "rotate" => {
                let v = a.need(if name == "translate" {
                    "offset"
                } else {
                    "angle|angles|rotation"
                })?;
                let s = a.need("shape")?.shape()?;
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
            "scale" | "offset" | "shell" | "extrude" => {
                let key = match name {
                    "scale" => "factor",
                    "offset" => "amount|distance|offset",
                    "shell" => "thickness",
                    _ => "height",
                };
                let x = a.need(key)?.scalar()?;
                let s = a.need("shape|profile")?.shape()?;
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
                    "shell" => Node::new(
                        s.dim,
                        r + x * 0.5,
                        Kind::Modifier(instruction(SHELL, &[x]), s),
                    ),
                    _ => {
                        if s.dim != 2 {
                            return Err("extrude needs a 2D profile".into());
                        }
                        Node::new(
                            3,
                            r.hypot(x * 0.5),
                            Kind::Extrude(instruction(SLAB, &[x]), s),
                        )
                    }
                }
            }
            "paint" => {
                let slot = a.need("slot|material")?.scalar()?;
                let s = a.need("shape")?.shape()?;
                if slot.fract() != 0.0 || !(0.0..SLOTS as f32).contains(&slot) {
                    return Err(format!(
                        "paint needs a material slot from 0 to {}, not {slot}",
                        SLOTS - 1
                    ));
                }
                if s.dim != 3 {
                    return Err(
                        "paint needs a solid. Paint the profile after extrude or revolve".into(),
                    );
                }
                Node::new(3, s.radius, Kind::Modifier(instruction(PAINT, &[slot]), s))
            }
            "revolve" => {
                let profile = a.need("profile")?.shape()?;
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

fn param_parts(p: &Form) -> Result<(&str, Option<&Form>)> {
    let Expr::Call(forms) = &p.expr else {
        return Ok((p.name()?, None));
    };
    let [name, default] = forms.as_slice() else {
        return Err("expected a parameter name or (name default)".into());
    };
    Ok((name.name()?, Some(default)))
}

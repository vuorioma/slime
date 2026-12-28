//! Numbers that differ from point to point of a surface, and the materials that are
//! made with them. The interpreter of the materials, `run_fields` in trace.wgsl,
//! works them out where a ray meets the surface.
use super::*;
use std::cell::OnceCell;

/// How many numbers the interpreter keeps at once.
const REGISTERS: usize = 64;

/// What one step does, by the number that trace.wgsl knows it by.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
enum Step {
    Constant,
    Place,
    Add,
    Subtract,
    Multiply,
    Divide,
    Least,
    Most,
    Rest,
    Absolute,
    Root,
    Floor,
    Sine,
    Cosine,
    Ramp,
    Image,
    ImageAt,
    Edge,
    Cavity,
    Open,
    Tint,
    Rough,
    Metal,
    Lay,
    Lean,
    Relief,
}

/// A number that differs over the surface, by how it comes about.
pub enum Field {
    /// The position and the normal in the world and the texture coordinates, by number:
    /// three, three and two.
    Place(u8),
    /// Red, green or blue of an image, which this material shows. The coordinates are
    /// those of the surface unless given.
    Image(Rc<Material>, Option<[Term; 2]>, u8),
    /// How sharply the surface bends away, or how near something else is, within this
    /// distance.
    Edge(f32),
    Cavity(f32),
    /// What `apply` does with two numbers.
    Of(&'static str, Term, Term),
    /// From 0 at the first number to 1 at the second, and gently if the flag is set.
    Ramp(Term, f32, f32, bool),
}

/// A number, or one that differs over the surface.
#[derive(Clone)]
pub enum Term {
    Number(f32),
    Field(Rc<Field>),
}

/// The operations of `apply` on fields.
const STEPS: &[(&str, Step)] = &[
    ("+", Step::Add),
    ("-", Step::Subtract),
    ("*", Step::Multiply),
    ("/", Step::Divide),
    ("min", Step::Least),
    ("max", Step::Most),
    ("mod", Step::Rest),
    ("abs", Step::Absolute),
    ("sqrt", Step::Root),
    ("floor", Step::Floor),
    ("sin", Step::Sine),
    ("cos", Step::Cosine),
];

/// `apply`, where at least one of the two is a field.
pub fn combined(op: &str, x: Term, y: Term) -> Result<Rc<Field>> {
    let known = STEPS.iter().find(|(name, _)| *name == op);
    let (name, _) = known.ok_or_else(|| format!("{op} does not take a field"))?;
    Ok(Rc::new(Field::Of(name, x, y)))
}

/// The same where both may be numbers, for a sum or a product.
fn joined(op: &str, x: Term, y: Term) -> Result<Term> {
    Ok(match (x, y) {
        (Term::Number(x), Term::Number(y)) if op == "+" => Term::Number(x + y),
        (Term::Number(x), Term::Number(y)) => Term::Number(x * y),
        (x, y) => Term::Field(combined(op, x, y)?),
    })
}

/// A part of a material: one with numbers of its own, what replaces those of them that
/// are fields, and how much of the whole it is.
#[derive(Clone)]
pub struct Layer {
    pub weight: Term,
    pub made: Material,
    pub color: Option<[Term; 3]>,
    pub roughness: Option<Term>,
    pub metallic: Option<Term>,
    /// How far it stands out, for its shading only.
    pub bump: Option<Term>,
}

/// What `material` makes, and `interpolate` of materials.
pub struct Layers {
    pub layers: Vec<Layer>,
    known: OnceCell<Material>,
}

impl Layers {
    pub fn new(layers: Vec<Layer>) -> Self {
        Self {
            layers,
            known: OnceCell::new(),
        }
    }

    /// One material for the model, with a program if it takes more than numbers.
    pub fn material(&self) -> Result<&Material> {
        if let Some(known) = self.known.get() {
            return Ok(known);
        }
        let made = self.compiled()?;
        Ok(self.known.get_or_init(|| made))
    }

    fn compiled(&self) -> Result<Material> {
        let plain = |l: &Layer| {
            matches!(l.weight, Term::Number(1.0))
                && l.color.is_none()
                && l.roughness.is_none()
                && l.metallic.is_none()
                && l.bump.is_none()
        };
        if let [layer] = &self.layers[..] {
            if plain(layer) {
                return Ok(layer.made.clone());
            }
        }
        // Light bends by one amount in all of it, so that of the clear ones goes.
        let clear = |l: &&Layer| l.made.transmission > 0.0;
        let mut iors = self.layers.iter().filter(clear).map(|l| l.made.ior);
        let ior = iors.next();
        if iors.any(|other| Some(other) != ior) {
            return Err("the clear materials in a mix need the same :ior".into());
        }
        let mut writer = Writer::default();
        // The height of the whole mix, so that one material can stand out from another.
        let mut height: Option<Term> = None;
        for layer in &self.layers {
            if let Some(bump) = &layer.bump {
                let part = joined("*", layer.weight.clone(), bump.clone())?;
                height = Some(match height {
                    Some(sum) => joined("+", sum, part)?,
                    None => part,
                });
            }
        }
        if let Some(height @ Term::Field(_)) = &height {
            writer.relief(height)?;
        }
        for layer in &self.layers {
            let mut made = layer.made.clone();
            made.ior = ior.unwrap_or(made.ior);
            let weight = writer.term(&layer.weight);
            let color = layer.color.as_ref().map(|c| c.each_ref().map(|c| writer.term(c)));
            let roughness = layer.roughness.as_ref().map(|r| writer.term(r));
            let metallic = layer.metallic.as_ref().map(|m| writer.term(m));
            let leaf = writer.leaf(&made);
            writer.act(Step::Open, &[], leaf);
            if let Some(color) = color {
                writer.act(Step::Tint, &color, 0.0);
            }
            if let Some(roughness) = roughness {
                writer.act(Step::Rough, &[roughness], 0.0);
            }
            if let Some(metallic) = metallic {
                writer.act(Step::Metal, &[metallic], 0.0);
            }
            writer.act(Step::Lay, &[weight], 0.0);
        }
        // What the mesh shows, and the most light that it gives off and lets through,
        // by which lamps and glass are found.
        let mut whole = self.layers[0].made.clone();
        whole.orm = None;
        whole.ior = ior.unwrap_or(whole.ior);
        for layer in &self.layers {
            whole.transmission = whole.transmission.max(layer.made.transmission);
            for (most, own) in whole.emission.iter_mut().zip(layer.made.emission) {
                *most = most.max(own);
            }
        }
        whole.fields = Some(Arc::new(writer.finish()?));
        Ok(whole)
    }
}

/// The program of a material, and the materials that it names, by their place here.
#[derive(Debug, Clone, PartialEq)]
pub struct Fields {
    /// What a step does, where its result goes and what it takes, as one number, and then
    /// up to three more numbers.
    pub steps: Vec<[f32; 4]>,
    pub leaves: Vec<Material>,
}

/// A step before it is known where each number is kept.
#[derive(Clone, PartialEq)]
struct Draft {
    step: Step,
    takes: Vec<usize>,
    more: [f32; 3],
    /// The first number that it makes, and how many.
    makes: (usize, usize),
}

#[derive(Default)]
struct Writer {
    drafts: Vec<Draft>,
    made: usize,
    leaves: Vec<Material>,
    /// The number of each field that is written already, by its address.
    known: HashMap<*const Field, usize>,
    /// And of each step, for those that are written alike.
    alike: HashMap<(u8, Vec<usize>, [u32; 3]), usize>,
    /// The steps that run three times, and the first number that they make.
    again: Option<(std::ops::Range<usize>, usize)>,
}

impl Writer {
    fn leaf(&mut self, made: &Material) -> f32 {
        let known = self.leaves.iter().position(|leaf| leaf == made);
        known.unwrap_or_else(|| {
            self.leaves.push(made.clone());
            self.leaves.len() - 1
        }) as f32
    }

    /// Works out how a height leans, from what it is here and at two places beside. How
    /// far that is from an edge or a corner takes many distances, so it comes first and
    /// counts as the same at all three.
    fn relief(&mut self, height: &Term) -> Result<()> {
        self.probes(height, &mut std::collections::HashSet::new())?;
        self.act(Step::Lean, &[], 0.0);
        let (start, made) = (self.drafts.len(), self.made);
        let height = self.term(height);
        let end = self.drafts.len();
        self.act(Step::Relief, &[height], (end - start) as f32);
        self.again = Some((start..end, made));
        Ok(())
    }

    fn probes(
        &mut self,
        term: &Term,
        seen: &mut std::collections::HashSet<*const Field>,
    ) -> Result<()> {
        let Term::Field(field) = term else {
            return Ok(());
        };
        if !seen.insert(Rc::as_ptr(field)) {
            return Ok(());
        }
        match &**field {
            Field::Edge(_) | Field::Cavity(_) => {
                self.term(term);
            }
            Field::Image(shown, None, _) if !shown.triplanar => {
                return Err("an image in a :bump needs :mapping \"triplanar\" or an :at".into())
            }
            Field::Place(6..) => return Err("a :bump cannot go by uv. Use position".into()),
            Field::Image(_, Some([u, v]), _) => {
                self.probes(u, seen)?;
                self.probes(v, seen)?;
            }
            Field::Of(_, x, y) => {
                self.probes(x, seen)?;
                self.probes(y, seen)?;
            }
            Field::Ramp(x, ..) => self.probes(x, seen)?,
            Field::Image(..) | Field::Place(_) => {}
        }
        Ok(())
    }

    /// A step that makes nothing to go on with.
    fn act(&mut self, step: Step, takes: &[usize], more: f32) {
        self.drafts.push(Draft {
            step,
            takes: takes.to_vec(),
            more: [more, 0.0, 0.0],
            makes: (0, 0),
        });
    }

    fn step(&mut self, step: Step, takes: Vec<usize>, more: [f32; 3], count: usize) -> usize {
        let key = (step as u8, takes.clone(), more.map(f32::to_bits));
        if let Some(known) = self.alike.get(&key) {
            return *known;
        }
        let first = self.made;
        self.made += count;
        self.alike.insert(key, first);
        self.drafts.push(Draft {
            step,
            takes,
            more,
            makes: (first, count),
        });
        first
    }

    fn term(&mut self, term: &Term) -> usize {
        let field = match term {
            Term::Number(x) => return self.step(Step::Constant, Vec::new(), [*x, 0.0, 0.0], 1),
            Term::Field(field) => field,
        };
        if let Some(known) = self.known.get(&Rc::as_ptr(field)) {
            return *known;
        }
        let made = match &**field {
            Field::Place(which) => {
                self.step(Step::Place, Vec::new(), [*which as f32, 0.0, 0.0], 1)
            }
            Field::Image(shown, at, part) => {
                let leaf = [self.leaf(shown), 0.0, 0.0];
                let first = match at {
                    None => self.step(Step::Image, Vec::new(), leaf, 3),
                    Some(at) => {
                        let at = at.iter().map(|x| self.term(x)).collect();
                        self.step(Step::ImageAt, at, leaf, 3)
                    }
                };
                first + *part as usize
            }
            Field::Edge(r) => self.step(Step::Edge, Vec::new(), [*r, 0.0, 0.0], 1),
            Field::Cavity(r) => self.step(Step::Cavity, Vec::new(), [*r, 0.0, 0.0], 1),
            Field::Of(name, x, y) => {
                let step = STEPS.iter().find(|(known, _)| known == name).unwrap().1;
                // A number beside a field goes into the step itself.
                let (takes, more) = match (x, y) {
                    (x, Term::Number(y)) => (vec![self.term(x)], [*y, 1.0, 0.0]),
                    (Term::Number(x), y) => (vec![self.term(y)], [*x, 2.0, 0.0]),
                    (x, y) => (vec![self.term(x), self.term(y)], [0.0; 3]),
                };
                self.step(step, takes, more, 1)
            }
            Field::Ramp(x, from, to, smooth) => {
                let x = self.term(x);
                // At a jump it is as steep as it can be.
                let steep = (1.0 / (to - from)).min(1e30);
                self.step(Step::Ramp, vec![x], [*from, steep, *smooth as u8 as f32], 1)
            }
        };
        self.known.insert(Rc::as_ptr(field), made);
        made
    }

    /// Gives each number a register for as long as something still takes it.
    fn finish(self) -> Result<Fields> {
        let mut last = vec![0; self.made];
        for (i, draft) in self.drafts.iter().enumerate() {
            for x in &draft.takes {
                last[*x] = last[*x].max(match &self.again {
                    // It is taken again when the steps run again.
                    Some((steps, made)) if steps.contains(&i) && x < made => steps.end,
                    _ => i,
                });
            }
        }
        let mut kept: [Option<usize>; REGISTERS] = [None; REGISTERS];
        let mut place = vec![0; self.made];
        let mut steps = Vec::with_capacity(self.drafts.len());
        for (i, draft) in self.drafts.iter().enumerate() {
            let mut from: Vec<usize> = draft.takes.iter().map(|x| place[*x]).collect();
            for x in &mut kept {
                x.take_if(|x| last[*x] <= i);
            }
            let (first, count) = draft.makes;
            let mut to = 0;
            if count > 0 {
                let free = |at: &usize| kept[*at..at + count].iter().all(Option::is_none);
                to = (0..=REGISTERS - count)
                    .find(free)
                    .ok_or("this material keeps too many numbers at once")?;
                for k in 0..count {
                    (kept[to + k], place[first + k]) = (Some(first + k), to + k);
                }
            } else if from.len() == 3 {
                to = from.remove(0);
            }
            // As one whole number, which a float holds exactly up to 24 bits.
            let [a, b] = [0, 1].map(|k| from.get(k).copied().unwrap_or(0));
            let word = draft.step as usize | to << 5 | a << 11 | b << 17;
            let [x, y, z] = draft.more;
            steps.push([word as f32, x, y, z]);
        }
        Ok(Fields {
            steps,
            leaves: self.leaves,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(material: &str) -> Result<Fields> {
        let source = format!("(defn f [] (paint {material} (sphere)))");
        let program = encode_with(&source, "f", &[], Path::new(""))?;
        let fields = program.materials[1].fields.clone();
        Ok((*fields.ok_or("it is plain")?).clone())
    }
    fn count(material: &str, step: Step) -> usize {
        let steps = fields(material).unwrap().steps;
        let same = |s: &&[f32; 4]| s[0] as u32 & 31 == step as u32;
        steps.iter().filter(same).count()
    }

    #[test]
    fn a_field_makes_a_program_and_a_number_does_not() {
        assert_eq!(fields("(material :color [1 0 0])").unwrap_err(), "it is plain");
        let height = "(material :color [(nth position 1) 0 0.5])";
        assert_eq!(count(height, Step::Place), 1);
        assert_eq!(count(height, Step::Tint), 1);
        assert!(count("(material :roughness (* 2 (cavity 0.1)))", Step::Rough) == 1);
        assert!(count("(material :metallic (- 1 (edge 0.1)))", Step::Metal) == 1);
        // All of the maths takes them, item by item.
        for maths in [
            "(/ (+ position 1) 2)",
            "(normalize (cross position normal))",
            "(* (dot normal [0 1 0]) [1 1 1])",
            "(mod (abs (floor (sin (cos (sqrt position))))) 2)",
            "(min 1 (max 0 position))",
            "(interpolate [[0 [0 0 0]] [1 [1 0 1]]] (length position) :ease \"smooth\")",
            "(interpolate [[0 position] [1 normal]] 0.5)",
        ] {
            assert!(fields(&format!("(material :color {maths})")).is_ok(), "{maths}");
        }
    }

    #[test]
    fn what_is_asked_for_twice_is_worked_out_once() {
        let twice = "(material :color (* (image \"no.png\") (image \"no.png\")))";
        assert_eq!(count(twice, Step::Image), 1);
        assert_eq!(count(twice, Step::Multiply), 3);
        // Each doubling would double the work.
        let deep = (0..40).fold("(edge 0.1)".to_owned(), |x, _| x);
        let deep = format!("(let [a {deep} {}] (material :roughness a))", "a (+ a a) ".repeat(40));
        assert_eq!(count(&deep, Step::Add), 40);
    }

    #[test]
    fn a_mix_has_a_layer_for_each_material() {
        let mix = "(interpolate [[0 (material :color [1 0 0])] [1 (material :emission [2 0 0])]
            [2 (interpolate [[0 (material)] [1 (material :transmission 1 :ior 1.3)]] (edge 0.1))]] (nth normal 1))";
        assert_eq!(count(mix, Step::Lay), 4);
        assert_eq!(count(mix, Step::Ramp), 3);
        let source = format!("(defn f [] (paint {mix} (sphere)))");
        let program = encode_with(&source, "f", &[], Path::new("")).unwrap();
        let whole = &program.materials[1];
        assert_eq!((whole.transmission, whole.ior), (1.0, 1.3));
        assert_eq!(whole.emission, [2.0, 0.0, 0.0]);
        // Its materials are in the list too, after those that something is painted with.
        assert_eq!(program.materials.len(), 2 + 4);
        assert!(program.materials[2..].iter().all(|m| m.ior == 1.3));
        // At a stop there is only that one.
        let one = "(interpolate [[0 (material :color [1 0 0])] [1 (material)]] 0)";
        assert_eq!(fields(one).unwrap_err(), "it is plain");
    }

    #[test]
    fn a_bump_runs_its_height_again_but_not_its_distances() {
        let pits = "(nth (image \"no.png\" :mapping \"triplanar\") 0)";
        let bumped = format!("(material :bump (* 0.01 (+ (edge 0.1) {pits})))");
        let steps = fields(&bumped).unwrap().steps;
        let at = |step| {
            let same = |s: &[f32; 4]| s[0] as u32 & 31 == step as u32;
            steps.iter().position(same).unwrap()
        };
        assert!(at(Step::Edge) < at(Step::Lean) && at(Step::Lean) < at(Step::Image));
        let relief = at(Step::Relief);
        assert_eq!(relief - steps[relief][1] as usize, at(Step::Lean) + 1);
        // A mix has one height, and one that is the same everywhere has no slope.
        let mix = "(interpolate [[0 (material :bump 0.01)] [1 (material)]] (edge 0.1))";
        assert_eq!(count(mix, Step::Relief), 1);
        assert_eq!(count("(material :roughness (edge 1) :bump 1)", Step::Relief), 0);
        for wrong in ["(nth uv 0)", "(nth (image \"no.png\") 0)"] {
            let err = fields(&format!("(material :bump {wrong})")).unwrap_err();
            assert!(err.contains(":bump"), "{err}");
        }
    }

    #[test]
    fn a_field_where_a_number_belongs_is_an_error() {
        let clear = |ior| format!("(material :transmission 1 :ior {ior})");
        for (wrong, why) in [
            ("(material :emission position)".to_owned(), "field"),
            ("(material :scale (edge 0.1))".to_owned(), "field"),
            ("(material :color [1 0 (if (> (edge 0.1) 0) 1 0)])".to_owned(), "field"),
            ("(material :color [(cavity 0) 0 0])".to_owned(), "positive"),
            (format!("(interpolate [[0 {}] [1 {}]] (edge 1))", clear(1.3), clear(1.5)), "same :ior"),
            ("(interpolate [[0 (material)] [1 2]] (edge 1))".to_owned(), "same way"),
        ] {
            let err = fields(&wrong).unwrap_err();
            assert!(err.contains(why), "{wrong}: {err}");
        }
        let moved = "(defn f [] (translate position (sphere)))";
        assert!(encode_with(moved, "f", &[], Path::new("")).unwrap_err().contains("field"));
    }
}

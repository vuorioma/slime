//! Evaluate arithmetic on runtime parameters once per frame on the CPU.
use super::Result;

const SLOTS: usize = 256;
// The first vec4 is the viewport and camera header.
pub type Frame = [[f32; 4]; 1 + SLOTS / 4];

#[derive(Debug, Clone, Copy)]
pub struct Scalar {
    pub value: f32,
    pub slot: Option<usize>,
}
impl Scalar {
    pub fn constant(value: f32) -> Self {
        Self { value, slot: None }
    }
    fn read(self, frame: &Frame) -> f32 {
        match self.slot {
            Some(i) => frame[1 + i / 4][i % 4],
            None => self.value,
        }
    }
}

#[derive(Debug)]
pub struct Parameter {
    pub name: String,
    pub value: f32,
    pub animated: bool,
    pub default: f32,
}
impl Parameter {
    pub fn adjust(&mut self, sign: f32) {
        let step = if self.default == 0.0 {
            0.01
        } else {
            self.default.abs() / 50.0
        };
        let next = self.value + sign * step;
        if next.is_finite() {
            self.value = next;
        }
    }
}

#[derive(Default, Debug)]
pub struct Runtime {
    pub params: Vec<Parameter>,
    pub(super) calculations: Vec<(String, Scalar, Scalar)>,
    positive: Vec<(Scalar, String)>,
}

fn apply(op: &str, x: f32, y: f32) -> Result<f32> {
    let n = match op {
        "+" => x + y,
        "-" => x - y,
        "*" => x * y,
        "/" => x / y,
        "min" => x.min(y),
        "max" => x.max(y),
        "abs" => x.abs(),
        "sin" => x.sin(),
        "cos" => x.cos(),
        "sqrt" => x.sqrt(),
        _ => return Err(format!("unknown arithmetic operator {op}")),
    };
    if n.is_finite() {
        Ok(n)
    } else {
        Err(format!("non-finite result in '{op}'"))
    }
}

impl Runtime {
    pub fn param(&mut self, p: Parameter) -> Result<Scalar> {
        let i = self.params.len();
        if i >= SLOTS {
            return Err("too many parameters".into());
        }
        let s = Scalar {
            value: p.value,
            slot: Some(i),
        };
        self.params.push(p);
        Ok(s)
    }
    pub fn math(&mut self, op: &str, a: Scalar, b: Scalar) -> Result<Scalar> {
        let value = apply(op, a.value, b.value)?;
        if a.slot.is_none() && b.slot.is_none() {
            return Ok(Scalar::constant(value));
        }
        let i = self.params.len() + self.calculations.len();
        if i >= SLOTS {
            return Err("more than 256 runtime parameters and derived scalars".into());
        }
        self.calculations.push((op.to_owned(), a, b));
        Ok(Scalar {
            value,
            slot: Some(i),
        })
    }
    pub fn positive(&mut self, s: Scalar, what: &str) -> Result<()> {
        if s.value <= 0.0 {
            return Err(format!("{what} must be positive"));
        }
        if s.slot.is_some() {
            self.positive.push((s, what.to_owned()))
        }
        Ok(())
    }
    pub fn frame(&self, width: u32, height: u32, angle: f32, camera: f32) -> Result<Frame> {
        let mut frame = [[0.0; 4]; 1 + SLOTS / 4];
        frame[0] = [width as f32, height as f32, 0.0, camera];
        for (i, p) in self.params.iter().enumerate() {
            frame[1 + i / 4][i % 4] = if p.animated { angle } else { p.value };
        }
        for (j, (op, a, b)) in self.calculations.iter().enumerate() {
            let i = j + self.params.len();
            frame[1 + i / 4][i % 4] = apply(op, a.read(&frame), b.read(&frame))?;
        }
        for (s, name) in &self.positive {
            if s.read(&frame) <= 0.0 {
                return Err(format!("{name} must be positive"));
            }
        }
        Ok(frame)
    }
}

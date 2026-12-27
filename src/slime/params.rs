//! The inputs of the entry function that the viewer can adjust, and the arithmetic
//! that construction does with numbers.
use super::Result;

/// The data the sphere tracer needs besides the program: the viewport, then
/// the centre, half size and rotation of the model's bounding box, then the
/// camera's angles and distance and the point it looks at, then where the
/// sun is, how the surface is shaded, the light of the sun, and last the light
/// that casts shadows and what the second rays do.
pub type Frame = [[f32; 4]; 11];

#[derive(Debug, Clone)]
pub struct Parameter {
    pub name: String,
    pub value: f32,
    pub default: f32,
    /// Where its slider starts and ends, if the file says so. A value can lie
    /// outside of it.
    pub range: Option<[f32; 2]>,
}
pub fn apply(op: &str, x: f32, y: f32) -> Result<f32> {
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
        "floor" => x.floor(),
        "mod" => modulo(x, y),
        "<" => (x < y) as u8 as f32,
        ">" => (x > y) as u8 as f32,
        "<=" => (x <= y) as u8 as f32,
        ">=" => (x >= y) as u8 as f32,
        "=" => (x == y) as u8 as f32,
        _ => return Err(format!("unknown arithmetic operator {op}")),
    };
    if n.is_finite() {
        Ok(n)
    } else {
        Err(format!("non-finite result in '{op}'"))
    }
}

/// What is left of x after whole steps of y: from 0 up to y, also for a
/// negative x.
fn modulo(x: f32, y: f32) -> f32 {
    let rest = x.rem_euclid(y);
    // Rounding can give y itself for a tiny negative x.
    if rest >= y.abs() {
        0.0
    } else {
        rest
    }
}

/// One step of the PCG hash.
fn pcg(v: u32) -> u32 {
    let state = v.wrapping_mul(747796405).wrapping_add(2891336453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277803737);
    (word >> 22) ^ word
}

/// A number from 0 up to 1 that depends on nothing but the seed.
pub fn random(seed: &[f32]) -> f32 {
    let key = seed.iter().fold(pcg(seed.len() as u32), |hash, x| {
        // Zero and minus zero are one seed.
        pcg(hash ^ if *x == 0.0 { 0 } else { x.to_bits() })
    });
    // As many bits as fit in the number without rounding up to 1.
    (pcg(key) >> 8) as f32 / 16777216.0
}

pub fn positive(x: f32, what: &str) -> Result<()> {
    if x > 0.0 {
        Ok(())
    } else {
        Err(format!("{what} must be positive"))
    }
}

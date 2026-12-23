//! The inputs of the entry function that the viewer can adjust, and the arithmetic
//! that construction does with numbers.
use super::Result;

/// The data the sphere tracer needs besides the program: the viewport, then
/// the centre, half size and rotation of the model's bounding box, then the
/// camera's angles and distance and the point it looks at.
pub type Frame = [[f32; 4]; 6];

#[derive(Debug, Clone)]
pub struct Parameter {
    pub name: String,
    pub value: f32,
    pub default: f32,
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
        _ => return Err(format!("unknown arithmetic operator {op}")),
    };
    if n.is_finite() {
        Ok(n)
    } else {
        Err(format!("non-finite result in '{op}'"))
    }
}

pub fn positive(x: f32, what: &str) -> Result<()> {
    if x > 0.0 {
        Ok(())
    } else {
        Err(format!("{what} must be positive"))
    }
}

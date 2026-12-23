//! Decode the exact records uploaded to the shader, including polygon data.
use super::*;
use std::fmt;

fn decode(op: Instruction) -> String {
    {
        let (name, count) = match op[0] {
            ROTATE => ("ROTATE", 3),
            BOX => ("BOX_HALF_EXTENTS", 3),
            SPHERE => ("SPHERE", 1),
            TRANSLATE => ("TRANSLATE", 3),
            PUSH_POSITION => ("PUSH_POSITION", 0),
            POP_POSITION => ("POP_POSITION", 0),
            UNION => ("UNION", 0),
            INTERSECTION => ("INTERSECTION", 0),
            DIFFERENCE => ("DIFFERENCE", 0),
            SMOOTH => ("SMOOTH_UNION", 1),
            OFFSET => ("OFFSET", 1),
            SHELL => ("SHELL", 1),
            SCALE => ("SCALE", 1),
            SCALE_DISTANCE => ("SCALE_DISTANCE", 1),
            CIRCLE => ("CIRCLE", 1),
            RECTANGLE => ("RECTANGLE_HALF_EXTENTS", 2),
            POLYGON => return format!("POLYGON {} vertices", op[1]),
            SKIP => {
                let leave = if op[2] == 1 {
                    ", leave its distance"
                } else {
                    ""
                };
                return format!("SKIP {} records when outside box{leave}", op[1]);
            }
            CENTRE => ("  CENTRE", 3),
            HALF_SIZE => ("  HALF_SIZE", 3),
            VERTEX => ("  VERTEX", 2),
            SLAB => ("SLAB", 1),
            EXTRUDE => ("EXTRUDE", 0),
            REVOLVE => ("REVOLVE", 0),
            _ => return "UNKNOWN".into(),
        };
        let mut text = name.to_owned();
        for i in 0..count {
            text.push(' ');
            text.push_str(&f32::from_bits(op[1 + i]).to_string());
        }
        text
    }
}

impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "{} records, {} bytes, stack depths {} position / {} distance",
            self.ops.len(),
            std::mem::size_of_val(self.ops.as_slice()),
            self.positions,
            self.distances
        )?;
        if let Some(b) = &self.bound {
            let ([x, y, z], [w, h, d]) = (b.centre, b.half);
            writeln!(f, "  bound = box at {x} {y} {z} half size {w} {h} {d}")?;
        }
        for p in &self.params {
            writeln!(f, "  {} = {} (default {})", p.name, p.value, p.default)?;
        }
        writeln!(f, "  PC  OPCODE   ARG0     ARG1     ARG2      DECODED")?;
        for (pc, op) in self.ops.iter().enumerate() {
            writeln!(
                f,
                "{pc:04}  {:08x} {:08x} {:08x} {:08x}  {}",
                op[0],
                op[1],
                op[2],
                op[3],
                decode(*op)
            )?;
        }
        Ok(())
    }
}

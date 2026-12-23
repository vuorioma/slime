//! Decode the exact records uploaded to the shader, including polygon data.
use super::*;
use std::fmt;

impl Program {
    fn slot(&self, index: usize) -> String {
        match self.runtime.params.get(index) {
            Some(p) => format!("${}", p.name),
            None => format!("%{index}"),
        }
    }

    fn decode(&self, op: Instruction) -> String {
        let (name, count) = match op[0] & 255 {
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
            VERTEX => ("  VERTEX", 2),
            SLAB => ("SLAB", 1),
            EXTRUDE => ("EXTRUDE", 0),
            REVOLVE => ("REVOLVE", 0),
            _ => return "UNKNOWN".into(),
        };
        let mut text = name.to_owned();
        for i in 0..count {
            text.push(' ');
            let word = op[1 + i];
            if op[0] & (256 << i) != 0 {
                text.push_str(&self.slot(word as usize));
            } else {
                text.push_str(&f32::from_bits(word).to_string());
            }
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
        for (i, p) in self.runtime.params.iter().enumerate() {
            let tag = if p.animated { "animated" } else { "default" };
            writeln!(f, "  %{i} = {} ({tag} {})", self.slot(i), p.default)?;
        }
        let operand = |s: &Scalar| match s.slot {
            Some(i) => self.slot(i),
            None => s.value.to_string(),
        };
        for (i, (op, a, b)) in self.runtime.calculations.iter().enumerate() {
            let slot = i + self.runtime.params.len();
            if matches!(op.as_str(), "sin" | "cos" | "sqrt" | "abs") {
                writeln!(f, "  %{slot} = ({op} {})", operand(a))?;
            } else {
                writeln!(f, "  %{slot} = ({op} {} {})", operand(a), operand(b))?;
            }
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
                self.decode(*op)
            )?;
        }
        Ok(())
    }
}

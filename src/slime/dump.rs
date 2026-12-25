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
                let [sign, margin] = [op[2], op[3]].map(f32::from_bits);
                let when = if sign < 0.0 {
                    "deeper than the surface is away".to_owned()
                } else if margin > 0.0 {
                    format!("nearer than the best distance and {margin}")
                } else {
                    "nearer than the best distance".to_owned()
                };
                return format!("SKIP {} records unless box is {when}", op[1]);
            }
            CENTRE => ("  CENTRE", 3),
            HALF_SIZE => ("  HALF_SIZE", 3),
            VERTEX if op[3] != 0 => ("  VERTEX", 3),
            VERTEX => ("  VERTEX", 2),
            SLAB if op[3] != 0 => ("SLAB", 3),
            SLAB => ("SLAB", 1),
            EXTRUDE if op[3] != 0 => ("EXTRUDE", 3),
            EXTRUDE => ("EXTRUDE", 0),
            REVOLVE => ("REVOLVE", 1),
            REVOLVED => ("REVOLVED", 0),
            REGION => {
                let fade = f32::from_bits(op[2]);
                return format!("REGION in the next {} records, fades over {fade}", op[1]);
            }
            PAINT if op[3] != 0 => {
                let [material, fade] = [op[1], op[2]].map(f32::from_bits);
                return format!("PAINT {material} in the region, fades over {fade}");
            }
            PAINT => ("PAINT", 1),
            ARRAY => {
                let which = if f32::from_bits(op[2]) > 0.5 {
                    "second nearest"
                } else {
                    "nearest"
                };
                return format!("ARRAY {} copies, the {which}", f32::from_bits(op[1]));
            }
            STEP => ("  STEP", 3),
            SEED => ("SEED", 1),
            CYLINDER => ("CYLINDER", 2),
            CONE => ("CONE", 3),
            TORUS => ("TORUS", 2),
            ELONGATE => ("ELONGATE", 3),
            STROKE => {
                let half = f32::from_bits(op[2]);
                return format!("STROKE {} vertices, half width {half}", op[1]);
            }
            SWEEP => {
                let closed = if op[2] == 1 { ", closed" } else { "" };
                return format!("SWEEP along {} points{closed}", op[1].div_ceil(2));
            }
            TAPERED => {
                let [gained, extent] = [op[2], op[3]].map(f32::from_bits);
                return format!(
                    "TAPERED along {} points, {gained} wider per unit, extent {extent}",
                    op[1].div_ceil(2)
                );
            }
            SIDE => ("  SIDE", 3),
            RING | RING_FLAT => {
                let [count, which, middle] = [1, 2, 3].map(|i| f32::from_bits(op[i]));
                let which = if which > 0.5 {
                    "second nearest"
                } else {
                    "nearest"
                };
                return format!("RING {count} copies, the {which}, middle at {middle}");
            }
            REFLECT => ("REFLECT", 3),
            MIRROR => ("MIRROR", 3),
            DISPLACE => {
                let [height, scale] = [op[2], op[3]].map(f32::from_bits);
                let raw = if op[1] & RAW != 0 { ", raw" } else { "" };
                let map = op[1] & !RAW;
                return format!("DISPLACE by map {map}, {height} high and {scale} wide{raw}");
            }
            CALM => ("CALM", 2),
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

/// A number to three decimals, without trailing zeros.
pub(super) fn short(x: f32) -> String {
    let text = format!("{x:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_owned()
}

fn triple(v: [f32; 3]) -> String {
    v.map(short).join(" ")
}

/// What a model came to: its size, its boxes and its parameters, a line each.
impl fmt::Display for Program {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "  program    {} records, {} bytes, stacks {} position / {} distance",
            self.ops.len(),
            std::mem::size_of_val(self.ops.as_slice()),
            self.positions,
            self.distances
        )?;
        let [min, max] = self.span.map(|corner| corner.map(short));
        writeln!(
            f,
            "  world box  x {} to {}, y {} to {}, z {} to {}",
            min[0], max[0], min[1], max[1], min[2], max[2]
        )?;
        if let Some(b) = &self.bound {
            write!(
                f,
                "  clip box   centre {}, half size {}",
                triple(b.centre),
                triple(b.half)
            )?;
            if b.turn != [0.0; 3] {
                write!(f, ", turned {}", triple(b.turn))?;
            }
            writeln!(f)?;
        }
        // The default material is always there and always the same.
        for (slot, m) in self.materials.iter().enumerate().skip(1) {
            let color = match (&m.color, &self.images[slot]) {
                (Color::Texture(path), Some(image)) => {
                    format!("texture {path}, {} x {}", image.width, image.height)
                }
                (Color::Texture(path), None) => format!("texture {path}"),
                (Color::Rgb(rgb), _) => format!("color {}", triple(*rgb)),
            };
            write!(
                f,
                "  material   {slot}: {color}, roughness {}, metallic {}",
                short(m.roughness),
                short(m.metallic)
            )?;
            if m.scale != 1.0 {
                write!(f, ", scale {}", short(m.scale))?;
            }
            if m.triplanar {
                write!(f, ", triplanar")?;
            }
            if m.emission != [0.0; 3] {
                write!(f, ", emission {}", triple(m.emission))?;
            }
            writeln!(f)?;
        }
        if !self.cards.is_empty() {
            writeln!(
                f,
                "  cards      {} of {} images",
                self.cards.len(),
                self.card_images.len()
            )?;
        }
        for p in &self.params {
            writeln!(
                f,
                "  parameter  {} = {} (default {})",
                p.name, p.value, p.default
            )?;
        }
        Ok(())
    }
}

/// The records as the shader gets them, one a line.
pub struct Listing<'a>(&'a Program);

impl Program {
    pub fn listing(&self) -> Listing<'_> {
        Listing(self)
    }
}

impl fmt::Display for Listing<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "  PC  OPCODE   ARG0     ARG1     ARG2      DECODED")?;
        for (pc, op) in self.0.ops.iter().enumerate() {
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

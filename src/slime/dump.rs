//! Decode the exact records uploaded to the shader, including polygon data.
use super::*;
use std::fmt;

/// One instruction, without the data that follows it.
fn decode(op: &Instruction) -> String {
    let word = Word(op[0]);
    let mut text = named(op);
    let mut add = |more: &str| {
        text.push_str(", ");
        text.push_str(more);
    };
    for (has, name) in [
        (word.pushes(), "push"),
        (word.positioned(), "position"),
        (word.rotated(), "rotation"),
    ] {
        if has {
            add(name);
        }
    }
    if let Some(material) = word.material() {
        add(&format!("material {material}"));
    }
    match word.combines() {
        Some(UNION) => add("union"),
        Some(INTERSECTION) => add("intersection"),
        Some(_) => add("difference"),
        None => {}
    }
    if word.pops() {
        add("pop");
    }
    text
}

/// The name of an instruction and its own numbers.
fn named(op: &Instruction) -> String {
    let word = Word(op[0]);
    let [a, b, c] = [1, 2, 3].map(|i| f32::from_bits(op[i]));
    let copy = if b > 0.5 { "second nearest" } else { "nearest" };
    let (name, count) = match word.number() {
        BOX => ("BOX", 3),
        SPHERE if op[2] != 0 => ("SPHERE", 2),
        SPHERE => ("SPHERE", 1),
        CYLINDER if op[3] != 0 => ("CYLINDER", 3),
        CYLINDER => ("CYLINDER", 2),
        CONE => ("CONE", 3),
        TORUS => ("TORUS", 2),
        CIRCLE => ("CIRCLE", 1),
        RECTANGLE if op[3] != 0 => ("RECTANGLE", 3),
        RECTANGLE => ("RECTANGLE", 2),
        POLYGON => return format!("POLYGON {} corners", op[1]),
        STROKE => return format!("STROKE {} corners, half width {b}", op[1]),
        SLAB if op[3] != 0 => ("SLAB", 3),
        SLAB => ("SLAB", 1),
        EXTRUDE if op[3] != 0 => ("EXTRUDE", 3),
        EXTRUDE => ("EXTRUDE", 0),
        REVOLVE => ("REVOLVE", 1),
        REVOLVED => ("REVOLVED", 0),
        SWEEP => {
            let closed = if op[2] == 1 { ", closed" } else { "" };
            return format!("SWEEP along {} points{closed}", op[1].div_ceil(2));
        }
        TAPERED => {
            return format!(
                "TAPERED along {} points, {b} wide at the end, extent {c}",
                op[1].div_ceil(2)
            )
        }
        MOVE => ("MOVE", 3),
        SCALE => ("SCALE", 1),
        ELONGATE => ("ELONGATE", 3),
        REFLECT => ("REFLECT", 3),
        MIRROR => ("MIRROR", 3),
        ARRAY => return format!("ARRAY {a} copies, the {copy}"),
        RING | RING_FLAT => return format!("RING {a} copies, the {copy}, middle at {c}"),
        OFFSET if op[2] == 1 => return format!("OFFSET {a} to both sides"),
        OFFSET => ("OFFSET", 1),
        SCALE_DISTANCE => ("SCALE_DISTANCE", 1),
        DISPLACE => {
            let raw = if op[1] & RAW != 0 { ", raw" } else { "" };
            let map = op[1] & !RAW;
            return format!("DISPLACE by map {map}, {b} high and {c} wide{raw}");
        }
        CALM => ("CALM", 2),
        SMOOTH => {
            let what = match (b < 0.0, c < 0.0) {
                (false, _) => "union",
                (true, true) => "intersection",
                (true, false) => "difference",
            };
            let how = if a < 0.0 { " with a bevel" } else { "" };
            return format!("SMOOTH {what}{how}, {} wide", a.abs());
        }
        CHAMFER_BOX => ("CHAMFER_BOX", 3),
        CHAMFER_CONE => ("CHAMFER_CONE", 3),
        TRIM => {
            let how = if a < 0.0 { "cut off" } else { "round" };
            return format!("TRIM {how} by {}", a.abs());
        }
        MORPH => ("MORPH", 1),
        WIRE => return format!("WIRE of {} arcs", op[1] / 2),
        SEED => ("SEED", 1),
        REGION => return format!("REGION in the next {} records, fades over {b}", op[1]),
        SKIP_ADD => {
            let more = if a > 0.0 {
                format!(" and {a}")
            } else {
                String::new()
            };
            let when = format!("nearer than the best distance{more}");
            return format!("SKIP_ADD {} records unless box is {when}", word.jump());
        }
        SKIP_CUT => {
            let less = if a > 0.0 {
                format!(" less {a}")
            } else {
                String::new()
            };
            let when = format!("deeper than the surface is away{less}");
            return format!("SKIP_CUT {} records unless box is {when}", word.jump());
        }
        NOTHING if ends_region(op) => return format!("NOTHING, region fades over {a}"),
        NOTHING => ("NOTHING", 0),
        _ => return "UNKNOWN".into(),
    };
    let numbers = [a, b, c].into_iter().take(count);
    numbers.fold(name.to_owned(), |text, x| format!("{text} {x}"))
}

/// The records of data that follow an instruction, one text each.
fn data(op: &Instruction, records: &[Instruction]) -> Vec<String> {
    let word = Word(op[0]);
    let numbers = |name: &str, record: &Instruction, count: usize| {
        let numbers = record.iter().take(count).map(|x| f32::from_bits(*x));
        numbers.fold(format!("  {name}"), |text, x| format!("{text} {x}"))
    };
    let placed = word.positioned() as usize;
    let own = placed + word.rotated() as usize;
    let one = |(i, record): (usize, &Instruction)| match word.number() {
        SKIP_ADD | SKIP_CUT => {
            let [x, y, z] = [op[2], op[3], record[0]].map(f32::from_bits);
            let [_, a, b, c] = record.map(f32::from_bits);
            format!("  centre {x} {y} {z}, half size {a} {b} {c}")
        }
        _ if i < placed => numbers("position", record, 3),
        _ if i < own => numbers("rotation", record, 4),
        // With arcs there is a record for each corner.
        POLYGON | STROKE if corners(op) == op[1] as usize => numbers("corner", record, 3),
        POLYGON | STROKE if 2 * (i - own) + 1 == op[1] as usize => numbers("corner", record, 2),
        POLYGON | STROKE => numbers("corners", record, 4),
        ARRAY => numbers("step", record, 3),
        WIRE if (i - own).is_multiple_of(2) => numbers("point and radius", record, 4),
        WIRE => numbers("arc and how fast the radius grows", record, 4),
        TRIM if i == 2 => {
            let [below, above, ..] = record.map(f32::from_bits);
            format!("  first end up to {below} along the path, last end from {above}")
        }
        TRIM => numbers(["plane of the first end", "plane of the last end"][i], record, 4),
        _ if i % 2 == 0 => numbers("point", record, 3),
        _ => numbers("side", record, 3),
    };
    records.iter().enumerate().map(one).collect()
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
            if let Some(path) = &m.orm {
                write!(f, ", orm {path}")?;
            }
            if m.scale != 1.0 {
                write!(f, ", scale {}", short(m.scale))?;
            }
            if m.offset != [0.0; 2] {
                write!(f, ", offset {} {}", short(m.offset[0]), short(m.offset[1]))?;
            }
            if m.triplanar {
                write!(f, ", triplanar")?;
            }
            if m.transmission != 0.0 {
                write!(f, ", transmission {}, ior {}", m.transmission, m.ior)?;
            }
            if m.emission != [0.0; 3] {
                write!(f, ", emission {}", triple(m.emission))?;
            }
            if let Some(density) = m.density {
                write!(f, ", a volume, density {}", short(density))?;
            }
            if let Some(fields) = &m.fields {
                let (steps, leaves) = (fields.steps.len(), fields.leaves.len());
                write!(f, ", worked out in {steps} steps from {leaves} others")?;
            }
            writeln!(f)?;
        }
        if let Some(volumes) = &self.volumes {
            writeln!(f, "  volumes    {} records besides", volumes.ops.len())?;
        }
        if !self.cards.is_empty() {
            writeln!(
                f,
                "  cards      {} of {} images",
                self.cards.len(),
                self.card_images.len()
            )?;
        }
        for path in &self.missing {
            writeln!(f, "  missing    {path}")?;
        }
        for p in &self.params {
            writeln!(
                f,
                "  parameter  {} = {} (default {})",
                p.name,
                p.text(p.value),
                p.text(p.default)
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
        writeln!(f, "  PC  WORD0    WORD1    WORD2    WORD3     DECODED")?;
        for (at, op) in instructions(&self.0.ops) {
            let records = &self.0.ops[at..at + length(op)];
            let texts = std::iter::once(decode(op)).chain(data(op, &records[1..]));
            for ((pc, [a, b, c, d]), text) in (at..).zip(records).zip(texts) {
                writeln!(f, "{pc:04}  {a:08x} {b:08x} {c:08x} {d:08x}  {text}")?;
            }
        }
        Ok(())
    }
}

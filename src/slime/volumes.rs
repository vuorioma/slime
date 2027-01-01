//! Volumes: solids that are filled with smoke, fire or fog instead of having a surface.
//! They are taken out of the model here, so that nothing that looks for surfaces sees
//! them, and the renderer sends light through them by records of their own.
use super::*;

/// What the renderer reads of the volumes of a model.
#[derive(Debug, Clone)]
pub struct Volumes {
    /// The records of the shapes that they fill.
    pub ops: Vec<Instruction>,
    pub bound: Aabb,
    /// No place in any of them is denser than this.
    most: f32,
    /// The material of all of them, if there is only one.
    sole: Option<usize>,
    /// Each material and a box around what it fills.
    parts: Vec<(usize, Aabb)>,
    /// Boxes around those that glow.
    pub lamps: Vec<[[f32; 4]; 4]>,
}

/// Parts a shape into its solids and what is filled with a volume.
pub(super) fn part(shape: &Shape, materials: &[Material]) -> Result<[Option<Shape>; 2]> {
    if materials.iter().all(|m| m.density.is_none()) {
        return Ok([Some(shape.clone()), None]);
    }
    let filled = materials.iter().map(|m| m.density.is_some()).collect();
    glass::part_by(shape, filled)?.ok_or_else(|| {
        "a volume has no surface, so it cannot share a shape with a solid: not in a smooth union, \
         as a cutter, or as the paint of a :region. Paint the whole shape with the volume, \
         and use union to put it beside solids"
            .into()
    })
}

/// The materials that these records paint with.
pub(super) fn slots(ops: &[Instruction]) -> impl Iterator<Item = usize> + '_ {
    instructions(ops).filter_map(|(_, op)| Word(op[0]).material().map(|slot| slot as usize))
}

/// How dense volumes can be in each cell of a grid over them.
pub struct Densest {
    pub low: [f32; 3],
    pub cell: f32,
    pub counts: [u32; 3],
    pub most: Vec<f32>,
}

/// About how many cells that grid has.
const CELLS: f32 = 8192.0;

/// The materials in a shape, each with a box around what it can fill. `paint` is that of what
/// has none of its own.
fn fills(shape: &Shape, at: &Placement, paint: usize, found: &mut Vec<(usize, Aabb)>) -> Result<()> {
    match &shape.kind {
        Kind::Modifier(op, s) if op[0] == PAINT => {
            return fills(s, at, f32::from_bits(op[1]) as usize, found);
        }
        Kind::Fold(op, shapes) if op[0] == UNION => {
            return shapes.iter().try_for_each(|s| fills(s, at, paint, found));
        }
        Kind::Transform(op, s) => {
            if let Some(at) = at.under(op) {
                return fills(s, &at, paint, found);
            }
        }
        _ => {}
    }
    let (middle, half) = (at.direction(shape.bound.centre()), at.reach(shape.bound.half()));
    let bound = Aabb {
        min: [0, 1, 2].map(|i| middle[i] + at.t[i] - half[i]),
        max: [0, 1, 2].map(|i| middle[i] + at.t[i] + half[i]),
    };
    found.push((paint, bound));
    found.extend(slots(&shape.program()?).map(|slot| (slot, bound)));
    Ok(())
}

impl Volumes {
    /// How dense they can be in each part of the box around them, and never less than they are.
    pub fn densest(&self, materials: &[Material]) -> Densest {
        let deepest = self.bound.half().into_iter().fold(f32::INFINITY, f32::min);
        let sides = self.bound.half().map(|half| 2.0 * half);
        let longest = sides.into_iter().fold(1e-6, f32::max);
        let sides = sides.map(|side| side.max(1e-2 * longest));
        let cell = (sides.iter().product::<f32>() / CELLS).cbrt();
        let counts = sides.map(|side| (side / cell).ceil().clamp(1.0, 1024.0) as u32);
        let low = self.bound.min;
        let [w, h, d] = counts;
        let most = (0..w * h * d).map(|i| {
            let at = [i % w, i / w % h, i / (w * h)];
            // A little more on each side, for the rounding.
            let (min, max) = (
                [0, 1, 2].map(|k| low[k] + (at[k] as f32 - 0.01) * cell),
                [0, 1, 2].map(|k| low[k] + (at[k] as f32 + 1.01) * cell),
            );
            let mut most = 0.0f32;
            for (slot, bound) in &self.parts {
                if (0..3).any(|k| min[k] > bound.max[k] || max[k] < bound.min[k]) {
                    continue;
                }
                let material = &materials[*slot];
                let here = Aabb { min, max };
                let own = match &material.fields {
                    Some(fields) => fields.most_in(&here, deepest).0,
                    None => material.density.unwrap_or(0.0),
                };
                most = if own.is_nan() { self.most } else { most.max(own) };
            }
            1.0001 * most.min(self.most)
        });
        let most = most.collect();
        Densest { low, cell, counts, most }
    }

    /// Also writes into the materials how dense and how bright they are at most, for those
    /// that differ from place to place.
    pub(super) fn new(shape: &Shape, materials: &mut [Material]) -> Result<Self> {
        let ops = shape.program()?;
        stack_depths(&ops)?;
        let mut used: Vec<usize> = slots(&ops).collect();
        used.sort_unstable();
        used.dedup();
        let mut most = 0.0f32;
        for slot in &used {
            let material = &mut materials[*slot];
            if let Some(fields) = &material.fields {
                let (density, emission) = fields.most(&shape.bound);
                (material.density, material.emission) = (Some(density), emission);
            }
            most = most.max(material.density.unwrap_or(0.0));
        }
        if !most.is_finite() {
            return Err("the :density of a volume has no upper limit, because it divides by \
                        something that can be 0. Put a min around it"
                .into());
        }
        let mut parts = Vec::new();
        fills(shape, &Placement::WORLD, 0, &mut parts)?;
        parts.sort_by_key(|(slot, _)| *slot);
        parts.dedup_by(|a, b| a.0 == b.0 && a.1.min == b.1.min && a.1.max == b.1.max);
        parts.retain(|(slot, _)| materials[*slot].density.is_some());
        Ok(Self {
            parts,
            lamps: lamps::find(shape, materials),
            ops,
            bound: shape.bound,
            most,
            sole: (used.len() == 1).then(|| used[0]),
        })
    }

    /// The records of the solids with those of the volumes after them, and three more at the
    /// end that volume.wgsl finds them by: the middle of a box around them and their first
    /// record, half its size and the greatest density, and their material or -1.
    pub fn after(&self, solids: &[Instruction]) -> Vec<Instruction> {
        let mut all = Vec::with_capacity(solids.len() + self.ops.len() + 3);
        all.extend_from_slice(solids);
        all.extend_from_slice(&self.ops);
        let [x, y, z] = self.bound.centre().map(f32::to_bits);
        all.push([x, y, z, solids.len() as u32]);
        let [x, y, z] = self.bound.half().map(|h| (h * 1.001 + 1e-4).to_bits());
        all.push([x, y, z, self.most.to_bits()]);
        let sole = self.sole.map_or(-1.0, |slot| slot as f32);
        all.push([sole.to_bits(), 0, 0, 0]);
        all
    }

    /// About how many records it takes to draw a pixel of them in the Fast view, which looks
    /// at them in many places. Steps of the materials count as records.
    pub fn work(&self, materials: &[Material]) -> usize {
        let steps = |m: &Material| m.fields.as_ref().map_or(0, |fields| fields.work());
        let paint = materials.iter().filter(|m| m.density.is_some()).map(steps).max();
        20 * (self.ops.len() + paint.unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn built(shape: &str) -> Result<Program> {
        let source = format!(
            "(def smoke (volume :density 3)) (def wall (material :color [1 0 0]))
             (def glow (volume :density 2 :emission [1 0 0])) (defn f [] {shape})"
        );
        encode_with(&source, "f", &[], Path::new(""))
    }

    #[test]
    fn volumes_are_parted_from_the_solids() {
        assert!(built("(paint wall (box))").unwrap().volumes.is_none());
        let both = built("(union (paint wall (box)) (paint smoke (translate [5 0 0] (sphere))))");
        let both = both.unwrap();
        let volumes = both.volumes.as_ref().unwrap();
        assert_eq!((volumes.most, volumes.sole.is_some()), (3.0, true));
        let filled = |ops: &[Instruction]| {
            let kinds = slots(ops).map(|slot| both.materials[slot].density.is_some());
            kinds.collect::<Vec<_>>()
        };
        assert_eq!((filled(&both.ops), filled(&volumes.ops)), (vec![false], vec![true]));
        // The camera looks at all of it, and the mesh is only of the solids.
        let far = both.bound.unwrap();
        assert!(far.centre[0] + far.half[0] > 5.5 && both.span[1][0] < 1.0);
        let all = volumes.after(&both.ops);
        assert_eq!(all[all.len() - 3][3] as usize, both.ops.len());
    }

    #[test]
    fn a_volume_shares_no_shape_with_a_solid() {
        for wrong in [
            "(union :smooth 0.1 (paint wall (sphere)) (paint smoke (box)))",
            "(difference (paint wall (box)) (paint smoke (sphere)))",
            "(paint smoke :region (box :size 0.5) (paint wall (sphere)))",
        ] {
            let e = built(wrong).unwrap_err();
            assert!(e.contains("volume has no surface"), "{wrong}: {e}");
        }
        for right in [
            "(paint smoke (difference (box) (sphere :radius 0.5)))",
            "(paint smoke (union :smooth 0.2 (box) (sphere :radius 0.9)))",
            "(union :smooth 0.2 (paint smoke (box)) (paint glow (sphere :radius 0.9)))",
        ] {
            assert!(built(right).unwrap().volumes.is_some(), "{right}");
        }
    }

    #[test]
    fn the_greatest_density_is_never_less_than_any() {
        let most = |density: &str| {
            let program = built(&format!("(paint (volume :density {density}) (sphere :radius 2))"))?;
            Ok::<_, String>(program.volumes.unwrap().most)
        };
        assert_eq!(most("(* 4 (noise 1))").unwrap(), 4.0);
        assert_eq!(most("(* 15 (interpolate [[0 0] [0.2 1]] depth))").unwrap(), 15.0);
        // As deep as it can be in a ball of 2.
        assert!((most("depth").unwrap() - 2.0).abs() < 0.01);
        assert!((most("(- 1 (pick position 1))").unwrap() - 3.0).abs() < 0.01);
        assert!(most("(/ 1 depth)").unwrap_err().contains("upper limit"));
        let mixed = "(interpolate [[0 smoke] [1 (volume :density 7)]] (noise 1))";
        let program = built(&format!("(paint {mixed} (sphere))")).unwrap();
        assert_eq!(program.volumes.unwrap().most, 7.0);
    }

    #[test]
    fn a_cell_is_as_dense_as_what_is_in_it() {
        let shape = "(union (paint smoke (translate [-5 0 0] (sphere)))
            (paint (volume :density (* 2 (+ 5 (pick position 0)))) (translate [0 0 0] (rotate [0 1 0] (box))))
            (union :smooth 0.5 (paint glow (translate [5 0 0] (sphere))) (paint smoke (translate [6 0 0] (sphere)))))";
        let program = built(shape).unwrap();
        let grid = program.volumes.as_ref().unwrap().densest(&program.materials);
        let at = |p: [f32; 3]| {
            let [x, y, z] = [0, 1, 2].map(|i| ((p[i] - grid.low[i]) / grid.cell) as usize);
            let [w, h, _] = grid.counts.map(|count| count as usize);
            grid.most[x + w * (y + h * z)]
        };
        assert!((at([-5.0, 0.0, 0.0]) - 3.0).abs() < 0.01);
        assert_eq!(at([-2.5, 0.0, 0.0]), 0.0);
        // Never less than it is, and not much more.
        let here = at([0.1, 0.0, 0.0]);
        assert!(here >= 10.2 && here < 10.2 + 2.2 * grid.cell, "{here}");
        // In a smooth union either can be anywhere.
        assert!((at([5.0, 0.0, 0.0]) - 3.0).abs() < 0.01);
    }

    #[test]
    fn what_glows_is_a_lamp() {
        let lamps = |shape: &str| {
            let mut program = built(shape).unwrap();
            program.light().unwrap();
            program.lamps.len()
        };
        assert_eq!(lamps("(paint smoke (sphere))"), 0);
        assert_eq!(lamps("(union (box) (paint glow (translate [3 0 0] (sphere))))"), 1);
        let fire = "(volume :emission [(* 5 (noise 1)) 0 0])";
        assert_eq!(lamps(&format!("(paint {fire} (sphere))")), 1);
    }
}

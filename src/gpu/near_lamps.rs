//! Which lamps matter where: a grid over the model with a short list for each cell. A
//! place then aims at a few lamps near it, and not at all of them. A lamp that is too far,
//! too small or too dim beside the others is in no list. It still glows, and the paths
//! that find it by chance count all of its light.
use crate::slime::Program;

type Record = [[f32; 4]; 4];

/// The most lamps in a list, as in path.wgsl.
const MOST_NEAR: usize = 12;
/// About how many cells there are.
const CELLS: f32 = 4096.0;
/// A lamp that gives less light than this part of what the strongest one there does is left out.
const FAINT: f32 = 0.01;

/// The buffer that path.wgsl reads: where the grid is, the lists of its cells, and the
/// lamps, each as large as a lamp is.
pub(super) fn listed(program: &Program) -> Vec<Record> {
    let [mut low, mut high] = program.span;
    if let Some(volumes) = &program.volumes {
        low = [0, 1, 2].map(|i| low[i].min(volumes.bound.min[i]));
        high = [0, 1, 2].map(|i| high[i].max(volumes.bound.max[i]));
    }
    lists(&program.lamps, low, high)
}

fn lists(lamps: &[Record], mut low: [f32; 3], mut high: [f32; 3]) -> Vec<Record> {
    let sides = [0, 1, 2].map(|i| high[i] - low[i]);
    if !sides.iter().all(|side| side.is_finite() && *side >= 0.0) {
        // A model without an end has one list.
        (low, high) = ([0.0; 3], [0.0; 3]);
    }
    let longest = (0..3).map(|i| high[i] - low[i]).fold(1e-3, f32::max);
    let sides = [0, 1, 2].map(|i| (high[i] - low[i]).max(1e-2 * longest));
    let cell = (sides.iter().product::<f32>() / CELLS).cbrt();
    let counts = sides.map(|side| (side / cell).ceil().clamp(1.0, 256.0) as usize);
    let [w, h, d] = counts;
    let first = 1 + w * h * d;
    let mut all = Vec::with_capacity(first + lamps.len());
    let [x, y, z] = counts.map(|count| count as f32);
    all.push([[low[0], low[1], low[2], cell], [x, y, z, 0.0], [0.0; 4], [0.0; 4]]);
    let mut strengths = Vec::with_capacity(lamps.len());
    for i in 0..w * h * d {
        let at = [i % w, i / w % h, i / (w * h)];
        let middle = [0, 1, 2].map(|k| low[k] + (at[k] as f32 + 0.5) * cell);
        strengths.clear();
        let strengths_here = lamps.iter().enumerate().map(|(i, lamp)| (strength(lamp, middle, cell), i));
        strengths.extend(strengths_here);
        strengths.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        let least = FAINT * strengths.first().map_or(0.0, |(strongest, _)| *strongest);
        let mut list = [0.0; 16];
        let kept = strengths.iter().take(MOST_NEAR).take_while(|(strength, _)| *strength >= least);
        for (_, lamp) in kept {
            list[0] += 1.0;
            list[list[0] as usize] = (first + lamp) as f32;
        }
        all.push(std::array::from_fn(|row| std::array::from_fn(|k| list[4 * row + k])));
    }
    all.extend(lamps);
    all
}

/// How strong a lamp is in a cell. It counts as no nearer than half a cell, so that a
/// small one does not push the others out just because it is there.
fn strength(lamp: &Record, middle: [f32; 3], cell: f32) -> f32 {
    let [[x, y, z, power], sides @ ..] = lamp;
    let from = [middle[0] - x, middle[1] - y, middle[2] - z];
    let (mut gap, mut size) = (0.0, 0.0);
    for [x, y, z, half] in sides {
        let along = (from[0] * x + from[1] * y + from[2] * z).abs();
        gap += (along - half).max(0.0).powi(2);
        size += half * half;
    }
    // From the nearest corner of the cell.
    let gap = (gap.sqrt() - 0.87 * cell).max(0.0);
    power / (gap * gap + size + 0.25 * cell * cell)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lamp(at: [f32; 3], half: f32, power: f32) -> Record {
        let [x, y, z] = at;
        [[x, y, z, power], [1.0, 0.0, 0.0, half], [0.0, 1.0, 0.0, half], [0.0, 0.0, 1.0, half]]
    }

    fn at(all: &[Record], p: [f32; 3]) -> Vec<usize> {
        let [[x, y, z, cell], [w, h, _, _], ..] = all[0];
        let [i, j, k] = [(p[0] - x) / cell, (p[1] - y) / cell, (p[2] - z) / cell].map(f32::floor);
        let list = all[1 + (i + w * (j + h * k)) as usize].concat();
        let first = 1 + all[0][1][..3].iter().product::<f32>() as usize;
        list[1..=list[0] as usize].iter().map(|n| *n as usize - first).collect()
    }

    #[test]
    fn each_place_has_the_lamps_that_matter_there() {
        // Two strong ones far apart, a bubble beside the first, and another by itself.
        let lamps = [
            lamp([0.0, 0.0, 0.0], 0.5, 1.0),
            lamp([100.0, 0.0, 0.0], 0.5, 1.0),
            lamp([1.0, 1.0, 0.0], 0.01, 0.0003),
        ];
        let all = lists(&lamps, [-2.0; 3], [102.0, 2.0, 2.0]);
        assert_eq!(at(&all, [1.0, 1.0, 0.1]), [0]);
        assert_eq!(at(&all, [99.0, 1.0, 0.1]), [1]);
        let mut middle = at(&all, [50.0, 0.0, 0.0]);
        middle.sort();
        assert_eq!(middle, [0, 1]);
        // One that is alone matters, however dim it is.
        let alone = lists(&lamps[2..], [-2.0; 3], [2.0; 3]);
        assert_eq!(at(&alone, [-1.0, 0.0, 0.0]), [0]);
        let many: Vec<_> = (0..200).map(|i| lamp([0.0, 0.0, i as f32 * 0.01], 0.1, 1.0)).collect();
        assert_eq!(at(&lists(&many, [-2.0; 3], [2.0; 3]), [1.0; 3]).len(), MOST_NEAR);
    }
}

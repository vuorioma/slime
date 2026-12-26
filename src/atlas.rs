//! Gives every part of a mesh a place of its own in one texture, for what is
//! baked into it. The texture coordinates of the materials overlap, so they
//! cannot be used for that.
//!
//! The triangles are gathered into charts: connected parts that face about
//! the same way, laid flat, and packed.
use crate::mesh::Mesh;
use crate::progress::Progress;
use std::collections::HashSet;

type V2 = [f32; 2];
type V3 = [f32; 3];

/// How much a chart may bend: the cosine of the angle between a triangle and
/// the one that the chart started with.
const BEND: f32 = 0.7;
/// Free texels around a chart, so that no other shines through at its rim.
const GUTTER: u32 = 2;
/// The sides that the texture can be asked to have, in texels.
pub const SIDES: std::ops::RangeInclusive<u32> = 256..=8192;

/// A texel that lies on the mesh, or right beside its chart.
pub struct Texel {
    pub at: [u32; 2],
    /// The triangle it is on, and how much of its first two corners it has.
    triangle: u32,
    parts: [f32; 2],
}

pub struct Atlas {
    pub size: [u32; 2],
    /// How wide a texel is on the surface.
    pub texel: f32,
    /// The mesh, with the vertices between two charts doubled.
    pub mesh: Mesh,
    /// One per vertex: its place in the texture, in texels.
    pub places: Vec<V2>,
    pub texels: Vec<Texel>,
}

impl Atlas {
    /// The corners around a texel, and how much of each it has.
    pub fn corners(&self, texel: &Texel) -> [(usize, f32); 3] {
        let first = texel.triangle as usize * 3;
        let [a, b] = texel.parts;
        [(0, a), (1, b), (2, 1.0 - a - b)]
            .map(|(k, part)| (self.mesh.indices[first + k] as usize, part))
    }
    fn mix(&self, texel: &Texel, values: &[V3]) -> V3 {
        let corners = self.corners(texel);
        [0, 1, 2].map(|k| corners.iter().map(|(i, part)| values[*i][k] * part).sum())
    }
    pub fn position(&self, texel: &Texel) -> V3 {
        self.mix(texel, &self.mesh.positions)
    }
    pub fn normal(&self, texel: &Texel) -> V3 {
        unit(self.mix(texel, &self.mesh.normals))
    }
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V3) -> V3 {
    let size = dot(a, a).sqrt();
    if size > 0.0 {
        a.map(|x| x / size)
    } else {
        a
    }
}

/// How much of each corner the point of the triangle nearest to p has, and
/// the square of its distance: 0 inside.
fn nearest(p: V2, [a, b, c]: [V2; 3]) -> ([f32; 3], f32) {
    let turn = |a: V2, b: V2, p: V2| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    let area = turn(a, b, c);
    if area.abs() > 1e-12 {
        let parts = [
            turn(b, c, p) / area,
            turn(c, a, p) / area,
            turn(a, b, p) / area,
        ];
        if parts.iter().all(|x| *x >= 0.0) {
            return (parts, 0.0);
        }
    }
    let corners = [a, b, c];
    let mut best = ([1.0, 0.0, 0.0], f32::MAX);
    for i in 0..3 {
        let j = (i + 1) % 3;
        let (from, to) = (corners[i], corners[j]);
        let edge = [to[0] - from[0], to[1] - from[1]];
        let offset = [p[0] - from[0], p[1] - from[1]];
        let size = edge[0] * edge[0] + edge[1] * edge[1];
        let along = if size > 0.0 {
            ((offset[0] * edge[0] + offset[1] * edge[1]) / size).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let away = (offset[0] - edge[0] * along).powi(2) + (offset[1] - edge[1] * along).powi(2);
        if away < best.1 {
            let mut parts = [0.0; 3];
            parts[i] = 1.0 - along;
            parts[j] += along;
            best = (parts, away);
        }
    }
    best
}

/// The whole numbers from a little before the lowest to a little after the
/// highest.
fn covered(values: [f32; 3], margin: f32) -> std::ops::RangeInclusive<i32> {
    let low = values.iter().copied().fold(f32::MAX, f32::min);
    let high = values.iter().copied().fold(f32::MIN, f32::max);
    (low - margin).floor() as i32..=(high + margin).ceil() as i32
}

/// Triangles laid flat. The corners are in units of length, from 0 up.
struct Chart {
    triangles: Vec<(u32, [V2; 3])>,
    size: V2,
}

impl Chart {
    /// Smaller than a texel, so that it gets one with a single value and
    /// needs no gutter.
    fn tiny(&self, texel: f32) -> bool {
        self.size[0] < texel && self.size[1] < texel
    }
    /// How many texels it takes each way.
    fn sides(&self, texel: f32) -> [u32; 2] {
        if self.tiny(texel) {
            return [1; 2];
        }
        self.size
            .map(|side| (side / texel).ceil().min(1e6) as u32 + 1 + 2 * GUTTER)
    }
}

/// Gathers the triangles into charts in which no two cover the same place,
/// looked at in steps of `step`. Fails if `progress` stops it.
fn charts(progress: &Progress, mesh: &Mesh, step: f32) -> Result<Vec<Chart>, String> {
    let triangles = mesh.indices.as_chunks::<3>().0;
    let at = |t: usize| triangles[t].map(|i| mesh.positions[i as usize]);
    let areas: Vec<V3> = (0..triangles.len())
        .map(|t| {
            let [a, b, c] = at(t);
            cross(sub(b, a), sub(c, a))
        })
        .collect();
    let size = |t: usize| dot(areas[t], areas[t]);
    // The triangles beside each one.
    let mut edges = Vec::with_capacity(triangles.len() * 3);
    for (t, [a, b, c]) in triangles.iter().enumerate() {
        for (p, q) in [(a, b), (b, c), (c, a)] {
            edges.push((*p.min(q), *p.max(q), t as u32));
        }
    }
    edges.sort_unstable();
    let mut beside = vec![Vec::new(); triangles.len()];
    for same in edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        for (_, _, s) in same {
            beside[*s as usize].extend(same.iter().map(|e| e.2).filter(|t| t != s));
        }
    }

    let mut order: Vec<usize> = (0..triangles.len()).collect();
    order.sort_by(|a, b| size(*b).total_cmp(&size(*a)));
    let mut taken = vec![false; triangles.len()];
    let mut charts = Vec::new();
    for (n, seed) in order.into_iter().enumerate() {
        if n % 1024 == 0 {
            progress.reached(n as f32 / triangles.len() as f32)?;
        }
        if taken[seed] {
            continue;
        }
        let facing = unit(areas[seed]);
        // Along the seed's longest edge, which makes a long part lie level.
        let [a, b, c] = at(seed);
        let longest = [sub(b, a), sub(c, b), sub(a, c)]
            .into_iter()
            .max_by(|a, b| dot(*a, *a).total_cmp(&dot(*b, *b)))
            .unwrap();
        let x = unit(longest);
        let y = cross(facing, x);
        let flat = |t: usize| at(t).map(|p| [dot(p, x), dot(p, y)]);
        let mut chart: Vec<(u32, [V2; 3])> = Vec::new();
        // What a bent chart covers. A flat one cannot cover itself.
        let mut seen: HashSet<[i32; 2]> = HashSet::new();
        let mut bent = false;
        let steps = |corners: [V2; 3]| {
            let corners = corners.map(|p| p.map(|x| x / step));
            let rows = covered(corners.map(|p| p[1]), 0.0);
            let columns = covered(corners.map(|p| p[0]), 0.0);
            let mut inside = Vec::new();
            for row in rows {
                for column in columns.clone() {
                    let (parts, away) = nearest([column as f32, row as f32], corners);
                    // Not on an edge, which two triangles share.
                    if away == 0.0 && parts.iter().all(|x| *x > 1e-3) {
                        inside.push([column, row]);
                    }
                }
            }
            inside
        };
        let mut next = std::collections::VecDeque::from([seed]);
        taken[seed] = true;
        while let Some(t) = next.pop_front() {
            let corners = flat(t);
            let along = dot(unit(areas[t]), facing);
            if t != seed && size(t) > 0.0 {
                if along < BEND {
                    taken[t] = false;
                    continue;
                }
                if !bent && along < 0.99999 {
                    bent = true;
                    seen.extend(chart.iter().flat_map(|(_, corners)| steps(*corners)));
                }
                if bent {
                    let inside = steps(corners);
                    if inside.iter().any(|place| seen.contains(place)) {
                        taken[t] = false;
                        continue;
                    }
                    seen.extend(inside);
                }
            }
            chart.push((t as u32, corners));
            for other in &beside[t] {
                if !taken[*other as usize] {
                    taken[*other as usize] = true;
                    next.push_back(*other as usize);
                }
            }
        }
        let corners = || chart.iter().flat_map(|(_, corners)| corners);
        let low = [0, 1].map(|i| corners().map(|p| p[i]).fold(f32::MAX, f32::min));
        let high = [0, 1].map(|i| corners().map(|p| p[i]).fold(f32::MIN, f32::max));
        let size = [high[0] - low[0], high[1] - low[1]];
        // Lying down, so that rows of charts are filled well.
        let up = size[1] > size[0];
        for p in chart.iter_mut().flat_map(|(_, corners)| corners) {
            *p = [p[0] - low[0], p[1] - low[1]];
            if up {
                p.swap(0, 1);
            }
        }
        let size = if up { [size[1], size[0]] } else { size };
        charts.push(Chart {
            triangles: chart,
            size,
        });
    }
    Ok(charts)
}

/// Places rectangles in rows from the tallest down, none wider than `width`.
/// Returns where each one starts and how much was used.
fn rows(sizes: &[[u32; 2]], width: u32) -> (Vec<[u32; 2]>, [u32; 2]) {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse((sizes[*i][1], sizes[*i][0])));
    let mut places = vec![[0; 2]; sizes.len()];
    let (mut x, mut y, mut tall, mut used) = (0, 0, 0, 0);
    for i in order {
        let [w, h] = sizes[i];
        if x > 0 && x + w > width {
            (x, y, tall) = (0, y + tall, 0);
        }
        places[i] = [x, y];
        x += w;
        tall = tall.max(h);
        used = used.max(x);
    }
    (places, [used, y + tall])
}

/// About as wide as high.
fn pack(sizes: &[[u32; 2]]) -> (Vec<[u32; 2]>, [u32; 2]) {
    let area: u64 = sizes.iter().map(|[w, h]| *w as u64 * *h as u64).sum();
    let widest = sizes.iter().map(|[w, _]| *w).max().unwrap_or(1);
    rows(sizes, widest.max((area as f64 * 1.1).sqrt() as u32))
}

/// Unwraps the mesh. The texels are as small as a texture with sides of at
/// most `side` allows. The texture is only larger if there are more charts than
/// it has texels.
pub fn unwrap(progress: &Progress, mesh: &Mesh, side: u32) -> Result<Atlas, String> {
    let mut side = side.clamp(*SIDES.start(), *SIDES.end());
    let area = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
        let across = cross(sub(b, a), sub(c, a));
        dot(across, across).sqrt() as f64 / 2.0
    };
    let triangles = mesh.indices.as_chunks::<3>().0;
    let surface = triangles.iter().map(area).sum::<f64>();
    // No packing can have smaller texels than one without any gaps.
    let least = |side: u32| ((surface.sqrt() / side as f64) as f32).max(1e-9);
    let mut texel = least(side);
    let charts = charts(progress, mesh, texel)?;
    // Every chart takes a texel at least, and rows leave some of the texture
    // empty. If that is too much, enlarge the texture.
    while charts.len() as u64 * 2 > side as u64 * side as u64 {
        if side >= *SIDES.end() {
            return Err("The mesh has too many parts to bake: lower the mesh resolution".into());
        }
        side = (side * 2).min(*SIDES.end());
    }
    texel = texel.min(least(side));
    let (corners, size) = loop {
        let (corners, size) = pack(&charts.iter().map(|c| c.sides(texel)).collect::<Vec<_>>());
        let [w, h] = size;
        if w <= side && h <= side {
            break (corners, size.map(|side| side.max(1)));
        }
        // About as much larger as it takes, and at least a little.
        let over = (w as f32 * h as f32).sqrt() / side as f32;
        texel *= over.clamp(1.03, 2.0);
        if !texel.is_finite() {
            return Err("The mesh does not fit in a texture to bake".into());
        }
    };
    Ok(laid_out(mesh, &charts, &corners, size, texel))
}

/// Cuts a mesh along its charts and finds what every texel is on.
fn laid_out(
    mesh: &Mesh,
    charts: &[Chart],
    corners: &[[u32; 2]],
    [width, height]: [u32; 2],
    texel: f32,
) -> Atlas {
    let mut cut = Mesh {
        indices: vec![0; mesh.indices.len()],
        ..Default::default()
    };
    let mut places = Vec::new();
    let triangles = mesh.indices.as_chunks::<3>().0;
    // The triangle nearest to each texel, how much of each corner, how far.
    let mut on = vec![(u32::MAX, [0.0f32; 3], 2.0f32); width as usize * height as usize];
    // The new number of each vertex, and the chart that it is for.
    let mut copy = vec![(u32::MAX, 0u32); mesh.positions.len()];
    for (number, (chart, corner)) in charts.iter().zip(corners).enumerate() {
        // Texel centres are half a texel in.
        let tiny = chart.tiny(texel);
        let start = corner.map(|x| (x + if tiny { 0 } else { GUTTER }) as f32 + 0.5);
        if tiny {
            // The middle of the triangle it started with, its largest.
            let place = corner[1] as usize * width as usize + corner[0] as usize;
            on[place] = (chart.triangles[0].0, [1.0 / 3.0; 3], 0.0);
        }
        for (t, flat) in &chart.triangles {
            let flat = flat.map(|p| {
                if tiny {
                    start
                } else {
                    [start[0] + p[0] / texel, start[1] + p[1] / texel]
                }
            });
            for (k, vertex) in triangles[*t as usize].iter().enumerate() {
                let i = *vertex as usize;
                if copy[i].0 != number as u32 {
                    copy[i] = (number as u32, cut.positions.len() as u32);
                    cut.positions.push(mesh.positions[i]);
                    cut.normals.push(mesh.normals[i]);
                    cut.uvs.extend(mesh.uvs.get(i));
                    cut.paints.extend(mesh.paints.get(i));
                    places.push(flat[k]);
                }
                cut.indices[*t as usize * 3 + k] = copy[i].1;
            }
            if tiny {
                continue;
            }
            let centred = flat.map(|p| p.map(|x| x - 0.5));
            for row in covered(centred.map(|p| p[1]), 1.0) {
                for column in covered(centred.map(|p| p[0]), 1.0) {
                    let best = &mut on[row as usize * width as usize + column as usize];
                    if best.2 > 0.0 {
                        let (parts, away) = nearest([column as f32, row as f32], centred);
                        if away < best.2 {
                            *best = (*t, parts, away);
                        }
                    }
                }
            }
        }
    }
    let texels = on.iter().enumerate().filter(|(_, (t, ..))| *t != u32::MAX);
    let texels = texels.map(|(i, (t, parts, _))| Texel {
        at: [i as u32 % width, i as u32 / width],
        triangle: *t,
        parts: [parts[0], parts[1]],
    });
    let texels = texels.collect();
    Atlas {
        size: [width, height],
        texel,
        mesh: cut,
        places,
        texels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A strip that climbs around an axis: `turns` times, over itself.
    fn ramp(turns: f32) -> Mesh {
        let steps = (turns * 24.0) as u32;
        let mut mesh = Mesh::default();
        for i in 0..=steps {
            let (sin, cos) = (i as f32 / 24.0 * std::f32::consts::TAU).sin_cos();
            for far in [1.0, 2.0] {
                mesh.positions.push([far * cos, i as f32 * 0.02, far * sin]);
                mesh.normals.push([0.0, 1.0, 0.0]);
            }
            if i < steps {
                let a = 2 * i;
                mesh.indices.extend([a, a + 2, a + 1, a + 1, a + 2, a + 3]);
            }
        }
        mesh
    }

    /// Counts the texels inside each triangle, and checks that no texel is
    /// inside two.
    fn check(atlas: &Atlas) -> usize {
        let mut owned = HashSet::new();
        for t in atlas.mesh.indices.as_chunks::<3>().0 {
            let flat = t.map(|i| atlas.places[i as usize].map(|x| x - 0.5));
            for row in covered(flat.map(|p| p[1]), 0.0) {
                for column in covered(flat.map(|p| p[0]), 0.0) {
                    let (parts, away) = nearest([column as f32, row as f32], flat);
                    if away == 0.0 && parts.iter().all(|x| *x > 1e-2) {
                        assert!(owned.insert((row, column)), "{row} {column}");
                        let inside =
                            (column as u32) < atlas.size[0] && (row as u32) < atlas.size[1];
                        assert!(inside);
                    }
                }
            }
        }
        owned.len()
    }

    #[test]
    fn a_ramp_over_itself_is_cut() {
        let progress = Progress::default();
        let mesh = ramp(2.5);
        assert_eq!(charts(&progress, &ramp(0.9), 0.01).unwrap().len(), 1);
        assert!(charts(&progress, &mesh, 0.01).unwrap().len() >= 3);
        let atlas = unwrap(&progress, &mesh, 1024).unwrap();
        assert!(check(&atlas) > 10_000);
        assert_eq!(atlas.mesh.indices.len(), mesh.indices.len());
        assert_eq!(atlas.places.len(), atlas.mesh.positions.len());
        // The same triangles as before, whatever their vertices are called.
        for (old, new) in mesh.indices.iter().zip(&atlas.mesh.indices) {
            assert_eq!(
                mesh.positions[*old as usize],
                atlas.mesh.positions[*new as usize]
            );
        }
        // Each texel is on the ramp.
        for texel in &atlas.texels {
            let position = atlas.position(texel);
            let far = position[0].hypot(position[2]);
            assert!((0.98..2.01).contains(&far), "{position:?}");
        }
    }

    #[test]
    fn a_large_model_gets_larger_texels() {
        let unwrapped = |mesh: &Mesh| unwrap(&Progress::default(), mesh, 1024).unwrap();
        let small = unwrapped(&ramp(0.9));
        let large = unwrapped(&ramp(20.0));
        for atlas in [&small, &large] {
            let longest = atlas.size.into_iter().max().unwrap();
            assert!((700..=1024).contains(&longest), "{:?}", atlas.size);
            check(atlas);
        }
        assert!(large.texel > 3.0 * small.texel);
        // Nothing at all is fine too.
        assert!(unwrapped(&Mesh::default()).texels.is_empty());
    }

    #[test]
    fn more_charts_than_fit_with_gutters_still_fit() {
        // Loose triangles, each a chart: more than a texture of 256 has
        // texels, and then so many that only one texel each is left.
        for (count, most) in [(20_000, 256), (100_000, 512)] {
            let mut mesh = Mesh::default();
            for i in 0..count {
                let (x, z) = ((i % 300) as f32, (i / 300) as f32);
                mesh.positions
                    .extend([[x, 0.0, z], [x, 0.0, z + 0.5], [x + 0.5, 0.0, z]]);
                mesh.normals.extend([[0.0, 1.0, 0.0]; 3]);
                mesh.indices.extend([3 * i, 3 * i + 1, 3 * i + 2]);
            }
            let atlas = unwrap(&Progress::default(), &mesh, 256).unwrap();
            assert!(
                atlas.size.iter().all(|side| *side <= most),
                "{:?}",
                atlas.size
            );
            assert!(atlas.texels.len() >= count as usize);
        }
    }
}

//! Finishes a mesh: finds its sharp edges and the borders between its
//! materials, merges the triangles of its flat parts, and cuts it along the
//! edges and borders, so that each side has vertices of its own.
use crate::mesh::Mesh;
use crate::progress::Progress;

type V3 = [f64; 3];

/// Two triangles that meet at a sharper angle than this meet at an edge of
/// the model: the cosine of 30 degrees.
const SHARP: f64 = 0.866;

/// How far the surface may move when triangles are merged, in cells of the
/// grid that the mesh came from. Small, so that only flat parts merge.
const TOLERANCE: f64 = 0.05;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn length(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: V3) -> V3 {
    let l = length(a);
    if l > 0.0 {
        a.map(|x| x / l)
    } else {
        a
    }
}

/// The material that weighs most in what the interpreter found.
fn material(found: &[f32; 12]) -> f32 {
    let heaviest = (0..4).max_by(|a, b| found[8 + a].total_cmp(&found[8 + b]));
    found[4 + heaviest.unwrap_or(0)]
}

struct Work {
    at: Vec<V3>,
    triangles: Vec<[u32; 3]>,
    alive: Vec<bool>,
    /// The triangles around each vertex. May name dead ones.
    around: Vec<Vec<u32>>,
    /// The vertices that each vertex shares a border edge with, and those
    /// of them that it shares a sharp edge with.
    borders: Vec<Vec<u32>>,
    creases: Vec<Vec<u32>>,
    /// How far the surface has moved at each vertex so far, and how far the
    /// border through it has.
    sag: Vec<f64>,
    bend: Vec<f64>,
    gone: Vec<bool>,
}

impl Work {
    fn normal(&self, t: [u32; 3]) -> V3 {
        let [a, b, c] = t.map(|i| self.at[i as usize]);
        cross(sub(b, a), sub(c, a))
    }

    fn weld(&mut self, u: u32, v: u32) -> bool {
        let (ui, vi) = (u as usize, v as usize);
        self.around[ui].retain(|t| self.alive[*t as usize]);
        let (shared, moved): (Vec<u32>, Vec<u32>) = self.around[ui]
            .iter()
            .partition(|t| self.triangles[**t as usize].contains(&v));
        for t in shared {
            self.alive[t as usize] = false;
        }
        for t in &moved {
            let triangle = &mut self.triangles[*t as usize];
            *triangle = triangle.map(|i| if i == u { v } else { i });
        }
        self.around[vi].retain(|t| self.alive[*t as usize]);
        self.around[vi].extend(moved);
        self.around[ui] = Vec::new();
        for kind in 0..2 {
            let lists = if kind == 0 {
                &mut self.borders
            } else {
                &mut self.creases
            };
            let old = std::mem::take(&mut lists[ui]);
            lists[vi].retain(|n| *n != u);
            for n in old {
                if n == v {
                    continue;
                }
                let of = &mut lists[n as usize];
                of.retain(|m| *m != u);
                if !of.contains(&v) {
                    of.push(v);
                }
                if !lists[vi].contains(&n) {
                    lists[vi].push(n);
                }
            }
        }
        self.sag[vi] = self.sag[vi].max(self.sag[ui]);
        self.bend[vi] = self.bend[vi].max(self.bend[ui]);
        self.gone[ui] = true;
        true
    }

    fn middle(&self, t: [u32; 3]) -> V3 {
        let [a, b, c] = t.map(|i| self.at[i as usize]);
        [0, 1, 2].map(|i| (a[i] + b[i] + c[i]) / 3.0)
    }

    /// Moves vertex u onto its neighbour v and drops the two triangles
    /// between them, if that keeps the surface and its borders where they
    /// are. Says whether it did.
    ///
    /// With `weld` the two are in the same place, as the vertices of
    /// neighbouring cells are at a corner of the model that both found.
    /// Then nothing moves, and v takes over the borders of u.
    fn merge(&mut self, u: u32, v: u32, tolerance: f64, weld: bool) -> bool {
        let (ui, vi) = (u as usize, v as usize);
        if weld {
            return self.weld(u, v);
        }
        // A vertex on a border moves along the border only, and one where
        // borders meet or end stays.
        let onward = match self.borders[ui].as_slice() {
            [] => None,
            [a, b] if *a == v => Some(*b),
            [a, b] if *b == v => Some(*a),
            _ => return false,
        };
        if onward.is_some_and(|w| self.borders[vi].contains(&w)) {
            return false;
        }
        let (from, to) = (self.at[ui], self.at[vi]);
        // The border then runs straight from the vertex beyond u to v, and
        // u must have been on that line.
        let mut bend = self.bend[ui];
        if let Some(w) = onward {
            let along = unit(sub(to, self.at[w as usize]));
            let off = sub(from, to);
            let beside = sub(off, along.map(|x| x * dot(off, along)));
            bend += length(beside);
            if bend > tolerance {
                return false;
            }
        }
        // The triangles of u: those with v go, the rest follow u to v.
        self.around[ui].retain(|t| self.alive[*t as usize]);
        let mut shared = Vec::new();
        let mut moved = Vec::new();
        for t in &self.around[ui] {
            match self.triangles[*t as usize].contains(&v) {
                true => shared.push(*t),
                false => moved.push(*t),
            }
        }
        if shared.len() != 2 {
            return false;
        }
        // Besides the two corners of the shared triangles, u and v may
        // have no neighbour in common, or the surface would pinch.
        let ring = |w: &Work, i: usize| {
            let mut ring: Vec<u32> = Vec::new();
            for t in &w.around[i] {
                if w.alive[*t as usize] {
                    ring.extend(w.triangles[*t as usize]);
                }
            }
            ring.sort_unstable();
            ring.dedup();
            ring
        };
        let (ring_u, ring_v) = (ring(self, ui), ring(self, vi));
        let common = ring_u
            .iter()
            .filter(|w| **w != u && **w != v && ring_v.binary_search(w).is_ok())
            .count();
        if common != 2 {
            return false;
        }
        // No triangle may turn over or shrink to nothing, and u must have
        // been on the planes of the triangles that take its place.
        let mut sag: f64 = 0.0;
        for t in &moved {
            let old = self.triangles[*t as usize];
            let new = old.map(|i| if i == u { v } else { i });
            let (before, after) = (self.normal(old), self.normal(new));
            let (area, was) = (length(after), length(before));
            if area <= 1e-6 * was || dot(before, after) < 0.9 * area * was {
                return false;
            }
            sag = sag.max((dot(after, sub(from, to)) / area).abs());
        }
        sag += self.sag[ui];
        if sag > tolerance {
            return false;
        }
        for t in shared {
            self.alive[t as usize] = false;
        }
        for t in &moved {
            let triangle = &mut self.triangles[*t as usize];
            *triangle = triangle.map(|i| if i == u { v } else { i });
        }
        self.around[vi].retain(|t| self.alive[*t as usize]);
        self.around[vi].extend(moved);
        self.around[ui] = Vec::new();
        if let Some(w) = onward {
            for (of, old, new) in [(vi, u, w), (w as usize, u, v)] {
                for n in self.borders[of].iter_mut().chain(&mut self.creases[of]) {
                    if *n == old {
                        *n = new;
                    }
                }
            }
        }
        self.borders[ui] = Vec::new();
        self.creases[ui] = Vec::new();
        self.sag[vi] = self.sag[vi].max(sag);
        self.bend[vi] = self.bend[vi].max(bend);
        if let Some(w) = onward {
            self.bend[w as usize] = self.bend[w as usize].max(bend);
        }
        self.gone[ui] = true;
        true
    }
}

/// Finishes a mesh whose vertices are shared by all the triangles around
/// them. `about` holds what the interpreter finds at the middle of each
/// triangle: u, v, an unused number, the distance, four materials and the
/// weight of each. `cell` is the spacing of the grid that the mesh came
/// from. `fades` says that paint may change along a flat surface, where the
/// triangles then stay small.
///
/// An edge of the mesh is a border if its two triangles meet at a sharp
/// angle, are of different materials, or are far apart in the texture.
/// Triangles are merged where that moves neither the surface nor a border.
/// Then every vertex on a border gets a copy for each side. The mesh gets
/// its normals, and for each vertex the place to ask the interpreter about
/// it, which for a copy is a little way into its own side. A vertex whose
/// side is all of one material gets that material; the paint of the others
/// is left as not a number, for the caller to ask about.
///
/// `progress` hears how much is done. If that stops it, the mesh is as it was.
pub fn finish(
    progress: &Progress,
    mesh: &mut Mesh,
    about: &[[f32; 12]],
    cell: f32,
    fades: bool,
) -> Result<(), String> {
    let cell = cell as f64;
    let at: Vec<V3> = mesh.positions.iter().map(|p| p.map(f64::from)).collect();
    let mut triangles = Vec::new();
    let mut found = Vec::new();
    for (t, about) in mesh.indices.as_chunks::<3>().0.iter().zip(about) {
        if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
            triangles.push(*t);
            found.push(*about);
        }
    }
    let mut work = Work {
        around: vec![Vec::new(); at.len()],
        borders: vec![Vec::new(); at.len()],
        creases: vec![Vec::new(); at.len()],
        sag: vec![0.0; at.len()],
        bend: vec![0.0; at.len()],
        gone: vec![false; at.len()],
        alive: vec![true; triangles.len()],
        at,
        triangles,
    };
    let facing: Vec<V3> = work.triangles.iter().map(|t| work.normal(*t)).collect();

    // The triangles on each edge, by sorting the edges.
    let mut edges: Vec<(u32, u32, u32)> = Vec::with_capacity(work.triangles.len() * 3);
    for (t, [a, b, c]) in work.triangles.iter().enumerate() {
        for (p, q) in [(a, b), (b, c), (c, a)] {
            edges.push((*p.min(q), *p.max(q), t as u32));
        }
    }
    edges.sort_unstable();
    // A triangle with no area, its corners in a row along an edge of the
    // model, faces no way of its own. It is taken as part of the triangle
    // across its longest side.
    let mut facing = facing;
    let flat = |t: usize| {
        let [a, b, c] = work.triangles[t].map(|i| work.at[i as usize]);
        let longest = length(sub(b, a))
            .max(length(sub(c, b)))
            .max(length(sub(a, c)));
        length(facing[t]) < 1e-3 * longest * longest
    };
    let mut stand_in = Vec::new();
    for same in edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        let [(p, q, s), (_, _, t)] = same else {
            continue;
        };
        let side = length(sub(work.at[*p as usize], work.at[*q as usize]));
        for (thin, other) in [(*s as usize, *t as usize), (*t as usize, *s as usize)] {
            let [a, b, c] = work.triangles[thin].map(|i| work.at[i as usize]);
            let longest = length(sub(b, a))
                .max(length(sub(c, b)))
                .max(length(sub(a, c)));
            if flat(thin) && !flat(other) && side >= longest * 0.999 {
                stand_in.push((thin, other));
            }
        }
    }
    for (thin, other) in stand_in {
        facing[thin] = facing[other];
        found[thin] = found[other];
    }
    let mut border_edges = Vec::new();
    for same in edges.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        // Whether the edge is a border, and whether it is a sharp one.
        let (border, sharp) = match same {
            [(_, _, s), (_, _, t)] => {
                let (s, t) = (*s as usize, *t as usize);
                let (n, m) = (unit(facing[s]), unit(facing[t]));
                let apart = length(sub(
                    work.middle(work.triangles[s]),
                    work.middle(work.triangles[t]),
                ));
                let (f, g) = (&found[s], &found[t]);
                let jump = ((f[0] - g[0]) as f64).hypot((f[1] - g[1]) as f64);
                let sharp = dot(n, m) < SHARP;
                let parted = material(f) != material(g) || jump > 2.5 * apart + 0.25 * cell;
                (sharp || parted, sharp)
            }
            _ => (true, true),
        };
        if border {
            border_edges.push((same[0].0, same[0].1, sharp));
        }
    }
    for (a, b, sharp) in &border_edges {
        work.borders[*a as usize].push(*b);
        work.borders[*b as usize].push(*a);
        if *sharp {
            work.creases[*a as usize].push(*b);
            work.creases[*b as usize].push(*a);
        }
    }
    for (t, corners) in work.triangles.iter().enumerate() {
        for corner in corners {
            work.around[*corner as usize].push(t as u32);
        }
    }

    // Merge, a pass over the vertices at a time, each onto its nearest
    // neighbour that will have it.
    let tolerance = TOLERANCE * cell;
    let near = |work: &Work, u: u32| {
        let mut near: Vec<u32> = Vec::new();
        for t in &work.around[u as usize] {
            if work.alive[*t as usize] {
                near.extend(work.triangles[*t as usize].iter().filter(|w| **w != u));
            }
        }
        near.sort_unstable();
        near.dedup();
        near
    };
    // First the vertices that are in one place become one.
    for u in 0..work.at.len() as u32 {
        let here = work.at[u as usize];
        let same = near(&work, u)
            .into_iter()
            .find(|w| length(sub(work.at[*w as usize], here)) < 1e-3 * cell);
        if let Some(v) = same {
            work.merge(u, v, tolerance, true);
        }
    }
    let mixed = |t: &u32| !(0..4).any(|i| found[*t as usize][8 + i] > 0.99);
    for pass in 0..64 {
        let mut merged = 0;
        for u in 0..work.at.len() as u32 {
            let ui = u as usize;
            if u % 4096 == 0 {
                // Nobody knows how many passes there will be. Each is taken
                // as half of what is left.
                let passes = pass as f32 + u as f32 / work.at.len() as f32;
                progress.reached(1.0 - 0.5f32.powf(passes))?;
            }
            let borders = work.borders[ui].len();
            if work.gone[ui] || work.around[ui].is_empty() || borders == 1 || borders > 2 {
                continue;
            }
            // Fewer triangles could not carry the fade.
            if fades && work.around[ui].iter().any(mixed) {
                continue;
            }
            let mut near = near(&work, u);
            let reach = |w: &u32| length(sub(work.at[*w as usize], work.at[ui]));
            near.sort_by(|a, b| reach(a).total_cmp(&reach(b)));
            for v in near {
                if work.merge(u, v, tolerance, false) {
                    merged += 1;
                    break;
                }
            }
        }
        if merged == 0 {
            break;
        }
    }

    // Around each vertex, the triangles that no border parts share a copy
    // of it. The copy's normal is that of all the triangles that no sharp
    // edge parts from them, so a border between two materials on a smooth
    // surface does not show in the shading.
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut probes = Vec::new();
    let mut paints = Vec::new();
    let mut indices = vec![0u32; 0];
    let mut copy_of = vec![u32::MAX; work.triangles.len() * 3];
    // The triangles around u in groups: joined where they share an edge at
    // u that is not one of `parting`.
    let grouped = |around: &[u32], u: usize, parting: &[u32]| {
        let mut group: Vec<usize> = (0..around.len()).collect();
        for i in 0..around.len() {
            for j in 0..i {
                let (s, t) = (
                    work.triangles[around[i] as usize],
                    work.triangles[around[j] as usize],
                );
                let joined = s
                    .iter()
                    .any(|w| *w != u as u32 && t.contains(w) && !parting.contains(w));
                let (from, to) = (group[i], group[j]);
                if joined && from != to {
                    for g in &mut group {
                        if *g == from {
                            *g = to;
                        }
                    }
                }
            }
        }
        group
    };
    for u in 0..work.at.len() {
        if u % 4096 == 0 {
            progress.reached(1.0)?;
        }
        if work.gone[u] {
            continue;
        }
        let around: Vec<u32> = work.around[u]
            .iter()
            .copied()
            .filter(|t| work.alive[*t as usize])
            .collect();
        let group = grouped(&around, u, &work.borders[u]);
        let smooth = grouped(&around, u, &work.creases[u]);
        let mut seen: Vec<usize> = group.clone();
        seen.sort_unstable();
        seen.dedup();
        for g in &seen {
            let copy = positions.len() as u32;
            // The largest triangle of the copy stands for its side.
            let (mut largest, mut area, mut first) = (0, -1.0, 0);
            for (i, t) in around.iter().enumerate() {
                if group[i] != *g {
                    continue;
                }
                first = i;
                let triangle = work.triangles[*t as usize];
                let size = length(work.normal(triangle));
                if size > area {
                    (largest, area) = (*t as usize, size);
                }
                let corner = triangle.iter().position(|w| *w == u as u32).unwrap_or(0);
                copy_of[*t as usize * 3 + corner] = copy;
            }
            let mut normal = [0.0; 3];
            for (i, t) in around.iter().enumerate() {
                if smooth[i] == smooth[first] {
                    let n = work.normal(work.triangles[*t as usize]);
                    for k in 0..3 {
                        normal[k] += n[k];
                    }
                }
            }
            let here = work.at[u];
            // A copy asks a little way into its own side.
            let mut probe = here;
            if seen.len() > 1 {
                let to = sub(work.middle(work.triangles[largest]), here);
                let far = length(to);
                if far > 0.0 {
                    let step = (0.15 * far).min(0.3 * cell) / far;
                    probe = [0, 1, 2].map(|k| here[k] + step * to[k]);
                }
            }
            positions.push(here.map(|x| x as f32));
            normals.push(unit(normal).map(|x| x as f32));
            probes.push(probe.map(|x| x as f32));
            // Where its side is all of one material, the copy is too.
            let about = &found[largest];
            let whole = (0..4).any(|i| about[8 + i] > 0.99);
            paints.push(if whole {
                let mut paint = [0.0; 8];
                paint[0] = material(about);
                paint[4] = 1.0;
                Some(paint)
            } else {
                None
            });
        }
    }
    for t in 0..work.triangles.len() {
        if work.alive[t] {
            indices.extend(&copy_of[t * 3..t * 3 + 3]);
        }
    }
    mesh.positions = positions;
    mesh.normals = normals;
    mesh.probes = probes;
    mesh.paints = paints
        .into_iter()
        .map(|p| p.unwrap_or([f32::NAN; 8]))
        .collect();
    mesh.indices = indices;
    Ok(())
}

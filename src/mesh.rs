//! Turns a grid of distances into triangles, and writes them as glTF.

use crate::progress::Progress;
use crate::skin::{heaviest, Skin, Textures};

/// A box of evenly spaced sample points. Sample (i, j, k) is at
/// `origin + cell * (i, j, k)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub origin: [f32; 3],
    pub cell: f32,
    /// Samples along each axis.
    pub counts: [u32; 3],
}

/// How many cells the grid starts before the box. Not a whole number: the
/// flat sides of a model often are the sides of its box, and samples right on
/// a surface are inside or outside by chance.
const MARGIN: f32 = 1.9;

/// The finest grid: this many cells along the model's longest side.
pub const MAX_RESOLUTION: u32 = 1024;

impl Grid {
    /// A grid over the box from `min` to `max` with `resolution` cells along
    /// its longest side, and a margin so that the surface never touches the
    /// grid's edge.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn around(min: [f32; 3], max: [f32; 3], resolution: u32) -> Self {
        let longest = (0..3).map(|i| max[i] - min[i]).fold(1e-6, f32::max);
        let cell = longest / resolution.clamp(4, MAX_RESOLUTION) as f32;
        Self {
            origin: min.map(|x| x - MARGIN * cell),
            cell,
            counts: [0, 1, 2].map(|i| ((max[i] - min[i]) / cell).ceil() as u32 + 5),
        }
    }
    /// A grid of the given spacing over the box from `min` to `max`, with
    /// the same margin.
    pub fn with_cell(min: [f32; 3], max: [f32; 3], cell: f32) -> Self {
        Self {
            origin: min.map(|x| x - MARGIN * cell),
            cell,
            counts: [0, 1, 2].map(|i| ((max[i] - min[i]) / cell).ceil() as u32 + 5),
        }
    }
    pub fn samples(&self) -> usize {
        self.counts.iter().map(|n| *n as usize).product()
    }
    #[cfg_attr(not(test), allow(dead_code))]
    fn index(&self, at: [usize; 3]) -> usize {
        let [nx, ny, _] = self.counts.map(|n| n as usize);
        at[0] + nx * (at[1] + ny * at[2])
    }
}

#[derive(Default, Debug)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    /// One per position, pointing out of the solid.
    pub normals: Vec<[f32; 3]>,
    /// One per position, or none: the texture coordinates, in units of
    /// length, so that a texture one unit wide repeats along u and v.
    pub uvs: Vec<[f32; 2]>,
    /// One per position, or none: the numbers of up to four materials, then
    /// the weight of each.
    pub paints: Vec<[f32; 8]>,
    /// One per position, or none: where to ask about the material and the
    /// texture coordinates of the vertex, if not at the vertex itself.
    pub probes: Vec<[f32; 3]>,
    /// Three per triangle. Seen from outside, a triangle's corners run
    /// anticlockwise when x is right, y is up and z points at the viewer.
    pub indices: Vec<u32>,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The two ends of each of a cell's twelve edges, as corner numbers. Bit 0
/// of a corner number is its x offset, bit 1 its y, bit 2 its z.
const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (2, 3),
    (4, 5),
    (6, 7),
    (0, 2),
    (1, 3),
    (4, 6),
    (5, 7),
    (0, 4),
    (1, 5),
    (2, 6),
    (3, 7),
];

/// Surface nets. Every cell that the surface passes through gets one vertex,
/// at the average of the points where the surface crosses the cell's edges.
/// Every grid edge that crosses the surface gets a quad between the four
/// cells around it. `distances` holds one value per sample, negative inside.
#[cfg_attr(not(test), allow(dead_code))]
pub fn surface_nets(grid: &Grid, distances: &[f32]) -> Mesh {
    let [nx, ny, nz] = grid.counts.map(|n| n as usize);
    assert_eq!(distances.len(), nx * ny * nz, "one distance per sample");
    let mut mesh = Mesh::default();
    if nx < 2 || ny < 2 || nz < 2 {
        return mesh;
    }
    let cells = [nx - 1, ny - 1, nz - 1];
    let cell_index = |at: [usize; 3]| at[0] + cells[0] * (at[1] + cells[1] * at[2]);
    const NONE: u32 = u32::MAX;
    let mut vertex_of = vec![NONE; cells[0] * cells[1] * cells[2]];

    for k in 0..cells[2] {
        for j in 0..cells[1] {
            for i in 0..cells[0] {
                let corner = |n: usize| [i + (n & 1), j + (n >> 1 & 1), k + (n >> 2)];
                let d: [f32; 8] = std::array::from_fn(|n| distances[grid.index(corner(n))]);
                let inside = d.iter().filter(|x| **x < 0.0).count();
                if inside == 0 || inside == 8 {
                    continue;
                }
                let (mut sum, mut crossings) = ([0.0f32; 3], 0.0);
                for (a, b) in EDGES {
                    if (d[a] < 0.0) != (d[b] < 0.0) {
                        let t = d[a] / (d[a] - d[b]);
                        let (pa, pb) = (corner(a), corner(b));
                        for axis in 0..3 {
                            sum[axis] += pa[axis] as f32 + t * (pb[axis] as f32 - pa[axis] as f32);
                        }
                        crossings += 1.0;
                    }
                }
                vertex_of[cell_index([i, j, k])] = mesh.positions.len() as u32;
                mesh.positions.push(
                    [0, 1, 2].map(|axis| grid.origin[axis] + grid.cell * sum[axis] / crossings),
                );
            }
        }
    }

    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let here = [i, j, k];
                let d0 = distances[grid.index(here)];
                for axis in 0..3 {
                    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                    // The edge runs from this sample along the axis. The four
                    // cells around it exist only away from the grid's faces.
                    if here[axis] + 1 >= grid.counts[axis] as usize
                        || here[u] == 0
                        || here[v] == 0
                        || here[u] >= cells[u]
                        || here[v] >= cells[v]
                    {
                        continue;
                    }
                    let mut next = here;
                    next[axis] += 1;
                    let d1 = distances[grid.index(next)];
                    if (d0 < 0.0) == (d1 < 0.0) {
                        continue;
                    }
                    let around = [(1, 1), (0, 1), (0, 0), (1, 0)].map(|(du, dv)| {
                        let mut cell = here;
                        cell[u] -= du;
                        cell[v] -= dv;
                        vertex_of[cell_index(cell)]
                    });
                    if around.contains(&NONE) {
                        continue;
                    }
                    // Going round the axis this way, the quad faces along it.
                    // It must face from the inside sample to the outside one.
                    let [a, b, c, d] = around;
                    if d0 < 0.0 {
                        mesh.indices.extend([a, b, c, a, c, d]);
                    } else {
                        mesh.indices.extend([a, c, b, a, d, c]);
                    }
                }
            }
        }
    }

    smooth_normals(&mut mesh);
    mesh
}

/// Gives the mesh its normals.
fn smooth_normals(mesh: &mut Mesh) {
    // Smooth normals: each vertex takes the sum of its triangles' normals,
    // which weighs them by area.
    let mut normals = vec![[0.0f32; 3]; mesh.positions.len()];
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = [0, 1, 2].map(|n| mesh.positions[triangle[n] as usize]);
        let face = cross(sub(b, a), sub(c, a));
        for corner in triangle {
            for axis in 0..3 {
                normals[*corner as usize][axis] += face[axis];
            }
        }
    }
    for n in &mut normals {
        let length = n.iter().map(|x| x * x).sum::<f32>().sqrt();
        *n = if length > 0.0 {
            n.map(|x| x / length)
        } else {
            [0.0, 1.0, 0.0]
        };
    }
    mesh.normals = normals;
}

/// Cells along the side of a block: the unit that near_surface samples in.
const BLOCK: u32 = 4;

/// How much farther from a block's middle than its corners the surface may
/// be for the block still to be sampled. Above 1 because a distance that
/// passed through a blend or an uneven scale is not exact.
const SLACK: f32 = 1.25;

/// The most samples that near_surface takes, which is 2 GB of distances.
const MAX_SAMPLES: usize = 500_000_000;

/// Where the surface crosses grid edges, for `near_surface`. It is handed
/// the edges that cross, as the place each starts, with its axis in w plus 4
/// if it starts inside the solid, and the spacing of the grid. For each it
/// gives the direction the surface faces where the edge crosses it, and in w
/// how far along the edge that is, from 0 to 1.
pub type Crossings<'a> = &'a mut dyn FnMut(&[[f32; 4]], f32) -> Result<Vec<[f32; 4]>, String>;

/// Meshes the surface over the same grid as `surface_nets`, but sampling
/// only near the surface. A distance says how far the surface is, so a cube
/// of cells whose middle is farther from it than its corners holds none of
/// it. The grid is cut into large cubes, each cube that may hold surface
/// into eight, and so on down to blocks of BLOCK cells, which alone are
/// sampled in full.
///
/// `measure` gives the distance at every sample of every block it is
/// handed: the first sample of each block, the spacing of the samples and
/// the number of samples along a side.
///
/// Without `crossings` the result is what `surface_nets` gives. With it
/// this is dual contouring: each cell's vertex goes where the planes of the
/// surface at the cell's crossings meet, which is on an edge or a corner of
/// the model if the cell holds one. That mesh has no normals yet: it is for
/// `simplify::finish`.
///
/// `progress` hears of the steps, and may stop them with an error.
pub fn near_surface(
    progress: &Progress,
    grid: &Grid,
    mut measure: impl FnMut(&[[f32; 3]], f32, u32) -> Result<Vec<f32>, String>,
    crossings: Option<Crossings>,
) -> Result<Mesh, String> {
    let mut mesh = Mesh::default();
    let cells = grid.counts.map(|n| n.saturating_sub(1));
    if cells.contains(&0) {
        return Ok(mesh);
    }
    let place = |at: [u32; 3]| [0, 1, 2].map(|i| grid.origin[i] + grid.cell * at[i] as f32);
    // The cubes to look at, by their first cell. They start large.
    let longest = cells.iter().copied().max().unwrap_or(1);
    let mut size = BLOCK;
    while size < 64 && size < longest {
        size *= 2;
    }
    let mut cubes = Vec::new();
    for z in (0..cells[2]).step_by(size as usize) {
        for y in (0..cells[1]).step_by(size as usize) {
            for x in (0..cells[0]).step_by(size as usize) {
                cubes.push([x, y, z]);
            }
        }
    }
    progress.step("finding the surface", 0.0, 0.02)?;
    loop {
        // Keep the cubes that the surface may pass through.
        let half = grid.cell * size as f32 / 2.0;
        let middles: Vec<[f32; 3]> = cubes
            .iter()
            .map(|at| place(*at).map(|x| x + half))
            .collect();
        let distances = measure(&middles, 0.0, 1)?;
        let reach = half * 3f32.sqrt() * SLACK;
        let mut kept = Vec::new();
        for (cube, distance) in cubes.iter().zip(&distances) {
            if distance.abs() <= reach {
                kept.push(*cube);
            }
        }
        cubes = kept;
        if size == BLOCK {
            break;
        }
        size /= 2;
        let mut smaller = Vec::with_capacity(cubes.len() * 8);
        for [x, y, z] in &cubes {
            for n in 0..8 {
                let at = [
                    x + size * (n & 1),
                    y + size * (n >> 1 & 1),
                    z + size * (n >> 2),
                ];
                if (0..3).all(|i| at[i] < cells[i]) {
                    smaller.push(at);
                }
            }
        }
        cubes = smaller;
    }

    // Every block is sampled in full, with the samples on its far faces,
    // which it shares with its neighbours.
    let side = (BLOCK + 1) as usize;
    let per = side * side * side;
    if cubes.len() * per > MAX_SAMPLES {
        return Err(format!(
            "the mesh needs {} samples, which is too many: lower the mesh resolution",
            cubes.len() * per
        ));
    }
    let origins: Vec<[f32; 3]> = cubes.iter().map(|at| place(*at)).collect();
    progress.step("sampling", 0.02, 0.1)?;
    let distances = measure(&origins, grid.cell, side as u32)?;
    let sample = |block: usize, at: [usize; 3]| {
        distances[block * per + at[0] + side * (at[1] + side * at[2])]
    };
    let key = |at: [u32; 3]| at[0] as u64 | (at[1] as u64) << 21 | (at[2] as u64) << 42;
    let block = BLOCK as usize;
    let within = block * block * block;
    let local = |n: usize| [n % block, n / block % block, n / (block * block)];

    // The grid edges that cross the surface. An edge belongs to the block
    // of the sample it starts at.
    let mut crossed: Vec<([u32; 3], usize, bool)> = Vec::new();
    for (b, first) in cubes.iter().enumerate() {
        for n in 0..within {
            let at = local(n);
            let d0 = sample(b, at);
            for axis in 0..3 {
                let mut next = at;
                next[axis] += 1;
                if (d0 < 0.0) != (sample(b, next) < 0.0) {
                    let here = [0, 1, 2].map(|i| first[i] + at[i] as u32);
                    crossed.push((here, axis, d0 < 0.0));
                }
            }
        }
    }
    // Where each crosses and which way the surface faces there, by the
    // edge's start and axis.
    let mut hermite = std::collections::HashMap::new();
    if let Some(crossings) = crossings {
        let asked: Vec<[f32; 4]> = crossed
            .iter()
            .map(|(here, axis, inside)| {
                let [x, y, z] = place(*here);
                [x, y, z, (*axis + 4 * *inside as usize) as f32]
            })
            .collect();
        progress.step("finding edges", 0.1, 0.2)?;
        let found = crossings(&asked, grid.cell)?;
        for ((here, axis, _), found) in crossed.iter().zip(found) {
            hermite.insert((key(*here), *axis), found);
        }
    }

    // One vertex for each cell that the surface passes through.
    progress.step("making triangles", 0.2, 0.4)?;
    let mut vertex_of = std::collections::HashMap::new();
    for (b, first) in cubes.iter().enumerate() {
        if b % 1024 == 0 {
            progress.reached(b as f32 / cubes.len() as f32)?;
        }
        for n in 0..within {
            let [i, j, k] = local(n);
            let corner = |n: usize| [i + (n & 1), j + (n >> 1 & 1), k + (n >> 2)];
            let d: [f32; 8] = std::array::from_fn(|n| sample(b, corner(n)));
            let Some(mut inside) = crossing(&d) else {
                continue;
            };
            let at = [
                first[0] + i as u32,
                first[1] + j as u32,
                first[2] + k as u32,
            ];
            if !hermite.is_empty() {
                // The planes of the surface at the cell's crossings.
                let mut planes = Vec::with_capacity(12);
                for (a, b) in EDGES {
                    if (d[a] < 0.0) == (d[b] < 0.0) {
                        continue;
                    }
                    let axis = (a ^ b).trailing_zeros() as usize;
                    let start = [0, 1, 2].map(|i| at[i] + (a >> i & 1) as u32);
                    if let Some([x, y, z, t]) = hermite.get(&(key(start), axis)) {
                        let mut point = [0, 1, 2].map(|i| (a >> i & 1) as f32);
                        point[axis] += t;
                        planes.push((point, [*x, *y, *z]));
                    }
                }
                if let Some(met) = meeting(&planes) {
                    inside = met;
                }
            }
            vertex_of.insert(key(at), mesh.positions.len() as u32);
            mesh.positions.push(
                [0, 1, 2]
                    .map(|axis| grid.origin[axis] + grid.cell * (at[axis] as f32 + inside[axis])),
            );
        }
    }

    // One quad for each edge that crosses, between the four cells around it.
    for (here, axis, inside) in &crossed {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        if here[u] == 0 || here[v] == 0 {
            continue;
        }
        let around = [(1, 1), (0, 1), (0, 0), (1, 0)].map(|(du, dv)| {
            let mut cell = *here;
            cell[u] -= du;
            cell[v] -= dv;
            vertex_of.get(&key(cell)).copied()
        });
        let [Some(a), Some(b), Some(c), Some(d)] = around else {
            continue;
        };
        // A quad is two triangles, cut along one diagonal or the other. On
        // a sharp edge of the model one diagonal lies along the edge and the
        // other cuts the corner off, so the cut is the one whose triangles
        // pass nearest to where the surface crosses the grid edge.
        let mut along_ac = true;
        if let Some([_, _, _, t]) = hermite.get(&(key(*here), *axis)) {
            let mut on = place(*here);
            on[*axis] += t * grid.cell;
            let corners = [a, b, c, d].map(|i| mesh.positions[i as usize]);
            let off = |i: usize, j: usize, k: usize| {
                let normal = cross(sub(corners[j], corners[i]), sub(corners[k], corners[i]));
                let length = normal.iter().map(|x| x * x).sum::<f32>().sqrt();
                let from = sub(on, corners[i]);
                let away: f32 = (0..3).map(|n| normal[n] * from[n]).sum();
                if length > 0.0 {
                    (away / length).abs()
                } else {
                    f32::MAX
                }
            };
            let ac = off(0, 1, 2).min(off(0, 2, 3));
            let bd = off(0, 1, 3).min(off(1, 2, 3));
            along_ac = ac <= bd + 1e-4 * grid.cell;
        }
        mesh.indices.extend(match (*inside, along_ac) {
            (true, true) => [a, b, c, a, c, d],
            (true, false) => [a, b, d, b, c, d],
            (false, true) => [a, c, b, a, d, c],
            (false, false) => [a, d, b, b, d, c],
        });
    }
    // With crossings the caller finishes the mesh: see simplify::finish.
    if hermite.is_empty() {
        smooth_normals(&mut mesh);
    }
    Ok(mesh)
}

/// How far outside its cell a vertex may go, in cells. An edge of the model
/// can pass just outside a cell that both of its faces cross, and the
/// vertex belongs on the edge.
const REACH: f32 = 0.5;

/// Where the planes meet, as nearly as one point can: the point with the
/// least squared distance to them all. Each plane is a point on it and the
/// direction it faces, in units of a cell from the cell's first corner, and
/// so is the result, which is kept inside the cell or just outside it. Where the planes leave
/// a direction open, as those of a flat face do, the point stays at the
/// average of the planes' points along it. None without planes.
fn meeting(planes: &[([f32; 3], [f32; 3])]) -> Option<[f32; 3]> {
    if planes.is_empty() {
        return None;
    }
    let count = planes.len() as f32;
    let mut middle = [0.0f32; 3];
    for (point, _) in planes {
        for i in 0..3 {
            middle[i] += point[i] / count;
        }
    }
    // The sum of n nT, and of n times the distance of the middle behind
    // each plane.
    let mut a = [[0.0f32; 3]; 3];
    let mut b = [0.0f32; 3];
    for (point, n) in planes {
        let behind: f32 = (0..3).map(|i| n[i] * (point[i] - middle[i])).sum();
        for i in 0..3 {
            b[i] += n[i] * behind;
            for j in 0..3 {
                a[i][j] += n[i] * n[j];
            }
        }
    }
    // The directions that the planes pin down: Jacobi turns until the
    // matrix is diagonal.
    let mut v = [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..12 {
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            if a[p][q].abs() < 1e-9 {
                continue;
            }
            let theta = (a[q][q] - a[p][p]) / (2.0 * a[p][q]);
            let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
            let c = 1.0 / (t * t + 1.0).sqrt();
            let s = t * c;
            for k in 0..3 {
                let (akp, akq) = (a[k][p], a[k][q]);
                a[k][p] = c * akp - s * akq;
                a[k][q] = s * akp + c * akq;
            }
            for k in 0..3 {
                let (apk, aqk) = (a[p][k], a[q][k]);
                a[p][k] = c * apk - s * aqk;
                a[q][k] = s * apk + c * aqk;
            }
            for row in &mut v {
                let (vp, vq) = (row[p], row[q]);
                row[p] = c * vp - s * vq;
                row[q] = s * vp + c * vq;
            }
        }
    }
    let largest = (0..3).map(|i| a[i][i]).fold(0.0, f32::max);
    let mut out = middle;
    for k in 0..3 {
        // A direction that the planes barely pin down is noise.
        if a[k][k] < 0.1 * largest || a[k][k] <= 0.0 {
            continue;
        }
        let along: f32 = (0..3).map(|i| v[i][k] * b[i]).sum::<f32>() / a[k][k];
        for i in 0..3 {
            out[i] += v[i][k] * along;
        }
    }
    Some(out.map(|x| x.clamp(-REACH, 1.0 + REACH)))
}

/// Where in a cell its vertex goes, from 0 to 1 along each axis: the average
/// of the points where the surface crosses the cell's edges. `d` holds the
/// distance at each corner. None if the surface does not pass through.
fn crossing(d: &[f32; 8]) -> Option<[f32; 3]> {
    let inside = d.iter().filter(|x| **x < 0.0).count();
    if inside == 0 || inside == 8 {
        return None;
    }
    let (mut sum, mut crossings) = ([0.0f32; 3], 0.0);
    for (a, b) in EDGES {
        if (d[a] < 0.0) != (d[b] < 0.0) {
            let t = d[a] / (d[a] - d[b]);
            for (axis, total) in sum.iter_mut().enumerate() {
                let (pa, pb) = ((a >> axis & 1) as f32, (b >> axis & 1) as f32);
                *total += pa + t * (pb - pa);
            }
            crossings += 1.0;
        }
    }
    Some(sum.map(|x| x / crossings))
}

/// A mesh and where its copies stand: one object of an exported scene for
/// each offset.
pub struct Piece<'a> {
    pub mesh: &'a Mesh,
    pub offsets: &'a [[f32; 3]],
    /// One per position, or none: its place in the textures of the skin,
    /// from 0 to 1 and with v down the picture.
    pub places: &'a [[f32; 2]],
}

/// One mesh as a binary glTF file, where it was made.
#[cfg(test)]
pub fn glb(mesh: &Mesh, name: &str) -> Result<Vec<u8>, String> {
    scene(
        &[Piece {
            mesh,
            offsets: &[[0.0; 3]],
            places: &[],
        }],
        name,
        None,
    )
}

/// The pieces as a binary glTF file (.glb): one file with the description
/// and the data. Each piece is a mesh, and each of its offsets a node that
/// shows the mesh there, so the nodes can be moved apart in another program.
///
/// glTF has z pointing at the viewer where Slime has it pointing away, so z
/// is negated and each triangle turned over. The model then looks the same
/// in a glTF viewer as in Slime's, instead of mirrored. glTF also has v
/// pointing down the picture, so v is negated.
///
/// The baked textures of a skin make one material for all pieces. They go by
/// a second set of texture coordinates, in which no two parts overlap. A skin
/// that keeps the images has a material for each of the model's, and a piece
/// a set of triangles for each material on it. The images go by the first set
/// of coordinates and only the occlusion by the second.
pub fn scene(pieces: &[Piece], name: &str, skin: Option<&Skin>) -> Result<Vec<u8>, String> {
    let pieces: Vec<&Piece> = pieces
        .iter()
        .filter(|p| !p.mesh.indices.is_empty() && !p.offsets.is_empty())
        .collect();
    if pieces.is_empty() {
        return Err("the mesh is empty, so there is nothing to export".into());
    }
    let positions = pieces
        .iter()
        .flat_map(|p| p.mesh.positions.iter().flatten());
    let offsets = pieces.iter().flat_map(|p| p.offsets.iter().flatten());
    if positions.chain(offsets).any(|x| !x.is_finite()) {
        return Err("the mesh has a position that is not a number".into());
    }
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    let mirror = |v: &[f32; 3]| [v[0], v[1], -v[2]];
    let nodes_in_all: usize = pieces.iter().map(|p| p.offsets.len()).sum();
    let mut data = Vec::new();
    let (mut meshes, mut views, mut accessors, mut nodes) = (vec![], vec![], vec![], vec![]);
    for (number, piece) in pieces.iter().enumerate() {
        let mesh = piece.mesh;
        let vertices = mesh.positions.len();
        let textured = mesh.uvs.len() == vertices;
        // Positions, normals, texture coordinates if there are any, and
        // triangles, one after the other. Each is a view and an accessor.
        let mut view = |data: &Vec<u8>, start: usize, target: u32| {
            views.push(format!(
                r#"{{"buffer":0,"byteOffset":{start},"byteLength":{},"target":{target}}}"#,
                data.len() - start
            ));
        };
        let first = accessors.len();
        let start = data.len();
        let mut low = [f32::MAX; 3];
        let mut high = [f32::MIN; 3];
        for v in &mesh.positions {
            let v = mirror(v);
            for axis in 0..3 {
                low[axis] = low[axis].min(v[axis]);
                high[axis] = high[axis].max(v[axis]);
                data.extend(v[axis].to_le_bytes());
            }
        }
        view(&data, start, 34962);
        accessors.push(format!(
            concat!(
                r#"{{"bufferView":{},"componentType":5126,"count":{},"type":"VEC3","#,
                r#""min":[{},{},{}],"max":[{},{},{}]}}"#
            ),
            first, vertices, low[0], low[1], low[2], high[0], high[1], high[2]
        ));
        let start = data.len();
        // A triangle without area has no normal. glTF wants one anyway.
        let normal = |n: &[f32; 3]| {
            if *n == [0.0; 3] {
                [0.0, 1.0, 0.0]
            } else {
                mirror(n)
            }
        };
        for x in mesh.normals.iter().flat_map(normal) {
            data.extend(x.to_le_bytes());
        }
        view(&data, start, 34962);
        accessors.push(format!(
            r#"{{"bufferView":{},"componentType":5126,"count":{vertices},"type":"VEC3"}}"#,
            first + 1
        ));
        let mut uv_attribute = String::new();
        if textured {
            let start = data.len();
            for [u, v] in &mesh.uvs {
                data.extend(u.to_le_bytes());
                data.extend((-v).to_le_bytes());
            }
            view(&data, start, 34962);
            accessors.push(format!(
                r#"{{"bufferView":{},"componentType":5126,"count":{vertices},"type":"VEC2"}}"#,
                first + 2
            ));
            uv_attribute = format!(r#","TEXCOORD_0":{}"#, first + 2);
        }
        let mut worn = false;
        if skin.is_some() && textured && piece.places.len() == vertices {
            let start = data.len();
            for x in piece.places.iter().flatten() {
                data.extend(x.to_le_bytes());
            }
            view(&data, start, 34962);
            accessors.push(format!(
                r#"{{"bufferView":{},"componentType":5126,"count":{vertices},"type":"VEC2"}}"#,
                first + 3
            ));
            uv_attribute += &format!(r#","TEXCOORD_1":{}"#, first + 3);
            worn = true;
        }
        // The triangles of each material.
        let mut parts = std::collections::BTreeMap::<Option<usize>, Vec<&[u32; 3]>>::new();
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let material = match skin.map(|skin| &skin.textures) {
                Some(Textures::Tiled { looks, .. }) if worn => {
                    let heaviest = heaviest(mesh, triangle);
                    looks.iter().position(|look| look.material == heaviest)
                }
                Some(Textures::Baked { .. }) if worn => Some(0),
                _ => None,
            };
            parts.entry(material).or_default().push(triangle);
        }
        let mut primitives = Vec::new();
        for (material, triangles) in parts {
            let start = data.len();
            for triangle in &triangles {
                for corner in [triangle[0], triangle[2], triangle[1]] {
                    data.extend(corner.to_le_bytes());
                }
            }
            view(&data, start, 34963);
            let last = accessors.len();
            accessors.push(format!(
                r#"{{"bufferView":{last},"componentType":5125,"count":{},"type":"SCALAR"}}"#,
                triangles.len() * 3
            ));
            let material = material.map_or(String::new(), |m| format!(r#","material":{m}"#));
            primitives.push(format!(
                r#"{{"attributes":{{"POSITION":{first},"NORMAL":{}{uv_attribute}}},"indices":{last}{material}}}"#,
                first + 1
            ));
        }
        meshes.push(format!(r#"{{"primitives":[{}]}}"#, primitives.join(",")));
        for (copy, offset) in piece.offsets.iter().enumerate() {
            // A lone object has the file's name. Otherwise each piece has a
            // number, and each of its copies another.
            let mut called = name.clone();
            if nodes_in_all > 1 {
                called += &format!("-{}", number + 1);
            }
            if piece.offsets.len() > 1 {
                called += &format!("-{}", copy + 1);
            }
            // Adding zero turns the -0 of a mirrored 0 into 0.
            let [x, y, z] = mirror(offset).map(|x| x + 0.0);
            let place = if *offset == [0.0; 3] {
                String::new()
            } else {
                format!(r#","translation":[{x},{y},{z}]"#)
            };
            nodes.push(format!(r#"{{"mesh":{number},"name":"{called}"{place}}}"#));
        }
    }
    let mut look = String::new();
    if let Some(skin) = skin {
        let mut images = Vec::new();
        let files: Vec<&Vec<u8>> = match &skin.textures {
            Textures::Baked {
                colour,
                finish,
                emission,
            } => [colour, finish].into_iter().chain(emission).collect(),
            Textures::Tiled { open, images, .. } => std::iter::once(open).chain(images).collect(),
        };
        for file in files {
            images.push(format!(
                r#"{{"bufferView":{},"mimeType":"image/png"}}"#,
                views.len()
            ));
            views.push(format!(
                r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
                data.len(),
                file.len()
            ));
            data.extend(file);
            data.resize(data.len().next_multiple_of(4), 0);
        }
        // What is baked stops at the rim of its picture. An image repeats.
        let textures: Vec<String> = (0..images.len())
            .map(|i| {
                let repeats = i > 0 && matches!(skin.textures, Textures::Tiled { .. });
                format!(r#"{{"sampler":{},"source":{i}}}"#, repeats as u8)
            })
            .collect();
        let materials = match &skin.textures {
            Textures::Baked { emission, .. } => format!(
                concat!(
                    r#"{{"name":"{}","pbrMetallicRoughness":{{"#,
                    r#""baseColorTexture":{{"index":0,"texCoord":1}},"#,
                    r#""metallicRoughnessTexture":{{"index":1,"texCoord":1}}}}{}}}"#
                ),
                name,
                emission.as_ref().map_or("", |_| concat!(
                    r#","emissiveFactor":[1,1,1],"#,
                    r#""emissiveTexture":{"index":2,"texCoord":1}"#
                ))
            ),
            Textures::Tiled { looks, .. } => {
                let looks = looks.iter().map(|look| {
                    let [r, g, b] = look.colour;
                    let mut emission = String::new();
                    if look.emission != [0.0; 3] {
                        let [r, g, b] = look.emission;
                        emission = format!(r#""emissiveFactor":[{r},{g},{b}],"#);
                    }
                    // The occlusion is the first texture.
                    let image = look.image.map_or(String::new(), |image| {
                        let scale = 1.0 / look.scale;
                        let offset = match look.offset {
                            [0.0, 0.0] => String::new(),
                            [x, y] => format!(r#""offset":[{x},{y}],"#),
                        };
                        format!(
                            concat!(
                                r#""baseColorTexture":{{"index":{},"texCoord":0,"extensions":{{"#,
                                r#""KHR_texture_transform":{{{}"scale":[{},{}]}}}}}},"#
                            ),
                            image + 1,
                            offset,
                            scale,
                            scale
                        )
                    });
                    format!(
                        concat!(
                            r#"{{"name":"{}-{}","pbrMetallicRoughness":{{{}"#,
                            r#""baseColorFactor":[{},{},{},1],"#,
                            r#""roughnessFactor":{},"metallicFactor":{}}},{}"#,
                            r#""occlusionTexture":{{"index":0,"texCoord":1}}}}"#
                        ),
                        name,
                        look.material,
                        image,
                        r,
                        g,
                        b,
                        look.roughness,
                        look.metallic,
                        emission
                    )
                });
                looks.collect::<Vec<_>>().join(",")
            }
        };
        // Needed to have the images at their size, but a program without it
        // can still show the model.
        if materials.contains("KHR_texture_transform") {
            look = r#""extensionsUsed":["KHR_texture_transform"],"#.into();
        }
        look += &format!(
            concat!(
                r#""materials":[{}],"textures":[{}],"#,
                r#""samplers":[{{"magFilter":9729,"minFilter":9987,"wrapS":33071,"wrapT":33071}},"#,
                r#"{{"magFilter":9729,"minFilter":9987,"wrapS":10497,"wrapT":10497}}],"#,
                r#""images":[{}],"#
            ),
            materials,
            textures.join(","),
            images.join(",")
        );
    }
    let listed: Vec<String> = (0..nodes.len()).map(|i| i.to_string()).collect();
    let mut json = format!(
        concat!(
            r#"{{"asset":{{"version":"2.0","generator":"Slime"}},"scene":0,"#,
            r#""scenes":[{{"nodes":[{}]}}],"nodes":[{}],"meshes":[{}],{}"#,
            r#""buffers":[{{"byteLength":{}}}],"bufferViews":[{}],"accessors":[{}]}}"#
        ),
        listed.join(","),
        nodes.join(","),
        meshes.join(","),
        look,
        data.len(),
        views.join(","),
        accessors.join(","),
    )
    .into_bytes();
    // Each chunk's length is a multiple of four.
    json.resize(json.len().next_multiple_of(4), b' ');
    data.resize(data.len().next_multiple_of(4), 0);

    let total = 12 + 8 + json.len() + 8 + data.len();
    let total = u32::try_from(total).map_err(|_| "the mesh is too large for one glTF file")?;
    let mut file = Vec::with_capacity(total as usize);
    file.extend(b"glTF");
    file.extend(2u32.to_le_bytes());
    file.extend(total.to_le_bytes());
    file.extend((json.len() as u32).to_le_bytes());
    file.extend(b"JSON");
    file.extend(json);
    file.extend((data.len() as u32).to_le_bytes());
    file.extend(b"BIN\0");
    file.extend(data);
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ball(radius: f32, resolution: u32) -> (Grid, Mesh) {
        let grid = Grid::around([-radius; 3], [radius; 3], resolution);
        let [nx, ny, nz] = grid.counts;
        let mut distances = Vec::new();
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let p = [i, j, k].map(|n| n as f32 * grid.cell);
                    let p = [0, 1, 2].map(|axis| grid.origin[axis] + p[axis]);
                    distances.push(p.iter().map(|x| x * x).sum::<f32>().sqrt() - radius);
                }
            }
        }
        let mesh = surface_nets(&grid, &distances);
        (grid, mesh)
    }

    #[test]
    fn a_ball_becomes_a_closed_surface_that_faces_out() {
        let (grid, mesh) = ball(1.0, 24);
        assert!(mesh.positions.len() > 500);
        assert_eq!(mesh.normals.len(), mesh.positions.len());
        for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
            let reach = p.iter().map(|x| x * x).sum::<f32>().sqrt();
            assert!((reach - 1.0).abs() < grid.cell, "{p:?}");
            let outward: f32 = (0..3).map(|i| p[i] * n[i]).sum();
            assert!(outward > 0.9 * reach, "{p:?} {n:?}");
        }
        // Closed and consistently turned: every edge of a triangle is
        // walked the other way by exactly one neighbour.
        let mut edges = std::collections::HashMap::new();
        for t in mesh.indices.as_chunks::<3>().0 {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                *edges.entry((a, b)).or_insert(0) += 1;
            }
        }
        for ((a, b), count) in &edges {
            assert_eq!((*count, edges.get(&(*b, *a))), (1, Some(&1)));
        }
    }

    #[test]
    fn a_skin_goes_by_the_second_texture_coordinates() {
        let (_, mut mesh) = ball(1.0, 8);
        mesh.uvs = mesh.positions.iter().map(|p| [p[0], p[1]]).collect();
        let places = vec![[0.25, 0.75]; mesh.positions.len()];
        let skin = Skin {
            size: [1, 1],
            textures: Textures::Baked {
                colour: vec![1, 2, 3],
                finish: vec![4, 5],
                emission: Some(vec![6]),
            },
        };
        let piece = Piece {
            mesh: &mesh,
            offsets: &[[0.0; 3]],
            places: &places,
        };
        let file = scene(&[piece], "ball", Some(&skin)).unwrap();
        let json = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
        let text = std::str::from_utf8(&file[20..20 + json]).unwrap();
        assert!(
            text.contains(r#""TEXCOORD_1":3},"indices":4,"material":0"#),
            "{text}"
        );
        assert!(
            text.contains(r#""baseColorTexture":{"index":0,"texCoord":1}"#),
            "{text}"
        );
        assert!(
            text.contains(r#""emissiveTexture":{"index":2,"texCoord":1}"#),
            "{text}"
        );
        // The three images are at the end, each from a multiple of four.
        assert_eq!(
            file[file.len() - 12..],
            [1, 2, 3, 0, 4, 5, 0, 0, 6, 0, 0, 0]
        );
    }

    #[test]
    fn a_skin_that_keeps_the_images_splits_the_triangles() {
        let (_, mut mesh) = ball(1.0, 8);
        mesh.uvs = mesh.positions.iter().map(|p| [p[0], p[1]]).collect();
        // Material 3 above, and what nothing painted below.
        let paint = |p: &[f32; 3]| [3.0, 0., 0., 0., (p[1] > 0.0) as u8 as f32, 0., 0., 0.];
        mesh.paints = mesh.positions.iter().map(paint).collect();
        let places = vec![[0.25, 0.75]; mesh.positions.len()];
        let look = |material, image| crate::skin::Look {
            material,
            colour: [1.0, 0.5, 0.25],
            image,
            roughness: 0.5,
            metallic: 0.0,
            scale: 4.0,
            offset: [0.5, 0.75],
            emission: [0.5, 0.25, 0.0],
        };
        let skin = Skin {
            size: [1, 1],
            textures: Textures::Tiled {
                open: vec![1, 2, 3, 4],
                images: vec![vec![5, 6, 7, 8]],
                looks: vec![look(0, None), look(3, Some(0))],
            },
        };
        let piece = Piece {
            mesh: &mesh,
            offsets: &[[0.0; 3]],
            places: &places,
        };
        let file = scene(&[piece], "ball", Some(&skin)).unwrap();
        let json = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
        let text = std::str::from_utf8(&file[20..20 + json]).unwrap();
        for part in [
            r#""indices":4,"material":0}"#,
            r#""indices":5,"material":1}"#,
            r#""extensionsUsed":["KHR_texture_transform"]"#,
            r#""baseColorTexture":{"index":1,"texCoord":0,"extensions":{"KHR_texture_transform":{"offset":[0.5,0.75],"scale":[0.25,0.25]}}}"#,
            r#""occlusionTexture":{"index":0,"texCoord":1}"#,
            r#""emissiveFactor":[0.5,0.25,0]"#,
            r#""textures":[{"sampler":0,"source":0},{"sampler":1,"source":1}]"#,
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        assert_eq!(file[file.len() - 8..], [1, 2, 3, 4, 5, 6, 7, 8]);
        // Every triangle is in one of the two.
        let above = mesh.indices.as_chunks::<3>().0;
        let above = above.iter().filter(|t| heaviest(&mesh, t) == 3).count();
        assert!(above > 0 && above * 3 < mesh.indices.len());
        for count in [above * 3, mesh.indices.len() - above * 3] {
            assert!(text.contains(&format!(r#""componentType":5125,"count":{count},"#)));
        }
    }

    #[test]
    fn glb_carries_texture_coordinates() {
        let (_, mut mesh) = ball(1.0, 8);
        mesh.uvs = mesh.positions.iter().map(|p| [p[0], p[1]]).collect();
        let file = glb(&mesh, "ball").unwrap();
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        let json = word(12);
        let text = std::str::from_utf8(&file[20..20 + json]).unwrap();
        assert!(text.contains(r#""TEXCOORD_0":2},"indices":3"#), "{text}");
        let data = 20 + json;
        assert_eq!(
            word(data),
            mesh.positions.len() * 32 + mesh.indices.len() * 4
        );
        // The first pair follows the positions and the normals. v is negated.
        let at = data + 8 + mesh.positions.len() * 24;
        let number = |at: usize| f32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        assert_eq!(
            [number(at), number(at + 4)],
            [mesh.uvs[0][0], -mesh.uvs[0][1]]
        );
    }

    // Sampling only near the surface gives the mesh that sampling everywhere
    // gives.
    #[test]
    fn near_the_surface_is_enough() {
        let far = |p: [f32; 3]| {
            let ball = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - 1.0;
            let q = [p[0] - 1.4, p[1] - 0.2, p[2]]
                .map(f32::abs)
                .map(|x| x - 0.5);
            let cube = q[0].max(q[1]).max(q[2]);
            ball.min(cube)
        };
        let grid = Grid::around([-1.0; 3], [1.9, 1.0, 1.0], 160);
        let [nx, ny, nz] = grid.counts.map(|n| n as usize);
        let at = |i: usize, j: usize, k: usize| {
            [i, j, k]
                .map(|n| n as f32)
                .iter()
                .zip(grid.origin)
                .map(|(n, o)| o + n * grid.cell)
                .collect::<Vec<_>>()
        };
        let mut distances = Vec::new();
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let p = at(i, j, k);
                    distances.push(far([p[0], p[1], p[2]]));
                }
            }
        }
        let dense = surface_nets(&grid, &distances);
        let mut sampled = 0;
        let sparse = near_surface(
            &Progress::default(),
            &grid,
            |origins, spacing, side| {
                let mut out = Vec::new();
                for o in origins {
                    for n in 0..side * side * side {
                        let step = [n % side, n / side % side, n / (side * side)];
                        out.push(far([0, 1, 2].map(|i| o[i] + spacing * step[i] as f32)));
                    }
                }
                sampled += out.len();
                Ok(out)
            },
            None,
        )
        .unwrap();
        assert!(dense.positions.len() > 5000);
        assert_eq!(sparse.positions.len(), dense.positions.len());
        assert_eq!(sparse.indices.len(), dense.indices.len());
        // Every vertex of one is a vertex of the other.
        let bucket = |p: &[f32; 3]| p.map(|x| (x / grid.cell).floor() as i32);
        let mut known = std::collections::HashMap::<[i32; 3], Vec<[f32; 3]>>::new();
        for p in &dense.positions {
            known.entry(bucket(p)).or_default().push(*p);
        }
        for p in &sparse.positions {
            let [x, y, z] = bucket(p);
            let near = (0..27).any(|n| {
                let at = [x + n % 3 - 1, y + n / 3 % 3 - 1, z + n / 9 - 1];
                let same = |q: &[f32; 3]| (0..3).all(|i| (p[i] - q[i]).abs() < 1e-4);
                known.get(&at).is_some_and(|all| all.iter().any(same))
            });
            assert!(near, "{p:?}");
        }
        assert!(
            sampled * 2 < distances.len(),
            "{sampled} of {}",
            distances.len()
        );
    }

    // Two planes that meet in a line, neither along the grid: every vertex
    // is on a plane, and no triangle cuts the corner between them.
    #[test]
    fn a_wedge_keeps_its_edge() {
        let unit = |n: [f32; 3]| {
            let l = n.iter().map(|x| x * x).sum::<f32>().sqrt();
            n.map(|x| x / l)
        };
        let (n1, n2) = (unit([0.3, 1.0, 0.2]), unit([1.0, -0.25, 0.4]));
        let side = |n: [f32; 3], p: [f32; 3]| (0..3).map(|i| n[i] * p[i]).sum::<f32>();
        let ball = |p: [f32; 3]| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt() - 0.9;
        let far = |p: [f32; 3]| side(n1, p).max(side(n2, p)).max(ball(p));
        let grid = Grid::around([-1.0; 3], [1.0; 3], 40);
        let mut crossings = |edges: &[[f32; 4]], cell: f32| {
            let mut out = Vec::new();
            for e in edges {
                let axis = e[3] as usize % 4;
                let at = |t: f32| {
                    let mut p = [e[0], e[1], e[2]];
                    p[axis] += t * cell;
                    p
                };
                let inside = e[3] >= 4.0;
                let (mut low, mut high) = (0.0f32, 1.0f32);
                for _ in 0..30 {
                    let middle = 0.5 * (low + high);
                    if (far(at(middle)) < 0.0) == inside {
                        low = middle;
                    } else {
                        high = middle;
                    }
                }
                let t = 0.5 * (low + high);
                let p = at(t);
                let n = if ball(p) > side(n1, p).max(side(n2, p)) {
                    unit(p)
                } else if side(n1, p) > side(n2, p) {
                    n1
                } else {
                    n2
                };
                out.push([n[0], n[1], n[2], t]);
            }
            Ok(out)
        };
        let measure = |origins: &[[f32; 3]], spacing: f32, side: u32| {
            let mut out = Vec::new();
            for o in origins {
                for n in 0..side * side * side {
                    let step = [n % side, n / side % side, n / (side * side)];
                    out.push(far([0, 1, 2].map(|i| o[i] + spacing * step[i] as f32)));
                }
            }
            Ok(out)
        };
        let progress = Progress::default();
        let mesh = near_surface(&progress, &grid, measure, Some(&mut crossings)).unwrap();
        let eps = 0.02 * grid.cell;
        // Away from the ball, which rounds the wedge off.
        let flat = |p: &[f32; 3]| ball(*p) < -3.0 * grid.cell;
        let on = |n: [f32; 3], p: &[f32; 3]| side(n, *p).abs() < eps;
        let mut off = 0;
        for p in mesh.positions.iter().filter(|p| flat(p)) {
            if !on(n1, p) && !on(n2, p) {
                off += 1;
            }
        }
        let mut cut = 0;
        let mut flats = 0;
        for t in mesh.indices.as_chunks::<3>().0 {
            let corners = t.map(|i| mesh.positions[i as usize]);
            if !corners.iter().all(flat) {
                continue;
            }
            flats += 1;
            if !corners.iter().all(|p| on(n1, p)) && !corners.iter().all(|p| on(n2, p)) {
                cut += 1;
            }
        }
        println!("{off} vertices off the planes, {cut} of {flats} triangles cut the corner");
        assert!(flats > 1000);
        // A cell that the edge passes through without crossing any of its
        // sides on one face cannot tell that the edge is there.
        assert!(off == 0 && cut * 200 < flats, "{off} {cut}");
    }

    #[test]
    fn nothing_inside_gives_no_triangles() {
        let grid = Grid::around([-1.0; 3], [1.0; 3], 8);
        let mesh = surface_nets(&grid, &vec![1.0; grid.samples()]);
        assert!(mesh.indices.is_empty() && mesh.positions.is_empty());
        assert!(glb(&mesh, "empty").is_err());
    }

    #[test]
    fn a_scene_has_a_node_for_every_copy_of_every_piece() {
        let (_, ball) = ball(1.0, 8);
        let pieces = [
            Piece {
                mesh: &ball,
                offsets: &[[0.0; 3], [3.0, 0.0, 2.0]],
                places: &[],
            },
            Piece {
                mesh: &ball,
                offsets: &[[0.0, 5.0, 0.0]],
                places: &[],
            },
        ];
        let file = scene(&pieces, "town", None).unwrap();
        let json = u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
        let text = std::str::from_utf8(&file[20..20 + json]).unwrap();
        assert!(text.contains(r#""scenes":[{"nodes":[0,1,2]}]"#), "{text}");
        // The first copy is where the mesh is. z is turned round.
        assert!(text.contains(r#"{"mesh":0,"name":"town-1-1"}"#), "{text}");
        assert!(text.contains(r#"{"mesh":0,"name":"town-1-2","translation":[3,0,-2]}"#));
        assert!(text.contains(r#"{"mesh":1,"name":"town-2","translation":[0,5,0]}"#));
        // Two meshes of three accessors each, the second after the first.
        assert_eq!(text.matches(r#""primitives""#).count(), 2);
        assert!(text.contains(r#"{"attributes":{"POSITION":3,"NORMAL":4},"indices":5}"#));
        let data = u32::from_le_bytes(file[20 + json..24 + json].try_into().unwrap()) as usize;
        assert_eq!(
            data,
            2 * (ball.positions.len() * 24 + ball.indices.len() * 4)
        );
    }

    #[test]
    fn glb_layout() {
        let (_, mesh) = ball(1.0, 8);
        let file = glb(&mesh, "a \"ball\"").unwrap();
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(
            (&file[..4], word(4), word(8)),
            (&b"glTF"[..], 2, file.len())
        );
        let json = word(12);
        assert_eq!((&file[16..20], json % 4), (&b"JSON"[..], 0));
        let text = std::str::from_utf8(&file[20..20 + json]).unwrap();
        assert!(
            text.starts_with(r#"{"asset":{"version":"2.0""#) && text.trim_end().ends_with("]}")
        );
        assert!(text.contains(r#""name":"a ball""#));
        assert!(text.contains(&format!(
            r#""count":{},"type":"SCALAR""#,
            mesh.indices.len()
        )));
        let data = 20 + json;
        assert_eq!(&file[data + 4..data + 8], b"BIN\0");
        assert_eq!(
            word(data),
            mesh.positions.len() * 24 + mesh.indices.len() * 4
        );
        assert_eq!(data + 8 + word(data), file.len());
        // No texture coordinates, so there is no attribute for them.
        assert!(!text.contains("TEXCOORD_0"));
        // The first position, with z turned round.
        let z = f32::from_le_bytes(file[data + 16..data + 20].try_into().unwrap());
        assert_eq!(z, -mesh.positions[0][2]);
    }
}

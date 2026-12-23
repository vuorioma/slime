//! Turns a grid of distances into triangles, and writes them as glTF.

/// A box of evenly spaced sample points. Sample (i, j, k) is at
/// `origin + cell * (i, j, k)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub origin: [f32; 3],
    pub cell: f32,
    /// Samples along each axis.
    pub counts: [u32; 3],
}

/// The finest grid: this many cells along the model's longest side.
pub const MAX_RESOLUTION: u32 = 256;

impl Grid {
    /// A grid over the box from `min` to `max` with `resolution` cells along
    /// its longest side, and a margin so that the surface never touches the
    /// grid's edge.
    pub fn around(min: [f32; 3], max: [f32; 3], resolution: u32) -> Self {
        let longest = (0..3).map(|i| max[i] - min[i]).fold(1e-6, f32::max);
        let cell = longest / resolution.clamp(4, MAX_RESOLUTION) as f32;
        Self {
            origin: min.map(|x| x - 2.0 * cell),
            cell,
            counts: [0, 1, 2].map(|i| ((max[i] - min[i]) / cell).ceil() as u32 + 5),
        }
    }
    pub fn samples(&self) -> usize {
        self.counts.iter().map(|n| *n as usize).product()
    }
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
    mesh
}

/// The mesh as a binary glTF file (.glb): one file with the description and
/// the data.
///
/// glTF has z pointing at the viewer where Slime has it pointing away, so z
/// is negated and each triangle turned over. The model then looks the same
/// in a glTF viewer as in Slime's, instead of mirrored. glTF also has v
/// pointing down the picture, so v is negated.
pub fn glb(mesh: &Mesh, name: &str) -> Result<Vec<u8>, String> {
    if mesh.indices.is_empty() {
        return Err("the mesh is empty, so there is nothing to export".into());
    }
    if mesh.positions.iter().flatten().any(|x| !x.is_finite()) {
        return Err("the mesh has a position that is not a number".into());
    }
    let mirror = |v: &[f32; 3]| [v[0], v[1], -v[2]];
    let mut data = Vec::new();
    for v in mesh.positions.iter().chain(&mesh.normals) {
        for x in mirror(v) {
            data.extend(x.to_le_bytes());
        }
    }
    let (vertices, corners) = (mesh.positions.len(), mesh.indices.len());
    let textured = mesh.uvs.len() == vertices;
    if textured {
        for [u, v] in &mesh.uvs {
            data.extend(u.to_le_bytes());
            data.extend((-v).to_le_bytes());
        }
    }
    for triangle in mesh.indices.as_chunks::<3>().0 {
        for corner in [triangle[0], triangle[2], triangle[1]] {
            data.extend(corner.to_le_bytes());
        }
    }
    let bytes = vertices * 12;
    // The texture coordinates, when there are any, sit between the normals
    // and the triangles and are attribute 2.
    let uv_bytes = if textured { vertices * 8 } else { 0 };
    let (uv_attribute, uv_view, uv_accessor) = if textured {
        (
            r#","TEXCOORD_0":2"#.to_owned(),
            format!(
                r#"{{"buffer":0,"byteOffset":{},"byteLength":{uv_bytes},"target":34962}},"#,
                2 * bytes
            ),
            format!(r#"{{"bufferView":2,"componentType":5126,"count":{vertices},"type":"VEC2"}},"#),
        )
    } else {
        Default::default()
    };
    let last = 2 + textured as usize;
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    for v in &mesh.positions {
        let v = mirror(v);
        for axis in 0..3 {
            low[axis] = low[axis].min(v[axis]);
            high[axis] = high[axis].max(v[axis]);
        }
    }
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    let mut json = format!(
        concat!(
            r#"{{"asset":{{"version":"2.0","generator":"Slime"}},"scene":0,"#,
            r#""scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0,"name":"{name}"}}],"#,
            r#""meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1{uv_attribute}}},"indices":{last}}}]}}],"#,
            r#""buffers":[{{"byteLength":{total}}}],"#,
            r#""bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{bytes},"target":34962}},"#,
            r#"{{"buffer":0,"byteOffset":{bytes},"byteLength":{bytes},"target":34962}},{uv_view}"#,
            r#"{{"buffer":0,"byteOffset":{indices_at},"byteLength":{index_bytes},"target":34963}}],"#,
            r#""accessors":[{{"bufferView":0,"componentType":5126,"count":{vertices},"type":"VEC3","#,
            r#""min":[{},{},{}],"max":[{},{},{}]}},"#,
            r#"{{"bufferView":1,"componentType":5126,"count":{vertices},"type":"VEC3"}},{uv_accessor}"#,
            r#"{{"bufferView":{last},"componentType":5125,"count":{corners},"type":"SCALAR"}}]}}"#
        ),
        low[0],
        low[1],
        low[2],
        high[0],
        high[1],
        high[2],
        name = name,
        total = data.len(),
        bytes = bytes,
        indices_at = 2 * bytes + uv_bytes,
        uv_attribute = uv_attribute,
        uv_view = uv_view,
        uv_accessor = uv_accessor,
        last = last,
        index_bytes = corners * 4,
        vertices = vertices,
        corners = corners,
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

    #[test]
    fn nothing_inside_gives_no_triangles() {
        let grid = Grid::around([-1.0; 3], [1.0; 3], 8);
        let mesh = surface_nets(&grid, &vec![1.0; grid.samples()]);
        assert!(mesh.indices.is_empty() && mesh.positions.is_empty());
        assert!(glb(&mesh, "empty").is_err());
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

use super::*;

#[test]
fn validate_shader() {
    let shader = shader();
    // Only surface_at carries the places that texture coordinates come from.
    let measuring = &shader[shader.find("fn distance_at").unwrap()..];
    let measuring = &measuring[..measuring.find("fn surface_at").unwrap()];
    assert!(!measuring.contains("places") && measuring.contains("return distances[0];"));
    // The tracer, and each of the shaders that add to it.
    for added in ["", SOLID, field::SAMPLE, field::PROBE] {
        let whole = format!("{shader}\n{added}");
        let module = naga::front::wgsl::parse_str(&whole)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&whole)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
    }
}

// Exercise the real interpreter without a window. The ray marcher and this
// probe share distance_at and the instruction buffer.
#[test]
#[ignore = "requires a Direct3D 12 adapter"]
fn dx12_distances() {
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::DX12,
        ..Default::default()
    });
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let probe = r#"
        @group(0) @binding(3) var<storage, read_write> samples: array<f32>;
        @compute @workgroup_size(1)
        fn probe(@builtin(global_invocation_id) id: vec3u) {
            samples[id.x] = distance_at(vec3f(f32(id.x), 0.0, 0.0));
        }
    "#;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(format!("{}\n{probe}", shader()).into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        module: &module,
        entry_point: Some("probe"),
        label: None,
        layout: None,
        compilation_options: Default::default(),
        cache: None,
    });
    let measure = |program: &crate::slime::Program| -> Vec<f32> {
        let code = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&program.ops),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            mapped_at_creation: false,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: code.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: out.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(4, 1, 1);
        }
        queue.submit([encoder.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        wgpu::util::DownloadBuffer::read_buffer(&device, &queue, &out.slice(..), move |result| {
            tx.send(result.unwrap().to_vec()).unwrap();
        });
        device.poll(wgpu::Maintain::Wait);
        let bytes = rx.recv().unwrap();
        let samples = bytes.as_chunks::<4>().0.iter();
        samples.map(|sample| f32::from_le_bytes(*sample)).collect()
    };
    let check = |program: &crate::slime::Program, expected: [f32; 4]| {
        for (actual, expected) in measure(program).into_iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 0.0001,
                "{actual} != {expected}, code {:?}",
                program.ops
            );
        }
    };
    // At 90 degrees the three centers are on +X. X=3 is outside.
    for (body, expected) in [
        (
            "(rotate [0 a 0] (union (box) (translate [0 0 1] (box)) (translate [0 0 2] (box))))",
            [-0.65, -0.65, -0.65, 0.35],
        ),
        ("(difference (box :size [4 4 4]) (sphere :radius 1))", [1., 0., 0., 1.]),
        (
            "(intersection (scale 2 (sphere :radius 1)) (box :size [3 4 4]))",
            [-1.5, -0.5, 0.5, 1.5],
        ),
        (
            "(shell 0.2 (offset 0.25 (sphere :radius 0.75)))",
            [0.9, -0.1, 0.9, 1.9],
        ),
        (
            "(smooth-union 0.4 (sphere :radius 1) (sphere :radius 1))",
            [-1.1, -0.1, 0.9, 1.9],
        ),
        (
            "(revolve (translate [2 0] (circle :radius 0.5)))",
            [1.5, 0.5, -0.5, 0.5],
        ),
        (
            "(extrude 2 (difference (rectangle :size [5 4]) (circle :radius 0.5)))",
            [0.5, -0.5, -0.5, 0.5],
        ),
        (
            "(extrude 1 (polygon [[-1 -1] [2 -1] [2 1] [-1 1]]))",
            [-0.5, -0.5, 0., 1.],
        ),
        (
            "(translate [0 0 1.5] (extrude 2 (scale 3 (circle :radius 1))))",
            [0.5, 0.5, 0.5, 0.5],
        ),
        (
            "(union (revolve (translate [1 0] (circle :radius 0.3))) (translate [3 0 0] (sphere :radius 0.5)))",
            [0.7, -0.3, 0.5, -0.5],
        ),
    ] {
        let program =
            crate::slime::encode(&format!("(defn myshape [(a 1.5707964)] {body})")).unwrap();
        check(&program, expected);
    }
    let mut p =
        crate::slime::encode("(defn myshape [(rot 1) (r 1) (gain 2)] (sphere :radius (* r gain)))")
            .unwrap();
    check(&p, [-2., -1., 0., 1.]);
    p.params[1].value = 0.5;
    p.refresh().unwrap();
    check(&p, [-1., 0., 1., 2.]);

    // Skipping must not change any distance. Taking the SKIP records out of
    // a program leaves the plain one, unless a SKIP stands in for its shape.
    let beam = "(union (box :size [3 0.15 0.15]) (sphere :radius 0.3) (translate [1.2 0 0] (sphere :radius 0.25)) \
                (translate [-1.2 0 0] (sphere :radius 0.25)) (translate [0 0.3 0] (box :size 0.2)))";
    for scene in [
        format!("(union (box :size 0.5) (translate [2 1 0] {beam}) (translate [9 0 0] {beam}))"),
        format!("(union (box :size 0.5) (rotate [0 0 0.7] {beam}) (translate [0 3 0] (rotate [0.2 0.9 -0.7] {beam})))"),
        String::from("(union (sphere :radius 0.2) (extrude 0.4 (union (circle :radius 0.3) (translate [2 0.5] (rotate 0.6 \
                 (union (rectangle :size [0.9 0.1]) (circle :radius 0.12) (translate [0.3 0] (circle :radius 0.12)) \
                 (translate [-0.3 0] (circle :radius 0.12)) (translate [0 0.1] (circle :radius 0.07)) (circle :radius 0.05)))))))"),
    ] {
        let culled = crate::slime::encode(&format!("(defn myshape [] {scene})")).unwrap();
        let mut plain = crate::slime::encode(&format!("(defn myshape [] {scene})")).unwrap();
        let mut header = 0;
        plain.ops.retain(|op| {
            if op[0] == 22 {
                header = 3;
            }
            header = header.max(1) - 1;
            header == 0 && op[0] != 22 && op[0] != 23 && op[0] != 24
        });
        assert!(plain.ops.len() + 6 <= culled.ops.len(), "{culled}");
        assert_eq!(measure(&culled), measure(&plain), "{culled}");
    }
}

// The grid sampler runs the same interpreter. A sphere's distances are known.
#[test]
#[ignore = "requires a GPU"]
fn grid_distances_and_mesh() {
    let instance = wgpu::Instance::default();
    let adapter = pollster::block_on(instance.request_adapter(&Default::default())).unwrap();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let program =
        crate::slime::encode("(defn myshape [] (translate [0.5 0 0] (sphere :radius 1)))").unwrap();
    let [low, high] = program.span;
    assert_eq!((low, high), ([-0.5, -1.0, -1.0], [1.5, 1.0, 1.0]));
    // More than one run of layers, and sides that are not multiples of four.
    let grid = crate::mesh::Grid::around(low, high, 30);
    let distances = field::Field::new(&device)
        .distances(&device, &queue, &program, &grid)
        .unwrap();
    assert_eq!(distances.len(), grid.samples());
    let [nx, ny, nz] = grid.counts.map(|n| n as usize);
    for (at, k, j, i) in [
        (0, 0, 0, 0),
        (nx * ny * nz - 1, nz - 1, ny - 1, nx - 1),
        (7 + nx * (5 + ny * 20), 20, 5, 7),
    ] {
        let p = [i, j, k].map(|n| n as f32 * grid.cell);
        let p = [0, 1, 2].map(|axis| grid.origin[axis] + p[axis]);
        let expected = ((p[0] - 0.5).powi(2) + p[1] * p[1] + p[2] * p[2]).sqrt() - 1.0;
        assert!(
            (distances[at] - expected).abs() < 1e-4,
            "{at}: {} {expected}",
            distances[at]
        );
    }
    let mesh = crate::mesh::surface_nets(&grid, &distances);
    assert!(mesh.positions.len() > 1000);
    for p in &mesh.positions {
        let reach = ((p[0] - 0.5).powi(2) + p[1] * p[1] + p[2] * p[2]).sqrt();
        assert!((reach - 1.0).abs() < grid.cell, "{p:?}");
    }
}

// surface_at carries a place beside every distance. These are places that
// can be worked out by hand.
#[test]
#[ignore = "requires a GPU"]
fn texture_coordinates_follow_the_primitives() {
    let (_, adapter) = pollster::block_on(adapter(None)).unwrap();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let field = field::Field::new(&device);
    let quarter = std::f32::consts::FRAC_PI_2;
    for (body, point, expected) in [
        // Zero at the front, and a quarter of the equator to the right.
        ("(sphere :r 1)", [0.0, 0.0, -1.0], [0.0, 0.0]),
        ("(sphere :r 2)", [2.0, 0.0, 0.0], [quarter * 2.0, 0.0]),
        ("(scale 2 (sphere :r 1))", [2.0, 0.0, 0.0], [quarter * 2.0, 0.0]),
        // Each face of a box is flat.
        ("(box :size 1.3)", [0.65, 0.1, 0.2], [0.2, 0.1]),
        ("(box :size 1.3)", [0.3, 0.65, 0.2], [0.3, 0.2]),
        ("(translate [1 0 0] (box :size 1.3))", [1.3, 0.1, -0.65], [0.3, 0.1]),
        // A wire: u along it, v around it.
        ("(extrude 2 (circle :r 0.5))", [0.5, 0.0, 0.3], [0.3, 0.0]),
        ("(extrude 2 (circle :r 0.5))", [0.0, 0.5, -0.7], [-0.7, quarter * 0.5]),
        // Its front cap is the profile's plane.
        ("(extrude 2 (circle :r 0.5))", [0.2, 0.1, -1.0], [0.2, 0.1]),
        // A rectangle's outline is walked from its lower right corner.
        ("(extrude 2 (rectangle :size [2 1]))", [1.0, 0.2, 0.0], [0.0, 0.7]),
        ("(extrude 2 (rectangle :size [2 1]))", [0.4, 0.5, 0.0], [0.0, 1.6]),
        // A polygon's from its last vertex.
        ("(extrude 2 (polygon [[1 -1] [1 1] [-1 1] [-1 -1]]))", [1.0, 0.5, 0.0], [0.0, 3.5]),
        // A ring: u around the axis at the tube's middle, v around the tube.
        ("(revolve (translate [2 0] (circle :r 0.5)))", [2.5, 0.0, 0.0], [quarter * 2.0, 0.0]),
        ("(revolve (translate [2 0] (circle :r 0.5)))", [0.0, 0.5, -2.0], [0.0, quarter * 0.5]),
        // The nearer operand of a hard union owns the surface.
        ("(union (sphere :r 1) (translate [3 0 0] (box :size 1)))", [3.5, 0.1, 0.2], [0.2, 0.1]),
        ("(difference (box :size 2) (sphere :r 0.5))", [0.0, 0.0, -0.5], [0.0, 0.0]),
        // Where both operands of a smooth union are as near, their places
        // count the same.
        (
            "(smooth-union 0.5 (translate [-1 0 0] (box :size 1)) (translate [1 0 0] (box :size 1)))",
            [0.0, 0.1, 0.2],
            [0.0, 0.1],
        ),
    ] {
        let program = crate::slime::encode(&format!("(defn myshape [] {body})")).unwrap();
        let found = field.uvs(&device, &queue, &program, &[point]).unwrap();
        for i in 0..2 {
            assert!(
                (found[0][i] - expected[i]).abs() < 1e-4,
                "{body} at {point:?}: {:?}, not {expected:?}",
                found[0]
            );
        }
    }
}

// A meshed wire keeps u along it and v around it.
#[test]
#[ignore = "requires a GPU"]
fn a_meshed_wire_has_texture_coordinates() {
    let program = crate::slime::encode("(defn myshape [] (extrude 2 (circle :r 0.5)))").unwrap();
    let mesh = pollster::block_on(mesh_headless(&program, 48)).unwrap();
    assert_eq!(mesh.uvs.len(), mesh.positions.len());
    assert_eq!(mesh.normals.len(), mesh.positions.len());
    let cell = 2.0 / 48.0;
    let mut wall = 0;
    for ((p, uv), normal) in mesh.positions.iter().zip(&mesh.uvs).zip(&mesh.normals) {
        // On the wall, not on a cap, and away from the line at the back of
        // the wire. A vertex on a rim is asked about a little way in.
        if normal[2].abs() < 0.1 && p[0] > -0.3 {
            wall += 1;
            let around = p[1].atan2(p[0]) * 0.5;
            assert!((uv[0] - p[2]).abs() < cell, "{p:?} {uv:?}");
            assert!((uv[1] - around).abs() < cell, "{p:?} {uv:?}");
        }
    }
    // Merging leaves the wall only its vertices on the rims.
    assert!(wall > 20, "{wall}");
}

// A model has as many materials as it likes, and a point of its surface
// keeps the four that weigh most there.
#[test]
#[ignore = "requires a GPU"]
fn a_point_keeps_its_four_heaviest_materials() {
    let (_, adapter) = pollster::block_on(adapter(None)).unwrap();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let field = field::Field::new(&device);
    let probe = |body: &str, points: &[[f32; 3]]| {
        let program = crate::slime::encode(&format!("(defn myshape [] {body})")).unwrap();
        field.surfaces(&device, &queue, &program, points).unwrap()
    };
    // Twelve boxes in a row, each in a material of its own.
    let row = "(union (for [i (range 12)]
        (paint (material :roughness (/ (+ i 1) 40)) (translate [(* 2 i) 0 0] (box :size 1)))))";
    let tops: Vec<[f32; 3]> = (0..12).map(|i| [2.0 * i as f32, 0.5, 0.0]).collect();
    for (i, found) in probe(row, &tops).iter().enumerate() {
        let heaviest = (0..4)
            .max_by(|a, b| found[8 + a].total_cmp(&found[8 + b]))
            .unwrap();
        assert_eq!(found[4 + heaviest], i as f32 + 1.0, "{found:?}");
        assert!((found[8 + heaviest] - 1.0).abs() < 1e-4, "{found:?}");
    }
    // Balls around a point, blended there: three keep all their weights,
    // and of six the four heaviest share the whole.
    for balls in [3, 6] {
        let ring = format!(
            "(smooth-union 1.5 (for [i (range {balls})]
               (paint (material :roughness (/ (+ i 1) 20))
                 (translate [(cos (* i (/ tau {balls}))) (sin (* i (/ tau {balls}))) 0]
                   (sphere :r 0.6)))))"
        );
        let found = probe(&ring, &[[0.05, 0.02, 0.3]])[0];
        let weights = &found[8..12];
        let painted = weights.iter().filter(|w| **w > 0.01).count();
        assert_eq!(painted, balls.min(4), "{found:?}");
        assert!(
            (weights.iter().sum::<f32>() - 1.0).abs() < 1e-4,
            "{found:?}"
        );
        // None of it fell to the default material.
        assert!(
            (0..4).all(|i| found[8 + i] == 0.0 || found[4 + i] >= 1.0),
            "{found:?}"
        );
    }
}

// The mesher samples only near the surface. On real models that has to give
// the mesh that sampling the whole grid gives.
#[test]
#[ignore = "requires a GPU"]
fn sampling_near_the_surface_meshes_the_examples_alike() {
    let (_, adapter) = pollster::block_on(adapter(None)).unwrap();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let field = field::Field::new(&device);
    for name in ["duck", "gear", "gallery"] {
        let source = std::fs::read_to_string(format!("examples/{name}.slime")).unwrap();
        let folder = std::path::Path::new("examples");
        let program = crate::slime::encode_with(&source, name, &[], folder).unwrap();
        let [low, high] = program.span;
        let grid = crate::mesh::Grid::around(low, high, 96);
        let distances = field.distances(&device, &queue, &program, &grid).unwrap();
        let dense = crate::mesh::surface_nets(&grid, &distances);
        let mut sampled = 0;
        let sparse = crate::mesh::near_surface(
            &grid,
            |origins, spacing, side| {
                sampled += origins.len() * (side * side * side) as usize;
                field.blocks(&device, &queue, &program, origins, spacing, side)
            },
            None,
        )
        .unwrap();
        println!("{name}: {sampled} of {} samples", distances.len());
        assert!(dense.positions.len() > 1000, "{name}");
        assert_eq!(sparse.positions.len(), dense.positions.len(), "{name}");
        assert_eq!(sparse.indices.len(), dense.indices.len(), "{name}");
    }
}

// Dual contouring puts vertices on the edges and corners of the model, and
// the mesh is cut there, so each face of a box is flat to its rim.
#[test]
#[ignore = "requires a GPU"]
fn a_meshed_box_keeps_its_corners_and_flat_faces() {
    // Turned, so that no face lies along the grid.
    let source = "(defn myshape [] (rotate [0.3 0.5 0.2] (box :size [2 1.4 1])))";
    let program = crate::slime::encode(source).unwrap();
    let mesh = pollster::block_on(mesh_headless(&program, 40)).unwrap();
    let [low, high] = program.span;
    let cell = (0..3).map(|i| high[i] - low[i]).fold(0.0, f32::max) / 40.0;
    // Back into the box's own axes, where it is easy to judge.
    let (device, queue) = {
        let (_, adapter) = pollster::block_on(adapter(None)).unwrap();
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap()
    };
    let field = field::Field::new(&device);
    let far = field
        .surfaces(&device, &queue, &program, &mesh.positions)
        .unwrap();
    // Every vertex is on the surface, where surface nets leaves the ones
    // along an edge up to a third of a cell inside.
    let worst = far.iter().map(|f| f[3].abs()).fold(0.0, f32::max);
    assert!(worst < 0.1 * cell, "{worst} of a cell of {cell}");
    // Nearly every normal is the normal of one of the six faces. The rest
    // are at the few places where an edge of the box passes through a cell
    // without crossing its sides on both faces.
    let mut faces: Vec<([f32; 3], usize)> = Vec::new();
    for n in &mesh.normals {
        let dot = |m: &[f32; 3]| (0..3).map(|i| n[i] * m[i]).sum::<f32>();
        match faces.iter_mut().find(|(m, _)| dot(m) > 0.9999) {
            Some((_, count)) => *count += 1,
            None => faces.push((*n, 1)),
        }
    }
    faces.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let flat: usize = faces.iter().take(6).map(|(_, count)| count).sum();
    println!("{flat} of {} normals are a face's", mesh.normals.len());
    assert!(
        flat * 100 >= mesh.normals.len() * 80,
        "{flat} of {}",
        mesh.normals.len()
    );
    assert_eq!(mesh.uvs.len(), mesh.positions.len());
    // The flat faces are few triangles, and the mesh is still closed: no
    // edge, by the places of its ends, has a triangle on one side only.
    println!("{} triangles", mesh.indices.len() / 3);
    assert!(mesh.indices.len() / 3 < 150, "{}", mesh.indices.len() / 3);
    let place = |i: u32| mesh.positions[i as usize].map(f32::to_bits);
    let mut sides = std::collections::HashMap::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (place(a), place(b));
            *sides.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    assert!(sides.values().all(|n| *n % 2 == 0), "the mesh has holes");
}

// The mesh of a turned box before it is finished: every vertex on a face,
// and next to no triangle across an edge.
#[test]
#[ignore = "requires a GPU"]
fn a_turned_box_has_its_vertices_on_its_faces() {
    let (_, adapter) = pollster::block_on(adapter(None)).unwrap();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let field = field::Field::new(&device);
    let source = "(defn myshape [] (rotate [0 0 0.3] (box :size [2 1.4 1])))";
    let program = crate::slime::encode(source).unwrap();
    let [low, high] = program.span;
    let grid = crate::mesh::Grid::around(low, high, 40);
    let mut crossings =
        |edges: &[[f32; 4]], cell: f32| field.crossings(&device, &queue, &program, edges, cell);
    let mesh = crate::mesh::near_surface(
        &grid,
        |origins, spacing, side| field.blocks(&device, &queue, &program, origins, spacing, side),
        Some(&mut crossings),
    )
    .unwrap();
    let eps = 0.02 * grid.cell;
    // Which faces a point is on, in the box's own axes: bit i for the face
    // across axis i on the positive side, bit 3 + i on the negative.
    let faces = |p: &[f32; 3], turn: f32| {
        let (s, c) = turn.sin_cos();
        let own = [c * p[0] + s * p[1], c * p[1] - s * p[0], p[2]];
        let half = [1.0, 0.7, 0.5];
        let mut on = 0u32;
        for i in 0..3 {
            if (own[i] - half[i]).abs() < eps {
                on |= 1 << i;
            }
            if (own[i] + half[i]).abs() < eps {
                on |= 8 << i;
            }
        }
        on
    };
    let count = |mesh: &crate::mesh::Mesh| {
        let off = mesh.positions.iter().filter(|p| faces(p, 0.3) == 0).count();
        let mut cut = 0;
        for t in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| faces(&mesh.positions[i as usize], 0.3));
            if a & b & c == 0 {
                cut += 1;
            }
        }
        (off, cut, mesh.positions.len(), mesh.indices.len() / 3)
    };
    let (off, cut, vertices, triangles) = count(&mesh);
    println!(
        "{off} of {vertices} vertices off the faces, {cut} of {triangles} triangles cut a corner"
    );
    assert!(off * 200 < vertices && cut * 200 < triangles);
    // Finished, it is the same surface with far fewer triangles.
    let mut mesh = mesh;
    let middles: Vec<[f32; 3]> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| mesh.positions[i as usize]);
            [0, 1, 2].map(|i| (a[i] + b[i] + c[i]) / 3.0)
        })
        .collect();
    let about = field.surfaces(&device, &queue, &program, &middles).unwrap();
    crate::simplify::finish(&mut mesh, &about, grid.cell);
    let (off_after, cut_after, vertices, triangles) = count(&mesh);
    println!("finished: {off_after} of {vertices} vertices off the faces, {cut_after} of {triangles} triangles cut a corner");
    assert!(
        off_after <= off && cut_after <= cut,
        "merging moved the surface"
    );
    // Two triangles a face, and a corner of each face at every corner.
    assert_eq!((vertices, triangles), (24, 12));
}

// An array folds space, so it has to measure as the copies written out do.
#[test]
#[ignore = "requires a GPU"]
fn an_array_measures_as_the_union_of_its_copies() {
    let (_, adapter) = pollster::block_on(adapter(None)).unwrap();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let field = field::Field::new(&device);
    // Off its origin and lopsided, so that the nearest copy is not always
    // the one whose cell the sample is in.
    let part = "(translate [0.3 0.1 0] (union (box :size [0.9 0.4 0.4]) (translate [0.3 0.3 0] (sphere :r 0.15))))";
    let folded = format!("(array 3 [0 0 1.5] (array 4 [1 0.2 0] {part}))");
    let copies = format!(
        "(union (for [k (range 3) i (range 4)] (translate [i (* 0.2 i) (* 1.5 k)] {part})))"
    );
    let mut points = Vec::new();
    for i in 0..4000 {
        // A spread of points around and between the copies.
        let f = |a: f32, span: f32| ((i as f32 * a).sin() * 43758.547).fract() * span;
        points.push([f(12.9898, 7.0) + 1.0, f(78.233, 3.0), f(37.719, 6.0) + 1.0]);
    }
    let measure = |body: &str| {
        let program = crate::slime::encode(&format!("(defn myshape [] {body})")).unwrap();
        field.surfaces(&device, &queue, &program, &points).unwrap()
    };
    let (folded, copies) = (measure(&folded), measure(&copies));
    for (i, (a, b)) in folded.iter().zip(&copies).enumerate() {
        assert!(
            (a[3] - b[3]).abs() < 1e-4,
            "{:?}: {} {}",
            points[i],
            a[3],
            b[3]
        );
    }
}

// surface_at carries eight weights beside every distance, one for each
// material slot.
#[test]
#[ignore = "requires a GPU"]
fn paint_gives_material_slots_their_weights() {
    let (_, adapter) = pollster::block_on(adapter(None)).unwrap();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    let field = field::Field::new(&device);
    let left = "(translate [-1 0 0] (box :size 1))";
    let right = "(translate [1 0 0] (box :size 1))";
    let on_left = [-1.0, 0.5, 0.0];
    let on_right = [1.0, 0.5, 0.0];
    let between = [0.0, 0.1, 0.2];
    // Each material takes the next free slot when a paint first uses it.
    let (red, green) = ("(material :color [1 0 0])", "(material :color [0 1 0])");
    for (body, point, expected) in [
        // Nothing painted is the default material.
        (left.to_owned(), on_left, [1.0, 0.0, 0.0, 0.0]),
        (
            format!("(paint {red} {left})"),
            on_left,
            [0.0, 1.0, 0.0, 0.0],
        ),
        // A hard union keeps the paint of the operand that owns the surface.
        (
            format!("(union (paint {red} {left}) (paint {green} {right}))"),
            on_left,
            [0.0, 1.0, 0.0, 0.0],
        ),
        (
            format!("(union (paint {red} {left}) (paint {green} {right}))"),
            on_right,
            [0.0, 0.0, 1.0, 0.0],
        ),
        // The inner paint wins, and the outer one takes what is unpainted.
        (
            format!("(paint {green} (union (paint {red} {left}) {right}))"),
            on_left,
            [0.0, 1.0, 0.0, 0.0],
        ),
        (
            format!("(paint {green} (union (paint {red} {left}) {right}))"),
            on_right,
            [0.0, 0.0, 1.0, 0.0],
        ),
        // A painted cutter colours the cut it leaves.
        (
            format!("(difference (box :size 2) (paint {red} (sphere :r 0.5)))"),
            [0.0, 0.0, -0.5],
            [0.0, 1.0, 0.0, 0.0],
        ),
        // Halfway through a smooth union both materials count the same.
        (
            format!("(smooth-union 0.5 (paint (material) {left}) (paint {red} {right}))"),
            between,
            [0.5, 0.5, 0.0, 0.0],
        ),
        // An outer paint fills only the unpainted half of the blend.
        (
            format!("(paint {green} (smooth-union 0.5 (paint {red} {left}) {right}))"),
            between,
            [0.0, 0.5, 0.5, 0.0],
        ),
        // Paint goes through transforms and modifiers.
        (
            format!("(rotate [0 0 0] (scale 1 (offset 0.01 (paint {red} {left}))))"),
            on_left,
            [0.0, 1.0, 0.0, 0.0],
        ),
    ] {
        let program = crate::slime::encode(&format!("(defn myshape [] {body})")).unwrap();
        let found = field.paints(&device, &queue, &program, &[point]).unwrap();
        for i in 0..4 {
            assert!(
                (found[0][i] - expected[i]).abs() < 1e-4,
                "{body} at {point:?}: {:?}, not {expected:?}",
                found[0]
            );
        }
    }
}

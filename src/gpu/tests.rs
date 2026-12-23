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
    for (p, uv) in mesh.positions.iter().zip(&mesh.uvs) {
        // Away from the caps and from the line at the back of the wire.
        if p[2].abs() < 0.8 && p[0] > -0.3 {
            wall += 1;
            let around = p[1].atan2(p[0]) * 0.5;
            assert!((uv[0] - p[2]).abs() < 1e-3, "{p:?} {uv:?}");
            assert!((uv[1] - around).abs() < cell, "{p:?} {uv:?}");
        }
    }
    assert!(wall > 500);
}

// surface_at carries four weights beside every distance, one for each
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
    for (body, point, expected) in [
        // Nothing painted is the default material.
        (left.to_owned(), on_left, [1.0, 0.0, 0.0, 0.0]),
        (format!("(paint 2 {left})"), on_left, [0.0, 0.0, 1.0, 0.0]),
        // A hard union keeps the paint of the operand that owns the surface.
        (
            format!("(union (paint 1 {left}) (paint 3 {right}))"),
            on_left,
            [0.0, 1.0, 0.0, 0.0],
        ),
        (
            format!("(union (paint 1 {left}) (paint 3 {right}))"),
            on_right,
            [0.0, 0.0, 0.0, 1.0],
        ),
        // The inner paint wins, and the outer one takes what is unpainted.
        (
            format!("(paint 2 (union (paint 1 {left}) {right}))"),
            on_left,
            [0.0, 1.0, 0.0, 0.0],
        ),
        (
            format!("(paint 2 (union (paint 1 {left}) {right}))"),
            on_right,
            [0.0, 0.0, 1.0, 0.0],
        ),
        // A painted cutter colours the cut it leaves.
        (
            "(difference (box :size 2) (paint 1 (sphere :r 0.5)))".to_owned(),
            [0.0, 0.0, -0.5],
            [0.0, 1.0, 0.0, 0.0],
        ),
        // Halfway through a smooth union both materials count the same.
        (
            format!("(smooth-union 0.5 (paint 0 {left}) (paint 1 {right}))"),
            between,
            [0.5, 0.5, 0.0, 0.0],
        ),
        // An outer paint fills only the unpainted half of the blend.
        (
            format!("(paint 3 (smooth-union 0.5 (paint 1 {left}) {right}))"),
            between,
            [0.0, 0.5, 0.0, 0.5],
        ),
        // Paint goes through transforms and modifiers.
        (
            format!("(rotate [0 0 0] (scale 1 (offset 0.01 (paint 2 {left}))))"),
            on_left,
            [0.0, 0.0, 1.0, 0.0],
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

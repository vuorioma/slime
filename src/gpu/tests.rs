use super::*;

#[test]
fn validate_shader() {
    let module = naga::front::wgsl::parse_str(SHADER)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::empty(),
    )
    .validate(&module)
    .unwrap();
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
        source: wgpu::ShaderSource::Wgsl(format!("{SHADER}\n{probe}").into()),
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
        ("(difference (box [4 4 4]) (sphere 1))", [1., 0., 0., 1.]),
        (
            "(intersection (scale 2 (sphere 1)) (box [3 4 4]))",
            [-1.5, -0.5, 0.5, 1.5],
        ),
        (
            "(shell 0.2 (offset 0.25 (sphere 0.75)))",
            [0.9, -0.1, 0.9, 1.9],
        ),
        (
            "(smooth-union 0.4 (sphere 1) (sphere 1))",
            [-1.1, -0.1, 0.9, 1.9],
        ),
        (
            "(revolve (translate [2 0] (circle 0.5)))",
            [1.5, 0.5, -0.5, 0.5],
        ),
        (
            "(extrude 2 (difference (rectangle [5 4]) (circle 0.5)))",
            [0.5, -0.5, -0.5, 0.5],
        ),
        (
            "(extrude 1 (polygon [[-1 -1] [2 -1] [2 1] [-1 1]]))",
            [-0.5, -0.5, 0., 1.],
        ),
        (
            "(translate [0 0 1.5] (extrude 2 (scale 3 (circle 1))))",
            [0.5, 0.5, 0.5, 0.5],
        ),
        (
            "(union (revolve (translate [1 0] (circle 0.3))) (translate [3 0 0] (sphere 0.5)))",
            [0.7, -0.3, 0.5, -0.5],
        ),
    ] {
        let program =
            crate::slime::encode(&format!("(defn myshape [(a 1.5707964)] {body})")).unwrap();
        check(&program, expected);
    }
    let mut p =
        crate::slime::encode("(defn myshape [rot (r 1) (gain 2)] (sphere (* r gain)))").unwrap();
    check(&p, [-2., -1., 0., 1.]);
    p.params[1].value = 0.5;
    p.refresh().unwrap();
    check(&p, [-1., 0., 1., 2.]);

    // Skipping must not change any distance. Taking the SKIP records out of
    // a program leaves the plain one, unless a SKIP stands in for its shape.
    let beam = "(union (box [3 0.15 0.15]) (sphere 0.3) (translate [1.2 0 0] (sphere 0.25)) \
                (translate [-1.2 0 0] (sphere 0.25)) (translate [0 0.3 0] (box 0.2)))";
    for scene in [
        format!("(union (box 0.5) (translate [2 1 0] {beam}) (translate [9 0 0] {beam}))"),
        format!("(union (box 0.5) (rotate [0 0 0.7] {beam}) (translate [0 3 0] (rotate [0.2 0.9 -0.7] {beam})))"),
        String::from("(union (sphere 0.2) (extrude 0.4 (union (circle 0.3) (translate [2 0.5] (rotate 0.6 \
                 (union (rectangle [0.9 0.1]) (circle 0.12) (translate [0.3 0] (circle 0.12)) \
                 (translate [-0.3 0] (circle 0.12)) (translate [0 0.1] (circle 0.07)) (circle 0.05)))))))"),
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
        crate::slime::encode("(defn myshape [] (translate [0.5 0 0] (sphere 1)))").unwrap();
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

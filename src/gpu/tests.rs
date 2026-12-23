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
// probe share distance_at and the same two input buffers.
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
        @group(0) @binding(2) var<storage, read_write> samples: array<f32>;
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
    let check = |program: &crate::slime::Program, expected: [f32; 4]| {
        let code = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&program.ops),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let frame = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(
                &program
                    .runtime
                    .frame(1, 1, std::f32::consts::FRAC_PI_2, 1.0)
                    .unwrap(),
            ),
            usage: wgpu::BufferUsages::UNIFORM,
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
                    binding: 1,
                    resource: frame.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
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
        for (sample, expected) in bytes.as_chunks::<4>().0.iter().zip(expected) {
            let actual = f32::from_le_bytes(*sample);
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
        let program = crate::slime::compile(&format!("(defn myshape [a] {body})")).unwrap();
        check(&program, expected);
    }
    let mut p =
        crate::slime::compile("(defn myshape [rot (r 1) (gain 2)] (sphere (* r gain)))").unwrap();
    check(&p, [-2., -1., 0., 1.]);
    p.runtime.params[1].value = 0.5;
    check(&p, [-1., 0., 1., 2.]);
}

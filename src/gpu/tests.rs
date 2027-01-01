use super::*;

#[test]
fn validate_shader() {
    let plain = Extras::default();
    let kinds = [(false, false), (true, false), (false, true), (true, true)];
    let [_, displaced, tapered, both] = kinds.map(|(displaced, tapered)| Extras {
        displaced,
        tapered,
        morphed: false,
        wired: false,
        cut: false,
        graded: false,
        filled: false,
        probed: false,
    });
    let morphed = Extras {
        morphed: true,
        ..plain
    };
    let all = Extras {
        morphed: true,
        ..both
    };
    let wired = Extras {
        wired: true,
        ..plain
    };
    let every = Extras { wired: true, cut: true, ..all };
    let cut = Extras { cut: true, ..plain };
    let graded = Extras { graded: true, ..plain };
    let graded_only = graded;
    let graded = Extras { probed: true, ..graded };
    let raised = Extras { displaced: true, ..graded };
    let fog = Extras { filled: true, ..plain };
    let smoke = Extras { filled: true, ..graded_only };
    let deep = Extras { filled: true, ..raised };
    let shader = shader(plain);
    assert!(!shader.contains("displaced(") && !shader.contains("swept_taper("));
    assert!(!shader.contains("34u") && !shader.contains("wire("));
    assert!(!shader.contains("38u") && super::shader(cut).contains("38u"));
    // Only surface_within carries the places that texture coordinates come from.
    let measuring = &shader[shader.find("fn distance_within").unwrap()..];
    let measuring = &measuring[..measuring.find("fn surface_within").unwrap()];
    assert!(!measuring.contains("places") && measuring.contains("return distances[0];"));
    // The tracer, and each of the shaders that add to it.
    let with = |added: &str| format!("{shader}\n{added}");
    for whole in [
        with(""),
        with(field::SAMPLE),
        with(field::PROBE),
        with(field::OPEN),
        super::shader(displaced).to_owned(),
        super::shader(tapered).to_owned(),
        super::shader(both).to_owned(),
        super::shader(morphed).to_owned(),
        super::shader(all).to_owned(),
        super::shader(wired).to_owned(),
        super::shader(every).to_owned(),
        super::shader(cut).to_owned(),
        tracer(every, true, true, true).to_owned(),
        tracer(all, true, true, true).to_owned(),
        tracer(both, true, true, true).to_owned(),
        tracer(plain, false, false, true).to_owned(),
        tracer(plain, false, true, true).to_owned(),
        tracer(plain, true, false, false).to_owned(),
        tracer(displaced, true, false, false).to_owned(),
        tracer(plain, false, true, false).to_owned(),
        tracer(both, true, true, false).to_owned(),
        with(cards::CARDS),
        with(boxes::BOXES),
        mesh_shader(),
        path_tracer(plain, false, false, false, [false, false, false]),
        path_tracer(plain, true, false, false, [false, false, false]),
        path_tracer(every, true, true, true, [true, false, false]),
        path_tracer(plain, true, false, false, [false, true, false]),
        path_tracer(deep, true, true, true, [true, true, true]),
        path_tracer(smoke, true, false, false, [true, true, false]),
        path_tracer(plain, false, false, false, [true, false, false]),
        path_tracer(plain, false, false, false, [false, true, false]),
        path_tracer(displaced, false, true, true, [false, true, false]),
        path_tracer(every, false, true, true, [true, false, false]),
        path_tracer(every, false, true, true, [true, true, false]),
        path_tracer(plain, false, false, false, [false, true, true]),
        path_tracer(displaced, false, true, true, [false, true, true]),
        path_tracer(every, false, true, true, [true, true, true]),
        tracer(graded, false, false, false).to_owned(),
        tracer(raised, false, false, false).to_owned(),
        path_tracer(raised, false, false, false, [true, true, false]),
        path_tracer(graded, false, false, false, [false, false, false]),
        path_tracer(graded, false, true, true, [true, true, true]),
        tracer(graded_only, false, false, false).to_owned(),
        path_tracer(graded_only, false, false, false, [true, false, false]),
        tracer(fog, false, false, false).to_owned(),
        tracer(smoke, true, false, false).to_owned(),
        tracer(deep, true, true, true).to_owned(),
        path_tracer(fog, false, false, false, [false, false, false]),
        path_tracer(smoke, false, false, false, [true, false, false]),
        path_tracer(smoke, false, false, false, [false, true, false]),
        path_tracer(smoke, false, true, true, [true, true, false]),
        path_tracer(deep, false, true, true, [true, true, true]),
        coarse::filler(plain),
        coarse::filler(every),
        coarse::filler(raised),
        coarse::filler(deep),
        sky::shiny_shader(),
        sky::matte_shader(),
        denoise::toning(),
    ] {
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

#[test]
fn every_card_is_in_the_tree_once() {
    let number = |i: u32, k: u32| (i.wrapping_mul(2654435761).rotate_left(k * 7) % 1000) as f32 / 100.0;
    let cards: Vec<crate::slime::Card> = (0..500)
        .map(|i| crate::slime::Card {
            // Some are all in one place.
            at: [0, 1, 2].map(|k| if i < 20 { 3.0 } else { number(i, k) }),
            across: [0.1, 0.0, number(i, 3) / 50.0],
            up: [0.0, if i % 2 == 0 { 0.3 } else { -0.3 }, 0.0],
            image: i,
        })
        .collect();
    let rows = cards::tree(&cards);
    let (count, first) = (rows[0][0], rows[0][1]);
    assert_eq!(rows.len() as u32, first + 3 * cards.len() as u32);
    let mut found = Vec::new();
    for i in 0..count {
        let [low, high] = [rows[1 + 2 * i as usize], rows[2 + 2 * i as usize]];
        assert!(high[3] > i && high[3] <= count);
        // All the cards in the boxes up to where the skip goes are in this one.
        for inner in i..high[3] {
            let content = rows[1 + 2 * inner as usize][3];
            for card in (content & 0xffffff)..(content & 0xffffff) + (content >> 24) {
                let place = (first + 3 * card) as usize;
                let card = &cards[rows[place][3] as usize];
                for axis in 0..3 {
                    let tip = card.at[axis] + card.up[axis];
                    let side = card.across[axis].abs();
                    let [low, high] = [low, high].map(|corner| f32::from_bits(corner[axis]));
                    assert!(low <= card.at[axis].min(tip) - side && high >= card.at[axis].max(tip) + side);
                }
                if inner == i {
                    found.push(card.image);
                }
            }
        }
    }
    found.sort();
    assert_eq!(found, (0..500).collect::<Vec<_>>());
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
        source: wgpu::ShaderSource::Wgsl(format!("{}\n{probe}", shader(Extras::default())).into()),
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
            "(union :smooth 0.4 (sphere :radius 1) (sphere :radius 1))",
            [-1.1, -0.1, 0.9, 1.9],
        ),
        (
            "(intersection :smooth 0.4 (sphere :radius 1) (sphere :radius 1))",
            [-0.9, 0.1, 1.1, 2.1],
        ),
        (
            "(difference :smooth 2 (box :size [4 4 4]) (sphere :radius 1))",
            [1., 0.125, 0.125, 1.],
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
            crate::slime::encode(&format!("(defn myshape [[a :default 1.5707964]] {body})")).unwrap();
        check(&program, expected);
    }
    let mut p =
        crate::slime::encode("(defn myshape [[rot :default 1] [r :default 1] [gain :default 2]] (sphere :radius (* r gain)))")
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
        plain.ops = crate::slime::without_skips(&plain.ops).into();
        assert!(plain.ops.len() + 4 <= culled.ops.len(), "{culled}");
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
        ("(sphere :radius 1)", [0.0, 0.0, -1.0], [0.0, 0.0]),
        ("(sphere :radius 2)", [2.0, 0.0, 0.0], [quarter * 2.0, 0.0]),
        ("(scale 2 (sphere :radius 1))", [2.0, 0.0, 0.0], [quarter * 2.0, 0.0]),
        // Each face of a box is flat.
        ("(box :size 1.3)", [0.65, 0.1, 0.2], [0.2, 0.1]),
        ("(box :size 1.3)", [0.3, 0.65, 0.2], [0.3, 0.2]),
        ("(translate [1 0 0] (box :size 1.3))", [1.3, 0.1, -0.65], [0.3, 0.1]),
        // The wall of a capsule goes on in v where a sphere would stand still.
        ("(capsule :radius 0.5 :height 3)", [0.0, 0.7, -0.5], [0.0, 0.7]),
        ("(capsule :radius 0.5 :height 3)", [0.5, -0.4, 0.0], [quarter * 0.5, -0.4]),
        ("(capsule :radius 0.5 :height 3)", [0.0, 1.353_553_4, -0.353_553_4], [0.0, 1.0 + quarter * 0.25]),
        // And a sphere after one is a plain sphere.
        (
            "(union (capsule :radius 0.5 :height 3) (translate [3 0 0] (sphere :radius 1)))",
            [3.0, 0.0, -1.0],
            [0.0, 0.0],
        ),
        // Around a tapered wire the outline is as long as it is there.
        ("(extrude 2 :taper 0.5 (circle :radius 1))", [0.0, 0.75, 0.0], [0.0, quarter * 0.75]),
        ("(sweep :taper 0.5 (polyline [[0 0 -1] [0 0 1]]) (circle :radius 1))", [0.0, 0.75, 0.0], [1.0, quarter * 0.75]),
        // A wire: u along it, v around it.
        ("(extrude 2 (circle :radius 0.5))", [0.5, 0.0, 0.3], [0.3, 0.0]),
        ("(extrude 2 (circle :radius 0.5))", [0.0, 0.5, -0.7], [-0.7, quarter * 0.5]),
        // Its front cap is the profile's plane.
        ("(extrude 2 (circle :radius 0.5))", [0.2, 0.1, -1.0], [0.2, 0.1]),
        // A rectangle's outline is walked from its lower right corner.
        ("(extrude 2 (rectangle :size [2 1]))", [1.0, 0.2, 0.0], [0.0, 0.7]),
        ("(extrude 2 (rectangle :size [2 1]))", [0.4, 0.5, 0.0], [0.0, 1.6]),
        // A polygon's from its last vertex.
        ("(extrude 2 (polygon [[1 -1] [1 1] [-1 1] [-1 -1]]))", [1.0, 0.5, 0.0], [0.0, 3.5]),
        // Along an arc, to its top and then its end.
        ("(extrude 2 (fill (arc [-1 0] [1 0] :radius 1)))", [0.0, 1.0, 0.0], [0.0, 2.0 + quarter]),
        ("(extrude 2 (stroke :width 0.5 (join (arc [-1 0] [1 0] :radius 1) (polyline [[1 0] [1 -2]]))))", [1.25, -1.0, 0.0], [0.0, 2.0 * quarter + 1.0]),
        // A ring: u around the axis at the tube's middle, v around the tube.
        ("(revolve (translate [2 0] (circle :radius 0.5)))", [2.5, 0.0, 0.0], [quarter * 2.0, 0.0]),
        ("(revolve (translate [2 0] (circle :radius 0.5)))", [0.0, 0.5, -2.0], [0.0, quarter * 0.5]),
        // The nearer operand of a hard union owns the surface.
        ("(union (sphere :radius 1) (translate [3 0 0] (box :size 1)))", [3.5, 0.1, 0.2], [0.2, 0.1]),
        ("(difference (box :size 2) (sphere :radius 0.5))", [0.0, 0.0, -0.5], [0.0, 0.0]),
        // Where both operands of a smooth union are as near, their places
        // count the same.
        (
            "(union :smooth 0.5 (translate [-1 0 0] (box :size 1)) (translate [1 0 0] (box :size 1)))",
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
    let program = crate::slime::encode("(defn myshape [] (extrude 2 (circle :radius 0.5)))").unwrap();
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
            "(union :smooth 1.5 (for [i (range {balls})]
               (paint (material :roughness (/ (+ i 1) 20))
                 (translate [(cos (* i (/ tau {balls}))) (sin (* i (/ tau {balls}))) 0]
                   (sphere :radius 0.6)))))"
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
    for name in ["duck", "gear", "bowling"] {
        let source = std::fs::read_to_string(format!("examples/{name}.slime")).unwrap();
        let folder = std::path::Path::new("examples");
        let program = crate::slime::encode_with(&source, name, &[], folder).unwrap();
        let [low, high] = program.span;
        let grid = crate::mesh::Grid::around(low, high, 96);
        let distances = field.distances(&device, &queue, &program, &grid).unwrap();
        let dense = crate::mesh::surface_nets(&grid, &distances);
        let mut sampled = 0;
        let sparse = crate::mesh::near_surface(
            &field.progress,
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
    // Most normals are the normal of one of the six faces. The rest are at
    // the places where an edge of the box passes through a cell without
    // crossing its sides on both faces. How many there are changes a lot with
    // where the grid falls, so this counts them over several grids.
    let (mut flat, mut all) = (0, 0);
    for resolution in 36..46 {
        let mesh = pollster::block_on(mesh_headless(&program, resolution)).unwrap();
        let mut faces: Vec<([f32; 3], usize)> = Vec::new();
        for n in &mesh.normals {
            let dot = |m: &[f32; 3]| (0..3).map(|i| n[i] * m[i]).sum::<f32>();
            match faces.iter_mut().find(|(m, _)| dot(m) > 0.9999) {
                Some((_, count)) => *count += 1,
                None => faces.push((*n, 1)),
            }
        }
        faces.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        flat += faces.iter().take(6).map(|(_, count)| count).sum::<usize>();
        all += mesh.normals.len();
    }
    println!("{flat} of {all} normals are a face's");
    assert!(flat * 100 >= all * 75, "{flat} of {all}");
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
        &field.progress,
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
    crate::simplify::finish(&field.progress, &mut mesh, &about, grid.cell, false).unwrap();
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
    let part = "(translate [0.3 0.1 0] (union (box :size [0.9 0.4 0.4]) (translate [0.3 0.3 0] (sphere :radius 0.15))))";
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

/// What surface_at finds at a spread of points in and around a model.
struct Probe {
    device: wgpu::Device,
    queue: wgpu::Queue,
    field: field::Field,
    points: Vec<[f32; 3]>,
}

impl Probe {
    fn new(reach: f32) -> Self {
        let (_, adapter) = pollster::block_on(adapter(None)).unwrap();
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
        let spread = |i: usize, a: f32| ((i as f32 * a).sin() * 43758.547).fract() * reach;
        let points = (0..6000)
            .map(|i| [spread(i, 12.9898), spread(i, 78.233), spread(i, 37.719)])
            .collect();
        let field = field::Field::new(&device);
        Self {
            device,
            queue,
            field,
            points,
        }
    }
    fn distances(&self, program: &Program) -> Vec<f32> {
        let found = self
            .field
            .surfaces(&self.device, &self.queue, program, &self.points);
        found.unwrap().iter().map(|at| at[3]).collect()
    }
    fn measure(&self, body: &str) -> Vec<f32> {
        let program = crate::slime::encode(&format!("(defn myshape [] {body})"));
        self.distances(&program.unwrap_or_else(|e| panic!("{body}: {e}")))
    }
}

// Construction measures solids with the same interpreter written in Rust.
#[test]
#[ignore = "requires a GPU"]
fn the_cpu_measures_what_the_shader_does() {
    let probe = Probe::new(4.0);
    let compare = |name: &str, program: &Program| {
        let cpu = crate::slime::measure::distances(program, &probe.points);
        for ((p, gpu), cpu) in probe.points.iter().zip(probe.distances(program)).zip(cpu) {
            let near = 2e-4 * (1.0 + gpu.abs());
            assert!((gpu - cpu).abs() < near, "{name} at {p:?}: {gpu}, {cpu}");
        }
    };
    for body in [
        "(translate [1 0.5 0] (rotate [0.3 0.7 1.1] (scale 1.4 (box :size [1 2 0.5]))))",
        "(union (sphere) (translate [2 0 0] (cylinder)) (translate [-2 0 0] (cone :top 0.2)) (torus :radius 2.5))",
        "(union :smooth 0.6 (box) (translate [0.8 0.6 0] (sphere :radius 0.7)))",
        "(intersection :smooth 0.6 (box) (translate [0.8 0.6 0] (sphere :radius 0.7)))",
        "(difference :smooth 0.6 (box) (translate [0.8 0.6 0] (sphere :radius 0.7)))",
        "(union :bevel 0.6 (box) (translate [0.8 0.6 0] (sphere :radius 0.7)))",
        "(intersection :bevel 0.6 (box) (translate [0.8 0.6 0] (sphere :radius 0.7)))",
        "(difference :bevel 0.6 (box) (translate [0.8 0.6 0] (sphere :radius 0.7)))",
        "(union (box :bevel 0.3 :corners [[0 0 0] [1 2 1]]) (translate [-1 0 0] (cylinder :smooth 0.3)))",
        "(extrude 1 (rectangle :size [1 2] :bevel 0.2) :bevel 0.2)",
        "(extrude 1 :axis [0 1 0] (rectangle :size [1 2] :smooth 0.2) :smooth 0.3)",
        "(extrude 1 :taper 0.4 (polygon [[-1 -1] [1 -1] [1.5 0.5] [0 0] [-1 1]] :smooth 0.2) :bevel 0.2)",
        "(sweep (polyline [[-2 0 0] [-1.8 0.1 0] [0 1 0] [1 1 2]]) (rectangle :size [0.6 0.9] :bevel 0.1) :bevel 0.25)",
        "(sweep :taper 0.45 (bezier [-2 0 0] [0 3 0] [2 0 2] [0 0 -1]) (circle :radius 0.5) :smooth 0.3)",
        "(union (extrude 1 (circle) :smooth 0.3) (translate [2 0 0] (extrude 1 (circle))))",
        "(union (translate [1 0 1] (box :smooth 0.3)) (translate [-1 0 0] (rotate [0.4 0 1] (cylinder :bevel 0.2))))",
        "(union (scale 1.5 (cone :bevel 0.1)) (translate [2 0 0] (cone :top 0.3 :bevel 0.1)) (translate [-2 0 0] (cone :top 0.3 :smooth 0.1)))",
        "(difference (shell 0.1 (sphere :radius 2)) (translate [1 1 0] (offset 0.2 (box))))",
        "(interpolate [[0 (box :size [1 2 3])] [1 (translate [0.5 0 0] (torus :radius 1))]] 0.3)",
        "(sweep :taper 0.2 (polyline [[-2 0 0] [0 1 0]]) (interpolate [[0 (circle)] [1 (rectangle)]] 0.6))",
        "(intersection (capsule :radius 1 :height 4) (elongate [1 0 2] (sphere :radius 1)))",
        "(extrude 2 :taper 0.4 (polygon [[-1 -1] [1 -1] [1.5 0.5] [0 0] [-1 1]]))",
        "(extrude 1 (fill (join (arc [0 2] [0 -2] :radius 2) (arc [0 -2] [0 2] :radius -3))))",
        "(extrude 1 (stroke :width 0.3 (join (arc [-2 0] [0 0] :radius 1) (polyline [[0 0] [2 1]]))))",
        "(revolve (translate [1.5 0] (rectangle :size [0.5 1])))",
        "(sweep (polyline [[-2 0 0] [0 1 0] [1 1 2]]) (rectangle :size [0.6 0.3]))",
        "(sweep (polyline [[-2 0 -2] [2 0 -2] [0 1 2] [-2 0 -2]]) (circle :radius 0.3))",
        "(sweep :taper 0.2 (polyline [[-2 0 0] [0 1 0] [1 1 2]]) (rectangle :size [0.6 0.3]))",
        // The nearest piece is found as if this were a circle, so its distance jumps
        // where two are equally near. No sample may be there: with 0.3 one is.
        "(sweep :taper 2.5 (polyline [[-2 0 0] [0 1 0] [1 1 2]]) (rectangle :size [0.6 0.3]))",
        "(sweep :taper 2.5 (polyline [[-2 0 0] [0 1 0] [1 1 2]]) (circle :radius 0.3))",
        "(sweep :taper 0.1 (bezier [-2 0 0] [0 3 0] [2 0 2] [0 0 -1]) (circle :radius 0.5))",
        "(wire :radius 0.3 (polyline [[-2 0 0] [0 1 0] [1 1 2]]))",
        "(wire :radius 0.4 (arc [-2 0 0] [2 0 0] :through [0 2 1]))",
        "(wire :radius [[0 0.8] [1 0]] (path [[-2 0 0] [0 1 0] [1 1 2] [2 -1 0]]))",
        "(translate [1 0 0] (rotate [0.4 0.2 1] (scale 1.4 (wire :radius [[0 0.2] [0.4 0.5] [1 0.1]] (path [[-1 0 0] [0 1 0] [1 0 1]])))))",
        "(array :count 4 :axis [1.5 0 0] (translate [-2 0.2 0] (sphere :radius 0.6)))",
        "(ring 7 (translate [2 0 0.3] (box :size [1 0.4 0.5])))",
        "(extrude 1 (ring 5 (translate [2 0] (circle :radius 0.5))))",
        "(mirror [1 0 0] (translate [2 0 0] (rotate [0 0 0.4] (box))))",
        "(union (for [i (range 40)] (translate [(- (* 0.2 i) 4) (sin i) (cos i)] (box :size 0.3))))",
    ] {
        let program = crate::slime::encode(&format!("(defn myshape [] {body})"));
        compare(body, &program.unwrap_or_else(|e| panic!("{body}: {e}")));
    }
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    for body in [
        "(displace \"textures/hills.png\" :height 1.3 :scale 4 (box :size [3.99 0.1 3.99]))",
        "(union :smooth 0.3 (sphere) (displace \"textures/hills.png\" :height 0.5 :scale 4 (box :size [5 0.5 5])))",
        "(difference :smooth 0.3 (displace \"textures/hills.png\" :height 0.5 :scale 4 (box :size [5 0.5 5])) (sphere))",
        "(interpolate [[0 (displace \"textures/hills.png\" :height 0.5 :scale 4 (box :size [5 0.5 5]))] [1 (sphere)]] 0.4)",
    ] {
        let source = format!("(defn myshape [] {body})");
        let program = crate::slime::encode_bare(&source, "myshape", &examples);
        compare(body, &program.unwrap_or_else(|e| panic!("{body}: {e}")));
    }
}

#[test]
#[ignore = "requires a GPU"]
fn new_shapes_measure_as_what_they_stand_for() {
    let probe = Probe::new(4.0);
    let blade = "(translate [2 0.3 0.4] (box :size [1.5 0.3 0.6]))";
    let hook = "(translate [0.9 0.2] (union (rectangle :size [0.5 0.2]) (translate [0.2 0.3] (circle :radius 0.2))))";
    for (new, old) in [
        (
            "(cylinder :radius 0.7 :height 2)",
            "(rotate [1.5707964 0 0] (extrude 2 (circle :radius 0.7)))",
        ),
        (
            "(cone :radius 1 :top 0.4 :height 2)",
            "(revolve (polygon [[-1 -1] [1 -1] [0.4 1] [-0.4 1]]))",
        ),
        (
            "(cone :radius 1 :height 2)",
            "(revolve (polygon [[-1 -1] [1 -1] [0 1]]))",
        ),
        (
            "(torus :radius 1.5 :tube 0.3)",
            "(revolve (translate [1.5 0] (circle :radius 0.3)))",
        ),
        (
            "(extrude 1 (stroke :width 0.6 (polyline [[-1 0] [1 0]])))",
            "(extrude 1 (offset 0.3 (polygon [[-1 0] [1 0] [0 0]])))",
        ),
        (
            "(cylinder :radius 0.5 :from [1 -1 0] :to [1 2 0])",
            "(translate [1 0.5 0] (cylinder :radius 0.5 :height 3))",
        ),
        (
            "(box :size [0.4 1] :from [0 0 -1] :to [0 0 2])",
            "(translate [0 0 0.5] (box :size [0.4 1 3]))",
        ),
        (
            "(extrude 1 :axis [0 1 0] (polygon [[0 0] [2 0] [0 1]]))",
            "(rotate [1.5707964 0 0] (extrude 1 (polygon [[0 0] [2 0] [0 1]])))",
        ),
        ("(elongate [1 0 2] (box :size 1))", "(box :size [2 1 3])"),
        // Halfway between two balls around one point is the ball between them.
        (
            "(interpolate [[0 (sphere :radius 1)] [1 (sphere :radius 2)]] 0.25)",
            "(sphere :radius 1.25)",
        ),
        (
            "(extrude 1 (elongate [1.5 0] (circle :radius 0.5)))",
            "(extrude 1 (stroke :width 1 (polyline [[-0.75 0] [0.75 0]])))",
        ),
        (
            "(elongate [0 2 0] (union (sphere :radius 0.5) (box :size [2 0.5 0.5]) (translate [1 0 0] (sphere :radius 0.6))))",
            "(union (capsule :radius 0.5 :height 3) (box :size [2 2.5 0.5]) (translate [1 0 0] (capsule :radius 0.6 :height 3.2)))",
        ),
        (
            "(look-at [1 0 0] (translate [0 1 -2] (sphere :radius 0.5)))",
            "(translate [2 1 0] (sphere :radius 0.5))",
        ),
        (
            "(look-at [1 2 2] (cone :radius 0.5 :from [0 0 0] :to [0 0 -3]))",
            "(cone :radius 0.5 :from [0 0 0] :to [1 2 2])",
        ),
        (
            "(look-at [0 1 0] (translate [1 0 -2] (sphere :radius 0.5)))",
            "(translate [1 2 0] (sphere :radius 0.5))",
        ),
        // x goes along the path and y stays up.
        (
            "(populate :count 3 (translate [0.5 1 0] (sphere :radius 0.3)) (polyline [[-2 0 0] [0 0 0] [0 0 -2]]))",
            "(union (translate [-1.5 1 0] (sphere :radius 0.3)) (translate [0 1 -2.5] (sphere :radius 0.3)) \
             (translate [0.35355339 1 -0.35355339] (sphere :radius 0.3)))",
        ),
        (
            "(populate :count 4 (translate [0.2 0.7 0] (sphere :radius 0.3)) (polyline [[-3 0 0] [3 0 0]]))",
            "(union (for [x [-3 -1 1 3]] (translate [(+ x 0.2) 0.7 0] (sphere :radius 0.3))))",
        ),
        // In a profile, y points away from a curve that goes around clockwise.
        (
            "(extrude 1 (populate :count 4 (translate [0 0.5] (circle :radius 0.3)) \
             (join (arc [0 2] [0 -2] :radius 2) (arc [0 -2] [0 2] :radius 2))))",
            "(extrude 1 (ring 4 (translate [2.5 0] (circle :radius 0.3))))",
        ),
        // A straight sweep is an extrusion.
        (
            "(sweep (polyline [[1 0 -1] [1 0 0] [1 0 2]]) (polygon [[0 0] [1 0] [0 0.5]]))",
            "(translate [1 0 0.5] (extrude 3 (polygon [[0 0] [1 0] [0 0.5]])))",
        ),
        (
            "(sweep (polyline [[0 0 0] [1 1 2]]) (rectangle :size [1 0.5]))",
            "(extrude :from [0 0 0] :to [1 1 2] (rectangle :size [1 0.5]))",
        ),
        (
            &format!("(ring 5 {blade})"),
            &format!("(union (for [i (range 5)] (rotate [0 (* i (/ tau 5)) 0] {blade})))"),
        ),
        (
            &format!("(ring 2 {blade})"),
            &format!("(union {blade} (rotate [0 pi 0] {blade}))"),
        ),
        (
            &format!("(extrude 1 (ring 7 {hook}))"),
            &format!("(extrude 1 (union (for [i (range 7)] (rotate (* i (/ tau 7)) {hook}))))"),
        ),
        (
            "(mirror [1 0 0] (translate [2 0.5 0] (rotate [0 0 0.4] (box :size [2 0.5 1]))))",
            "(union (translate [2 0.5 0] (rotate [0 0 0.4] (box :size [2 0.5 1]))) \
             (translate [-2 0.5 0] (rotate [0 0 -0.4] (box :size [2 0.5 1]))))",
        ),
        (
            "(mirror [1 0 0] (translate [0.5 0.5 0] (rotate [0 0 0.4] (box :size [2 0.5 1]))))",
            "(union (translate [0.5 0.5 0] (rotate [0 0 0.4] (box :size [2 0.5 1]))) \
             (translate [-0.5 0.5 0] (rotate [0 0 -0.4] (box :size [2 0.5 1]))))",
        ),
        (
            "(mirror [1 1 0] (translate [2 0 0] (sphere :radius 0.5)))",
            "(union (translate [2 0 0] (sphere :radius 0.5)) (translate [0 -2 0] (sphere :radius 0.5)))",
        ),
    ] {
        let (a, b) = (probe.measure(new), probe.measure(old));
        for ((a, b), p) in a.iter().zip(&b).zip(&probe.points) {
            assert!((a - b).abs() < 2e-4, "{new} at {p:?}: {a}, not {b}");
        }
    }
    // A capsule is as far as the line inside it.
    let (from, to) = ([-1.0, 0.5, 2.0], [1.5, -1.0, -0.5]);
    let found = probe.measure("(capsule :radius 0.4 :from [-1 0.5 2] :to [1.5 -1 -0.5])");
    for (d, p) in found.iter().zip(&probe.points) {
        let sum = |f: &dyn Fn(usize) -> f32| f(0) + f(1) + f(2);
        let along =
            sum(&|i| (p[i] - from[i]) * (to[i] - from[i])) / sum(&|i| (to[i] - from[i]).powi(2));
        let nearest = |i: usize| from[i] + (to[i] - from[i]) * along.clamp(0.0, 1.0);
        let expected = sum(&|i| (p[i] - nearest(i)).powi(2)).sqrt() - 0.4;
        assert!((d - expected).abs() < 2e-4, "{p:?}: {d}, not {expected}");
    }
}

// Arcs measure as circles do, also on the lines through their ends and
// middles, where a wrong side would tear the surface.
#[test]
#[ignore = "requires a GPU"]
fn arcs_measure_as_circles_and_as_many_lines() {
    let mut probe = Probe::new(4.0);
    for (i, p) in probe.points.iter_mut().enumerate() {
        p[2] = 0.0;
        if i % 3 == 0 {
            *p = p.map(|x| (x * 4.0).round() / 4.0);
        }
    }
    let disc = "(circle :radius 1.5)";
    let half = "(union (stroke :width 0.5 (arc [-1.5 0] [1.5 0] :radius 1.5)))";
    let pie =
        "(fill (join (polyline [[0 0] [0 2]]) (arc [0 2] [2 0] :radius 2) (polyline [[2 0] [0 0]])))";
    for (arcs, same) in [
        ("(fill (join (arc [-1.5 0] [1.5 0] :radius 1.5) (arc [1.5 0] [-1.5 0] :radius 1.5)))", disc),
        ("(fill (join (arc [0 1.5] [0 -1.5] :radius -1.5) (arc [0 -1.5] [0 1.5] :radius -1.5)))", disc),
        ("(fill (join (arc [0.9 1.2] [0.9 -1.2] :through [-1.5 0]) (arc [0.9 -1.2] [0.9 1.2] :radius -1.5)))", disc),
        // A line of this width with round ends.
        (half, "(fill (join (arc [-1.75 0] [1.75 0] :radius 1.75) (arc [1.75 0] [1.25 0] :radius 0.25) (arc [1.25 0] [-1.25 0] :radius -1.25) (arc [-1.25 0] [-1.75 0] :radius 0.25)))"),
        (pie, "(polygon (points-of (join :tolerance 1e-5 (polyline [[0 0] [0 2]]) (arc [0 2] [2 0] :radius 2))))"),
        // Cut out of a square, around the other way, and flat.
        (
            "(fill (join (polyline [[-1 -1] [1 -1]]) (arc [1 -1] [1 1] :radius 1) (arc [-1 1] [-1 -1] :radius -4)))",
            "(polygon (points-of (join :tolerance 1e-5 (polyline [[-1 -1] [1 -1]]) (arc [1 -1] [1 1] :radius 1) (arc [-1 1] [-1 -1] :radius -4))))",
        ),
        (
            "(fill (join :tolerance 1e-4 (bezier [-2 0] [-2 3] [2 3] [2 0]) (bezier [2 0] [1 -3] [-1 2] [-2 0])))",
            "(polygon (points-of (join :tolerance 3e-5 (bezier [-2 0] [-2 3] [2 3] [2 0]) (bezier [2 0] [1 -3] [-1 2] [-2 0]))))",
        ),
        (
            "(stroke :width 0.3 (bezier :tolerance 1e-4 [-2 0] [-2 3] [2 -3] [2 1]))",
            "(stroke :width 0.3 (polyline (points-of (bezier :tolerance 3e-5 [-2 0] [-2 3] [2 -3] [2 1]))))",
        ),
    ] {
        let measured = |profile: &str| probe.measure(&format!("(extrude 20 {profile})"));
        let (a, b) = (measured(arcs), measured(same));
        for ((a, b), p) in a.iter().zip(&b).zip(&probe.points) {
            assert!((a - b).abs() < 5e-4, "{arcs} at {p:?}: {a}, not {b}");
        }
    }
}

// The corners of a sweep are mitres, so a frame around a square is a box
// without its middle. The distance may be too short near a corner, never too
// long, and the surface is exact.
#[test]
#[ignore = "requires a GPU"]
fn a_sweep_meets_itself_in_mitres() {
    let probe = Probe::new(4.0);
    let swept = probe.measure(
        "(sweep (polyline [[-2 0 -2] [2 0 -2] [2 0 2] [-2 0 2] [-2 0 -2]]) (rectangle :size [0.6 1]))",
    );
    let frame = probe.measure("(difference (box :size [4.6 1 4.6]) (box :size [3.4 2 3.4]))");
    let mut inside = 0;
    for ((a, b), p) in swept.iter().zip(&frame).zip(&probe.points) {
        if b.abs() > 1e-3 {
            assert_eq!(*a < 0.0, *b < 0.0, "at {p:?}: {a} {b}");
        }
        // The difference itself is too short around the hole.
        let hole = p[0].abs().max(p[2].abs()) < 1.7;
        assert!(*a < 0.0 || hole || *a <= b + 1e-4, "at {p:?}: {a} {b}");
        inside += (*a < 0.0) as u32;
    }
    assert!(inside > 100);
}

// The walls of a taper slant, so its distance is too short, but never too
// long, and the surface is where a cone's is.
#[test]
#[ignore = "requires a GPU"]
fn a_tapered_extrusion_is_safe_to_trace() {
    let mut probe = Probe::new(4.0);
    for (top, axis, cone) in [
        ("0.4", "[0 1 0]", "(cone :radius 1.5 :top 0.6 :height 2)"),
        ("0", "[0 1 0]", "(cone :radius 1.5 :top 0.0015 :height 2)"),
        ("0.4", "[0 -1 0]", "(cone :radius 0.6 :top 1.5 :height 2)"),
        ("2", "[0 1 0]", "(cone :radius 1.5 :top 3 :height 2)"),
    ] {
        let taper = probe.measure(&format!(
            "(extrude 2 :axis {axis} :taper {top} (circle :radius 1.5))"
        ));
        let cone = probe.measure(cone);
        for ((a, b), p) in taper.iter().zip(&cone).zip(&probe.points) {
            assert!(
                (*a < 0.0) == (*b < 0.0) || b.abs() < 1e-3,
                "at {p:?}: {a}, not {b}"
            );
            assert!(a.abs() <= b.abs() + 1e-3, "at {p:?}: {a}, longer than {b}");
        }
    }
    // Away from the middle, and cut: no two samples differ by more than they
    // are apart.
    let body = "(extrude 3 :taper 0.2 (union :smooth 0.3 (translate [1.5 0.5] (circle :radius 0.6)) \
        (difference (rectangle :size 2) (translate [0.5 1.8] (circle :radius 1.2)) (offset 0.1 (rectangle :size 0.5)))))";
    let cut = "(extrude 3 :taper 0.2 (difference :smooth 0.5 (rectangle :size 2) (translate [0.5 1.2] (circle :radius 1))))";
    let both = "(extrude 3 :taper 0.2 (intersection :smooth 0.5 (rectangle :size 2) (translate [0.5 0.5] (circle :radius 1))))";
    for body in [body, cut, both] {
        let here = probe.measure(body);
        for step in [[0.02, 0.0, 0.0], [0.0, 0.0, 0.02], [0.01, 0.01, -0.014142]] {
            let points = probe.points.clone();
            for p in &mut probe.points {
                *p = [0, 1, 2].map(|i| p[i] + step[i]);
            }
            let there = probe.measure(body);
            for ((a, b), p) in here.iter().zip(&there).zip(&points) {
                assert!((a - b).abs() < 0.02 * 1.001 + 2e-5, "at {p:?}: {a} {b}");
            }
            probe.points = points;
        }
    }
}

// A tapered sweep is where a cone is, also around a corner, and stays whole
// where a thick part curls past a thin one.
#[test]
#[ignore = "requires a GPU"]
fn a_tapered_sweep_is_whole_and_safe_to_trace() {
    let mut probe = Probe::new(4.0);
    for (taper, top) in [("0.4", "0.6"), ("0", "0.0015"), ("2", "3")] {
        let straight = "[[0 -1 0] [0 -0.3 0] [0 0.2 0] [0 1 0]]";
        let sweep = probe.measure(&format!(
            "(sweep :taper {taper} (polyline {straight}) (circle :radius 1.5))"
        ));
        let cone = probe.measure(&format!("(cone :radius 1.5 :top {top} :height 2)"));
        for ((a, b), p) in sweep.iter().zip(&cone).zip(&probe.points) {
            let same = (*a < 0.0) == (*b < 0.0) || b.abs() < 1e-3;
            assert!(same, "at {p:?}: {a}, not {b}");
            // Inside, a sweep does not see how near its flat ends are.
            assert!(*a < 0.0 || *a <= b + 1e-3, "at {p:?}: {a}, longer than {b}");
        }
    }
    // Along a fine curve it is the union of balls as wide as it is there.
    let curl = |i: usize| {
        let (t, turn) = (i as f32 / 400.0, i as f32 / 400.0 * 9.0);
        let r = 1.9 - 1.6 * t;
        ([r * turn.cos(), 0.6 * t, r * turn.sin()], t)
    };
    let points: Vec<_> = (0..=400).map(curl).collect();
    let mut walked = vec![0.0f32];
    for ends in points.windows(2) {
        let step = [0, 1, 2].map(|i| ends[1].0[i] - ends[0].0[i]);
        walked.push(walked.last().unwrap() + step.iter().map(|x| x * x).sum::<f32>().sqrt());
    }
    let total = walked[400];
    let list: Vec<_> = points
        .iter()
        .map(|(p, _)| format!("[{} {} {}]", p[0], p[1], p[2]))
        .collect();
    let body = format!(
        "(sweep :taper 0.1 (polyline [{}]) (circle :radius 0.6))",
        list.join(" ")
    );
    let spread = probe.points.clone();
    probe.points = spread.iter().map(|p| p.map(|x| 0.6 * x)).collect();
    let found = probe.measure(&body);
    let mut inside = 0;
    for (d, p) in found.iter().zip(&probe.points) {
        let ball = |(i, (at, _)): (usize, &([f32; 3], f32))| {
            let away = [0, 1, 2].map(|k| p[k] - at[k]);
            away.iter().map(|x| x * x).sum::<f32>().sqrt() - 0.6 * (1.0 - 0.9 * walked[i] / total)
        };
        let balls = points.iter().enumerate().map(ball).fold(f32::MAX, f32::min);
        // The ends are flat, not round, so keep to where they are not nearest.
        let end = |at: [f32; 3]| (0..3).map(|k| (p[k] - at[k]).powi(2)).sum::<f32>().sqrt() < 0.8;
        if balls > 0.2 || end(points[0].0) || end(points[400].0) {
            continue;
        }
        assert!(
            (*d < 0.0) == (balls < 0.0) || balls.abs() < 0.02,
            "at {p:?}: {d}, not {balls}"
        );
        assert!(
            *d <= balls.max(0.0) + 0.02,
            "at {p:?}: {d}, longer than {balls}"
        );
        inside += (balls < -0.02) as u32;
    }
    assert!(inside > 50, "{inside}");
    probe.points = spread;
    // Around sharp corners no two samples differ by more than they are apart.
    for body in [
        "(sweep :taper 0.2 (polyline [[-2 0 -1] [1.5 0 -1] [1.5 0 2]]) (rectangle :size [0.8 0.5]))",
        "(sweep :taper 3 (polyline [[-2 0 -1] [1.5 0 -1] [1.5 1 2]]) (circle :radius 0.3))",
        "(wire :radius [[0 0.15] [0.3 0.6] [0.7 0.18] [1 0.45]] (polyline [[-2 0 -1] [1.5 0 -1] [1.5 1 2]]))",
        "(wire :radius [[0 0.2] [0.3 0.6] [0.6 0.3] [1 0.5]] (path [[-2 0 -1] [0 1 0] [1.5 0 -1] [1 1 2]]))",
        "(wire :radius [[0 0.1] [0.5 0.65] [1 0.1]] (arc [-1 0 0] [1 0 0] :through [0 1 0]))",
        "(wire :radius 0.4 (bezier [-2 0 0] [0 3 0] [2 0 2] [0 0 -1]))",
    ] {
        let here = probe.measure(body);
        for step in [[0.01, 0.0, 0.0], [0.0, 0.0, 0.01], [0.005, 0.005, -0.00707]] {
            let points = probe.points.clone();
            for p in &mut probe.points {
                *p = [0, 1, 2].map(|i| p[i] + step[i]);
            }
            let there = probe.measure(body);
            for ((a, b), p) in here.iter().zip(&there).zip(&points) {
                // Only near the surface: far from it the nearest piece changes.
                if a.abs() < 0.1 {
                    assert!((a - b).abs() < 0.0101 + 2e-5, "{body} at {p:?}: {a} {b}");
                }
            }
            probe.points = points;
        }
    }
}

// Skipping changes nothing that surface_at finds: a program without its SKIP
// records gives the same distances, places and paint.
#[test]
#[ignore = "requires a GPU"]
fn skipping_changes_nothing() {
    let probe = Probe::new(6.0);
    let hard = "(def red (material :color [1 0 0]))
        (def blue (material :color [0 0 1]))
        (defn thing [i]
          (let [at (randf -5 5 [i 1])
                up (randf -5 5 [i 2])
                in (randf -5 5 [i 3])]
            (translate [at up in] (rotate [i (* 2 i) 0]
              (if (= (mod i 3) 0)
                (paint red (union (box :size [2 0.3 0.3]) (sphere :radius 0.3) (cylinder :radius 0.1 :height 1)))
                (scale 0.7 (union (torus) (box :size 0.5 :bevel 0.1) (translate [0.5 1 0] (cylinder :radius 0.3 :bevel 0.1)) (paint blue (capsule :radius 0.1)) (ring 5 (translate [0.8 0 0] (cone :radius 0.1 :height 0.5))))))))))
        (defn myshape []
          (union
            (paint blue (union (for [i (range 40)] (thing i))))
            (difference
              (union (for [i (range 40 60)] (thing i)) (box :size [3 1 3]))
              (for [i (range 60 90)] (thing i)))
            (union :smooth 0.4 (box :size 1) (for [i (range 90 110)] (thing i)))
            (difference :smooth 0.4
              (union (for [i (range 120 140)] (thing i)) (translate [3 3 0] (box :size 3)))
              (for [i (range 140 170)] (thing i)))
            (intersection :smooth 0.4 (translate [-3 3 0] (box :size 3)) (union (for [i (range 170 190)] (thing i))))
            (union :bevel 0.4 (translate [0 0 4] (box :size 1)) (for [i (range 190 210)] (thing i)))
            (difference :bevel 0.4 (translate [-4 -3 2] (box :size 3)) (for [i (range 210 240)] (thing i)))
            (union :smooth 0.8 (for [i (range 12)] (translate [(* 0.1 i) -5 0] (box :size [1 0.2 1]))))
            (mirror [1 0 0] (translate [6 0 0] (scale 0.4 (union (for [i (range 110 120)] (thing i))))))
            (array 3 [0 2 0] (translate [0 -4 0] (sphere :radius 0.5)))))";
    // A region has boxes to skip as well.
    let region =
        "(union (for [i (range 12)] (translate [(- i 6) 0 0] (rotate [i 0 0] (box :size 0.8)))))";
    let soft = hard.replace(
        "(paint red",
        &format!("(paint red :region {region} :blend 0.9"),
    );
    let soft = soft.replace(
        "(paint blue (union",
        &format!("(paint blue :region {region} (union"),
    );
    for source in [hard, &soft] {
        let culled = crate::slime::encode(source).unwrap();
        let mut plain = crate::slime::encode(source).unwrap();
        plain.ops = crate::slime::without_skips(&plain.ops).into();
        assert!(plain.ops.len() + 200 < culled.ops.len());
        let find = |program: &Program| {
            let found = probe
                .field
                .surfaces(&probe.device, &probe.queue, program, &probe.points);
            found.unwrap()
        };
        let (culled, plain) = (find(&culled), find(&plain));
        for ((a, b), p) in culled.iter().zip(&plain).zip(&probe.points) {
            // The last digit of a blended weight can differ, and which of the
            // four places a material has.
            let weight = |of: &[f32; 12], material: f32| -> f32 {
                (0..4)
                    .filter(|i| of[4 + i] == material)
                    .map(|i| of[8 + i])
                    .sum()
            };
            let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
            let same = (0..4).all(|i| near(a[i], b[i]))
                && (0..4).all(|m| near(weight(a, m as f32), weight(b, m as f32)));
            assert!(same, "at {p:?}: {a:?}, not {b:?}");
        }
    }
}

#[test]
#[ignore = "requires a GPU"]
fn corners_are_less_open_than_flat_ground() {
    let probe = Probe::new(1.0);
    // A floor with its top at 0, a wall on it with its side at 0, and a
    // roof far from the wall, 0.2 above the floor.
    let body = "(union (translate [0 -0.5 0] (box :size [20 1 20]))
        (translate [-0.5 1 0] (box :size [1 4 20]))
        (translate [7 0.7 0] (box :size [4 1 4])))";
    let program = crate::slime::encode(&format!("(defn myshape [] {body})")).unwrap();
    let up = [0.0, 1.0, 0.0, 0.0];
    let spots = [
        // Open floor, also where the mesh is a little off the surface.
        [[3.0, 0.0, 0.0, 0.0], up],
        [[3.0, 0.01, 0.0, 0.0], up],
        [[3.0, -0.01, 0.0, 0.0], up],
        // Nearer and nearer to the wall, and under the roof.
        [[0.5, 0.0, 0.0, 0.0], up],
        [[0.1, 0.0, 0.0, 0.0], up],
        [[7.0, 0.0, 0.0, 0.0], up],
        // The wall, as far from the floor as the floor's spot from it.
        [[0.0, 0.1, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0]],
    ];
    let (device, queue) = (&probe.device, &probe.queue);
    let open = probe.field.open(device, queue, &program, &spots, 1.0, 0.02);
    let open = open.unwrap();
    println!("{open:?}");
    assert!(open[..3].iter().all(|x| *x > 0.99), "{open:?}");
    assert!(open[3] < 0.99 && open[4] < open[3] - 0.1, "{open:?}");
    assert!(open[5] < 0.4, "{open:?}");
    assert!((open[4] - open[6]).abs() < 0.1, "{open:?}");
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
    let long = "(box :size [2 1 1])";
    let beyond = "(translate [5 0 0] (box :size 10))";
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
            format!("(difference (box :size 2) (paint {red} (sphere :radius 0.5)))"),
            [0.0, 0.0, -0.5],
            [0.0, 1.0, 0.0, 0.0],
        ),
        // Halfway through a smooth union both materials count the same.
        (
            format!("(union :smooth 0.5 (paint (material) {left}) (paint {red} {right}))"),
            between,
            [0.5, 0.5, 0.0, 0.0],
        ),
        // So do those of a smooth cut, where the cutter meets the surface.
        (
            format!("(difference :smooth 0.5 (paint (material) (box :size 2)) (paint {red} (translate [1.5 0 0] (sphere :radius 0.5))))"),
            [1.0, 0.0, 0.0],
            [0.5, 0.5, 0.0, 0.0],
        ),
        // An outer paint fills only the unpainted half of the blend.
        (
            format!("(paint {green} (union :smooth 0.5 (paint {red} {left}) {right}))"),
            between,
            [0.0, 0.5, 0.5, 0.0],
        ),
        // Paint in a region: all inside, nothing outside, and the paint
        // around it gets the rest. The region here is everything with x > 0.
        (
            format!("(paint {green} (paint {red} :region {beyond} {long}))"),
            [0.01, 0.5, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ),
        (
            format!("(paint {green} (paint {red} :region {beyond} {long}))"),
            [-0.01, 0.5, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ),
        // With a :blend it is half on the edge, and fades as far either way.
        (
            format!("(paint {green} (paint {red} :region {beyond} :blend 0.4 {long}))"),
            [0.0, 0.5, 0.0],
            [0.0, 0.5, 0.5, 0.0],
        ),
        (
            format!("(paint {green} (paint {red} :region {beyond} :blend 0.4 {long}))"),
            [-0.2, 0.5, 0.0],
            [0.0, 0.15625, 0.84375, 0.0],
        ),
        (
            format!("(paint {green} (paint {red} :region {beyond} :blend 0.4 {long}))"),
            [-0.41, 0.5, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ),
        // The region is scaled and turned with the paint, and so is the fade.
        (
            format!("(rotate [0 pi 0] (scale 0.5 (paint {green} (paint {red} :region {beyond} :blend 0.4 {long}))))"),
            [0.1, 0.25, 0.0],
            [0.0, 0.15625, 0.84375, 0.0],
        ),
        // One region over another: the inner takes its share first.
        (
            format!("(paint {green} :region {beyond} :blend 0.4 (paint {red} :region {beyond} :blend 0.4 {long}))"),
            [0.0, 0.5, 0.0],
            [0.25, 0.5, 0.25, 0.0],
        ),
        // Of several shapes, copies and all, and next to one without paint.
        (
            format!("(union (translate [0 3 0] (box)) (paint {red} :region {beyond} :blend 0.4 (union {long} (for [i (range 1 9)] (translate [0 0 (* 3 i)] {long})))))"),
            [0.2, 0.5, 3.0],
            [0.15625, 0.84375, 0.0, 0.0],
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

#[test]
fn first_picture_is_coarser_for_longer_programs() {
    assert_eq!(first_divisor(1920, 1080, 2), 1);
    let long = first_divisor(1920, 1080, 69_478);
    assert_eq!(long, 64);
    assert!(first_divisor(1920, 1080, 5_000) < long);
}

#[test]
fn a_finer_picture_stays_clear_of_the_timeout() {
    let ms = Duration::from_millis;
    assert_eq!(finer(ms(10)), Some(ms(40)));
    assert_eq!(finer(ms(249)), Some(ms(996)));
    assert_eq!(finer(ms(250)), None);
}

#[test]
fn a_full_picture_tells_how_to_trace_the_next() {
    let ms = Duration::from_millis;
    let whole = |took, coarse, render| Whole {
        took: ms(took),
        usual: ms(took),
        coarse,
        size: [1280, 720],
        records: 1000,
        render,
    };
    assert!(whole(8, None, false).at_first() && !whole(120, None, false).at_first());
    let slow = whole(600, Some((2, ms(300))), false);
    assert!(slow.in_one(2, ms(300)) && slow.in_one(2, ms(100)));
    // This view takes twice as long.
    assert!(!slow.in_one(2, ms(600)));
    // Nothing to compare with.
    assert!(!slow.in_one(4, ms(300)) && !whole(600, None, false).in_one(2, ms(300)));
    assert!(!whole(1100, Some((2, ms(300))), false).in_one(2, ms(300)));
    assert!(!whole(600, Some((2, ms(300))), true).in_one(2, ms(300)));
    assert!(slow.like([1280, 720], 1050, false) && !slow.like([1280, 720], 2000, false));
    assert!(!slow.like([1281, 720], 1000, false) && !slow.like([1280, 720], 1000, true));
}

#[test]
fn tiles_cover_the_picture_once() {
    for (width, height, side) in [(1920, 1080, 37), (5, 3, 8), (64, 64, 32)] {
        let mut seen = vec![0; (width * height) as usize];
        let all = tiles(width, height, side);
        for [x, y, w, h] in all.into_iter().flat_map(quarters) {
            for row in y..y + h {
                for column in x..x + w {
                    seen[(row * width + column) as usize] += 1;
                }
            }
        }
        assert!(seen.iter().all(|count| *count == 1));
    }
}

#[test]
fn slower_pictures_get_smaller_tiles() {
    let ms = Duration::from_millis;
    assert_eq!(tile_side(ms(40), 4e-6), 100);
    assert_eq!(tile_side(ms(40), 1.0), SMALLEST_TILE);
    assert_eq!(tile_side(ms(40), 0.0), LARGEST_TILE);

    // Fast tiles let the next ones grow, twice as wide at most each time.
    let mut picture = Refining::new(8192, 8192, None);
    let mut sides = Vec::new();
    for _ in 0..40 {
        let tile = picture.next().unwrap();
        sides.push(tile[2]);
        picture.took(tile, Duration::from_micros(10));
    }
    assert!(sides.is_sorted() && sides[0] == 8, "{sides:?}");
    assert_eq!(picture.side, LARGEST_TILE);
    // A slow one makes them smaller, and they stay so for the next few. When
    // those are fast, it was a stall, and the tiles grow again.
    let slow = [0, 0, 64, 64];
    picture.took(slow, ms(1600));
    assert_eq!(picture.side, 20);
    for _ in 0..3 {
        let tile = picture.next().unwrap();
        picture.took(tile, Duration::from_micros(10));
    }
    assert!(picture.side <= 100, "{}", picture.side);
    for _ in 0..100 {
        let tile = picture.next().unwrap();
        picture.took(tile, Duration::from_micros(10));
    }
    assert_eq!(picture.side, LARGEST_TILE);
    // A few pixels take as long as many, so slow small tiles still grow.
    let mut picture = Refining::new(8192, 8192, None);
    for _ in 0..40 {
        let tile = picture.next().unwrap();
        picture.took(tile, ms(20));
    }
    assert_eq!(picture.side, 181);
    // Even when each takes longer than it should.
    let mut picture = Refining::new(8192, 8192, None);
    for _ in 0..40 {
        let tile = picture.next().unwrap();
        picture.took(tile, ms(80));
    }
    assert_eq!(picture.side, 128);
    // One stall of the GPU does not keep the rest tiny.
    let mut picture = Refining::new(1920, 1080, None);
    let mut count = 0;
    while let Some(tile) = picture.next() {
        count += 1;
        picture.took(tile, ms(if count == 3 { 700 } else { 20 }));
    }
    assert!(count < 200, "{count}");
    // Every pixel is traced once, however the tiles are cut.
    let mut picture = Refining::new(300, 200, None);
    let mut pixels = 0;
    while let Some(tile) = picture.next() {
        pixels += tile[2] * tile[3];
        picture.took(tile, Duration::from_micros((pixels % 900) as u64));
    }
    assert_eq!(pixels, 300 * 200);
}

// The tracer steps by the distance and the mesher skips by it, so after a
// DISPLACE it must never be more than the true one, on the steepest slopes
// and across the edges of the image too. Its sign must be right.
#[test]
#[ignore = "requires a GPU"]
fn a_displaced_distance_is_safe_and_ends_on_the_surface() {
    let (_, adapter) = pollster::block_on(adapter(None)).unwrap();
    let (device, queue) =
        pollster::block_on(adapter.request_device(&Default::default(), None)).unwrap();
    // Ridges and a plain with one tower. Not a multiple of the cells.
    let (width, height) = (50usize, 37usize);
    let mut bytes = vec![0u8; width * height];
    for (i, byte) in bytes.iter_mut().enumerate() {
        let (x, y) = (i % width, i / width);
        let ridge = 60.0 + 50.0 * (x as f32 * 0.9).sin() * (y as f32 * 0.35).cos();
        *byte = if x > 25 { 30 } else { ridge as u8 };
    }
    bytes[12 * width + 38] = 255;
    let folder = std::env::temp_dir().join(format!("slime-displace-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let rgb: Vec<u8> = bytes.iter().flat_map(|b| [*b; 3]).collect();
    let png = crate::png::bytes(width as u32, height as u32, &rgb);
    std::fs::write(folder.join("map.png"), png).unwrap();
    // By itself, and blended with a ball that is far inside of it. The
    // distances of a blend come about in another way.
    let ground = "(displace \"map.png\" :height 3 :scale 10 \
                  (translate [0 -2 0] (box :size [60 4 60])))";
    let blend = format!("(union :smooth 0.1 {ground} (translate [0 -2 0] (sphere :radius 0.5)))");
    let programs = [ground, &blend].map(|body| {
        let source = format!("(defn myshape [] {body})");
        crate::slime::encode_bare(&source, "myshape", &folder)
    });
    std::fs::remove_dir_all(&folder).unwrap();
    let [program, blended] = programs.map(Result::unwrap);

    // The surface over a place, blended as in displace.wgsl.
    let pixel = 10.0 / width as f32;
    let top = |x: f32, z: f32| {
        let at = [x / pixel + 25.0, -z / pixel + 18.5];
        let near = at.map(f32::floor);
        let weights = [0, 1].map(|i| {
            let f = at[i] - near[i] - 0.5;
            [
                0.5 * (0.5 - f).powi(2),
                0.75 - f * f,
                0.5 * (0.5 + f).powi(2),
            ]
        });
        let mut sum = 0.0;
        for j in 0..3 {
            for i in 0..3 {
                let column = (near[0] as i32 + i - 1).rem_euclid(width as i32) as usize;
                let row = (near[1] as i32 + j - 1).rem_euclid(height as i32) as usize;
                let weight = weights[0][i as usize] * weights[1][j as usize];
                sum += weight * bytes[row * width + column] as f32 / 255.0;
            }
        }
        3.0 * sum
    };
    const ACROSS: usize = 480;
    let step = 24.0 / ACROSS as f32;
    let mut surface = Vec::new();
    for j in 0..=ACROSS {
        for i in 0..=ACROSS {
            let (x, z) = (i as f32 * step - 12.0, j as f32 * step - 12.0);
            surface.push([x, top(x, z), z]);
        }
    }
    let grid = crate::mesh::Grid::around([-6.0, -0.4, -6.0], [6.0, 5.0, 6.0], 19);
    let field = field::Field::new(&device);
    let found = field.distances(&device, &queue, &program, &grid).unwrap();
    let blended = field.distances(&device, &queue, &blended, &grid).unwrap();
    let [nx, ny, _] = grid.counts.map(|n| n as usize);
    let mut share = 0.0;
    for (at, d) in found.iter().enumerate() {
        let place = [at % nx, at / nx % ny, at / (nx * ny)];
        let p = [0, 1, 2].map(|i| grid.origin[i] + place[i] as f32 * grid.cell);
        let over = p[1] - top(p[0], p[2]);
        assert!(
            d * over >= 0.0 || over.abs() < 1e-3,
            "{p:?}: {d}, {over} above"
        );
        let squares = surface
            .iter()
            .map(|s| (0..3).map(|i| (s[i] - p[i]).powi(2)).sum::<f32>());
        let nearest = squares.fold(f32::MAX, f32::min).sqrt();
        assert!(d.abs() <= nearest + 1e-3, "{p:?}: {d}, but {nearest} away");
        let blend = blended[at];
        assert!(
            blend * over >= 0.0 || over.abs() < 1e-3,
            "{p:?}: {blend}, {over} above"
        );
        assert!(
            blend.abs() <= nearest + 1e-3,
            "{p:?}: {blend}, but {nearest} away"
        );
        share += d.abs() / nearest.max(1e-3) / found.len() as f32;
    }
    // Safe, but not by taking tiny steps everywhere.
    assert!(share > 0.25, "{share}");

    // A point of the surface.
    let at = [2.3, top(2.3, -1.1), -1.1];
    let there = field.surfaces(&device, &queue, &program, &[at]).unwrap()[0];
    assert!(there[3].abs() < 1e-4, "{}", there[3]);
}

#[test]
fn a_new_model_fits_the_view() {
    for (centre, half, turn) in [
        ([0.0; 3], [0.5; 3], [0.0; 3]),
        ([90.0, 3.0, -40.0], [300.0, 40.0, 260.0], [0.0; 3]),
        ([0.2, 0.0, 0.0], [0.01, 2.0, 0.01], [0.3, 1.0, -0.4]),
    ] {
        let bound = crate::slime::Bound { centre, half, turn };
        let camera = Camera::on(&bound.corners());
        let (sy, cy) = camera.yaw.sin_cos();
        let (sp, cp) = camera.pitch.sin_cos();
        let (right, up) = ([cy, 0.0, -sy], [sy * sp, cp, cy * sp]);
        let (ahead, eye) = (camera.ahead(), camera.eye());
        let mut most = 0.0f32;
        for corner in bound.corners() {
            let along =
                |way: [f32; 3]| (0..3).map(|i| way[i] * (corner[i] - eye[i])).sum::<f32>();
            assert!(along(ahead) > 0.0);
            most = most.max(2.45 * along(right).abs().max(along(up).abs()) / along(ahead));
        }
        assert!((most - 0.85).abs() < 0.01, "{most}");
    }
}

/// The render mode goes as far as the coarse grids say, so a surface may never be nearer.
#[test]
#[ignore = "requires a GPU"]
fn a_coarse_grid_never_says_too_much() {
    let probe = Probe::new(1.0);
    let (device, queue) = (&probe.device, &probe.queue);
    let source = "(def pane (material :transmission 1)) (def jelly (material :transmission 1 :ior 1.33)) (def smoke (volume :density 3))
        (defn f [] (union
          (translate [2 0 0] (rotate [0.4 0.3 0] (box :size [1 0.02 1])))
          (union :smooth 0.3 (sphere :radius 0.5) (translate [0.6 0.3 0] (box :size 0.4)))
          (difference (translate [-2 0 0] (sphere)) (translate [-2 0.5 0] (box :size 0.9)))
          (array 5 [0.3 0 0] (translate [-0.6 -1.5 0] (cylinder :radius 0.05 :height 0.4)))
          (ring 7 (translate [0 0 2.5] (torus :radius 0.2 :tube 0.03)))
          (paint pane (translate [0 1.5 0] (rotate [0.7 0 0.5] (box :size [2 0.1 2]))))
          (paint jelly (translate [0.5 -2 0.5] (sphere :radius 0.6)))
          (paint smoke (translate [0 0 -2] (sphere :radius 0.7)))))";
    let folder = std::path::Path::new("");
    let mut program = crate::slime::encode_bare(source, "f", folder).unwrap();
    program.light().unwrap();
    let (glass, volumes) = (program.glass.clone().unwrap(), program.volumes.clone().unwrap());
    let code = Records::parted(device, &program, &glass);
    let extras = Extras::of(&program);
    let fill = || coarse::pipeline(device, extras);
    let grids = coarse::Coarse::new(device, queue, fill, &program, &code, None);
    // For each grid the exact distance beside what the grid says, at places all over it.
    let compare = r#"
        @group(0) @binding(9) var<uniform> parts: array<vec4u, 4>;
        @group(0) @binding(10) var<storage, read_write> found: array<vec4f>;
        @compute @workgroup_size(64)
        fn compare(@builtin(global_invocation_id) id: vec3u) {
            for (var which = 0u; which < 3u; which++) {
                let grid = coarse[which];
                let part = fract(f32(id.x) * vec3f(0.8191725, 0.6710436, 0.5497005));
                let p = grid.low.xyz + part * grid.counts.xyz * grid.low.w;
                records = parts[which].xy;
                var exact = distance_at(p);
                // There are two kinds of glass.
                if which == 1u { records = parts[3].xy; exact = min(exact, distance_at(p)); }
                found[3u * id.x + which] = vec4f(exact, about(p, which), grid.low.w);
            }
        }
    "#;
    let shader = format!("{}\n{}\n{compare}", shader(extras), coarse::COARSE);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        module: &module,
        entry_point: Some("compare"),
        label: None,
        layout: None,
        compilation_options: Default::default(),
        cache: None,
    });
    let (first, solids) = (glass.first as u32, glass.ops.len() as u32);
    let last = solids + volumes.ops.len() as u32;
    let [one, other] = [0, 1].map(|i| glass.pieces[i].0.clone()).map(|r| [r.start as u32, r.end as u32, 0, 0]);
    let parts = [[0, first, 0, 0], one, [solids, last, 0, 0], other];
    let parts = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::cast_slice(&parts),
        usage: wgpu::BufferUsages::UNIFORM,
    });
    const PLACES: u32 = 1 << 16;
    let size = PLACES as u64 * 48;
    let buffer = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let found = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    let entries = [(0, &code.code), (9, &parts), (10, &found)].map(|(binding, buffer)| {
        wgpu::BindGroupEntry {
            binding,
            resource: buffer.as_entire_binding(),
        }
    });
    let bind = |group, entries: &[wgpu::BindGroupEntry]| {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(group),
            entries,
        })
    };
    // This shader does not look at how dense the volumes are.
    let mut near = grids.entries();
    near.retain(|entry| entry.binding != 10);
    let groups = [bind(0, &entries), bind(1, &near)];
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &groups[0], &[]);
        pass.set_bind_group(1, &groups[1], &[]);
        pass.dispatch_workgroups(PLACES / 64, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&found, 0, &read, 0, size);
    queue.submit([encoder.finish()]);
    read.slice(..).map_async(wgpu::MapMode::Read, |result| result.unwrap());
    device.poll(wgpu::Maintain::Wait);
    let view = read.slice(..).get_mapped_range();
    let mut far = [0; 3];
    for (i, [exact, least, most, cell]) in bytemuck::cast_slice::<u8, [f32; 4]>(&view).iter().enumerate() {
        assert!(least <= exact && exact <= most, "grid {}: {least} {exact} {most}", i % 3);
        assert!(most - least < 2.0 * cell, "grid {} is there: {least} {most}", i % 3);
        far[i % 3] += (*least > *cell) as u32;
    }
    assert!(far.iter().all(|far| *far > PLACES / 20), "it helps: {far:?}");
}

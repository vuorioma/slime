//! The grids that coarse.wgsl looks distances up in, for the render mode. They are filled
//! by the interpreter once for each model, which takes far less than following the rays.
use super::*;

pub(super) const COARSE: &str = include_str!("../coarse.wgsl");

/// Appended to the interpreter. Each invocation measures at the middle of one cell.
pub(super) const FILL: &str = r#"
struct Fill {
    // The lowest corner of the grid, and the side of a cell in w.
    low: vec4f,
    // Cells along x, y and z, and in w the first z layer of this run.
    counts: vec4u,
    // The first of the records of each piece, and the one after its last. Pieces are
    // programs of their own, and the nearest of them counts. Those not used are empty.
    pieces: array<vec4u, 8>,
}
@group(1) @binding(0) var<uniform> fill: Fill;
@group(1) @binding(1) var filled: texture_storage_3d<r32float, write>;

@compute @workgroup_size(4, 4, 4)
fn fill_cells(@builtin(global_invocation_id) id: vec3u) {
    let at = vec3u(id.xy, id.z + fill.counts.w);
    if any(at >= fill.counts.xyz) { return; }
    var d = 1e9;
    for (var k = 0u; k < 8u && fill.pieces[k].y > fill.pieces[k].x; k++) {
        records = fill.pieces[k].xy;
        d = min(d, distance_at(fill.low.xyz + (vec3f(at) + 0.5) * fill.low.w));
    }
    textureStore(filled, at, vec4f(d, 0.0, 0.0, 0.0));
}
"#;

/// About how many cells a grid has. Each takes four bytes.
const CELLS: f32 = (1 << 23) as f32;
/// The most along one side.
const LONGEST: f32 = 1024.0;
/// How long one command should take, so that the screen is never held up.
const PACE: Duration = Duration::from_millis(10);

/// The shader that fills them.
pub(super) fn filler(extras: Extras) -> String {
    let interpreter = shader(extras);
    if extras.filled {
        // It runs a part of the records already.
        format!("{interpreter}\n{FILL}")
    } else {
        format!("{}\nvar<private> records: vec2u;\n{FILL}", ranged(interpreter))
    }
}

/// What makes the grids of all models with the same `Extras`.
pub(super) fn pipeline(device: &wgpu::Device, extras: Extras) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Slime interpreter, filling a coarse grid"),
        source: wgpu::ShaderSource::Wgsl(filler(extras).into()),
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("Fill a coarse grid"),
        layout: None,
        module: &module,
        entry_point: Some("fill_cells"),
        compilation_options: Default::default(),
        cache: None,
    })
}

/// A grid to fill.
struct Grid {
    low: [f32; 3],
    cell: f32,
    counts: [u32; 3],
    /// The records of each program that is in it.
    pieces: Vec<std::ops::Range<usize>>,
}

impl Grid {
    /// Over this box. None if it is empty or has no end.
    fn over([low, high]: [[f32; 3]; 2], pieces: Vec<std::ops::Range<usize>>) -> Option<Self> {
        let sides = [0, 1, 2].map(|i| high[i] - low[i]);
        let longest = sides.into_iter().fold(0.0, f32::max);
        if pieces.iter().all(|records| records.is_empty()) || !sides.iter().all(|side| side.is_finite()) || longest <= 0.0 {
            return None;
        }
        // Flat is as good as this thin.
        let sides = sides.map(|side| side.max(1e-3 * longest));
        let cell = (sides.iter().product::<f32>() / CELLS).cbrt().max(longest / LONGEST);
        Some(Self {
            low,
            cell,
            counts: sides.map(|side| (side / cell).ceil().clamp(1.0, LONGEST) as u32),
            pieces,
        })
    }
}

/// The grids of coarse.wgsl on the GPU.
pub(super) struct Coarse {
    about: wgpu::Buffer,
    near: [wgpu::TextureView; 3],
    /// How dense the volumes can be, if there are any.
    density: Option<wgpu::TextureView>,
}

impl Coarse {
    /// For a program that `Program::light` has been called on, whose records with the
    /// volumes are `code`.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipeline: impl FnOnce() -> wgpu::ComputePipeline,
        program: &Program,
        code: &Records,
        heights: Option<&Heights>,
    ) -> Self {
        let around = |centre: [f32; 3], half: [f32; 3]| {
            [-1.0, 1.0].map(|side| [0, 1, 2].map(|i| centre[i] + side * half[i]))
        };
        let (first, solids) = match &program.glass {
            Some(glass) => (glass.first, glass.ops.len()),
            None => (program.ops.len(), program.ops.len()),
        };
        let glass = program.glass.as_ref();
        let volumes = program.volumes.as_ref();
        let grids = [
            program.bound.and_then(|_| Grid::over(program.span, vec![0..first])),
            glass.and_then(|glass| {
                let pieces = glass.pieces.iter().map(|(records, _)| records.clone()).collect();
                Grid::over(around(glass.centre, glass.half), pieces)
            }),
            volumes.and_then(|volumes| {
                let bound = &volumes.bound;
                Grid::over([bound.min, bound.max], vec![solids..solids + volumes.ops.len()])
            }),
        ];
        let textures = grids.each_ref().map(|grid| {
            let [width, height, depth_or_array_layers] =
                grid.as_ref().map_or([1; 3], |grid| grid.counts);
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Coarse distances"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        });
        let near = textures.each_ref().map(|texture| texture.create_view(&Default::default()));
        let mut numbers = Vec::new();
        for grid in &grids {
            let (low, counts) = match grid {
                Some(Grid { low: [x, y, z], cell, counts, .. }) => {
                    let [w, h, d] = counts.map(|count| count as f32);
                    ([*x, *y, *z, *cell], [w, h, d, 0.0])
                }
                None => ([0.0, 0.0, 0.0, 1.0], [0.0; 4]),
            };
            numbers.extend([low, counts]);
        }
        let dense = volumes.map(|volumes| volumes.densest(&program.materials));
        let density = dense.as_ref().map(|dense| {
            let ([x, y, z], [w, h, d]) = (dense.low, dense.counts);
            numbers.extend([[x, y, z, dense.cell], [w as f32, h as f32, d as f32, 0.0]]);
            let texture = device.create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("Greatest densities"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: d,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format: wgpu::TextureFormat::R32Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                bytemuck::cast_slice(&dense.most),
            );
            texture.create_view(&Default::default())
        });
        numbers.resize(8, [0.0, 0.0, 0.0, 1.0]);
        let about = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Where the coarse grids are"),
            contents: bytemuck::cast_slice(&numbers),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        if grids.iter().any(Option::is_some) {
            let pipeline = pipeline();
            let mut entries = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: code.code.as_entire_binding(),
            }];
            entries.extend(heights.map(Heights::entry));
            let program = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Slime program"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            });
            for (grid, view) in grids.iter().zip(&near) {
                if let Some(grid) = grid {
                    grid.fill(device, queue, &pipeline, &program, view);
                }
            }
        }
        Self { about, near, density }
    }

    /// Bindings 6 to 10 of group 1.
    pub fn entries(&self) -> Vec<wgpu::BindGroupEntry<'_>> {
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 6,
            resource: self.about.as_entire_binding(),
        }];
        entries.extend(self.near.iter().zip(7..).map(|(view, binding)| {
            wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::TextureView(view),
            }
        }));
        entries.extend(self.density.as_ref().map(|view| wgpu::BindGroupEntry {
            binding: 10,
            resource: wgpu::BindingResource::TextureView(view),
        }));
        entries
    }
}

impl Grid {
    /// Fills it a few layers at a time, in short commands.
    fn fill(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipeline: &wgpu::ComputePipeline,
        program: &wgpu::BindGroup,
        view: &wgpu::TextureView,
    ) {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Layers to fill"),
            size: 32 + 16 * crate::slime::MOST_PIECES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let target = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Coarse grid to fill"),
            layout: &pipeline.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
            ],
        });
        let [w, h, d] = self.counts;
        let [x, y, z] = self.low.map(f32::to_bits);
        let (mut layer, mut next) = (0, 4);
        while layer < d {
            let count = next.min(d - layer);
            let mut words = vec![[x, y, z, self.cell.to_bits()], [w, h, d, layer]];
            words.extend(self.pieces.iter().map(|records| [records.start as u32, records.end as u32, 0, 0]));
            words.resize(2 + crate::slime::MOST_PIECES, [0; 4]);
            queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&words));
            let started = Instant::now();
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, program, &[]);
                pass.set_bind_group(1, &target, &[]);
                pass.dispatch_workgroups(w.div_ceil(4), h.div_ceil(4), count.div_ceil(4));
            }
            queue.submit([encoder.finish()]);
            device.poll(wgpu::Maintain::Wait);
            layer += count;
            let time = started.elapsed();
            super::rest(time);
            let fits = PACE.as_secs_f64() / time.as_secs_f64().max(1e-6);
            next = ((count as f64 * fits.min(2.0)) as u32 / 4 * 4).max(4);
        }
    }
}

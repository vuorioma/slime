//! Runs the interpreter in a compute pass: to fill a grid with distances,
//! and to find the texture coordinates at a list of points.
use super::shader;
use crate::mesh::Grid;
use crate::slime::Program;
use wgpu::util::DeviceExt;

/// Appended to the interpreter. Each invocation samples one grid point.
pub(super) const SAMPLE: &str = r#"
struct Grid {
    // The first sample's position, and the spacing in w.
    origin: vec4f,
    // Samples along x, y and z, and in w the first z layer of this run.
    counts: vec4u,
}
@group(1) @binding(0) var<uniform> grid: Grid;
@group(1) @binding(1) var<storage, read_write> samples: array<f32>;

@compute @workgroup_size(4, 4, 4)
fn sample(@builtin(global_invocation_id) id: vec3u) {
    let at = vec3u(id.xy, id.z + grid.counts.w);
    if any(at >= grid.counts.xyz) { return; }
    let p = grid.origin.xyz + vec3f(at) * grid.origin.w;
    samples[at.x + grid.counts.x * (at.y + grid.counts.y * at.z)] = distance_at(p);
}
"#;

/// Layers of the grid sampled by one command. A whole fine grid of a heavy
/// model in one command could run long enough for Windows to reset the GPU.
const LAYERS: u32 = 16;

/// Appended to the interpreter. Each invocation looks up one point.
pub(super) const PROBE: &str = r#"
// The first point of this run, and how many points there are.
@group(1) @binding(0) var<uniform> run: vec4u;
@group(1) @binding(1) var<storage, read> points: array<vec4f>;
// Two for each point: the place, then the weights of the material slots.
@group(1) @binding(2) var<storage, read_write> found: array<vec4f>;

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x + run.x;
    if i >= run.y { return; }
    let surface = surface_at(points[i].xyz);
    found[2u * i] = vec4f(surface.place, surface.distance);
    found[2u * i + 1u] = surface.paint;
}
"#;

/// Points looked up by one command, for the reason LAYERS has.
const POINTS: u32 = 1 << 16;

pub struct Field {
    pipeline: wgpu::ComputePipeline,
    probe: wgpu::ComputePipeline,
}

/// Copies a buffer that the GPU wrote back to the CPU.
fn read<T: bytemuck::Pod>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    written: &wgpu::Buffer,
    size: u64,
) -> Result<Vec<T>, String> {
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Results, readable"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(written, 0, &read, 0, size);
    queue.submit([encoder.finish()]);

    let (sender, mapped) = std::sync::mpsc::channel();
    read.slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
    device.poll(wgpu::Maintain::Wait);
    mapped
        .recv()
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    let values = bytemuck::cast_slice(&read.slice(..).get_mapped_range()).to_vec();
    Ok(values)
}

impl Field {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Slime interpreter, sampling a grid"),
            source: wgpu::ShaderSource::Wgsl(format!("{}\n{SAMPLE}", shader()).into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Sample distances"),
            layout: None,
            module: &module,
            entry_point: Some("sample"),
            compilation_options: Default::default(),
            cache: None,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Slime interpreter, looking up points"),
            source: wgpu::ShaderSource::Wgsl(format!("{}\n{PROBE}", shader()).into()),
        });
        let probe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Find texture coordinates"),
            layout: None,
            module: &module,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { pipeline, probe }
    }

    /// The program's distance at every sample of the grid, in the order x
    /// fastest, then y, then z.
    pub fn distances(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        grid: &Grid,
    ) -> Result<Vec<f32>, String> {
        let size = (grid.samples() * 4) as u64;
        let limit = device
            .limits()
            .max_storage_buffer_binding_size
            .min(u32::MAX - 3) as u64;
        if size > limit {
            return Err(format!(
                "a grid of {:?} samples is too large for this GPU",
                grid.counts
            ));
        }
        let code = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Slime instructions"),
            contents: bytemuck::cast_slice(&program.ops),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Grid"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let samples = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Distances"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let interpreter = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Slime program"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: code.as_entire_binding(),
            }],
        });
        let target = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Grid and distances"),
            layout: &self.pipeline.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: samples.as_entire_binding(),
                },
            ],
        });

        let [nx, ny, nz] = grid.counts;
        let [x, y, z] = grid.origin;
        for first in (0..nz).step_by(LAYERS as usize) {
            let mut words = [0u32; 8];
            words[..4].copy_from_slice(&[x, y, z, grid.cell].map(f32::to_bits));
            words[4..].copy_from_slice(&[nx, ny, nz, first]);
            queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&words));
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &interpreter, &[]);
                pass.set_bind_group(1, &target, &[]);
                let layers = LAYERS.min(nz - first);
                pass.dispatch_workgroups(nx.div_ceil(4), ny.div_ceil(4), layers.div_ceil(4));
            }
            queue.submit([encoder.finish()]);
        }
        read(device, queue, &samples, size)
    }

    /// The texture coordinates of the surface nearest to each point.
    pub fn uvs(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        points: &[[f32; 3]],
    ) -> Result<Vec<[f32; 2]>, String> {
        let found = self.surfaces(device, queue, program, points)?;
        Ok(found.iter().map(|f| [f[0], f[1]]).collect())
    }

    /// The weight of each material slot on the surface nearest to each point.
    #[cfg(test)]
    pub fn paints(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        points: &[[f32; 3]],
    ) -> Result<Vec<[f32; 4]>, String> {
        let found = self.surfaces(device, queue, program, points)?;
        Ok(found.iter().map(|f| [f[4], f[5], f[6], f[7]]).collect())
    }

    /// What surface_at finds at each point, as eight numbers: u, v, an
    /// unused one, the distance, and the four weights.
    fn surfaces(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        points: &[[f32; 3]],
    ) -> Result<Vec<[f32; 8]>, String> {
        if points.is_empty() {
            return Ok(Vec::new());
        }
        let size = (points.len() * 32) as u64;
        let limit = device.limits().max_storage_buffer_binding_size as u64;
        if size > limit || points.len() > u32::MAX as usize {
            return Err(format!("{} points are too many for this GPU", points.len()));
        }
        let padded: Vec<[f32; 4]> = points.iter().map(|p| [p[0], p[1], p[2], 0.0]).collect();
        let code = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Slime instructions"),
            contents: bytemuck::cast_slice(&program.ops),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let asked = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Points"),
            contents: bytemuck::cast_slice(&padded),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Run of points"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let found = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Texture coordinates"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let interpreter = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Slime program"),
            layout: &self.probe.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: code.as_entire_binding(),
            }],
        });
        let buffers = [&uniform, &asked, &found];
        let entries: Vec<_> = (0..3)
            .map(|i| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: buffers[i].as_entire_binding(),
            })
            .collect();
        let target = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Points and texture coordinates"),
            layout: &self.probe.get_bind_group_layout(1),
            entries: &entries,
        });
        let count = points.len() as u32;
        for first in (0..count).step_by(POINTS as usize) {
            queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&[first, count, 0, 0]));
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&self.probe);
                pass.set_bind_group(0, &interpreter, &[]);
                pass.set_bind_group(1, &target, &[]);
                pass.dispatch_workgroups(POINTS.min(count - first).div_ceil(64), 1, 1);
            }
            queue.submit([encoder.finish()]);
        }
        read(device, queue, &found, size)
    }
}

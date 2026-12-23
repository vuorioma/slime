//! Fills a grid with distances by running the interpreter in a compute pass.
use super::SHADER;
use crate::mesh::Grid;
use crate::slime::Program;
use wgpu::util::DeviceExt;

/// Appended to the interpreter. Each invocation samples one grid point.
const SAMPLE: &str = r#"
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

pub struct Field {
    pipeline: wgpu::ComputePipeline,
}

impl Field {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Slime interpreter, sampling a grid"),
            source: wgpu::ShaderSource::Wgsl(format!("{SHADER}\n{SAMPLE}").into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Sample distances"),
            layout: None,
            module: &module,
            entry_point: Some("sample"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { pipeline }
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
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Distances, readable"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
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
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&samples, 0, &read, 0, size);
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
        let distances = bytemuck::cast_slice(&read.slice(..).get_mapped_range()).to_vec();
        Ok(distances)
    }
}

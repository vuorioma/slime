//! The Box view: the bounding boxes of the model as lines.
use super::*;

/// Appended to the tracer for its frame data, camera and colours.
pub const BOXES: &str = r#"
struct Edge {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(flat) level: f32,
    @location(1) away: f32,
}
// A box is its centre, with its level in w, and three half axes. It has four
// edges along each axis, and an edge has two ends.
@vertex
fn vs_box(
    @builtin(vertex_index) i: u32,
    @location(0) centre: vec4f,
    @location(1) x: vec4f,
    @location(2) y: vec4f,
    @location(3) z: vec4f,
) -> Edge {
    let along = f32(i & 1u) * 2.0 - 1.0;
    let one = f32((i >> 1u) & 1u) * 2.0 - 1.0;
    let other = f32((i >> 2u) & 1u) * 2.0 - 1.0;
    var side = vec3f(along, one, other);
    if i >= 16u { side = side.yzx; } else if i >= 8u { side = side.zxy; }
    let world = centre.xyz + side.x * x.xyz + side.y * y.xyz + side.z * z.xyz;
    // As in vs_mesh.
    let from_eye = world - frame.look_at.xyz - orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let seen = vec3f(
        dot(from_eye, orbit(vec3f(1.0, 0.0, 0.0))),
        dot(from_eye, orbit(vec3f(0.0, 1.0, 0.0))),
        dot(from_eye, orbit(vec3f(0.0, 0.0, 1.0)))
    );
    let focal = 2.45 * min(frame.view.x, frame.view.y) / frame.view.xy;
    let near = 0.02;
    let far = 5000.0;
    return Edge(
        vec4f(seen.xy * focal, (seen.z - near) * far / (far - near), seen.z),
        centre.w,
        max(seen.z, 0.0) / frame.camera.z
    );
}
// Fainter with the distance, so that near boxes stand out.
@fragment
fn fs_box(edge: Edge) -> @location(0) vec4f {
    return vec4f(level_colour(edge.level) / (0.6 + 0.6 * edge.away), 1.0);
}
"#;

/// Two ends for each of twelve edges.
const ENDS: u32 = 24;

/// Draws boxes. They are sent to the GPU when they are first drawn.
pub struct Boxes {
    pipeline: wgpu::RenderPipeline,
    bindings: wgpu::BindGroup,
    boxes: Option<wgpu::Buffer>,
    count: u32,
}

impl Boxes {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat, frame: &wgpu::Buffer) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Boxes"),
            source: wgpu::ShaderSource::Wgsl(
                format!("{}\n{BOXES}", shader(Extras::default())).into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Boxes"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_box"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<[[f32; 4]; 4]>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_box"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview: None,
            cache: None,
        });
        Self {
            bindings: mesh_bind(device, &pipeline, frame, None),
            pipeline,
            boxes: None,
            count: 0,
        }
    }

    /// Forgets the boxes of the last program.
    pub fn clear(&mut self) {
        self.boxes = None;
    }

    /// Chooses the boxes to draw: all of the program's that are nested no
    /// deeper than this.
    pub fn choose(&mut self, device: &wgpu::Device, program: &Program, depth: u32) {
        let most = device.limits().max_buffer_size as usize / std::mem::size_of::<[[f32; 4]; 4]>();
        let all = &program.outlines[..program.outlines.len().min(most)];
        self.count = program.boxes_to(depth).min(all.len()) as u32;
        if self.boxes.is_none() && !all.is_empty() {
            self.boxes = Some(
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Bounding boxes"),
                    contents: bytemuck::cast_slice(all),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
            );
        }
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    /// Draws them over black.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        depth: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Boxes"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        if let Some(boxes) = &self.boxes {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bindings, &[]);
            pass.set_vertex_buffer(0, boxes.slice(..));
            pass.draw(0..ENDS, 0..self.count);
        }
    }
}

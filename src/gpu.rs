use crate::mesh::{Grid, Mesh};
use crate::slime::{Frame, Program};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wgpu::util::DeviceExt;
use winit::{dpi::PhysicalSize, window::Window};

const TRACE: &str = include_str!("trace.wgsl");
const INTERPRETER: &str = include_str!("interpreter.wgsl");

/// The interpreter without the lines that end in this mark.
fn interpreter(without: &str) -> String {
    let kept = INTERPRETER
        .lines()
        .filter(|line| !line.trim_end().ends_with(without));
    kept.flat_map(|line| [line, "\n"]).collect()
}

/// The tracer and both forms of the interpreter: distance_at, which only
/// measures, and surface_at, which also finds the texture coordinates.
pub fn shader() -> &'static str {
    static SHADER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SHADER.get_or_init(|| {
        format!(
            "{TRACE}\n{}\n{}",
            interpreter("// uv"),
            interpreter("// distance")
        )
    })
}

/// Appended to the interpreter for its frame data and camera. Draws the
/// mesh with the camera and light that the tracer uses, so that the two
/// views of a model line up.
const SOLID: &str = r#"
struct Vertex {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) uv: vec2f,
}
struct Lit {
    @builtin(position) clip: vec4f,
    @location(0) normal: vec3f,
    @location(1) uv: vec2f,
}
@vertex
fn vs_mesh(vertex: Vertex) -> Lit {
    let eye = frame.look_at.xyz + orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let from_eye = vertex.position - eye;
    // Along the camera's right, up and forward.
    let seen = vec3f(
        dot(from_eye, orbit(vec3f(1.0, 0.0, 0.0))),
        dot(from_eye, orbit(vec3f(0.0, 1.0, 0.0))),
        dot(from_eye, orbit(vec3f(0.0, 0.0, 1.0)))
    );
    // 2.45 is the tracer's focal length, in half the view's shorter side.
    let focal = 2.45 * min(frame.view.x, frame.view.y) / frame.view.xy;
    let near = 0.02;
    let far = 200.0;
    return Lit(
        vec4f(seen.xy * focal, (seen.z - near) * far / (far - near), seen.z),
        vertex.normal,
        vertex.uv
    );
}
// How bright the light of the tracer makes a surface that faces this way.
fn shade(normal: vec3f) -> f32 {
    let light = orbit(normalize(vec3f(-0.45, 1.0, -0.62)));
    return 0.065 + 0.935 * max(dot(normalize(normal), light), 0.0);
}
@fragment
fn fs_mesh(lit: Lit) -> @location(0) vec4f {
    return vec4f(vec3f(shade(lit.normal)), 1.0);
}
// The lit mesh under a checkerboard of its texture coordinates.
@fragment
fn fs_uv(lit: Lit) -> @location(0) vec4f {
    return vec4f(shade(lit.normal) * checker(lit.uv), 1.0);
}
// Fills the triangles with the background, so that they hide the edges
// behind them in the wireframe view.
@fragment
fn fs_hide(lit: Lit) -> @location(0) vec4f {
    return vec4f(0.0, 0.0, 0.0, 1.0);
}
"#;

/// What the viewer shows of the model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    /// The traced distance field.
    Sdf,
    /// The traced distance field with the bounding boxes over it.
    SdfBox,
    /// The mesh as lit triangles.
    Mesh,
    /// The traced distance field under a checkerboard of its texture
    /// coordinates.
    SdfUv,
    /// The traced distance field, each material slot in its own colour.
    SdfPaint,
    /// The edges of the mesh's triangles, hidden where a triangle covers them.
    Wireframe,
    /// The mesh under a checkerboard of its texture coordinates.
    MeshUv,
}

/// What the tracer draws over the lit surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Overlay {
    None,
    /// A checkerboard of the texture coordinates.
    Uv,
    /// A colour for each material slot.
    Paint,
}

impl Overlay {
    fn write(self, frame: &mut Frame) {
        frame[0][2] = self as u8 as f32;
    }
}

impl View {
    pub const ALL: [View; 7] = [
        View::Sdf,
        View::SdfBox,
        View::SdfUv,
        View::SdfPaint,
        View::Mesh,
        View::Wireframe,
        View::MeshUv,
    ];
    pub fn name(self) -> &'static str {
        match self {
            View::Sdf => "SDF",
            View::SdfBox => "SDF + Box",
            View::Mesh => "Mesh",
            View::Wireframe => "Wireframe",
            View::MeshUv => "Mesh + UV",
            View::SdfUv => "SDF + UV",
            View::SdfPaint => "SDF + Material",
        }
    }
    /// Whether the view draws the mesh, and so needs one.
    pub fn meshed(self) -> bool {
        matches!(self, View::Mesh | View::Wireframe | View::MeshUv)
    }
}

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Copies the stored picture of the model to the window.
const SHOW: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var nearest: sampler;
struct Corner {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}
@vertex
fn vs(@builtin(vertex_index) i: u32) -> Corner {
    // Oversized fullscreen triangle, as in trace.wgsl.
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return Corner(vec4f(2.0 * x - 1.0, 2.0 * y - 1.0, 0.0, 1.0), vec2f(x, 1.0 - y));
}
@fragment
fn fs(corner: Corner) -> @location(0) vec4f {
    return textureSampleLevel(picture, nearest, corner.uv, 0.0);
}
"#;

/// Where the camera is: on a sphere around the point it looks at.
#[derive(Clone, Copy)]
pub struct Camera {
    /// Turn around the Y axis, in radians.
    pub yaw: f32,
    /// Tilt above the horizon, in radians.
    pub pitch: f32,
    pub distance: f32,
    pub target: [f32; 3],
}

impl Default for Camera {
    /// At x = 0, y = 0, z = -5, looking at the origin.
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            distance: 5.0,
            target: [0.0; 3],
        }
    }
}

impl Camera {
    /// Turns around the target so that the model follows the pointer.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw = (self.yaw + dx * 0.008) % std::f32::consts::TAU;
        self.pitch = (self.pitch + dy * 0.008).clamp(-1.55, 1.55);
    }
    /// Moves nearer for a positive scroll amount and away for a negative one.
    pub fn zoom(&mut self, scroll: f32) {
        self.distance = (self.distance * (-scroll * 0.002).exp()).clamp(0.05, 80.0);
    }
    /// Slides the target across the screen so that the model follows the
    /// pointer. `side` is the shorter side of the view, in the same units
    /// as the movement.
    pub fn pan(&mut self, dx: f32, dy: f32, side: f32) {
        // One unit of movement at the target's distance, in world units.
        // The 2.45 is the focal length in trace.wgsl.
        let step = self.distance * 2.0 / (2.45 * side.max(1.0));
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let right = [cy, 0.0, -sy];
        let up = [sy * sp, cp, cy * sp];
        for i in 0..3 {
            self.target[i] += (up[i] * dy - right[i] * dx) * step;
        }
    }
    fn write(&self, frame: &mut Frame) {
        frame[4] = [self.yaw, self.pitch, self.distance, 0.0];
        let [x, y, z] = self.target;
        frame[5] = [x, y, z, 0.0];
    }
}

pub struct Renderer {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    frame: wgpu::Buffer,
    bindings: wgpu::BindGroup,
    gui: egui_wgpu::Renderer,
    /// Tracing is slow, so the traced model is kept as a picture and only
    /// traced again when what it shows has changed.
    picture: Picture,
    show: wgpu::RenderPipeline,
    /// The frame data the picture was traced with. None: trace again.
    traced: Option<Frame>,
    /// The frame data last given to `update`, which the next trace uses.
    pending: Option<Frame>,
    field: field::Field,
    solid: MeshPipeline,
    /// The wireframe view draws `hide` and then `wire` over it.
    hide: MeshPipeline,
    wire: MeshPipeline,
    checked: MeshPipeline,
    depth: wgpu::TextureView,
    /// The mesh on the GPU.
    mesh: Option<MeshBuffers>,
}

fn depth(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Depth"),
        size: wgpu::Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    texture.create_view(&Default::default())
}

struct MeshBuffers {
    vertices: wgpu::Buffer,
    /// Three indices for each triangle, and how many there are.
    triangles: wgpu::Buffer,
    triangle_indices: u32,
    /// Two indices for each edge of each triangle, and how many there are.
    edges: wgpu::Buffer,
    edge_indices: u32,
}

/// A pipeline that draws the mesh, with the camera bound for it.
struct MeshPipeline {
    pipeline: wgpu::RenderPipeline,
    bindings: wgpu::BindGroup,
}

/// The four pipelines that draw the mesh: lit triangles, triangles in the
/// background colour, edges, and triangles under a checkerboard.
fn mesh_pipelines(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    frame: &wgpu::Buffer,
) -> [MeshPipeline; 4] {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Mesh"),
        source: wgpu::ShaderSource::Wgsl(format!("{}\n{SOLID}", shader()).into()),
    });
    let triangles = wgpu::PrimitiveTopology::TriangleList;
    let lines = wgpu::PrimitiveTopology::LineList;
    // The hiding triangles sit a little behind their own edges.
    [
        ("fs_mesh", triangles, 0, wgpu::CompareFunction::Less),
        ("fs_hide", triangles, 2, wgpu::CompareFunction::Less),
        ("fs_mesh", lines, 0, wgpu::CompareFunction::LessEqual),
        ("fs_uv", triangles, 0, wgpu::CompareFunction::Less),
    ]
    .map(|(fragment, topology, bias, compare)| {
        let pipeline = solid(device, format, &module, fragment, topology, bias, compare);
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Camera"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 1,
                resource: frame.as_entire_binding(),
            }],
        });
        MeshPipeline { pipeline, bindings }
    })
}

fn solid(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    module: &wgpu::ShaderModule,
    fragment: &str,
    topology: wgpu::PrimitiveTopology,
    bias: i32,
    depth_compare: wgpu::CompareFunction,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("Mesh"),
        layout: None,
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_mesh"),
            compilation_options: Default::default(),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: 32,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2],
            }],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        primitive: wgpu::PrimitiveState {
            topology,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: true,
            depth_compare,
            stencil: Default::default(),
            bias: wgpu::DepthBiasState {
                constant: bias,
                slope_scale: bias as f32,
                clamp: 0.0,
            },
        }),
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

/// Samples the program on a grid over its box and meshes the result, then
/// asks the interpreter for the texture coordinates at each vertex.
/// `resolution` is the number of cells along the box's longest side.
fn mesh(
    field: &field::Field,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    program: &Program,
    resolution: u32,
) -> Result<Mesh, String> {
    let [low, high] = program.span;
    let grid = Grid::around(low, high, resolution);
    let distances = field.distances(device, queue, program, &grid)?;
    let mut mesh = crate::mesh::surface_nets(&grid, &distances);
    mesh.uvs = field.uvs(device, queue, program, &mesh.positions)?;
    Ok(mesh)
}

/// Meshes the program without a window.
pub async fn mesh_headless(
    program: &Program,
    resolution: u32,
) -> Result<Mesh, Box<dyn std::error::Error>> {
    let (_, adapter) = adapter(None).await?;
    let (device, queue) = adapter.request_device(&Default::default(), None).await?;
    let field = field::Field::new(&device);
    Ok(mesh(&field, &device, &queue, program, resolution)?)
}

struct Picture {
    view: wgpu::TextureView,
    bindings: wgpu::BindGroup,
}

fn picture(
    device: &wgpu::Device,
    config: &wgpu::SurfaceConfiguration,
    show: &wgpu::RenderPipeline,
) -> Picture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Traced picture"),
        size: wgpu::Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: config.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let nearest = device.create_sampler(&Default::default());
    let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Traced picture"),
        layout: &show.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&nearest),
            },
        ],
    });
    Picture { view, bindings }
}

impl Renderer {
    pub async fn new(
        window: Arc<Window>,
        program: &Program,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let (surface, adapter) = adapter(Some(&window)).await?;
        let surface = surface.ok_or("The window has no surface")?;
        let info = adapter.get_info();
        println!("{} ({:?})", info.name, info.backend);
        let (device, queue) = adapter.request_device(&Default::default(), None).await?;
        let size = window.inner_size();
        let config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("The surface has no compatible format")?;
        surface.configure(&device, &config);

        let pipeline = pipeline(&device, config.format);
        let frame = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Viewport and bounding box"),
            size: std::mem::size_of::<Frame>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bindings = bind(&device, &pipeline, &frame, program);
        let gui = egui_wgpu::Renderer::new(&device, config.format, None, 1, false);
        let show = fullscreen(&device, config.format, SHOW, "Show the picture");
        let picture = picture(&device, &config, &show);
        let field = field::Field::new(&device);
        let [solid, hide, wire, checked] = mesh_pipelines(&device, config.format, &frame);
        let depth = depth(&device, &config);

        Ok(Self {
            window,
            surface,
            config,
            device,
            queue,
            pipeline,
            frame,
            bindings,
            gui,
            picture,
            show,
            traced: None,
            pending: None,
            field,
            solid,
            hide,
            wire,
            checked,
            depth,
            mesh: None,
        })
    }

    pub fn replace_program(&mut self, program: &Program) {
        self.bindings = bind(&self.device, &self.pipeline, &self.frame, program);
        self.traced = None;
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.device, &self.config);
            self.picture = picture(&self.device, &self.config, &self.show);
            self.depth = depth(&self.device, &self.config);
            self.traced = None;
        }
    }

    /// Meshes the program. `resolution` is the number of cells along the
    /// longest side of the model's box.
    pub fn mesh(&self, program: &Program, resolution: u32) -> Result<Mesh, String> {
        mesh(&self.field, &self.device, &self.queue, program, resolution)
    }

    /// Makes this the mesh that the mesh view draws.
    pub fn show_mesh(&mut self, mesh: &Mesh) {
        // Position, normal and texture coordinates: eight numbers a vertex.
        let mut both = Vec::with_capacity(mesh.positions.len() * 8);
        for (i, (p, n)) in mesh.positions.iter().zip(&mesh.normals).enumerate() {
            both.extend(p);
            both.extend(n);
            both.extend(mesh.uvs.get(i).copied().unwrap_or_default());
        }
        let both: Vec<f32> = both;
        let buffer = |label, contents: &[u8], usage| {
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents,
                    usage,
                })
        };
        let edges: Vec<u32> = mesh
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|t| [t[0], t[1], t[1], t[2], t[2], t[0]])
            .collect();
        self.mesh = (!mesh.indices.is_empty()).then(|| MeshBuffers {
            vertices: buffer(
                "Mesh vertices",
                bytemuck::cast_slice(&both),
                wgpu::BufferUsages::VERTEX,
            ),
            triangles: buffer(
                "Mesh triangles",
                bytemuck::cast_slice(&mesh.indices),
                wgpu::BufferUsages::INDEX,
            ),
            triangle_indices: mesh.indices.len() as u32,
            edges: buffer(
                "Mesh edges",
                bytemuck::cast_slice(&edges),
                wgpu::BufferUsages::INDEX,
            ),
            edge_indices: edges.len() as u32,
        });
    }

    /// Says what the next picture should show. Returns whether that differs
    /// from the picture there is, so that `draw` will trace.
    pub fn update(&mut self, program: &Program, view: View, camera: &Camera) -> bool {
        let (width, height) = (self.config.width, self.config.height);
        let mut frame = program.frame(width, height, view == View::SdfBox);
        let overlay = match view {
            View::SdfUv => Overlay::Uv,
            View::SdfPaint => Overlay::Paint,
            _ => Overlay::None,
        };
        overlay.write(&mut frame);
        camera.write(&mut frame);
        if self.traced == Some(frame) {
            return false;
        }
        self.queue
            .write_buffer(&self.frame, 0, bytemuck::cast_slice(&frame));
        self.traced = None;
        self.pending = Some(frame);
        true
    }

    /// Shows the model with the panel over it: the mesh or its edges in the
    /// mesh views, and otherwise the traced picture, tracing it first if it
    /// is out of date.
    /// Returns how long the frame took, from the first command to the GPU
    /// finishing the last, unless it only showed the stored picture.
    pub fn draw(
        &mut self,
        view_mode: View,
        panel: &[egui::ClippedPrimitive],
        textures: &egui::TexturesDelta,
        pixels_per_point: f32,
    ) -> Result<Option<Duration>, wgpu::SurfaceError> {
        let started = Instant::now();
        let output = self.surface.get_current_texture()?;
        let view = output.texture.create_view(&Default::default());
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point,
        };
        for (id, change) in &textures.set {
            self.gui
                .update_texture(&self.device, &self.queue, *id, change);
        }

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let as_mesh = view_mode.meshed();
        let tracing = !as_mesh && self.traced.is_none();
        if as_mesh {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Mesh"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if let Some(mesh) = &self.mesh {
                pass.set_vertex_buffer(0, mesh.vertices.slice(..));
                let filled = match view_mode {
                    View::Wireframe => &self.hide,
                    View::MeshUv => &self.checked,
                    _ => &self.solid,
                };
                pass.set_pipeline(&filled.pipeline);
                pass.set_bind_group(0, &filled.bindings, &[]);
                pass.set_index_buffer(mesh.triangles.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..mesh.triangle_indices, 0, 0..1);
                if view_mode == View::Wireframe {
                    pass.set_pipeline(&self.wire.pipeline);
                    pass.set_bind_group(0, &self.wire.bindings, &[]);
                    pass.set_index_buffer(mesh.edges.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..mesh.edge_indices, 0, 0..1);
                }
            }
        } else {
            if tracing {
                paint(
                    &mut encoder,
                    &self.picture.view,
                    &self.pipeline,
                    &self.bindings,
                );
                self.traced = self.pending;
            }
            paint(&mut encoder, &view, &self.show, &self.picture.bindings);
        }
        let mut commands =
            self.gui
                .update_buffers(&self.device, &self.queue, &mut encoder, panel, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Panel"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            self.gui.render(&mut pass.forget_lifetime(), panel, &screen);
        }
        commands.push(encoder.finish());
        self.queue.submit(commands);
        for id in &textures.free {
            self.gui.free_texture(id);
        }
        // Wait for the GPU after drawing the model, so that the time is the
        // frame's and not only the time it took to queue it.
        let time = (tracing || as_mesh).then(|| {
            self.device.poll(wgpu::Maintain::Wait);
            started.elapsed()
        });
        self.window.pre_present_notify();
        output.present();
        Ok(time)
    }
}

/// Picks a Vulkan adapter, or a Direct3D 12 one when there is none. Vulkan
/// comes first because its driver caches the interpreter shader between runs,
/// while Direct3D 12 rebuilds it on every start.
async fn adapter(
    window: Option<&Arc<Window>>,
) -> Result<(Option<wgpu::Surface<'static>>, wgpu::Adapter), Box<dyn std::error::Error>> {
    for backends in [wgpu::Backends::VULKAN, wgpu::Backends::DX12] {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let surface = match window {
            Some(window) => Some(instance.create_surface(window.clone())?),
            None => None,
        };
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: surface.as_ref(),
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
            })
            .await;
        if let Some(adapter) = adapter {
            return Ok((surface, adapter));
        }
    }
    Err("No Vulkan or Direct3D 12 adapter found".into())
}

fn pipeline(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    fullscreen(device, format, shader(), "Sphere tracing")
}

/// A pipeline that runs the shader's `fs` over every pixel of its target.
fn fullscreen(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    shader: &str,
    label: &str,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(shader.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

/// Records one pass that runs a fullscreen pipeline over the whole target.
fn paint(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    bindings: &wgpu::BindGroup,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Fullscreen"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bindings, &[]);
    pass.draw(0..3, 0..1);
}

/// Side of one view in a preview image, in pixels. Readback rows must be a
/// multiple of 256 bytes, which four bytes per pixel gives at this size.
const TILE: u32 = 384;
const _: () = assert!((TILE * 4).is_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));

pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Three bytes per pixel, top row first.
    pub rgb: Vec<u8>,
}

/// Draws the program without a window. Given a camera, the image is the one
/// view from it. Without one, the image holds four views in a two-by-two
/// grid, with the camera a quarter turn further around the Y axis in each:
/// front and right on top, back and left below.
pub async fn render(
    program: &Program,
    show_bounds: bool,
    overlay: Overlay,
    camera: Option<Camera>,
) -> Result<Image, Box<dyn std::error::Error>> {
    // The image has the same size either way.
    let (cameras, across, size) = match camera {
        Some(camera) => (vec![camera], 1, 2 * TILE),
        None => {
            let quarter = |i: u8| Camera {
                yaw: i as f32 * std::f32::consts::FRAC_PI_2,
                ..Default::default()
            };
            ((0..4).map(quarter).collect(), 2, TILE)
        }
    };
    let (_, adapter) = adapter(None).await?;
    let (device, queue) = adapter.request_device(&Default::default(), None).await?;
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let pipeline = pipeline(&device, format);
    let frame = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Viewport and bounding box"),
        size: std::mem::size_of::<Frame>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let bindings = bind(&device, &pipeline, &frame, program);
    let extent = wgpu::Extent3d {
        width: size,
        height: size,
        depth_or_array_layers: 1,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Preview view"),
        size: extent,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());

    let (sender, mapped) = std::sync::mpsc::channel();
    let mut tiles = Vec::new();
    for camera in &cameras {
        let mut values = program.frame(size, size, show_bounds);
        overlay.write(&mut values);
        camera.write(&mut values);
        queue.write_buffer(&frame, 0, bytemuck::cast_slice(&values));
        let tile = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Preview pixels"),
            size: (size * size * 4) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        paint(&mut encoder, &view, &pipeline, &bindings);
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &tile,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * 4),
                    rows_per_image: None,
                },
            },
            extent,
        );
        queue.submit([encoder.finish()]);
        let sender = sender.clone();
        tile.slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
        tiles.push(tile);
    }
    device.poll(wgpu::Maintain::Wait);
    for _ in &tiles {
        mapped.recv()??;
    }

    let (tile, side) = (size as usize, 2 * TILE as usize);
    let mut rgb = vec![0; side * side * 3];
    for (i, pixels) in tiles.iter().enumerate() {
        let pixels = pixels.slice(..).get_mapped_range();
        let (left, top) = (i % across * tile, i / across * tile);
        for (y, row) in pixels.chunks_exact(tile * 4).enumerate() {
            let start = ((top + y) * side + left) * 3;
            let out = &mut rgb[start..start + tile * 3];
            let (to, from) = (out.as_chunks_mut::<3>().0, row.as_chunks::<4>().0);
            for (to, from) in to.iter_mut().zip(from) {
                to.copy_from_slice(&from[..3]);
            }
        }
    }
    Ok(Image {
        width: 2 * TILE,
        height: 2 * TILE,
        rgb,
    })
}

fn bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    frame: &wgpu::Buffer,
    program: &Program,
) -> wgpu::BindGroup {
    let code = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Slime instructions"),
        contents: bytemuck::cast_slice(&program.ops),
        usage: wgpu::BufferUsages::STORAGE,
    });
    // A buffer cannot be empty, so there is always one box. The frame says
    // how many to draw.
    let none = [[[0.0; 4]; 4]];
    let outlines = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Bounding boxes"),
        contents: bytemuck::cast_slice(if program.outlines.is_empty() {
            &none
        } else {
            &program.outlines[..]
        }),
        usage: wgpu::BufferUsages::STORAGE,
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Slime program"),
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
                resource: outlines.as_entire_binding(),
            },
        ],
    })
}

pub mod field;
#[cfg(test)]
mod tests;

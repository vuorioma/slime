use crate::mesh::{Grid, Mesh};
use crate::slime::{Color, Frame, Program};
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
    // The numbers of up to four materials, then the weight of each.
    @location(3) paint0: vec4f,
    @location(4) paint1: vec4f,
    // Where this copy of the mesh stands.
    @location(5) offset: vec3f,
}
struct Lit {
    @builtin(position) clip: vec4f,
    @location(0) normal: vec3f,
    @location(1) uv: vec2f,
    // Every corner of a triangle names the same materials.
    @location(2) @interpolate(flat) paint0: vec4f,
    @location(3) world: vec3f,
    @location(4) paint1: vec4f,
}
@vertex
fn vs_mesh(vertex: Vertex) -> Lit {
    let eye = frame.look_at.xyz + orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let position = vertex.position + vertex.offset;
    let from_eye = position - eye;
    // Along the camera's right, up and forward.
    let seen = vec3f(
        dot(from_eye, orbit(vec3f(1.0, 0.0, 0.0))),
        dot(from_eye, orbit(vec3f(0.0, 1.0, 0.0))),
        dot(from_eye, orbit(vec3f(0.0, 0.0, 1.0)))
    );
    // 2.45 is the tracer's focal length, in half the view's shorter side.
    let focal = 2.45 * min(frame.view.x, frame.view.y) / frame.view.xy;
    let near = 0.02;
    let far = 5000.0;
    return Lit(
        vec4f(seen.xy * focal, (seen.z - near) * far / (far - near), seen.z),
        vertex.normal,
        vertex.uv,
        vertex.paint0,
        position,
        vertex.paint1
    );
}
// How bright the light of the tracer makes a surface that faces this way.
fn shade(normal: vec3f) -> f32 {
    let light = orbit(normalize(vec3f(-0.45, 1.0, -0.62)));
    return 0.065 + 0.935 * max(dot(normalize(normal), light), 0.0);
}
// The mesh in its materials, as the tracer draws them.
@fragment
fn fs_mesh(lit: Lit) -> @location(0) vec4f {
    let eye = frame.look_at.xyz + orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let light = orbit(normalize(vec3f(-0.45, 1.0, -0.62)));
    let normal = normalize(lit.normal);
    let material = material_at(Surface(vec3f(lit.uv, 0.0), 0.0, mat2x4f(lit.paint0, lit.paint1)));
    let lit_by = max(dot(normal, light), 0.0);
    return vec4f(finished(material, normal, light, normalize(eye - lit.world), lit_by), 1.0);
}
// The edges of the wireframe, lit and without a material.
@fragment
fn fs_wire(lit: Lit) -> @location(0) vec4f {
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
    /// The traced distance field in its materials.
    Sdf,
    /// The traced distance field with the bounding boxes over it.
    Boxes,
    /// The mesh as lit triangles in their materials.
    Mesh,
    /// The traced distance field under a checkerboard of its texture
    /// coordinates.
    SdfUv,
    /// The edges of the mesh's triangles, hidden where a triangle covers them.
    Wireframe,
    /// The mesh under a checkerboard of its texture coordinates.
    MeshUv,
}

/// What the tracer draws on the surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Overlay {
    /// The materials: their colours or textures, and their finish.
    None,
    /// A checkerboard of the texture coordinates instead.
    Uv,
}

impl Overlay {
    fn write(self, frame: &mut Frame) {
        frame[0][2] = self as u8 as f32;
    }
}

impl View {
    pub const ALL: [View; 6] = [
        View::Sdf,
        View::Boxes,
        View::SdfUv,
        View::Mesh,
        View::Wireframe,
        View::MeshUv,
    ];
    pub fn name(self) -> &'static str {
        match self {
            View::Sdf => "SDF",
            View::Boxes => "Box",
            View::Mesh => "Mesh",
            View::Wireframe => "Wireframe",
            View::MeshUv => "Mesh + UV",
            View::SdfUv => "SDF + UV",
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
        self.distance = (self.distance * (-scroll * 0.002).exp()).clamp(0.05, 3000.0);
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

/// The paint of a vertex without any: all of it the default material. Four
/// numbers of materials, then the weight of each.
const UNPAINTED: [f32; 8] = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];

/// The paint of a vertex: up to four materials and the weight of each.
type Paint = [(f32, f32); 4];

/// The paint as the interpreter gave it, with the materials that have
/// weight first, lowest number first, so that two vertices painted with the
/// same materials name them in the same order.
fn tidy(found: &[f32; 8]) -> Paint {
    let mut paint: Paint = std::array::from_fn(|i| (found[i], found[4 + i].max(0.0)));
    for entry in &mut paint {
        if entry.1 == 0.0 {
            entry.0 = f32::MAX;
        }
    }
    paint.sort_by(|a, b| a.0.total_cmp(&b.0));
    paint.map(|(material, weight)| (if weight > 0.0 { material } else { 0.0 }, weight))
}

/// The paints of a triangle's corners over one list of materials: the four
/// that weigh most on the triangle. Each corner keeps its own weights for
/// them, made to add up to what it had.
fn shared(corners: [Paint; 3]) -> [Paint; 3] {
    let mut all: Vec<(f32, f32)> = Vec::new();
    for (material, weight) in corners.iter().flatten().filter(|(_, weight)| *weight > 0.0) {
        match all.iter_mut().find(|(known, _)| known == material) {
            Some(entry) => entry.1 += weight,
            None => all.push((*material, *weight)),
        }
    }
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.truncate(4);
    corners.map(|corner| {
        let own = |material: f32| {
            let found = corner.iter().find(|(m, w)| *m == material && *w > 0.0);
            found.map_or(0.0, |(_, weight)| *weight)
        };
        let had: f32 = corner.iter().map(|(_, weight)| weight).sum();
        let kept: f32 = all.iter().map(|(material, _)| own(*material)).sum();
        let scale = if kept > 0.0 { had / kept } else { 0.0 };
        std::array::from_fn(|i| match all.get(i) {
            Some((material, _)) => (*material, own(*material) * scale),
            None => (0.0, 0.0),
        })
    })
}

struct MeshBuffers {
    vertices: wgpu::Buffer,
    /// Three indices for each triangle.
    triangles: wgpu::Buffer,
    /// Two indices for each edge of each triangle.
    edges: wgpu::Buffer,
    /// Where each copy of each object stands.
    offsets: wgpu::Buffer,
    objects: Vec<Drawn>,
}

/// One object of the mesh: its part of each buffer.
struct Drawn {
    triangles: std::ops::Range<u32>,
    edges: std::ops::Range<u32>,
    copies: std::ops::Range<u32>,
}

/// A pipeline that draws the mesh, with the camera bound for it.
struct MeshPipeline {
    pipeline: wgpu::RenderPipeline,
    bindings: wgpu::BindGroup,
}

/// What a mesh pipeline reads: the camera, and the materials if it draws
/// them.
fn mesh_bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    frame: &wgpu::Buffer,
    materials: Option<&Materials>,
) -> wgpu::BindGroup {
    let mut entries = vec![wgpu::BindGroupEntry {
        binding: 1,
        resource: frame.as_entire_binding(),
    }];
    if let Some(materials) = materials {
        entries.extend(materials.entries());
    }
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Camera"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    })
}

/// The four pipelines that draw the mesh: triangles in their materials,
/// triangles in the background colour, edges, and triangles under a
/// checkerboard. Only the first reads the materials.
fn mesh_pipelines(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    frame: &wgpu::Buffer,
    materials: &Materials,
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
        ("fs_wire", lines, 0, wgpu::CompareFunction::LessEqual),
        ("fs_uv", triangles, 0, wgpu::CompareFunction::Less),
    ]
    .map(|(fragment, topology, bias, compare)| {
        let pipeline = solid(device, format, &module, fragment, topology, bias, compare);
        let materials = (fragment == "fs_mesh").then_some(materials);
        let bindings = mesh_bind(device, &pipeline, frame, materials);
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
            buffers: &[
                wgpu::VertexBufferLayout {
                    array_stride: 64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4, 4 => Float32x4],
                },
                wgpu::VertexBufferLayout {
                    array_stride: 12,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![5 => Float32x3],
                },
            ],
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
/// asks the interpreter for the texture coordinates and the material weights
/// at each vertex.
/// `cell` is the spacing of the grid.
fn mesh(
    field: &field::Field,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    program: &Program,
    cell: f32,
) -> Result<Mesh, String> {
    let [low, high] = program.span;
    let grid = Grid::with_cell(low, high, cell);
    let mut crossings =
        |edges: &[[f32; 4]], cell: f32| field.crossings(device, queue, program, edges, cell);
    let mut mesh = crate::mesh::near_surface(
        &grid,
        |origins, spacing, side| field.blocks(device, queue, program, origins, spacing, side),
        Some(&mut crossings),
    )?;
    // What each triangle is made of, asked at its middle. That finds the
    // borders between materials, which the mesh is cut along.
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
    let about = field.surfaces(device, queue, program, &middles)?;
    crate::simplify::finish(&mut mesh, &about, cell);
    // A vertex on a border is asked about a little way into its side.
    let found = field.surfaces(device, queue, program, &mesh.probes)?;
    mesh.uvs = found.iter().map(|f| [f[0], f[1]]).collect();
    // The paint where a vertex is on a blend of materials.
    for (paint, f) in mesh.paints.iter_mut().zip(&found) {
        if paint[0].is_nan() {
            *paint = std::array::from_fn(|i| f[4 + i]);
        }
    }
    Ok(mesh)
}

/// A meshed object of the model and where its copies stand.
pub type Meshed = (Mesh, Vec<[f32; 3]>);

/// Meshes each object of the program by itself, all on grids of one
/// spacing. A program that is one object gives one mesh.
fn pieces(
    field: &field::Field,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    program: &Program,
    resolution: u32,
) -> Result<Vec<Meshed>, String> {
    // One grid spacing for every object: `resolution` cells along the longest
    // side of a box around one copy of each.
    let spans: Vec<[[f32; 3]; 2]> = match program.objects.len() {
        0 => vec![program.span],
        _ => program.objects.iter().map(|o| o.program.span).collect(),
    };
    let side = |i: usize| {
        let low = spans.iter().map(|s| s[0][i]).fold(f32::MAX, f32::min);
        let high = spans.iter().map(|s| s[1][i]).fold(f32::MIN, f32::max);
        high - low
    };
    let longest = (0..3).map(side).fold(1e-6, f32::max);
    let cell = longest / resolution.clamp(4, crate::mesh::MAX_RESOLUTION) as f32;
    if program.objects.is_empty() {
        let whole = mesh(field, device, queue, program, cell)?;
        return Ok(vec![(whole, vec![[0.0; 3]])]);
    }
    let mut pieces = Vec::new();
    for object in &program.objects {
        // Before the work of meshing: too many copies is an error.
        let mut offsets = object.offsets()?;
        let mut part = mesh(field, device, queue, &object.program, cell)?;
        // The object turns and scales around the middle of its own box in
        // another program, not around the model's origin.
        let [low, high] = object.program.span;
        let middle: [f32; 3] = std::array::from_fn(|i| (low[i] + high[i]) / 2.0);
        for at in &mut part.positions {
            *at = std::array::from_fn(|i| at[i] - middle[i]);
        }
        for at in &mut offsets {
            *at = std::array::from_fn(|i| at[i] + middle[i]);
        }
        pieces.push((part, offsets));
    }
    Ok(pieces)
}

/// Meshes the objects of the program without a window.
pub async fn pieces_headless(
    program: &Program,
    resolution: u32,
) -> Result<Vec<Meshed>, Box<dyn std::error::Error>> {
    let (_, adapter) = adapter(None).await?;
    let (device, queue) = adapter.request_device(&Default::default(), None).await?;
    let field = field::Field::new(&device);
    Ok(pieces(&field, &device, &queue, program, resolution)?)
}

/// Meshes the program without a window.
#[cfg(test)]
pub async fn mesh_headless(
    program: &Program,
    resolution: u32,
) -> Result<Mesh, Box<dyn std::error::Error>> {
    let (_, adapter) = adapter(None).await?;
    let (device, queue) = adapter.request_device(&Default::default(), None).await?;
    let field = field::Field::new(&device);
    let [low, high] = program.span;
    let longest = (0..3).map(|i| high[i] - low[i]).fold(1e-6, f32::max);
    Ok(mesh(
        &field,
        &device,
        &queue,
        program,
        longest / resolution as f32,
    )?)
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
        let materials = Materials::new(&device, &queue, program);
        let bindings = bind(&device, &pipeline, &frame, program, &materials);
        let gui = egui_wgpu::Renderer::new(&device, config.format, None, 1, false);
        let show = fullscreen(&device, config.format, SHOW, "Show the picture");
        let picture = picture(&device, &config, &show);
        let field = field::Field::new(&device);
        let [solid, hide, wire, checked] =
            mesh_pipelines(&device, config.format, &frame, &materials);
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
        let materials = Materials::new(&self.device, &self.queue, program);
        self.bindings = bind(
            &self.device,
            &self.pipeline,
            &self.frame,
            program,
            &materials,
        );
        self.solid.bindings = mesh_bind(
            &self.device,
            &self.solid.pipeline,
            &self.frame,
            Some(&materials),
        );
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

    /// Meshes each object of the program by itself, for the mesh view and
    /// for an export. `resolution` is the number of cells along the longest
    /// side of a box around one copy of each object.
    pub fn pieces(&self, program: &Program, resolution: u32) -> Result<Vec<Meshed>, String> {
        pieces(&self.field, &self.device, &self.queue, program, resolution)
    }

    /// Makes these the objects that the mesh view draws: each mesh once for
    /// every place that a copy of it stands.
    pub fn show_meshes(&mut self, meshed: &[Meshed]) {
        self.mesh = mesh_buffers(&self.device, meshed);
    }

    /// Says what the next picture should show. Returns whether that differs
    /// from the picture there is, so that `draw` will trace.
    pub fn update(&mut self, program: &Program, view: View, camera: &Camera) -> bool {
        let (width, height) = (self.config.width, self.config.height);
        let mut frame = program.frame(width, height, view == View::Boxes);
        let overlay = match view {
            View::SdfUv => Overlay::Uv,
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
            let filled = match view_mode {
                View::Wireframe => &self.hide,
                View::MeshUv => &self.checked,
                _ => &self.solid,
            };
            let wire = (view_mode == View::Wireframe).then_some(&self.wire);
            let mesh = self.mesh.as_ref();
            draw_meshes(&mut encoder, &view, &self.depth, mesh, filled, wire);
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

/// The objects on the GPU, for drawing: each mesh once for every place that
/// a copy of it stands. None without triangles.
fn mesh_buffers(device: &wgpu::Device, meshed: &[Meshed]) -> Option<MeshBuffers> {
    // Position, normal, texture coordinates and paint: sixteen numbers a
    // vertex.
    let mut both: Vec<f32> = Vec::new();
    let mut triangles: Vec<u32> = Vec::new();
    let mut edges: Vec<u32> = Vec::new();
    let mut offsets: Vec<[f32; 3]> = Vec::new();
    let mut objects = Vec::new();
    for (mesh, places) in meshed {
        let first = (both.len() / 16) as u32;
        let starts = (
            triangles.len() as u32,
            edges.len() as u32,
            offsets.len() as u32,
        );
        let vertex = |both: &mut Vec<f32>, i: usize, paint: Paint| {
            both.extend(mesh.positions[i]);
            both.extend(mesh.normals[i]);
            both.extend(mesh.uvs.get(i).copied().unwrap_or_default());
            both.extend(paint.map(|(material, _)| material));
            both.extend(paint.map(|(_, weight)| weight));
        };
        let paints: Vec<Paint> = (0..mesh.positions.len())
            .map(|i| tidy(mesh.paints.get(i).unwrap_or(&UNPAINTED)))
            .collect();
        for (i, paint) in paints.iter().enumerate() {
            vertex(&mut both, i, *paint);
        }
        // The numbers of the materials cannot be mixed across a
        // triangle, only their weights. A triangle whose corners are
        // painted with different materials gets corners of its own,
        // which all name the same materials in the same order.
        for corners in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = corners.map(|i| paints[i as usize]);
            let named = |paint: Paint| paint.map(|(material, weight)| (material, weight > 0.0));
            if named(a) == named(b) && named(b) == named(c) {
                triangles.extend(corners.map(|i| first + i));
                continue;
            }
            for (corner, paint) in corners.iter().zip(shared([a, b, c])) {
                triangles.push((both.len() / 16) as u32);
                vertex(&mut both, *corner as usize, paint);
            }
        }
        for t in mesh.indices.as_chunks::<3>().0 {
            edges.extend([t[0], t[1], t[1], t[2], t[2], t[0]].map(|i| first + i));
        }
        offsets.extend(places);
        objects.push(Drawn {
            triangles: starts.0..triangles.len() as u32,
            edges: starts.1..edges.len() as u32,
            copies: starts.2..offsets.len() as u32,
        });
    }
    let buffer = |label, contents: &[u8], usage| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents,
            usage,
        })
    };
    let vertex = wgpu::BufferUsages::VERTEX;
    let index = wgpu::BufferUsages::INDEX;
    (!triangles.is_empty()).then(|| MeshBuffers {
        vertices: buffer("Mesh vertices", bytemuck::cast_slice(&both), vertex),
        triangles: buffer("Mesh triangles", bytemuck::cast_slice(&triangles), index),
        edges: buffer("Mesh edges", bytemuck::cast_slice(&edges), index),
        offsets: buffer("Mesh copies", bytemuck::cast_slice(&offsets), vertex),
        objects,
    })
}

/// Draws the objects with a mesh pipeline, over black.
fn draw_meshes(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    depth: &wgpu::TextureView,
    mesh: Option<&MeshBuffers>,
    filled: &MeshPipeline,
    wire: Option<&MeshPipeline>,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Mesh"),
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
    let Some(mesh) = mesh else {
        return;
    };
    pass.set_vertex_buffer(0, mesh.vertices.slice(..));
    pass.set_vertex_buffer(1, mesh.offsets.slice(..));
    pass.set_pipeline(&filled.pipeline);
    pass.set_bind_group(0, &filled.bindings, &[]);
    pass.set_index_buffer(mesh.triangles.slice(..), wgpu::IndexFormat::Uint32);
    for object in &mesh.objects {
        pass.draw_indexed(object.triangles.clone(), 0, object.copies.clone());
    }
    if let Some(wire) = wire {
        pass.set_pipeline(&wire.pipeline);
        pass.set_bind_group(0, &wire.bindings, &[]);
        pass.set_index_buffer(mesh.edges.slice(..), wgpu::IndexFormat::Uint32);
        for object in &mesh.objects {
            pass.draw_indexed(object.edges.clone(), 0, object.copies.clone());
        }
    }
}

/// Draws the program without a window. Given a camera, the image is the one
/// view from it. Without one, the image holds four views in a two-by-two
/// grid, with the camera a quarter turn further around the Y axis in each:
/// front and right on top, back and left below. With `meshed` the image
/// shows the mesh of that resolution instead of the traced surface, and
/// the edges of its triangles if the flag is set.
pub async fn render(
    program: &Program,
    show_bounds: bool,
    overlay: Overlay,
    camera: Option<Camera>,
    meshed: Option<(u32, bool)>,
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
    let materials = Materials::new(&device, &queue, program);
    let bindings = bind(&device, &pipeline, &frame, program, &materials);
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

    let mesh = match meshed {
        Some((resolution, wire)) => {
            let field = field::Field::new(&device);
            let pieces = pieces(&field, &device, &queue, program, resolution)?;
            let [solid, hide, edges, _] = mesh_pipelines(&device, format, &frame, &materials);
            let depth = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Preview depth"),
                size: extent,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let depth = depth.create_view(&Default::default());
            let buffers = mesh_buffers(&device, &pieces);
            let filled = if wire { hide } else { solid };
            Some((buffers, depth, filled, wire.then_some(edges)))
        }
        None => None,
    };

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
        match &mesh {
            Some((buffers, depth, filled, wire)) => {
                let (buffers, wire) = (buffers.as_ref(), wire.as_ref());
                draw_meshes(&mut encoder, &view, depth, buffers, filled, wire);
            }
            None => paint(&mut encoder, &view, &pipeline, &bindings),
        }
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

/// Each material as the tracer reads it: red, green, blue and the layer of
/// its image, or -1 without one; then roughness, metalness, the scale of the
/// image and an unused number.
fn material_data(program: &Program) -> Vec<[[f32; 4]; 2]> {
    let mut layer = -1.0;
    let mut data = Vec::new();
    for (material, image) in program.materials.iter().zip(&program.images) {
        // An image gives the colour by itself.
        let (rgb, layer) = match (&material.color, image) {
            (Color::Texture(_), Some(_)) => {
                layer += 1.0;
                ([1.0; 3], layer)
            }
            (Color::Rgb(rgb), _) => (*rgb, -1.0),
            (Color::Texture(_), None) => ([1.0; 3], -1.0),
        };
        data.push([
            [rgb[0], rgb[1], rgb[2], layer],
            [material.roughness, material.metallic, material.scale, 0.0],
        ]);
    }
    data
}

/// The side of every layer of the image array, in pixels. The layers of an
/// array are all one size, so each image is brought to this one.
const IMAGE_SIDE: u32 = 1024;

/// The image at IMAGE_SIDE by IMAGE_SIDE pixels. A larger image is averaged
/// down and a smaller one repeats its pixels.
fn resized(image: &crate::texture::Image) -> Vec<u8> {
    let side = IMAGE_SIDE as usize;
    let (width, height) = (image.width as usize, image.height as usize);
    if (width, height) == (side, side) {
        return image.rgba.clone();
    }
    // The source pixels that one pixel of the result covers along an axis.
    let covered = |at: usize, length: usize| {
        let from = at * length / side;
        from..((at + 1) * length / side).max(from + 1).min(length)
    };
    let mut out = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let mut sum = [0u32; 4];
            let mut count = 0;
            for row in covered(y, height) {
                for column in covered(x, width) {
                    let at = (row * width + column) * 4;
                    for (total, byte) in sum.iter_mut().zip(&image.rgba[at..at + 4]) {
                        *total += *byte as u32;
                    }
                    count += 1;
                }
            }
            out.extend(sum.map(|total| (total / count.max(1)) as u8));
        }
    }
    out
}

/// The materials of a program on the GPU, for the tracer and the mesh.
struct Materials {
    data: wgpu::Buffer,
    images: wgpu::TextureView,
    tiling: wgpu::Sampler,
}

impl Materials {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, program: &Program) -> Self {
        let data = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Materials"),
            contents: bytemuck::cast_slice(&material_data(program)),
            usage: wgpu::BufferUsages::STORAGE,
        });
        // A layer for each image, in the order of material_data. An array
        // cannot be empty, so without images there is one unused layer.
        let mut pixels = Vec::new();
        for image in program.images.iter().flatten() {
            pixels.extend(resized(image));
        }
        let layer = (IMAGE_SIDE * IMAGE_SIDE * 4) as usize;
        pixels.resize(pixels.len().max(layer), 255);
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("Material images"),
                size: wgpu::Extent3d {
                    width: IMAGE_SIDE,
                    height: IMAGE_SIDE,
                    depth_or_array_layers: (pixels.len() / layer) as u32,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &pixels,
        );
        let images = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let tiling = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Material images"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            data,
            images,
            tiling,
        }
    }

    /// Bindings 4 to 6 of trace.wgsl.
    fn entries(&self) -> Vec<wgpu::BindGroupEntry<'_>> {
        vec![
            wgpu::BindGroupEntry {
                binding: 4,
                resource: self.data.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(&self.images),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::Sampler(&self.tiling),
            },
        ]
    }
}

fn bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    frame: &wgpu::Buffer,
    program: &Program,
    materials: &Materials,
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
    let mut entries = materials.entries();
    for (binding, buffer) in [&code, frame, &outlines].into_iter().enumerate() {
        entries.push(wgpu::BindGroupEntry {
            binding: binding as u32,
            resource: buffer.as_entire_binding(),
        });
    }
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Slime program"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &entries,
    })
}

pub mod field;
#[cfg(test)]
mod tests;

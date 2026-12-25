//! Runs the interpreter in a compute pass: to fill a grid with distances,
//! and to find the texture coordinates at a list of points.
use super::{shader, Extras, Heights};
use crate::mesh::Grid;
use crate::progress::Progress;
use crate::slime::Program;
use std::cell::{OnceCell, RefCell};
use std::sync::Arc;
use wgpu::util::DeviceExt;

/// Appended to the interpreter. Each invocation samples one grid point.
pub(super) const SAMPLE: &str = r#"
struct Grid {
    // The first sample's position, and the spacing in w.
    origin: vec4f,
    // Samples along x, y and z, and in w the first z layer of this run.
    counts: vec4u,
    // The z layer that `samples` starts at: it holds a slab of the grid.
    slab: vec4u,
}
@group(1) @binding(0) var<uniform> grid: Grid;
@group(1) @binding(1) var<storage, read_write> samples: array<f32>;

@compute @workgroup_size(4, 4, 4)
fn sample(@builtin(global_invocation_id) id: vec3u) {
    let at = vec3u(id.xy, id.z + grid.counts.w);
    if any(at >= grid.counts.xyz) { return; }
    let p = grid.origin.xyz + vec3f(at) * grid.origin.w;
    samples[at.x + grid.counts.x * (at.y + grid.counts.y * (at.z - grid.slab.x))] = distance_at(p);
}
"#;

/// Layers of the grid sampled by one command. A whole fine grid of a heavy
/// model in one command could run long enough for Windows to reset the GPU.
const LAYERS: u32 = 16;

/// The largest grid: its distances take 2 GB of memory, and the mesher as
/// much again.
const MAX_SAMPLES: usize = 500_000_000;

/// Appended to the interpreter. Each invocation looks up one point.
pub(super) const PROBE: &str = r#"
// The first point of this run, and how many points there are.
@group(1) @binding(0) var<uniform> run: vec4u;
@group(1) @binding(1) var<storage, read> points: array<vec4f>;
// Three for each point: the place, then the numbers of up to four
// materials, then the weight of each.
@group(1) @binding(2) var<storage, read_write> found: array<vec4f>;

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x + run.x;
    if i >= run.y { return; }
    let surface = surface_at(points[i].xyz);
    found[3u * i] = vec4f(surface.place, surface.distance);
    found[3u * i + 1u] = surface.paint[0];
    found[3u * i + 2u] = surface.paint[1];
}
"#;

/// Appended to the interpreter. Each invocation samples one point of one
/// block: a small cube of evenly spaced samples.
pub(super) const MEASURE: &str = r#"
struct Blocks {
    // The spacing of the samples in a block.
    spacing: f32,
    // Samples along each side of a block.
    side: u32,
    // The first sample of this run, and how many samples there are.
    first: u32,
    total: u32,
}
@group(1) @binding(0) var<uniform> blocks: Blocks;
// The first sample of each block.
@group(1) @binding(1) var<storage, read> origins: array<vec4f>;
@group(1) @binding(2) var<storage, read_write> measured: array<f32>;

@compute @workgroup_size(64)
fn measure(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x + blocks.first;
    if i >= blocks.total { return; }
    let side = blocks.side;
    let n = i % (side * side * side);
    let at = vec3u(n % side, (n / side) % side, n / (side * side));
    let origin = origins[i / (side * side * side)].xyz;
    measured[i] = distance_at(origin + vec3f(at) * blocks.spacing);
}
"#;

/// Appended to the interpreter. Each invocation finds where one grid edge
/// crosses the surface, and which way the surface faces there.
pub(super) const CROSS: &str = r#"
struct Edges {
    // The first edge of this run, and how many edges there are.
    first: u32,
    total: u32,
    // The length of an edge.
    cell: f32,
    unused: u32,
}
@group(1) @binding(0) var<uniform> edges: Edges;
// Where each edge starts. w: its axis, plus 4 if it starts inside the solid.
@group(1) @binding(1) var<storage, read> starts: array<vec4f>;
// The direction the surface faces, and in w how far along the edge it is.
@group(1) @binding(2) var<storage, read_write> crossed: array<vec4f>;

@compute @workgroup_size(64)
fn cross_edges(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x + edges.first;
    if i >= edges.total { return; }
    let start = starts[i];
    let code = u32(start.w);
    let inside = code >= 4u;
    var along = vec3f(0.0);
    along[code % 4u] = edges.cell;
    // Halve the part of the edge that holds the crossing, then take the
    // distance to run straight across what is left.
    var low = 0.0;
    var high = 1.0;
    var at_low = distance_at(start.xyz);
    var at_high = distance_at(start.xyz + along);
    for (var n = 0; n < 4; n++) {
        let middle = 0.5 * (low + high);
        let d = distance_at(start.xyz + along * middle);
        if (d < 0.0) == inside {
            low = middle;
            at_low = d;
        } else {
            high = middle;
            at_high = d;
        }
    }
    var t = 0.5 * (low + high);
    if at_low != at_high {
        t = clamp(low + (high - low) * at_low / (at_low - at_high), low, high);
    }
    let q = start.xyz + along * t;
    // The slope of the distance, from four samples around the crossing.
    let reach = max(max(abs(q.x), abs(q.y)), abs(q.z));
    let h = max(0.002 * edges.cell, 0.00002 * reach);
    let k = vec2f(1.0, -1.0);
    let slope = k.xyy * distance_at(q + k.xyy * h) + k.yyx * distance_at(q + k.yyx * h)
        + k.yxy * distance_at(q + k.yxy * h) + k.xxx * distance_at(q + k.xxx * h);
    let size = length(slope);
    var facing = vec3f(0.0);
    if size > 0.0 { facing = slope / size; }
    crossed[i] = vec4f(facing, t);
}
"#;

/// Appended to the interpreter. Each invocation finds how open one point of
/// the surface is: 1 where nothing is near it, 0 in a closed corner.
pub(super) const OPEN: &str = r#"
struct Run {
    // The first point of this run, and how many points there are.
    first: u32,
    total: u32,
    // How far away a part of the model still counts.
    reach: f32,
    // How far the point may be from the true surface.
    off: f32,
}
struct Spot {
    position: vec3f,
    normal: vec3f,
}
@group(1) @binding(0) var<uniform> run: Run;
@group(1) @binding(1) var<storage, read> spots: array<Spot>;
@group(1) @binding(2) var<storage, read_write> open: array<f32>;

// How much of a cone from p is free. The cone is as wide on each side as
// half the way along it, so a flat surface never cuts into one that leans
// away from the normal by 55 degrees.
fn free(p: vec3f, way: vec3f) -> f32 {
    var least = 1.0;
    var along = run.reach;
    for (var i = 0; i < 5; i++) {
        let wide = 0.5 * along;
        let part = clamp(distance_within(p + way * along, wide) / wide, 0.0, 1.0);
        // What is far away counts less, so that the reach has no edge.
        least = min(least, 1.0 - (1.0 - part) * (1.0 - 0.6 * along / run.reach));
        along *= 0.5;
    }
    return least;
}

@compute @workgroup_size(64)
fn find_open(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x + run.first;
    if i >= run.total { return; }
    let n = spots[i].normal;
    // The mesh cuts corners, so go to the true surface first.
    var p = spots[i].position;
    p -= n * clamp(distance_within(p, 2.0 * run.off), -run.off, run.off);
    let up = select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(n.y) > 0.9);
    let right = normalize(cross(up, n));
    let ahead = cross(n, right);
    // One cone straight out and five around it, weighed as matte light is.
    var sum = free(p, n);
    var weights = 1.0;
    for (var k = 0; k < 5; k++) {
        let around = 1.2566371 * f32(k);
        let lean = 0.574 * n + 0.819 * (cos(around) * right + sin(around) * ahead);
        sum += 0.574 * free(p, lean);
        weights += 0.574;
    }
    open[i] = sum / weights;
}
"#;

/// Points of the surface looked at from one buffer.
const SPOTS: usize = 1 << 21;

/// How long one command of a long run should take. The first one is small,
/// and each may be twice as large as the one before. The window waits for the
/// command that runs when it draws, so they are short.
const PACE: std::time::Duration = std::time::Duration::from_millis(10);

/// Edges crossed into one buffer.
const EDGE_BATCH: usize = 1 << 21;

/// Samples measured into one buffer.
const BATCH: usize = 1 << 23;

/// Points looked up into one buffer: as many as fit in what every GPU
/// allows a buffer to hold.
const POINT_BATCH: usize = 1 << 21;

/// The passes, with the interpreter in one of its two forms.
struct Passes {
    pipeline: wgpu::ComputePipeline,
    probe: wgpu::ComputePipeline,
    measure: wgpu::ComputePipeline,
    cross: wgpu::ComputePipeline,
    open: wgpu::ComputePipeline,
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

impl Passes {
    fn new(device: &wgpu::Device, extras: Extras) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Slime interpreter, sampling a grid"),
            source: wgpu::ShaderSource::Wgsl(format!("{}\n{SAMPLE}", shader(extras)).into()),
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
            source: wgpu::ShaderSource::Wgsl(format!("{}\n{PROBE}", shader(extras)).into()),
        });
        let probe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Find texture coordinates"),
            layout: None,
            module: &module,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Slime interpreter, measuring blocks"),
            source: wgpu::ShaderSource::Wgsl(format!("{}\n{MEASURE}", shader(extras)).into()),
        });
        let measure = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Measure blocks"),
            layout: None,
            module: &module,
            entry_point: Some("measure"),
            compilation_options: Default::default(),
            cache: None,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Slime interpreter, crossing edges"),
            source: wgpu::ShaderSource::Wgsl(format!("{}\n{CROSS}", shader(extras)).into()),
        });
        let cross = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Cross edges"),
            layout: None,
            module: &module,
            entry_point: Some("cross_edges"),
            compilation_options: Default::default(),
            cache: None,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Slime interpreter, looking around points"),
            source: wgpu::ShaderSource::Wgsl(format!("{}\n{OPEN}", shader(extras)).into()),
        });
        let open = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Look around points"),
            layout: None,
            module: &module,
            entry_point: Some("find_open"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            pipeline,
            probe,
            measure,
            cross,
            open,
        }
    }
}

pub struct Field {
    /// By what a model needs. All but the plain ones are made when the first
    /// model comes that needs them.
    passes: [OnceCell<Passes>; Extras::KINDS],
    /// Of the last model with a DISPLACE.
    heights: RefCell<Option<Heights>>,
    /// Of the work that the field is used for.
    pub progress: Arc<Progress>,
}

/// A pass over many items, each an invocation, that is cut into short
/// commands.
struct Run<'a> {
    pass: &'a wgpu::ComputePipeline,
    bindings: [&'a wgpu::BindGroup; 2],
    /// Says which items a command is for.
    uniform: &'a wgpu::Buffer,
    /// How many items the next command takes, and the most that one may.
    next: u32,
    most: u32,
    /// Items done, and how many there are in all batches.
    done: usize,
    all: usize,
}

impl Run<'_> {
    /// Runs the pass over the items of a batch. `words` is what the uniform
    /// holds for a command that starts at an item. Fails if the work is to
    /// stop.
    fn over(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        progress: &Progress,
        total: u32,
        words: impl Fn(u32) -> [u32; 4],
    ) -> Result<(), String> {
        let mut first = 0;
        while first < total {
            progress.reached(self.done as f32 / self.all as f32)?;
            let count = self.next.min(total - first);
            queue.write_buffer(self.uniform, 0, bytemuck::cast_slice(&words(first)));
            let started = std::time::Instant::now();
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(self.pass);
                pass.set_bind_group(0, self.bindings[0], &[]);
                pass.set_bind_group(1, self.bindings[1], &[]);
                pass.dispatch_workgroups(count.div_ceil(64), 1, 1);
            }
            queue.submit([encoder.finish()]);
            device.poll(wgpu::Maintain::Wait);
            first += count;
            self.done += count as usize;
            let fits = PACE.as_secs_f64() / started.elapsed().as_secs_f64().max(1e-6);
            self.next = ((count as f64 * fits.min(2.0)) as u32).clamp(1024, self.most);
        }
        Ok(())
    }
}

/// Items in the first command of a run.
const FIRST: u32 = 4096;

/// The most items in a command: near as many workgroups as one can have.
const MOST: u32 = 1 << 21;

impl Field {
    pub fn new(device: &wgpu::Device) -> Self {
        let passes = [const { OnceCell::new() }; Extras::KINDS];
        let _ = passes[0].set(Passes::new(device, Extras::default()));
        Self {
            passes,
            heights: RefCell::new(None),
            progress: Default::default(),
        }
    }

    /// The passes that this program needs.
    fn passes(&self, device: &wgpu::Device, program: &Program) -> &Passes {
        let extras = Extras::of(program);
        self.passes[extras.index()].get_or_init(|| Passes::new(device, extras))
    }

    /// The program for one of its passes: the records and the height maps.
    fn program(
        &self,
        device: &wgpu::Device,
        pass: &wgpu::ComputePipeline,
        program: &Program,
    ) -> wgpu::BindGroup {
        let code = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Slime instructions"),
            contents: bytemuck::cast_slice(&program.ops),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: code.as_entire_binding(),
        }];
        let mut last = self.heights.borrow_mut();
        let heights = Heights::new(device, program, last.as_ref());
        entries.extend(heights.as_ref().map(Heights::entry));
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Slime program"),
            layout: &pass.get_bind_group_layout(0),
            entries: &entries,
        });
        drop(entries);
        *last = heights;
        bindings
    }

    /// How open the surface is at each spot, from 0 to 1. A spot is a place
    /// at most `off` from the surface and the direction the surface faces.
    /// What is farther away than `reach` does not count.
    pub fn open(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        spots: &[[[f32; 4]; 2]],
        reach: f32,
        off: f32,
    ) -> Result<Vec<f32>, String> {
        let mut found = Vec::with_capacity(spots.len());
        if spots.is_empty() {
            return Ok(found);
        }
        let storage = wgpu::BufferUsages::STORAGE;
        let passes = self.passes(device, program);
        let buffer = |label, size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let copied = wgpu::BufferUsages::COPY_DST;
        let held = SPOTS.min(spots.len());
        let uniform = buffer("Run of spots", 16, wgpu::BufferUsages::UNIFORM | copied);
        let asked = buffer("Spots", held * 32, storage | copied);
        let open = buffer("Openness", held * 4, storage | wgpu::BufferUsages::COPY_SRC);
        let target = {
            let buffers = [&uniform, &asked, &open];
            let entries: Vec<_> = buffers
                .iter()
                .enumerate()
                .map(|(i, buffer)| wgpu::BindGroupEntry {
                    binding: i as u32,
                    resource: buffer.as_entire_binding(),
                })
                .collect();
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Spots and openness"),
                layout: &passes.open.get_bind_group_layout(1),
                entries: &entries,
            })
        };
        let interpreter = self.program(device, &passes.open, program);
        let mut run = Run {
            pass: &passes.open,
            bindings: [&interpreter, &target],
            uniform: &uniform,
            next: FIRST,
            most: MOST,
            done: 0,
            all: spots.len(),
        };
        for batch in spots.chunks(SPOTS) {
            queue.write_buffer(&asked, 0, bytemuck::cast_slice(batch));
            let total = batch.len() as u32;
            run.over(device, queue, &self.progress, total, |first| {
                [first, total, reach.to_bits(), off.to_bits()]
            })?;
            found.extend(read::<f32>(device, queue, &open, total as u64 * 4)?);
        }
        Ok(found)
    }

    /// Where each grid edge crosses the surface: the direction the surface
    /// faces there, and how far along the edge it is, from 0 to 1. An edge
    /// is where it starts, with its axis in w plus 4 if it starts inside
    /// the solid. `cell` is the length of an edge.
    pub fn crossings(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        edges: &[[f32; 4]],
        cell: f32,
    ) -> Result<Vec<[f32; 4]>, String> {
        let mut found = Vec::with_capacity(edges.len());
        if edges.is_empty() {
            return Ok(found);
        }
        let passes = self.passes(device, program);
        let interpreter = self.program(device, &passes.cross, program);
        let buffer = |label, size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let storage = wgpu::BufferUsages::STORAGE;
        let held = EDGE_BATCH.min(edges.len()) * 16;
        let uniform = buffer(
            "Run of edges",
            16,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let starts = buffer("Edges", held, storage | wgpu::BufferUsages::COPY_DST);
        let crossed = buffer("Crossings", held, storage | wgpu::BufferUsages::COPY_SRC);
        let buffers = [&uniform, &starts, &crossed];
        let entries: Vec<_> = (0..3)
            .map(|i| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: buffers[i].as_entire_binding(),
            })
            .collect();
        let target = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Edges and crossings"),
            layout: &passes.cross.get_bind_group_layout(1),
            entries: &entries,
        });
        let mut run = Run {
            pass: &passes.cross,
            bindings: [&interpreter, &target],
            uniform: &uniform,
            next: FIRST,
            most: MOST,
            done: 0,
            all: edges.len(),
        };
        for batch in edges.chunks(EDGE_BATCH) {
            queue.write_buffer(&starts, 0, bytemuck::cast_slice(batch));
            let total = batch.len() as u32;
            run.over(device, queue, &self.progress, total, |first| {
                [first, total, cell.to_bits(), 0]
            })?;
            found.extend(read::<[f32; 4]>(
                device,
                queue,
                &crossed,
                total as u64 * 16,
            )?);
        }
        Ok(found)
    }

    /// The program's distance at every sample of every block. A block is a
    /// cube of `side` samples along each side, `spacing` apart, that starts
    /// at its origin. Each block's samples run x fastest, then y, then z.
    pub fn blocks(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        origins: &[[f32; 3]],
        spacing: f32,
        side: u32,
    ) -> Result<Vec<f32>, String> {
        let per = (side * side * side) as usize;
        let mut distances = Vec::with_capacity(origins.len() * per);
        if origins.is_empty() {
            return Ok(distances);
        }
        let passes = self.passes(device, program);
        let interpreter = self.program(device, &passes.measure, program);
        let most = (BATCH / per).max(1);
        let buffer = |label, size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let storage = wgpu::BufferUsages::STORAGE;
        let uniform = buffer(
            "Run of samples",
            16,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let held = most.min(origins.len());
        let asked = buffer("Blocks", held * 16, storage | wgpu::BufferUsages::COPY_DST);
        let measured = buffer(
            "Distances",
            held * per * 4,
            storage | wgpu::BufferUsages::COPY_SRC,
        );
        let buffers = [&uniform, &asked, &measured];
        let entries: Vec<_> = (0..3)
            .map(|i| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: buffers[i].as_entire_binding(),
            })
            .collect();
        let target = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Blocks and distances"),
            layout: &passes.measure.get_bind_group_layout(1),
            entries: &entries,
        });
        let mut run = Run {
            pass: &passes.measure,
            bindings: [&interpreter, &target],
            uniform: &uniform,
            next: FIRST,
            most: MOST,
            done: 0,
            all: origins.len() * per,
        };
        for batch in origins.chunks(most) {
            let padded: Vec<[f32; 4]> = batch.iter().map(|p| [p[0], p[1], p[2], 0.0]).collect();
            queue.write_buffer(&asked, 0, bytemuck::cast_slice(&padded));
            let total = (batch.len() * per) as u32;
            run.over(device, queue, &self.progress, total, |first| {
                [spacing.to_bits(), side, first, total]
            })?;
            distances.extend(read::<f32>(device, queue, &measured, total as u64 * 4)?);
        }
        Ok(distances)
    }

    /// The program's distance at every sample of the grid, in the order x
    /// fastest, then y, then z.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn distances(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        grid: &Grid,
    ) -> Result<Vec<f32>, String> {
        let [nx, ny, nz] = grid.counts;
        // The GPU holds a slab of the grid at a time: as many runs of
        // layers as fit in a buffer of a modest size.
        let layer = nx as u64 * ny as u64 * 4;
        let limit = (device.limits().max_storage_buffer_binding_size as u64).min(64 << 20);
        let runs = limit / (layer * LAYERS as u64);
        if runs == 0 || grid.samples() > MAX_SAMPLES {
            return Err(format!(
                "a grid of {nx} by {ny} by {nz} samples is too large: lower the mesh resolution"
            ));
        }
        let slab = (runs as u32 * LAYERS).min(nz.next_multiple_of(LAYERS));
        let size = layer * slab as u64;
        let passes = self.passes(device, program);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Grid"),
            size: 48,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let samples = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Distances"),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let interpreter = self.program(device, &passes.pipeline, program);
        let target = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Grid and distances"),
            layout: &passes.pipeline.get_bind_group_layout(1),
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

        let [x, y, z] = grid.origin;
        let mut distances = Vec::with_capacity(grid.samples());
        for first in (0..nz).step_by(LAYERS as usize) {
            let start = first - first % slab;
            let mut words = [0u32; 12];
            words[..4].copy_from_slice(&[x, y, z, grid.cell].map(f32::to_bits));
            words[4..8].copy_from_slice(&[nx, ny, nz, first]);
            words[8] = start;
            queue.write_buffer(&uniform, 0, bytemuck::cast_slice(&words));
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&passes.pipeline);
                pass.set_bind_group(0, &interpreter, &[]);
                pass.set_bind_group(1, &target, &[]);
                let layers = LAYERS.min(nz - first);
                pass.dispatch_workgroups(nx.div_ceil(4), ny.div_ceil(4), layers.div_ceil(4));
            }
            queue.submit([encoder.finish()]);
            // The last run of a slab: bring the slab back.
            let end = (first + LAYERS).min(nz);
            if end == nz || end % slab == 0 {
                let filled = layer * (end - start) as u64;
                distances.extend(read::<f32>(device, queue, &samples, filled)?);
            }
        }
        Ok(distances)
    }

    /// The texture coordinates of the surface nearest to each point.
    #[cfg(test)]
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

    /// The weight of each of the first four materials on the surface nearest
    /// to each point.
    #[cfg(test)]
    pub fn paints(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        points: &[[f32; 3]],
    ) -> Result<Vec<[f32; 4]>, String> {
        let found = self.surfaces(device, queue, program, points)?;
        // The weights of materials 0 to 3, each in its own place.
        let weights = |f: &[f32; 12]| {
            let mut out = [0.0; 4];
            for i in 0..4 {
                if let Some(weight) = out.get_mut(f[4 + i] as usize) {
                    *weight += f[8 + i];
                }
            }
            out
        };
        Ok(found.iter().map(weights).collect())
    }

    /// What surface_at finds at each point, as twelve numbers: u, v, an
    /// unused one, the distance, the numbers of four materials and the
    /// weight of each.
    pub fn surfaces(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        points: &[[f32; 3]],
    ) -> Result<Vec<[f32; 12]>, String> {
        let mut all = Vec::with_capacity(points.len());
        for batch in points.chunks(POINT_BATCH) {
            let of = (all.len(), points.len());
            all.extend(self.surfaces_in(device, queue, program, batch, of)?);
        }
        Ok(all)
    }

    /// The same for as many points as fit in a buffer, at least one. `done`
    /// points of `all` came before.
    fn surfaces_in(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        points: &[[f32; 3]],
        (done, all): (usize, usize),
    ) -> Result<Vec<[f32; 12]>, String> {
        let size = (points.len() * 48) as u64;
        let padded: Vec<[f32; 4]> = points.iter().map(|p| [p[0], p[1], p[2], 0.0]).collect();
        let passes = self.passes(device, program);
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
        let interpreter = self.program(device, &passes.probe, program);
        let buffers = [&uniform, &asked, &found];
        let entries: Vec<_> = (0..3)
            .map(|i| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: buffers[i].as_entire_binding(),
            })
            .collect();
        let target = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Points and texture coordinates"),
            layout: &passes.probe.get_bind_group_layout(1),
            entries: &entries,
        });
        let count = points.len() as u32;
        let mut run = Run {
            pass: &passes.probe,
            bindings: [&interpreter, &target],
            uniform: &uniform,
            next: FIRST,
            most: MOST,
            done,
            all,
        };
        run.over(device, queue, &self.progress, count, |first| {
            [first, count, 0, 0]
        })?;
        read(device, queue, &found, size)
    }
}

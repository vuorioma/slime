use boxes::Boxes;
use cards::{Cards, Shows};

use crate::atlas::Atlas;
use crate::heights::HeightMap;
use crate::mesh::{Grid, Mesh};
use crate::skin::Skin;
use crate::slime::{Color, Frame, Program};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use wgpu::util::DeviceExt;
use winit::{dpi::PhysicalSize, window::Window};

const TRACE: &str = concat!(include_str!("on_screen.wgsl"), include_str!("trace.wgsl"));
/// The part of it that says how light is shown on a screen.
const ON_SCREEN: &str = include_str!("on_screen.wgsl");
/// What follows light in the render mode, in place of the fs of TRACE.
const PATH: &str = include_str!("path.wgsl");
const INTERPRETER: &str = include_str!("interpreter.wgsl");
const DISPLACE: &str = include_str!("displace.wgsl");
const TAPER: &str = include_str!("taper.wgsl");
const WIRE: &str = include_str!("wire.wgsl");
const NOISE: &str = include_str!("noise.wgsl");
const VOLUME: &str = include_str!("volume.wgsl");

/// What a model needs of the interpreter beyond the plain one. The code for
/// it would slow down every other model.
#[derive(Clone, Copy, Default)]
pub struct Extras {
    /// It has a DISPLACE.
    displaced: bool,
    /// It has a TAPERED.
    tapered: bool,
    /// It has a MORPH.
    morphed: bool,
    /// It has a WIRE.
    wired: bool,
    /// It has a CHAMFER_BOX, a CHAMFER_CONE or a TRIM.
    cut: bool,
    /// It has a material with fields.
    graded: bool,
    /// It has volumes.
    filled: bool,
    /// Its fields ask what is nearby, for an edge or a cavity.
    probed: bool,
}

impl Extras {
    /// How many there are of them.
    const KINDS: usize = 256;

    fn of(program: &Program) -> Self {
        let [tapered, morphed, wired, cut] = program.rare();
        Self {
            displaced: !program.heights.is_empty(),
            tapered,
            morphed,
            wired,
            cut,
            graded: program.materials.iter().any(|m| m.fields.is_some()),
            filled: program.volumes.is_some(),
            probed: program.materials.iter().any(|m| m.fields.as_ref().is_some_and(|f| f.probes())),
        }
    }
    fn index(self) -> usize {
        let rare = [
            self.displaced,
            self.tapered,
            self.morphed,
            self.wired,
            self.cut,
            self.graded,
            self.filled,
            self.probed,
        ];
        rare.iter()
            .rev()
            .fold(0, |index, has| 2 * index + *has as usize)
    }
    /// The mark of the lines that a shader has to leave out: those for a
    /// model with a DISPLACE, or those for one without.
    fn unused(self) -> &'static str {
        if self.displaced {
            "// plain"
        } else {
            "// displace"
        }
    }
}

/// A shader without the lines that end in one of these marks.
fn without(shader: &str, marks: &[&str]) -> String {
    let marked = |line: &&str| marks.iter().any(|mark| line.trim_end().ends_with(mark));
    let kept = shader.lines().filter(|line| !marked(line));
    kept.flat_map(|line| [line, "\n"]).collect()
}

/// What draws the mesh: the tracer and SOLID.
fn mesh_shader() -> String {
    format!("{}\n{SOLID}", tracer(Extras::default(), false, true, true))
}

/// The tracer and both forms of the interpreter: distance_at, which only
/// measures, and surface_at, which also finds the texture coordinates.
pub fn shader(extras: Extras) -> &'static str {
    tracer(extras, false, false, false)
}

/// The same for a model that also has cards, if `carded` says so, or a
/// material with a triplanar image or with an ORM map. Only the tracer's own fs differs, and
/// material_at, which the mesh uses too.
fn tracer(extras: Extras, carded: bool, triplanar: bool, orm: bool) -> &'static str {
    static SHADERS: [std::sync::OnceLock<String>; TRACERS] =
        [const { std::sync::OnceLock::new() }; TRACERS];
    SHADERS[which_tracer(extras, carded, triplanar, orm)]
        .get_or_init(|| assembled(TRACE, extras, carded, triplanar, orm))
}

/// The shader of the render mode, for a model that has cards if `carded` says so. With `lamps`
/// it aims rays at them, and with `glass` it runs on the records of a `Glass`, which is `mixed`
/// if some of it bends light more than the rest.
fn path_tracer(extras: Extras, carded: bool, triplanar: bool, orm: bool, [lamps, glass, mixed]: [bool; 3]) -> String {
    let shared = TRACE.split("@fragment").next().unwrap_or(TRACE);
    let marks: &[&str] = match (lamps, glass) {
        (true, true) => &[],
        (true, false) => &["// glass", "// lamps glass", "// glass fields"],
        (false, true) => &["// lamps", "// lamps glass", "// lamps fields"],
        (false, false) => &[
            "// lamps",
            "// glass",
            "// lamps glass",
            "// lamps fields",
            "// glass fields",
        ],
    };
    let path = without(PATH, marks);
    let path = without(
        &path,
        match (carded, glass) {
            (false, _) => &["// flat", "// flat glass"],
            (true, false) => &["// flat glass"],
            (true, true) => &[],
        },
    );
    let path = match (lamps, glass) {
        _ if !extras.filled => without(
            &path,
            &[
                "// volume",
                "// volume open",
                "// lamps volume",
                "// glass volume",
                "// glass lamps volume",
            ],
        ),
        (true, true) => without(&path, &["// volume open"]),
        (true, false) => without(&path, &["// glass volume", "// glass lamps volume"]),
        (false, true) => without(
            &path,
            &["// volume open", "// lamps volume", "// glass lamps volume"],
        ),
        (false, false) => without(
            &path,
            &["// lamps volume", "// glass volume", "// glass lamps volume"],
        ),
    };
    // With volumes, what goes for all of them is there without glass too.
    let path = if extras.filled || !glass {
        without(&path, &["// glass alone"])
    } else {
        path
    };
    let path = without(&path, &[if glass && mixed { "// single" } else { "// mixed" }]);
    let path = if glass {
        path
    } else {
        without(&path, &["// single"])
    };
    let coarse = coarse::COARSE;
    let whole = assembled(&format!("{shared}{path}\n{coarse}"), extras, false, triplanar, orm);
    let whole = if glass { ranged(&whole) } else { whole };
    whole
}

/// The interpreter so that it only runs the records of a part of the program.
fn ranged(shader: &str) -> String {
    shader.replace(
        "for (var pc = 0u; pc < arrayLength(&code); pc++) {",
        "for (var pc = records.x; pc < records.y; pc++) {",
    )
}

/// `trace` with the interpreter, and without the lines that a model does not need.
fn assembled(trace: &str, extras: Extras, carded: bool, triplanar: bool, orm: bool) -> String {
    let trace = if carded {
        trace.to_owned()
    } else {
        without(trace, &["// cards"])
    };
    let trace = if triplanar {
        trace
    } else {
        without(&trace, &["// triplanar", "// orm triplanar"])
    };
    let trace = if orm {
        trace
    } else {
        without(&trace, &["// orm", "// orm triplanar"])
    };
    let trace = without(&trace, &[extras.unused()]);
    let trace = if extras.filled {
        without(&trace, if carded { &[] } else { &["// cards volume"] })
    } else {
        without(&trace, &["// volume", "// cards volume", "// fields volume"])
    };
    let trace = if extras.probed {
        trace
    } else {
        without(&trace, &["// fields probed"])
    };
    let trace = if extras.graded && extras.displaced {
        trace
    } else {
        without(&trace, &["// fields displace"])
    };
    let trace = if extras.graded {
        trace
    } else {
        without(&trace, &["// fields", "// fields probed", "// fields volume", "// lamps fields", "// glass fields"])
    };
    let (interpreter, taper) = if extras.tapered {
        (INTERPRETER.to_owned(), TAPER)
    } else {
        (without(INTERPRETER, &["// taper", "// taper uv", "// cut taper", "// sharp taper"]), "")
    };
    let interpreter = if extras.cut {
        without(&interpreter, &["// sharp", "// sharp taper"])
    } else {
        without(&interpreter, &["// cut", "// cut taper"])
    };
    let interpreter = if extras.morphed {
        interpreter
    } else {
        without(&interpreter, &["// morph", "// morph uv"])
    };
    let (interpreter, wire) = if extras.wired {
        (interpreter, WIRE)
    } else {
        (without(&interpreter, &["// wire", "// wire uv"]), "")
    };
    let (interpreter, displace) = if extras.displaced {
        (interpreter, DISPLACE)
    } else {
        (without(&interpreter, &["// displace"]), "")
    };
    let measures = without(
        &interpreter,
        &["// uv", "// taper uv", "// morph uv", "// wire uv"],
    );
    let places = without(&interpreter, &["// distance"]);
    let sky = sky::SKY;
    let noise = if extras.graded { NOISE } else { "" };
    let whole = format!("{trace}\n{sky}\n{displace}\n{taper}\n{wire}\n{noise}\n{measures}\n{places}");
    if extras.filled {
        // Only the render mode has a grid to look distances up in.
        let volume = if trace.contains("fn leap(") {
            VOLUME.to_owned()
        } else {
            let (shared, rest) = VOLUME.split_once("// ---- For the render mode ----").unwrap();
            format!("{shared}{}", rest.split_once("// ---- For the Fast view ----").unwrap().1)
        };
        ranged(&format!("{whole}\nvar<private> records: vec2u;\n{volume}"))
    } else {
        whole
    }
}

/// How many forms the tracer has, and the place of one among them.
const TRACERS: usize = 8 * Extras::KINDS;
fn which_tracer(extras: Extras, carded: bool, triplanar: bool, orm: bool) -> usize {
    extras.index() + Extras::KINDS * (carded as usize + 2 * triplanar as usize + 4 * orm as usize)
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
    // Its place in the baked texture, in texels.
    @location(5) place: vec2f,
}
struct Lit {
    @builtin(position) clip: vec4f,
    @location(0) normal: vec3f,
    @location(1) uv: vec2f,
    // Every corner of a triangle names the same materials.
    @location(2) @interpolate(flat) paint0: vec4f,
    @location(3) world: vec3f,
    @location(4) paint1: vec4f,
    @location(5) baked: vec2f,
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
    let far = 5000.0;
    return Lit(
        vec4f(seen.xy * focal, (seen.z - near) * far / (far - near), seen.z),
        vertex.normal,
        vertex.uv,
        vertex.paint0,
        vertex.position,
        vertex.paint1,
        vertex.place
    );
}
// How bright the light of the tracer makes a surface that faces this way.
fn shade(normal: vec3f) -> f32 {
    return brightened(max(dot(normalize(normal), frame.sun.xyz), 0.0));
}
// The sky as a surface reflects it, a level for each roughness, and the
// light that it gives a matte one.
@group(1) @binding(0) var sky_shiny: texture_2d<f32>;
@group(1) @binding(1) var sky_matte: texture_2d<f32>;
@group(1) @binding(2) var sky_smoothly: sampler;

// How open the surface is, baked: 1 where all of the sky reaches it.
@group(2) @binding(0) var openness: texture_2d<f32>;
@group(2) @binding(1) var evenly: sampler;

// The mesh in its materials, lit by the sky from all around, less
// where something near covers it.
@fragment
fn fs_mesh(lit: Lit) -> @location(0) vec4f {
    let eye = frame.look_at.xyz + orbit(vec3f(0.0, 0.0, -frame.camera.z));
    let to_eye = normalize(eye - lit.world);
    let normal = normalize(lit.normal);
    let material = material_at(Surface(vec3f(lit.uv, 0.0), 0.0, mat2x4f(lit.paint0, lit.paint1)), lit.world, normal, 0.001);
    let base = material.colour.rgb;
    let roughness = clamp(material.finish.x, 0.0, 1.0);
    let metal = clamp(material.finish.y, 0.0, 1.0);

    let facing = clamp(dot(normal, to_eye), 0.0, 1.0);
    let part = sheen(roughness, facing);
    // Metals reflect in their own colour and other materials 4% of white.
    let shown = mix(vec3f(0.04), base, metal) * part.x + part.y;
    let blur = roughness * f32(textureNumLevels(sky_shiny) - 1u);
    let shiny = textureSampleLevel(sky_shiny, sky_smoothly, sky_uv(reflect(-to_eye, normal)), blur).rgb;
    let matte = textureSampleLevel(sky_matte, sky_smoothly, sky_uv(normal), 0.0).rgb;
    let open = material.map.x * textureSampleLevel(openness, evenly, lit.baked / vec2f(textureDimensions(openness)), 0.0).r;
    // A sharp reflection comes from one direction, which something near only
    // covers when most directions are. Lagarde's estimate.
    let seen = clamp(pow(facing + open, exp2(-16.0 * roughness - 1.0)) - 1.0 + open, 0.0, 1.0);
    // What is reflected does not reach the matte part, and a metal has none.
    let below = matte * base * (1.0 - metal) * (1.0 - shown);
    return vec4f(on_screen(seen * shiny * shown + open * below + material.emission.rgb), 1.0);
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
    /// The traced distance field in its materials, with one ray for a pixel.
    Fast,
    /// The same in the render mode.
    Render,
    /// The edges of the bounding boxes.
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

/// How the traced views shade the model, whether the sky is behind it, and how far
/// rays go. The numbers of the shading say how strongly, up to MOST. With all of them 0 the look is plain.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    /// Whether the sky is behind the model, or black.
    pub sky: bool,
    /// Light from the sky picture, by which way the surface faces.
    pub ambient: f32,
    /// A warm sun and cool shadows.
    pub tint: f32,
    /// Darker where something near keeps the light away.
    pub contact_shadows: bool,
    /// How dark they are.
    pub darkness: f32,
    /// How strong the light is that falls directly, up to MOST.
    pub strength: f32,
    /// Where it stands, in degrees: around the Y axis from +Z toward +X, and
    /// above the horizon. None: at the brightest place of the sky picture.
    pub azimuth: Option<f32>,
    pub altitude: Option<f32>,
    /// How wide it is, in degrees. At 0 its shadows are hard. Only the render
    /// mode has shadows.
    pub size: f32,
    pub limits: Limits,
}

/// Where rays give up. Lower limits draw a heavy scene sooner, and less of it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limits {
    /// How many times a path of the render mode goes on from a surface.
    pub bounces: u32,
    /// The most steps of a ray.
    pub steps: u32,
    /// How far a ray goes. What is farther away is not there.
    pub distance: f32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            bounces: crate::slime::BOUNCES,
            steps: crate::slime::STEPS,
            distance: crate::slime::DISTANCE,
        }
    }
}

impl Limits {
    pub const BOUNCES: std::ops::RangeInclusive<u32> = 1..=32;
    pub const STEPS: std::ops::RangeInclusive<u32> = 16..=4096;
    pub const DISTANCES: std::ops::RangeInclusive<f32> = 1.0..=4000.0;
}

impl Default for Look {
    fn default() -> Self {
        Self {
            sky: false,
            ambient: 0.0,
            tint: 0.0,
            contact_shadows: false,
            darkness: 1.0,
            strength: 1.0,
            azimuth: None,
            altitude: None,
            size: 5.0,
            limits: Limits::default(),
        }
    }
}

impl Look {
    /// What the window starts with. Pictures from the command line start plain.
    pub fn for_window() -> Self {
        Self {
            sky: true,
            ambient: 1.0,
            tint: 0.3,
            contact_shadows: true,
            ..Self::default()
        }
    }

    pub const MOST: f32 = 3.0;
    /// What azimuth, altitude and size can be.
    pub const AZIMUTHS: std::ops::RangeInclusive<f32> = -180.0..=180.0;
    pub const ALTITUDES: std::ops::RangeInclusive<f32> = 5.0..=90.0;
    pub const SIZES: std::ops::RangeInclusive<f32> = 0.0..=40.0;

    /// Goes after what the program and the sky write, and changes that.
    fn write(self, frame: &mut Frame) {
        let contact = if self.contact_shadows {
            self.darkness
        } else {
            0.0
        };
        frame[7] = [self.ambient, self.tint, contact, self.sky as u8 as f32];
        let [mut x, mut y, mut z, _] = frame[9];
        if self.azimuth.is_some() || self.altitude.is_some() {
            let [azimuth, altitude] = sky::angles([x, y, z]);
            let moved = [
                self.azimuth.unwrap_or(azimuth),
                self.altitude.unwrap_or(altitude),
            ];
            [x, y, z] = sky::toward(moved);
        }
        frame[9] = [x, y, z, self.strength];
        frame[10] = [
            (self.size / 2.0).to_radians().tan(),
            self.limits.bounces as f32,
            self.limits.steps as f32,
            self.limits.distance,
        ];
    }
}

/// How well the render mode draws.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Quality {
    /// How many random paths of light a pixel gets.
    pub samples: u32,
    /// Whether to take the noise out of what they come to.
    pub denoise: bool,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            samples: 16,
            denoise: false,
        }
    }
}

impl View {
    pub const ALL: [View; 7] = [
        View::Fast,
        View::Render,
        View::Boxes,
        View::SdfUv,
        View::Mesh,
        View::Wireframe,
        View::MeshUv,
    ];
    pub fn name(self) -> &'static str {
        match self {
            View::Fast => "Fast",
            View::Render => "Render",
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
    /// Whether the view traces the distance field.
    pub fn traced(self) -> bool {
        matches!(self, View::Fast | View::Render | View::SdfUv)
    }
}

const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// How long one command may keep the GPU. Windows resets the driver, and the
/// device is lost, when one takes longer than this.
const TIMEOUT: Duration = Duration::from_millis(2000);

/// How many times longer than estimated a trace may take without reaching
/// TIMEOUT. The time grows with the pixels only roughly, and other programs
/// use the GPU too.
const MARGIN: u32 = 2;

/// A finer picture that takes longer than this waits until the coarser one
/// has been shown and the camera has rested for SETTLE.
const PROMPT: Duration = Duration::from_millis(30);
const SETTLE: Duration = Duration::from_millis(200);

/// How long one tile should take when the picture is refined tile by tile.
/// Some tiles take ten times the average, which still is far from TIMEOUT.
const TILE_TIME: Duration = Duration::from_millis(40);

/// How long the slowest tile may be expected to take. Far enough from
/// TIMEOUT for a tile that is slower than any before it.
const SLOWEST_TILE: Duration = Duration::from_millis(400);

/// How long a tile of AT_ONCE may take before it is cut smaller.
const LONG_TILE: Duration = Duration::from_millis(200);

/// How long tiles are traced before the window is shown again.
const TILES: Duration = Duration::from_millis(60);

/// The shortest and the longest side of a tile, in pixels.
const SMALLEST_TILE: u32 = 8;
const LARGEST_TILE: u32 = 256;

/// How many pixels the GPU traces at once, at the least. It takes as long for
/// fewer: a small tile lasts as long as its slowest ray.
const AT_ONCE: u64 = 128 * 128;

/// How many percent of the time the pictures of --render may keep the GPU. The rest is
/// for the other programs, so that the screen does not freeze.
static SHARE: AtomicU32 = AtomicU32::new(100);

/// How long a tile should take when the GPU is shared, and its side at the least. The screen
/// waits for one tile at the most, and still smaller ones hardly take less.
const SHARED_TILE: Duration = Duration::from_millis(20);
const SHARED_SIDE: u32 = 80;

/// Lets --render keep the GPU for so many percent of the time.
pub fn share(percent: u32) {
    SHARE.store(percent.clamp(1, 100), Ordering::Relaxed);
}

/// Leaves the GPU alone after a command that took `time`, for as long as SHARE says.
fn rest(time: Duration) {
    let share = SHARE.load(Ordering::Relaxed);
    if share < 100 {
        std::thread::sleep(time * (100 - share) / share);
    }
}

/// Seconds for a pixel of a picture or a tile that took `time`.
fn each_pixel(time: Duration, pixels: u64) -> f64 {
    time.as_secs_f64() / pixels.max(AT_ONCE) as f64
}

/// The side of a tile that should take `time` at `each` seconds a pixel.
fn tile_side(time: Duration, each: f64) -> u32 {
    let side = (time.as_secs_f64() / each.max(1e-12)).sqrt();
    (side as u32).clamp(SMALLEST_TILE, LARGEST_TILE)
}

/// The side of the next tiles, at `each` seconds a pixel. They take TILE_TIME, or more if
/// that would need smaller ones than the GPU traces at once: those would last as long,
/// and there would be more of them. Only what takes longer than LONG_TILE is cut smaller.
fn next_side(each: f64) -> u32 {
    if SHARE.load(Ordering::Relaxed) < 100 {
        return tile_side(SHARED_TILE, each).max(SHARED_SIDE);
    }
    let side = tile_side(TILE_TIME, each);
    if each * AT_ONCE as f64 <= LONG_TILE.as_secs_f64() {
        side.max(AT_ONCE.isqrt() as u32)
    } else {
        side
    }
}

/// A part of the picture in pixels: left, top, width and height.
type Tile = [u32; 4];

/// Cuts the picture into tiles. The last one is nearest the centre, since
/// they are taken from the end.
fn tiles(width: u32, height: u32, side: u32) -> Vec<Tile> {
    let mut all = Vec::new();
    for y in (0..height).step_by(side as usize) {
        for x in (0..width).step_by(side as usize) {
            all.push([x, y, side.min(width - x), side.min(height - y)]);
        }
    }
    all.sort_by_key(|[x, y, w, h]| {
        let across = (2 * x + w) as i64 - width as i64;
        let down = (2 * y + h) as i64 - height as i64;
        std::cmp::Reverse(across * across + down * down)
    });
    all
}

/// Cuts a tile in up to four, none of them empty.
fn quarters([x, y, w, h]: Tile) -> Vec<Tile> {
    let (left, top) = (w.div_ceil(2), h.div_ceil(2));
    [
        [x, y, left, top],
        [x + left, y, w - left, top],
        [x, y + top, left, h - top],
        [x + left, y + top, w - left, h - top],
    ]
    .into_iter()
    .filter(|[_, _, w, h]| *w > 0 && *h > 0)
    .collect()
}

/// A full-size picture that is being traced tile by tile.
struct Refining {
    /// The tiles still to trace, the next one last.
    left: Vec<Tile>,
    /// The longest side a tile may have. Larger ones are cut first.
    side: u32,
    /// Seconds for a pixel where that took longest, less for every tile since.
    worst: f64,
    /// The time that all the tiles took so far.
    spent: Duration,
}

impl Refining {
    /// Starts a picture of which a pixel should take about `each` seconds.
    /// Without an estimate it starts with the smallest tile.
    fn new(width: u32, height: u32, each: Option<f64>) -> Self {
        Self {
            left: tiles(width, height, LARGEST_TILE),
            side: each.map_or(SMALLEST_TILE, next_side),
            worst: each.unwrap_or(0.0),
            spent: Duration::ZERO,
        }
    }

    /// The next tile to trace.
    fn next(&mut self) -> Option<Tile> {
        loop {
            let tile = self.left.pop()?;
            let [_, _, w, h] = tile;
            if w.max(h) <= self.side {
                return Some(tile);
            }
            self.left.extend(quarters(tile));
        }
    }

    /// Fits the size of the next tiles to how long this one took: smaller
    /// when it was slow for its size, and up to twice as wide otherwise.
    fn took(&mut self, [_, _, w, h]: Tile, time: Duration) {
        self.spent += time;
        let each = each_pixel(time, (w * h) as u64);
        // Forgotten little by little: a tile is also slow when something else
        // had the GPU meanwhile, and the rest must not stay tiny for that.
        self.worst = each.max(0.9 * self.worst);
        let (side, fits) = (w.max(h), next_side(each));
        self.side = if time > SLOWEST_TILE {
            fits.min(side / 2).max(SMALLEST_TILE)
        } else if fits < side {
            fits
        } else {
            // Also when it was slow: a small one lasts as long as its slowest ray,
            // and so does a larger one.
            self.side.max(fits.min(2 * side))
        };
        self.side = self.side.min(tile_side(SLOWEST_TILE, self.worst));
    }
}

/// Pixels times records in the first picture of a view, about which nothing
/// has been measured yet. An RTX 4070 needs well under a second for the
/// slowest known scene at this size.
const FIRST_WORK: u64 = 100_000_000;

/// What the sides of the first picture are divided by: a power of two that
/// is larger for a longer program.
fn first_divisor(width: u32, height: u32, records: usize) -> u32 {
    let work = |divisor: u32| {
        let pixels = width.div_ceil(divisor) as u64 * height.div_ceil(divisor) as u64;
        pixels * records as u64
    };
    let mut divisor = 1;
    while divisor < 64 && work(divisor) > FIRST_WORK {
        divisor *= 2;
    }
    divisor
}

/// How long a picture with twice the width and height should take, given
/// how long this one took. None if that comes too near TIMEOUT.
fn finer(took: Duration) -> Option<Duration> {
    let guess = took * 4;
    (guess * MARGIN < TIMEOUT).then_some(guess)
}

/// A full picture that takes no longer than this is traced at once, without a coarse
/// one before it, also while the camera moves.
const AT_FIRST: Duration = Duration::from_millis(100);
/// One that takes no longer than this is traced in one command and not in tiles. Another
/// view can take twice as long before it comes to TIMEOUT.
const IN_ONE: Duration = Duration::from_millis(1000);

/// What the last full picture took, by which the next one is judged.
#[derive(Clone, Copy)]
struct Whole {
    took: Duration,
    /// The same, evened out: now and then one is slow because the GPU was asleep.
    usual: Duration,
    /// The coarse picture of the same view that came before it: what its sides were
    /// divided by, and how long it took.
    coarse: Option<(u32, Duration)>,
    /// What it was a picture of.
    size: [u32; 2],
    records: usize,
    render: bool,
}

impl Whole {
    /// Whether another picture is like this one.
    fn like(&self, size: [u32; 2], records: usize, render: bool) -> bool {
        self.size == size
            && self.render == render
            && self.records.abs_diff(records) <= self.records / 10
    }

    /// Whether to trace the next one at once.
    fn at_first(&self) -> bool {
        self.usual <= AT_FIRST
    }

    /// Whether to trace the next one in one command, when its coarse picture took this
    /// long: longer than the last coarse one means as much longer for the full one.
    fn in_one(&self, divisor: u32, coarse: Duration) -> bool {
        let Some((_, before)) = self.coarse.filter(|(of, _)| *of == divisor) else {
            return false;
        };
        let more = coarse.as_secs_f64() / before.as_secs_f64().max(1e-6);
        !self.render && self.took.as_secs_f64() * more.max(1.0) <= IN_ONE.as_secs_f64()
    }
}

/// Copies the stored picture of the model to the window, stretched if it is
/// a coarse one.
const SHOW: &str = r#"
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var stretch: sampler;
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
    return textureSampleLevel(picture, stretch, corner.uv, 0.0);
}
"#;

/// The focal length in trace.wgsl, in half the shorter side of the view.
pub const FOCAL: f64 = 2.45;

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
    /// One that has all of these corners of a model in view, from the front, a bit from
    /// the side and from above.
    pub fn on(corners: &[[f32; 3]]) -> Self {
        // How much of the shorter side of the view the model takes.
        const PART: f32 = 0.85;
        let mut camera = Self {
            yaw: 0.5,
            pitch: 0.35,
            ..Self::default()
        };
        for i in 0..3 {
            let along = corners.iter().map(|corner| corner[i]);
            let low = along.clone().fold(f32::INFINITY, f32::min);
            let high = along.fold(f32::NEG_INFINITY, f32::max);
            camera.target[i] = 0.5 * (low + high);
        }
        let (sy, cy) = camera.yaw.sin_cos();
        let (sp, cp) = camera.pitch.sin_cos();
        let (right, up) = ([cy, 0.0, -sy], [sy * sp, cp, cy * sp]);
        let ahead = camera.ahead();
        let far = corners.iter().map(|corner| {
            let along = |way: [f32; 3]| -> f32 {
                (0..3).map(|i| way[i] * (corner[i] - camera.target[i])).sum()
            };
            let aside = along(right).abs().max(along(up).abs());
            // The 2.45 is the focal length in trace.wgsl.
            2.45 / PART * aside - along(ahead)
        });
        let far = far.fold(0.0, f32::max);
        if far.is_finite() && far > 0.0 {
            camera.distance = far.clamp(0.05, 3000.0);
        }
        camera
    }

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
    /// The direction that it looks in.
    fn ahead(&self) -> [f32; 3] {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [sy * cp, -sp, cy * cp]
    }
    pub fn eye(&self) -> [f32; 3] {
        let ahead = self.ahead();
        [0, 1, 2].map(|i| self.target[i] - self.distance * ahead[i])
    }
    /// Turns the eye where it is, as the mouse moves by so many pixels.
    pub fn look(&mut self, dx: f32, dy: f32) {
        let eye = self.eye();
        self.yaw = (self.yaw + dx * 0.002) % std::f32::consts::TAU;
        self.pitch = (self.pitch + dy * 0.002).clamp(-1.55, 1.55);
        let ahead = self.ahead();
        self.target = [0, 1, 2].map(|i| eye[i] + self.distance * ahead[i]);
    }
    /// Moves the eye by so much in the direction that it looks in, and to the right.
    pub fn walk(&mut self, ahead: f32, right: f32) {
        let (sy, cy) = self.yaw.sin_cos();
        let (forward, side) = (self.ahead(), [cy, 0.0, -sy]);
        for i in 0..3 {
            self.target[i] += forward[i] * ahead + side[i] * right;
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
    tracers: Tracers,
    /// The tracer for the model that is shown.
    pipeline: wgpu::RenderPipeline,
    frame: wgpu::Buffer,
    bindings: wgpu::BindGroup,
    materials: Materials,
    code: Records,
    sky: sky::Sky,
    /// The picture that was given to use instead of the stock sky.
    own_sky: Option<Light>,
    /// It is another one than `sky` was made from.
    sky_stale: bool,
    boxes: Boxes,
    cards: Option<Cards>,
    /// What draws the traced picture when that is one of the render mode.
    paths: Option<paths::Paths>,
    /// Whether the Render view waits for its shader.
    preparing: bool,
    /// How many samples a pixel of it gets, and whether they are denoised.
    quality: Quality,
    /// None: nothing has been denoised yet.
    denoiser: Option<denoise::Denoiser>,
    /// The last picture without noise of this view, and how many samples the
    /// last one that was sent to be cleaned had.
    clean: Option<Picture>,
    cleaned: u32,
    gui: egui_wgpu::Renderer,
    /// Tracing is slow, so the traced model is kept as a picture and only
    /// traced again when what it shows has changed.
    picture: Picture,
    show: wgpu::RenderPipeline,
    /// The frame data last given to `update`, at the size of the window.
    /// None: trace again whatever comes next.
    pending: Option<Frame>,
    /// When `pending` last changed.
    changed: Instant,
    /// What the sides of the picture are divided by, and how long it took to
    /// trace. None: `pending` has not been traced yet.
    level: Option<(u32, Duration)>,
    /// What the last full picture took.
    whole: Option<Whole>,
    /// The tiles of a picture that is too slow to trace in one command.
    refining: Option<Refining>,
    /// Whether the picture is as sharp as the window.
    finished: bool,
    /// The number of records in the program.
    records: usize,
    /// Meshes, bakes and exports on a thread of its own.
    worker: work::Worker,
    /// The program as the worker gets it. None: not copied yet.
    snapshot: Option<Arc<Program>>,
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
    /// Three indices for each triangle, and how many there are.
    triangles: (wgpu::Buffer, u32),
    /// Two indices for each edge of each triangle, and how many there are.
    edges: (wgpu::Buffer, u32),
    /// The baked texture, for the pipeline that lights the mesh.
    baked: wgpu::BindGroup,
}

/// A pipeline that draws the mesh, with the camera bound for it.
struct MeshPipeline {
    pipeline: wgpu::RenderPipeline,
    bindings: wgpu::BindGroup,
    /// The sky, for the one that is lit by it.
    sky: Option<wgpu::BindGroup>,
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
/// checkerboard. Only the first reads the materials and the sky.
fn mesh_pipelines(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    frame: &wgpu::Buffer,
    materials: &Materials,
    sky: &sky::Sky,
) -> [MeshPipeline; 4] {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Mesh"),
        source: wgpu::ShaderSource::Wgsl(mesh_shader().into()),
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
        let sky = materials.map(|_| sky.bind(device, &pipeline));
        MeshPipeline {
            pipeline,
            bindings,
            sky,
        }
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
                array_stride: 72,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4, 4 => Float32x4, 5 => Float32x2],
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
    let progress = &*field.progress;
    let mut mesh = crate::mesh::near_surface(
        progress,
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
    progress.step("looking up materials", 0.4, 0.45)?;
    let about = field.surfaces(device, queue, program, &middles)?;
    progress.step("merging triangles", 0.45, 0.95)?;
    crate::simplify::finish(progress, &mut mesh, &about, cell, program.fades())?;
    // A vertex on a border is asked about a little way into its side.
    progress.step("looking up textures", 0.95, 1.0)?;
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

/// About how much of the way to the mesh view meshing is. The rest is baking.
const MESHING: f32 = 0.6;

/// Meshes the program with `resolution` cells along its longest side.
fn whole(
    field: &field::Field,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    program: &Program,
    resolution: u32,
) -> Result<Mesh, String> {
    let [low, high] = program.span;
    let longest = (0..3).map(|i| high[i] - low[i]).fold(1e-6, f32::max);
    let cell = longest / resolution.clamp(4, crate::mesh::MAX_RESOLUTION) as f32;
    field.progress.within(0.0, MESHING);
    mesh(field, device, queue, program, cell)
}

/// How far away a part of the model still takes light from a surface, as a
/// part of the model's longest side.
const REACH: f32 = 0.1;

/// The mesh as the mesh view draws it: cut along the charts of one
/// texture, and in that how open the surface is, from 0 to 255.
struct Baked {
    atlas: Atlas,
    open: Vec<u8>,
    /// What it came to, in words.
    summary: String,
}

impl Baked {
    /// Bakes how much of the sky the rest of the model leaves to each part
    /// of the mesh.
    fn new(
        field: &field::Field,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        mesh: &Mesh,
        side: u32,
    ) -> Result<Self, String> {
        let started = Instant::now();
        let [low, high] = program.span;
        let longest = (0..3).map(|i| high[i] - low[i]).fold(1e-6, f32::max);
        let progress = &*field.progress;
        progress.within(MESHING, 1.0);
        progress.step("laying out the texture", 0.0, 0.4)?;
        let atlas = crate::atlas::unwrap(progress, mesh, side)?;
        let [width, height] = atlas.size;
        let (mut spots, mut texels) = (Vec::new(), Vec::new());
        for texel in &atlas.texels {
            let ([x, y, z], [n, m, o]) = (atlas.position(texel), atlas.normal(texel));
            spots.push([[x, y, z, 0.0], [n, m, o, 0.0]]);
            texels.push(texel.at[1] * width + texel.at[0]);
        }
        progress.step("baking occlusion", 0.4, 0.9)?;
        // The mesh is this near to the surface, away from thin parts.
        let off = 0.004 * longest;
        let found = field.open(device, queue, program, &spots, REACH * longest, off)?;
        let mut open = vec![255; width as usize * height as usize];
        for (at, value) in texels.iter().zip(&found) {
            open[*at as usize] = (value * 255.0).round() as u8;
        }
        Ok(Self {
            atlas,
            open,
            summary: format!(
                "occlusion baked into {width} x {height} texels in {:.0?}",
                started.elapsed()
            ),
        })
    }

    /// Group 2 of the pipeline that lights the mesh.
    fn bind(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lit: &wgpu::RenderPipeline,
    ) -> wgpu::BindGroup {
        let [width, height] = self.atlas.size;
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("Openness"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &self.open,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Openness"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Openness"),
            layout: &lit.get_bind_group_layout(2),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(
                        &texture.create_view(&Default::default()),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        })
    }
}

/// The mesh as an export has it: cut along the charts of one texture, and what
/// that texture holds.
pub struct Skinned {
    pub atlas: Atlas,
    pub skin: Skin,
}

fn skinned(
    field: &field::Field,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    program: &Program,
    mesh: &Mesh,
    side: u32,
    tiled: bool,
) -> Result<Skinned, String> {
    let baked = Baked::new(field, device, queue, program, mesh, side)?;
    field.progress.step("painting textures", 0.9, 0.95)?;
    let skin = if tiled { Skin::tiled } else { Skin::new };
    Ok(Skinned {
        skin: skin(program, &baked.atlas, &baked.open)?,
        atlas: baked.atlas,
    })
}

/// Meshes the program and bakes its textures without a
/// window. `tiled` keeps the images of the materials.
pub async fn skinned_headless(
    program: &Program,
    resolution: u32,
    side: u32,
    tiled: bool,
) -> Result<Skinned, Box<dyn std::error::Error>> {
    let (_, adapter) = adapter(None).await?;
    let (device, queue) = device(&adapter).await?;
    let field = field::Field::new(&device);
    let mesh = whole(&field, &device, &queue, program, resolution)?;
    Ok(skinned(
        &field, &device, &queue, program, &mesh, side, tiled,
    )?)
}

/// Meshes the program without a window.
#[cfg(test)]
pub async fn mesh_headless(
    program: &Program,
    resolution: u32,
) -> Result<Mesh, Box<dyn std::error::Error>> {
    let (_, adapter) = adapter(None).await?;
    let (device, queue) = device(&adapter).await?;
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
    /// Width and height in pixels.
    size: [u32; 2],
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    bindings: wgpu::BindGroup,
}

fn picture(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    size: [u32; 2],
    show: &wgpu::RenderPipeline,
) -> Picture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Traced picture"),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    // Smooth between the pixels of a coarse picture. One of the window's own
    // size is read at the centres of its pixels, which leaves it as it is.
    let stretch = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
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
                resource: wgpu::BindingResource::Sampler(&stretch),
            },
        ],
    });
    Picture {
        size,
        texture,
        view,
        bindings,
    }
}

/// What the worker came to, in words.
pub enum Finished {
    /// About the meshing and about the bake.
    Shown(Result<[String; 2], String>),
    Exported(Result<String, String>),
}

impl Renderer {
    pub async fn new(
        window: Arc<Window>,
        program: &Program,
        own_sky: Option<Light>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let (surface, adapter) = adapter(Some(&window)).await?;
        let surface = surface.ok_or("The window has no surface")?;
        let info = adapter.get_info();
        println!("{} ({:?})", info.name, info.backend);
        let (device, queue) = device(&adapter).await?;
        fits(&device, program)?;
        let size = window.inner_size();
        let config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("The surface has no compatible format")?;
        surface.configure(&device, &config);

        let mut tracers = Tracers::new(&device, config.format);
        let pipeline = tracers.of(&device, program);
        let frame = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Viewport and bounding box"),
            size: std::mem::size_of::<Frame>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let materials = Materials::new(&device, &queue, program, None);
        let code = Records::new(&device, program);
        let sky = sky::Sky::new(&device, &queue, own_sky.as_ref());
        let bindings = bind(&device, &pipeline, &frame, &code, &materials, &sky, &[]);
        let cards = Cards::new(&device, &queue, program, &frame, &sky, Shows::Colour, None);
        let gui = egui_wgpu::Renderer::new(&device, config.format, None, 1, false);
        let show = fullscreen(&device, config.format, SHOW, "Show the picture");
        let picture = picture(&device, config.format, [1, 1], &show);
        let [solid, hide, wire, checked] =
            mesh_pipelines(&device, config.format, &frame, &materials, &sky);
        let boxes = Boxes::new(&device, config.format, &frame);
        let depth = depth(&device, &config);
        let worker = work::Worker::new(&device, &queue, &solid.pipeline)?;

        Ok(Self {
            window,
            surface,
            config,
            device,
            queue,
            tracers,
            pipeline,
            frame,
            bindings,
            materials,
            code,
            sky,
            own_sky,
            sky_stale: false,
            boxes,
            cards,
            paths: None,
            preparing: false,
            quality: Quality::default(),
            denoiser: None,
            clean: None,
            cleaned: 0,
            gui,
            picture,
            show,
            pending: None,
            changed: Instant::now(),
            level: None,
            whole: None,
            refining: None,
            finished: false,
            records: program.work(),
            worker,
            snapshot: None,
            solid,
            hide,
            wire,
            checked,
            depth,
            mesh: None,
        })
    }

    /// An error if the program is too long for this GPU to draw.
    pub fn fits(&self, program: &Program) -> Result<(), String> {
        fits(&self.device, program)
    }

    /// The azimuth and the altitude of the light unless it is moved.
    pub fn light(&self) -> [f32; 2] {
        self.sky.angles()
    }

    /// Takes the sky picture of the model, or None for the stock sky.
    pub fn replace_sky(&mut self, own: Option<Light>) {
        self.sky_stale = own.is_some() || self.own_sky.is_some();
        self.own_sky = own;
    }

    /// Draws this program from now on. The mesh view keeps the mesh that it
    /// has, in its own materials, until `show_meshes` has made a new one.
    pub fn replace_program(&mut self, program: &Program) {
        self.worker.stop_showing();
        self.snapshot = None;
        self.boxes.clear();
        self.materials = Materials::new(&self.device, &self.queue, program, Some(&self.materials));
        self.pipeline = self.tracers.of(&self.device, program);
        self.code = Records::new(&self.device, program);
        self.rebind();
        self.show_cards(program);
        self.paths = None;
        self.records = program.work();
        self.pending = None;
    }

    /// Sends the cards of this program to the GPU.
    fn show_cards(&mut self, program: &Program) {
        self.cards = Cards::new(
            &self.device,
            &self.queue,
            program,
            &self.frame,
            &self.sky,
            Shows::Colour,
            self.cards.as_ref(),
        );
    }

    /// Gives the tracer what it reads now.
    fn rebind(&mut self) {
        self.bindings = bind(
            &self.device,
            &self.pipeline,
            &self.frame,
            &self.code,
            &self.materials,
            &self.sky,
            &[],
        );
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        if size.width > 0 && size.height > 0 {
            self.config.width = size.width;
            self.config.height = size.height;
            self.surface.configure(&self.device, &self.config);
            self.depth = depth(&self.device, &self.config);
            self.paths = None;
            self.pending = None;
        } else {
            // Nothing is drawn, so nothing would let the worker go on.
            self.worker.hold(false);
        }
    }

    /// Has the worker do something with the program.
    fn order(&mut self, program: &Program, resolution: u32, side: u32, task: work::Task) {
        let snapshot = self
            .snapshot
            .get_or_insert_with(|| Arc::new(program.clone()));
        self.worker.order(work::Order {
            program: snapshot.clone(),
            resolution,
            side,
            task,
        });
    }

    /// Starts to make what the mesh view draws: a mesh of the program, with
    /// `resolution` cells along its longest side, and its occlusion, baked into
    /// a texture with sides of at most `side` texels. An earlier call that is not finished is
    /// dropped. Only what changed since the last one is made again.
    pub fn show_meshes(&mut self, program: &Program, resolution: u32, side: u32) {
        self.order(program, resolution, side, work::Task::Show);
    }

    /// Starts to write the program's mesh to a file.
    pub fn export(
        &mut self,
        program: &Program,
        resolution: u32,
        side: u32,
        out: std::path::PathBuf,
        keep_images: bool,
    ) {
        let task = work::Task::Export { out, keep_images };
        self.order(program, resolution, side, task);
    }

    /// How far `show_meshes` and `export` are, for each that is not finished:
    /// what it is doing, and how much is done, from 0 to 1.
    pub fn progress(&self) -> [Option<(&'static str, f32)>; 2] {
        self.worker.progress()
    }

    /// What `show_meshes` or `export` came to, once after each is finished. A
    /// new mesh is drawn from then on.
    pub fn finished(&mut self) -> Option<Finished> {
        Some(match self.worker.next()? {
            work::Made::Shown(Ok(shown)) => {
                self.mesh = shown.mesh;
                // The mesh names its materials by number, so it comes with
                // those of its program, which is still the current one: with
                // another the worker would have been stopped.
                self.solid.bindings = mesh_bind(
                    &self.device,
                    &self.solid.pipeline,
                    &self.frame,
                    Some(&self.materials),
                );
                Finished::Shown(Ok([shown.meshed, shown.baked]))
            }
            work::Made::Shown(Err(e)) => Finished::Shown(Err(e)),
            work::Made::Exported(written) => Finished::Exported(written),
        })
    }

    /// Says what the next picture should show. Returns whether that differs
    /// from the picture there is, so that `draw` will trace. `look` is
    /// how the traced views shade it, `depth` is how deeply nested a box the Box
    /// view shows, and `quality` is how well the render mode draws.
    pub fn update(
        &mut self,
        program: &Program,
        view: View,
        camera: &Camera,
        look: Look,
        depth: u32,
        quality: Quality,
    ) -> bool {
        self.quality = quality;
        if self.sky_stale {
            self.sky_stale = false;
            self.paths = None;
            self.pending = None;
            self.sky = sky::Sky::new(&self.device, &self.queue, self.own_sky.as_ref());
            self.rebind();
            self.solid.sky = Some(self.sky.bind(&self.device, &self.solid.pipeline));
            self.show_cards(program);
        }
        if view == View::Boxes {
            self.boxes.choose(&self.device, program, depth);
        }
        let (width, height) = (self.config.width, self.config.height);
        let wanted = view == View::Render && self.renders();
        let window = self.window.clone();
        let done = move || window.request_redraw();
        // Until its shader is there, the fast picture stays.
        let render = wanted && self.tracers.prepare(&self.device, program, done);
        if self.preparing != (wanted && !render) {
            self.preparing = !self.preparing;
            // The panel says so in the next frame.
            self.window.request_redraw();
        }
        // The other views leave the traced picture as it is.
        if view.traced() && render != self.paths.is_some() {
            self.pending = None;
            self.paths = render.then(|| {
                paths::Paths::new(
                    (&self.device, &self.queue),
                    &mut self.tracers,
                    program,
                    &self.frame,
                    &self.code,
                    &self.materials,
                    &self.sky,
                    [width, height],
                )
            });
        }
        let mut frame = program.frame(width, height);
        let overlay = match view {
            View::SdfUv => Overlay::Uv,
            _ => Overlay::None,
        };
        overlay.write(&mut frame);
        camera.write(&mut frame);
        self.sky.write(&mut frame);
        look.write(&mut frame);
        if self.pending == Some(frame) {
            return false;
        }
        self.queue
            .write_buffer(&self.frame, 0, bytemuck::cast_slice(&frame));
        self.pending = Some(frame);
        self.changed = Instant::now();
        self.clean = None;
        self.cleaned = 0;
        self.level = None;
        self.refining = None;
        self.finished = false;
        true
    }

    /// What the sides of the traced picture are divided by: 1 is as sharp as
    /// the window.
    pub fn divisor(&self) -> u32 {
        self.level.map_or(1, |(divisor, _)| divisor)
    }

    /// Whether the traced picture is as sharp as the window.
    pub fn sharp(&self) -> bool {
        self.finished
    }

    /// Whether the window is small enough for the render mode on this GPU.
    pub fn renders(&self) -> bool {
        paths::fits(&self.device, [self.config.width, self.config.height]).is_ok()
    }

    /// Whether the Render view still shows the fast picture, as its shader is being made.
    pub fn preparing(&self) -> bool {
        self.preparing
    }

    /// How many samples a pixel of the sharp picture has in the render mode.
    pub fn sampled(&self) -> Option<u32> {
        let paths = self.paths.as_ref().filter(|_| self.finished)?;
        Some(paths.taken)
    }

    /// How much of the sharp picture has been traced tile by tile, in
    /// percent, while that goes on.
    pub fn refined(&self) -> Option<u32> {
        let whole = self.config.width as u64 * self.config.height as u64;
        let refining = self.refining.as_ref()?;
        let left = refining.left.iter().map(|[_, _, w, h]| (w * h) as u64);
        Some(((whole - whole.min(left.sum())) * 100 / whole.max(1)) as u32)
    }

    /// Traces the pending view coarsely, and then again at twice the width
    /// and height for as long as the estimate stays clear of TIMEOUT. From
    /// there the full picture is traced over it tile by tile. Slow steps are
    /// left to later calls. In the render mode all of these have one sample, and
    /// the sharp picture gets the others once the view stays. Returns how long the
    /// last picture took, or its tiles or samples so far, or None if there was
    /// nothing to do.
    fn trace(&mut self) -> Option<Duration> {
        let frame = self.pending?;
        let started = Instant::now();
        let mut last = None;
        while !self.finished {
            let known = self.known();
            let divisor = match self.level {
                None if known.is_some_and(|whole| whole.at_first()) => 1,
                None => {
                    // A path takes many rays.
                    let rays = if self.paths.is_some() { 16 } else { 1 };
                    let work = self.records * rays;
                    first_divisor(self.config.width, self.config.height, work)
                }
                Some((1, took)) => {
                    self.finished = true;
                    if let Some(paths) = &mut self.paths {
                        let pixels = self.config.width as u64 * self.config.height as u64;
                        paths.restart(1, Some(each_pixel(took, pixels)));
                    }
                    break;
                }
                Some((divisor, took)) => {
                    let Some(guess) = finer(took) else {
                        let in_one = known.is_some_and(|whole| whole.in_one(divisor, took));
                        if in_one && self.refining.is_none() {
                            if last.is_some() || self.changed.elapsed() < SETTLE {
                                break;
                            }
                            let took = self.trace_at(frame, 1);
                            self.learn(took);
                            self.level = Some((1, took));
                            last = Some(took);
                            continue;
                        }
                        // Show the coarse picture first, and only refine a
                        // view that stays.
                        if last.is_none() && self.changed.elapsed() >= SETTLE {
                            last = Some(self.refine(divisor, took));
                        }
                        break;
                    };
                    let slow = guess > PROMPT;
                    if slow && self.changed.elapsed() < SETTLE
                        || last.is_some() && started.elapsed() + guess > PROMPT
                    {
                        break;
                    }
                    divisor / 2
                }
            };
            let took = self.trace_at(frame, divisor);
            if divisor == 1 {
                self.learn(took);
            }
            self.level = Some((divisor, took));
            last = Some(took);
        }
        if last.is_none() && self.unsampled() && self.changed.elapsed() >= SETTLE {
            let paths = self.paths.as_mut()?;
            paths.sample(
                (&self.device, &self.queue),
                &self.picture.view,
                &self.frame,
                frame,
                self.quality.samples,
                TILES,
            );
            last = Some(paths.spent);
        }
        last
    }

    /// What the last full picture took, if the next one is like it.
    fn known(&self) -> Option<Whole> {
        let size = [self.config.width, self.config.height];
        self.whole
            .filter(|whole| whole.like(size, self.records, self.paths.is_some()))
    }

    /// Notes how long a full picture took, right after the coarse one in `level`.
    fn learn(&mut self, took: Duration) {
        let usual = self.known().map_or(took, |whole| (whole.usual + took) / 2);
        self.whole = Some(Whole {
            took,
            usual,
            coarse: self.level,
            size: [self.config.width, self.config.height],
            records: self.records,
            render: self.paths.is_some(),
        });
    }

    /// Whether the sharp picture is there and gets more samples.
    fn unsampled(&self) -> bool {
        self.sampled().is_some_and(|taken| taken < self.quality.samples)
    }

    /// Whether what `draw` shows is without noise.
    pub fn cleaned(&self) -> bool {
        self.quality.denoise && self.paths.is_some() && self.clean.is_some()
    }

    /// Has the picture cleaned each time that it has twice as many samples, and
    /// when it has them all. Returns whether one is still to come, or an error,
    /// after which there will be none.
    pub fn denoise(&mut self) -> Result<bool, String> {
        if let Some(denoiser) = &mut self.denoiser {
            if let Some((of, clean)) = denoiser.receive() {
                let clean = clean?;
                if of == self.changed && self.paths.is_some() {
                    let size = [self.config.width, self.config.height];
                    let shown = picture(&self.device, self.config.format, size, &self.show);
                    let toner = &denoiser.toner;
                    toner.paint(&self.device, &self.queue, &clean, &shown.view);
                    self.clean = Some(shown);
                }
            }
        }
        let Some(taken) = self.sampled().filter(|_| self.quality.denoise) else {
            return Ok(false);
        };
        let all = taken >= self.quality.samples;
        let due = taken > self.cleaned && (all || taken >= 2 * self.cleaned);
        let denoiser = self
            .denoiser
            .get_or_insert_with(|| denoise::Denoiser::new(&self.device, self.config.format));
        if due && !denoiser.busy && self.changed.elapsed() >= SETTLE {
            if let Some(paths) = &self.paths {
                let size = [self.config.width, self.config.height];
                let noisy = paths.read(&self.device, &self.queue, size)?;
                denoiser.send(self.changed, noisy);
                self.cleaned = taken;
            }
        }
        Ok(denoiser.busy || due)
    }

    /// What traces the picture: the pipeline and its groups 0 and 1.
    fn tracing(
        &self,
    ) -> (
        &wgpu::RenderPipeline,
        &wgpu::BindGroup,
        Option<&wgpu::BindGroup>,
    ) {
        match &self.paths {
            Some(paths) => (&paths.pipeline, &paths.bindings, Some(&paths.layer)),
            None => {
                let layer = self.cards.as_ref().and_then(Cards::layer);
                (&self.pipeline, &self.bindings, layer)
            }
        }
    }

    /// Traces tiles of the full-size picture until TILES has passed, one
    /// command for each, over the coarse picture that took `took`. Returns
    /// how long all the tiles have taken so far.
    fn refine(&mut self, divisor: u32, took: Duration) -> Duration {
        let (width, height) = (self.config.width, self.config.height);
        let mut refining = self.refining.take().unwrap_or_else(|| {
            // Start from the coarse picture, stretched to the full size.
            let full = picture(
                &self.device,
                self.config.format,
                [width, height],
                &self.show,
            );
            let mut encoder = self.device.create_command_encoder(&Default::default());
            paint(
                &mut encoder,
                &full.view,
                &self.show,
                &self.picture.bindings,
                None,
            );
            self.queue.submit([encoder.finish()]);
            self.picture = full;
            if let (Some(cards), None) = (&mut self.cards, &self.paths) {
                cards.draw(&self.device, &self.queue, &self.pipeline, [width, height]);
            }
            let pixels = width.div_ceil(divisor) as u64 * height.div_ceil(divisor) as u64;
            Refining::new(width, height, Some(each_pixel(took, pixels)))
        });
        let (pipeline, bindings, layer) = self.tracing();
        let started = Instant::now();
        while started.elapsed() < TILES {
            let Some(tile) = refining.next() else {
                break;
            };
            let time = trace_tile(
                &self.device,
                &self.queue,
                &self.picture.view,
                pipeline,
                bindings,
                layer,
                tile,
            );
            refining.took(tile, time);
        }
        let spent = refining.spent;
        if refining.left.is_empty() {
            // In one command it takes no longer than all its tiles do.
            self.learn(spent);
            self.level = Some((1, spent));
            self.finished = true;
        } else {
            self.refining = Some(refining);
        }
        spent
    }

    /// Traces the picture with its sides divided by `divisor` and waits for
    /// it. Returns how long that took.
    fn trace_at(&mut self, frame: Frame, divisor: u32) -> Duration {
        let size = [self.config.width, self.config.height].map(|side| side.div_ceil(divisor));
        if self.picture.size != size {
            self.picture = picture(&self.device, self.config.format, size, &self.show);
        }
        let mut coarse = frame;
        coarse[0][0] = size[0] as f32;
        coarse[0][1] = size[1] as f32;
        self.queue
            .write_buffer(&self.frame, 0, bytemuck::cast_slice(&coarse));
        let started = Instant::now();
        if let (Some(cards), None) = (&mut self.cards, &self.paths) {
            cards.draw(&self.device, &self.queue, &self.pipeline, size);
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let (pipeline, bindings, layer) = self.tracing();
        paint(&mut encoder, &self.picture.view, pipeline, bindings, layer);
        self.queue.submit([encoder.finish()]);
        self.device.poll(wgpu::Maintain::Wait);
        let took = started.elapsed();
        // The mesh views read the size of the window from the same buffer.
        self.queue
            .write_buffer(&self.frame, 0, bytemuck::cast_slice(&frame));
        took
    }

    /// Shows the model with the panel over it: the mesh or its edges in the
    /// mesh views, and otherwise the traced picture, tracing it first if it
    /// is out of date or can be made finer. Asks for another frame while the
    /// picture is not finished.
    /// Returns how long the mesh or the last trace took, unless it only
    /// showed the stored picture.
    pub fn draw(
        &mut self,
        view_mode: View,
        panel: &[egui::ClippedPrimitive],
        textures: &egui::TexturesDelta,
        pixels_per_point: f32,
    ) -> Result<Option<Duration>, wgpu::SurfaceError> {
        let tracing = view_mode.traced();
        let traced = if tracing { self.trace() } else { None };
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
        if view_mode == View::Boxes {
            self.boxes.draw(&mut encoder, &view, &self.depth);
        } else if !tracing {
            let filled = match view_mode {
                View::Wireframe => &self.hide,
                View::MeshUv => &self.checked,
                _ => &self.solid,
            };
            let wire = (view_mode == View::Wireframe).then_some(&self.wire);
            let mesh = self.mesh.as_ref();
            draw_meshes(&mut encoder, &view, &self.depth, mesh, filled, wire);
        } else {
            paint(
                &mut encoder,
                &view,
                &self.show,
                match &self.clean {
                    Some(clean) if self.cleaned() => &clean.bindings,
                    _ => &self.picture.bindings,
                },
                None,
            );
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
        // Wait for the GPU after drawing the mesh or the boxes, so that the time is the
        // frame's and not only the time it took to queue it.
        let time = if !tracing {
            self.device.poll(wgpu::Maintain::Wait);
            Some(started.elapsed())
        } else {
            traced
        };
        self.window.pre_present_notify();
        output.present();
        // The tiles are sized by how long they take, which the worker's use
        // of the GPU would add to.
        self.worker.hold(tracing && self.refining.is_some());
        // Also after the last trace, so that the panel shows its time.
        if tracing && (traced.is_some() || !self.finished || self.unsampled()) {
            self.window.request_redraw();
        }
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

/// The device, which lets a shader read as long a program as there can be, if
/// the GPU is able to.
async fn device(
    adapter: &wgpu::Adapter,
) -> Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError> {
    let usual = wgpu::Limits::default();
    let longest = (crate::slime::MAX_WORDS * std::mem::size_of::<[u32; 4]>()) as u32;
    let able = adapter.limits().max_storage_buffer_binding_size;
    let required_limits = wgpu::Limits {
        max_storage_buffer_binding_size: able
            .min(longest)
            .max(usual.max_storage_buffer_binding_size),
        max_buffer_size: adapter
            .limits()
            .max_buffer_size
            .min(longest as u64)
            .max(usual.max_buffer_size),
        ..usual
    };
    let wanted = wgpu::DeviceDescriptor {
        required_limits,
        ..Default::default()
    };
    adapter.request_device(&wanted, None).await
}

/// An error if the program is too long for this GPU, or has too many cards.
fn fits(device: &wgpu::Device, program: &Program) -> Result<(), String> {
    let most = device.limits().max_storage_buffer_binding_size as usize;
    let most = most / std::mem::size_of_val(&program.ops[0]);
    if program.ops.len() > most {
        return Err(format!(
            "the program has {} records, and this GPU takes {most}",
            program.ops.len()
        ));
    }
    let most = device.limits().max_storage_buffer_binding_size as usize / cards::CARD_SIZE;
    if program.cards.len() > most {
        return Err(format!(
            "the program has {} cards, and this GPU takes {most}",
            program.cards.len()
        ));
    }
    Ok(())
}

/// The sphere tracer in all its forms: with or without what a DISPLACE or a
/// TAPERED needs, cards, triplanar images, and ORM maps. All but the plain one are made when the
/// first model comes that needs them.
struct Tracers {
    format: wgpu::TextureFormat,
    made: [Option<wgpu::RenderPipeline>; TRACERS],
    /// Those of the render mode.
    paths: HashMap<Lit, wgpu::RenderPipeline>,
    /// Those that a thread is making.
    coming: HashMap<Lit, Receiver<wgpu::RenderPipeline>>,
    /// What fills the grids that they look distances up in, by `Extras::index`.
    fillers: HashMap<usize, wgpu::ComputePipeline>,
}

/// Which of the shaders of the render mode: the place of the tracer that it goes with,
/// and whether there are lamps, glass, and glass of more than one index of refraction.
type Lit = (usize, [bool; 3]);

impl Tracers {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let plain = fullscreen(device, format, shader(Extras::default()), "Sphere tracing");
        let mut made = [const { None }; TRACERS];
        made[0] = Some(plain);
        Self {
            format,
            made,
            paths: Default::default(),
            coming: Default::default(),
            fillers: Default::default(),
        }
    }

    /// The one that this program needs.
    fn of(&mut self, device: &wgpu::Device, program: &Program) -> wgpu::RenderPipeline {
        let extras = Extras::of(program);
        let carded = !program.cards.is_empty();
        let triplanar = program.materials.iter().any(|m| m.triplanar);
        let orm = program.materials.iter().any(|m| m.orm.is_some());
        let make = || {
            let label = "Sphere tracing, with more than the plain one";
            fullscreen(
                device,
                self.format,
                tracer(extras, carded, triplanar, orm),
                label,
            )
        };
        self.made[which_tracer(extras, carded, triplanar, orm)]
            .get_or_insert_with(make)
            .clone()
    }

    /// Which one draws this program in the render mode, and what makes it.
    fn lit(
        &self,
        device: &wgpu::Device,
        program: &Program,
    ) -> (Lit, impl FnOnce() -> wgpu::RenderPipeline + Send + 'static) {
        let extras = Extras::of(program);
        let triplanar = program.materials.iter().any(|m| m.triplanar);
        let orm = program.materials.iter().any(|m| m.orm.is_some());
        let carded = !program.cards.is_empty();
        let glass = program.glass.as_ref();
        let more = [
            !program.lamps.is_empty(),
            glass.is_some(),
            glass.is_some_and(|glass| glass.pieces.len() > 1),
        ];
        let (device, format) = (device.clone(), self.format);
        let make = move || {
            let shader = path_tracer(extras, carded, triplanar, orm, more);
            fullscreen(&device, format, &shader, "Path tracing")
        };
        ((which_tracer(extras, carded, triplanar, orm), more), make)
    }

    /// The one that draws this program in the render mode.
    fn path(&mut self, device: &wgpu::Device, program: &Program) -> wgpu::RenderPipeline {
        let (which, make) = self.lit(device, program);
        self.paths.entry(which).or_insert_with(make).clone()
    }

    /// What fills the coarse grids of this program.
    fn filler(&mut self, device: &wgpu::Device, program: &Program) -> wgpu::ComputePipeline {
        let extras = Extras::of(program);
        let make = || coarse::pipeline(device, extras);
        self.fillers.entry(extras.index()).or_insert_with(make).clone()
    }

    /// Whether `path` has it at once. If not, a thread makes it, since the driver can take
    /// many seconds the first time, and calls `done`.
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        program: &Program,
        done: impl FnOnce() + Send + 'static,
    ) -> bool {
        let (which, make) = self.lit(device, program);
        if self.paths.contains_key(&which) {
            return true;
        }
        let Some(coming) = self.coming.get(&which) else {
            let (tell, coming) = channel();
            self.coming.insert(which, coming);
            std::thread::spawn(move || {
                let _ = tell.send(make());
                done();
            });
            return false;
        };
        match coming.try_recv() {
            Ok(made) => {
                self.paths.insert(which, made);
            }
            Err(TryRecvError::Empty) => return false,
            // The thread failed. `path` tries again, and fails where it is seen.
            Err(TryRecvError::Disconnected) => {}
        }
        self.coming.remove(&which);
        true
    }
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
/// `layer` is the one of the cards, for a tracer that reads it.
fn paint(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    bindings: &wgpu::BindGroup,
    layer: Option<&wgpu::BindGroup>,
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
    if let Some(layer) = layer {
        pass.set_bind_group(1, layer, &[]);
    }
    pass.draw(0..3, 0..1);
}

/// Waits until the GPU has what was sent to it, such as the program. The time
/// of the first tile would include that otherwise, and since tiles are never
/// larger than the slowest one allows, all the others would stay tiny.
fn settle(device: &wgpu::Device, queue: &wgpu::Queue) {
    queue.submit([]);
    device.poll(wgpu::Maintain::Wait);
}

/// Runs a fullscreen pipeline over one tile, waits for it, and returns how
/// long it took.
fn trace_tile(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    bindings: &wgpu::BindGroup,
    layer: Option<&wgpu::BindGroup>,
    tile: Tile,
) -> Duration {
    let began = Instant::now();
    let mut encoder = device.create_command_encoder(&Default::default());
    paint_tile(&mut encoder, view, pipeline, bindings, layer, tile);
    queue.submit([encoder.finish()]);
    device.poll(wgpu::Maintain::Wait);
    let time = began.elapsed();
    rest(time);
    time
}

/// Records one pass that runs a fullscreen pipeline over one tile and leaves
/// the rest of the target as it is.
fn paint_tile(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    bindings: &wgpu::BindGroup,
    layer: Option<&wgpu::BindGroup>,
    [x, y, width, height]: Tile,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("Tile"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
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
    pass.set_scissor_rect(x, y, width, height);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, bindings, &[]);
    if let Some(layer) = layer {
        pass.set_bind_group(1, layer, &[]);
    }
    pass.draw(0..3, 0..1);
}

pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Three bytes per pixel, top row first.
    pub rgb: Vec<u8>,
    /// How long tracing took, and the slowest tile. Zero for a mesh.
    pub spent: Duration,
    pub slowest: Duration,
}

/// The mesh on the GPU, for drawing. None without triangles.
/// `lit` is the pipeline that reads the baked texture.
fn mesh_buffers(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    lit: &wgpu::RenderPipeline,
    baked: &Baked,
) -> Option<MeshBuffers> {
    // Position, normal, texture coordinates, paint and the place in the
    // baked texture: NUMBERS for a vertex.
    const NUMBERS: usize = 18;
    let mut both: Vec<f32> = Vec::new();
    let mut triangles: Vec<u32> = Vec::new();
    let mut edges: Vec<u32> = Vec::new();
    let mesh = &baked.atlas.mesh;
    let vertex = |both: &mut Vec<f32>, i: usize, paint: Paint| {
        both.extend(mesh.positions[i]);
        both.extend(mesh.normals[i]);
        both.extend(mesh.uvs.get(i).copied().unwrap_or_default());
        both.extend(paint.map(|(material, _)| material));
        both.extend(paint.map(|(_, weight)| weight));
        both.extend(baked.atlas.places[i]);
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
            triangles.extend(corners);
            continue;
        }
        for (corner, paint) in corners.iter().zip(shared([a, b, c])) {
            triangles.push((both.len() / NUMBERS) as u32);
            vertex(&mut both, *corner as usize, paint);
        }
    }
    for t in mesh.indices.as_chunks::<3>().0 {
        edges.extend([t[0], t[1], t[1], t[2], t[2], t[0]]);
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
        triangles: (
            buffer("Mesh triangles", bytemuck::cast_slice(&triangles), index),
            triangles.len() as u32,
        ),
        edges: (
            buffer("Mesh edges", bytemuck::cast_slice(&edges), index),
            edges.len() as u32,
        ),
        baked: baked.bind(device, queue, lit),
    })
}

/// Draws the mesh with a mesh pipeline, over black.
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
    pass.set_pipeline(&filled.pipeline);
    pass.set_bind_group(0, &filled.bindings, &[]);
    if let Some(sky) = &filled.sky {
        pass.set_bind_group(1, sky, &[]);
        pass.set_bind_group(2, &mesh.baked, &[]);
    }
    let (triangles, count) = &mesh.triangles;
    pass.set_index_buffer(triangles.slice(..), wgpu::IndexFormat::Uint32);
    pass.draw_indexed(0..*count, 0, 0..1);
    if let Some(wire) = wire {
        pass.set_pipeline(&wire.pipeline);
        pass.set_bind_group(0, &wire.bindings, &[]);
        let (edges, count) = &mesh.edges;
        pass.set_index_buffer(edges.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..*count, 0, 0..1);
    }
}

/// How to render the mesh: the resolution of its grid, the longest side of
/// the texture baked for it, and whether to draw only its edges.
pub struct MeshView {
    pub resolution: u32,
    pub side: u32,
    pub wire: bool,
}

/// Draws programs without a window, one after the other. What two of them have
/// in common, such as their images, stays on the GPU.
pub struct Studio {
    device: wgpu::Device,
    queue: wgpu::Queue,
    tracers: Tracers,
    frame: wgpu::Buffer,
    sky: sky::Sky,
    /// The materials and the records of the last program.
    loaded: Option<(Materials, Records)>,
    /// What takes the noise out of pictures, once one asked for that.
    denoiser: Option<(denoise::Filter, denoise::Toner)>,
}

impl Studio {
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

    pub async fn new(own_sky: Option<&Light>) -> Result<Self, Box<dyn std::error::Error>> {
        let (_, adapter) = adapter(None).await?;
        let (device, queue) = device(&adapter).await?;
        let frame = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Viewport and bounding box"),
            size: std::mem::size_of::<Frame>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            tracers: Tracers::new(&device, Self::FORMAT),
            sky: sky::Sky::new(&device, &queue, own_sky),
            device,
            queue,
            frame,
            loaded: None,
            denoiser: None,
        })
    }

    /// Sends a program to the GPU, in place of the last one.
    pub fn load(&mut self, program: &Program) -> Result<(), Box<dyn std::error::Error>> {
        fits(&self.device, program)?;
        let last = self.loaded.take().map(|(materials, _)| materials);
        let materials = Materials::new(&self.device, &self.queue, program, last.as_ref());
        self.loaded = Some((materials, Records::new(&self.device, program)));
        Ok(())
    }
}

/// Draws the program that the studio has loaded, `size` pixels wide and high.
/// Given a camera, the image is the one
/// view from it. Without one, the image holds four views in a two-by-two
/// grid, with the camera a quarter turn further around the Y axis in each:
/// front and right on top, back and left below. With `meshed` the image
/// shows the mesh of that resolution instead of the traced surface, and
/// the edges of its triangles if the flag is set. With `quality` it is drawn
/// in the render mode.
#[allow(clippy::too_many_arguments)]
pub fn render(
    studio: &mut Studio,
    program: &Program,
    size: [u32; 2],
    boxes_to: Option<u32>,
    overlay: Overlay,
    look: Look,
    camera: Option<Camera>,
    meshed: Option<MeshView>,
    quality: Option<Quality>,
) -> Result<Image, Box<dyn std::error::Error>> {
    let (cameras, across, [width, height]) = match camera {
        Some(camera) => (vec![camera], 1, size),
        None => {
            let quarter = |i: u8| Camera {
                yaw: i as f32 * std::f32::consts::FRAC_PI_2,
                ..Default::default()
            };
            let size = size.map(|side| side.div_ceil(2));
            ((0..4).map(quarter).collect(), 2, size)
        }
    };
    let Studio {
        device,
        queue,
        tracers,
        frame,
        sky,
        loaded,
        denoiser,
    } = studio;
    let (materials, code) = loaded.as_ref().ok_or("There is no program to draw")?;
    let most = device.limits().max_texture_dimension_2d;
    if width.max(height) > most {
        return Err(format!("a picture can be {most} pixels wide and high at most").into());
    }
    // A row in a buffer takes a multiple of so many bytes.
    let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let format = Studio::FORMAT;
    if quality.is_some() {
        paths::fits(device, [width, height])?;
    }
    if quality.is_some_and(|quality| quality.denoise) && denoiser.is_none() {
        *denoiser = Some((denoise::Filter::load()?, denoise::Toner::new(device, format)));
    }
    let mut paths = quality.map(|_| {
        let size = [width, height];
        paths::Paths::new((device, queue), tracers, program, frame, code, materials, sky, size)
    });
    let pipeline = tracers.of(device, program);
    let bindings = bind(device, &pipeline, frame, code, materials, sky, &[]);
    let mut cards = match quality {
        Some(_) => None,
        None => Cards::new(device, queue, program, frame, sky, Shows::Colour, None),
    };
    let extent = wgpu::Extent3d {
        width,
        height,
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
        Some(MeshView {
            resolution,
            side,
            wire,
        }) => {
            let field = field::Field::new(device);
            let mesh = whole(&field, device, queue, program, resolution)?;
            let [solid, hide, edges, _] = mesh_pipelines(device, format, frame, materials, sky);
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
            let baked = Baked::new(&field, device, queue, program, &mesh, side)?;
            println!("  {}", baked.summary);
            let buffers = mesh_buffers(device, queue, &solid.pipeline, &baked);
            let filled = if wire { hide } else { solid };
            Some((buffers, depth, filled, wire.then_some(edges)))
        }
        None => None,
    };

    let boxes = boxes_to.map(|deepest| {
        let mut boxes = Boxes::new(device, format, frame);
        boxes.choose(device, program, deepest);
        let descriptor = wgpu::TextureDescriptor {
            label: Some("Preview depth"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        };
        let depth = device.create_texture(&descriptor);
        (boxes, depth.create_view(&Default::default()))
    });

    let (sender, mapped) = std::sync::mpsc::channel();
    let mut tiles = Vec::new();
    let (mut spent, mut slowest) = (Duration::ZERO, Duration::ZERO);
    for camera in &cameras {
        let mut values = program.frame(width, height);
        overlay.write(&mut values);
        camera.write(&mut values);
        sky.write(&mut values);
        look.write(&mut values);
        queue.write_buffer(frame, 0, bytemuck::cast_slice(&values));
        let tile = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Preview pixels"),
            size: row as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        match &mesh {
            _ if boxes.is_some() => {
                if let Some((boxes, depth)) = &boxes {
                    let began = Instant::now();
                    let mut encoder = device.create_command_encoder(&Default::default());
                    boxes.draw(&mut encoder, &view, depth);
                    queue.submit([encoder.finish()]);
                    device.poll(wgpu::Maintain::Wait);
                    println!("  {} boxes in {:.1?}", boxes.count(), began.elapsed());
                }
            }
            Some((buffers, depth, filled, wire)) => {
                let (buffers, wire) = (buffers.as_ref(), wire.as_ref());
                draw_meshes(&mut encoder, &view, depth, buffers, filled, wire);
            }
            None if paths.is_some() => {
                settle(device, queue);
                if let (Some(paths), Some(quality)) = (&mut paths, quality) {
                    paths.restart(0, None);
                    let most = quality.samples;
                    paths.sample((device, queue), &view, frame, values, most, Duration::MAX);
                    spent += paths.spent;
                    slowest = slowest.max(paths.slowest);
                    if let (true, Some((filter, toner))) = (quality.denoise, &denoiser) {
                        let clean = filter.clean(&paths.read(device, queue, [width, height])?)?;
                        toner.paint(device, queue, &clean, &view);
                    }
                }
            }
            // Tile by tile, since a whole view of a large model can take
            // longer than TIMEOUT.
            None => {
                if let Some(cards) = &mut cards {
                    cards.draw(device, queue, &pipeline, [width, height]);
                }
                let layer = cards.as_ref().and_then(Cards::layer);
                settle(device, queue);
                let mut refining = Refining::new(width, height, None);
                while let Some(tile) = refining.next() {
                    let time = trace_tile(device, queue, &view, &pipeline, &bindings, layer, tile);
                    slowest = slowest.max(time);
                    refining.took(tile, time);
                }
                spent += refining.spent;
            }
        }
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &tile,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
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

    let whole = [width, height].map(|side| side as usize * across);
    let (tile, tall) = (width as usize, height as usize);
    let mut rgb = vec![0; whole[0] * whole[1] * 3];
    for (i, pixels) in tiles.iter().enumerate() {
        let pixels = pixels.slice(..).get_mapped_range();
        let (left, top) = (i % across * tile, i / across * tall);
        for (y, row) in pixels.chunks_exact(row as usize).enumerate() {
            let start = ((top + y) * whole[0] + left) * 3;
            let out = &mut rgb[start..start + tile * 3];
            let (to, from) = (out.as_chunks_mut::<3>().0, row.as_chunks::<4>().0);
            // What fills the row up is left out: there is nowhere to put it.
            for (to, from) in to.iter_mut().zip(from) {
                to.copy_from_slice(&from[..3]);
            }
        }
    }
    Ok(Image {
        width: whole[0] as u32,
        height: whole[1] as u32,
        rgb,
        spent,
        slowest,
    })
}

/// Each material as the tracer reads it: red, green, blue and -1, or for an
/// image its offset, nothing and its layer; then roughness, or the density of a volume, metalness, the scale of the
/// image and 1 if it is triplanar; then the emission and how much light
/// goes through; then the offset, the layer of the ORM map or -1, and the index of
/// refraction. One with fields has the number of its steps, the first of the materials that
/// they name, and -2 less the place of the first step instead of the offset and the layer.
/// `layers` has the layer of each material's image, and then of each one's map.
fn material_data(program: &Program, layers: &[Option<usize>]) -> Vec<[[f32; 4]; 4]> {
    let mut data = Vec::new();
    let (images, maps) = layers.split_at(program.materials.len());
    for ((material, layer), map) in program.materials.iter().zip(images).zip(maps) {
        // An image gives the colour by itself.
        let (rgb, layer) = match (&material.color, layer) {
            (Color::Texture(_), Some(layer)) => {
                let [x, y] = material.offset;
                ([x, y, 0.0], *layer as f32)
            }
            (Color::Rgb(rgb), _) => (*rgb, -1.0),
            (Color::Texture(_), None) => ([1.0; 3], -1.0),
        };
        let [red, green, blue] = material.emission;
        data.push([
            [rgb[0], rgb[1], rgb[2], layer],
            [
                material.density.unwrap_or(material.roughness),
                material.metallic,
                material.scale,
                material.triplanar as u8 as f32,
            ],
            [red, green, blue, material.transmission],
            [
                material.offset[0],
                material.offset[1],
                map.map_or(-1.0, |layer| layer as f32),
                material.ior,
            ],
        ]);
    }
    // The programs of those with fields follow, four steps in the place of a material.
    let fields = |m: &crate::slime::Material| m.fields.clone();
    let leaves: usize = program.materials.iter().filter_map(fields).map(|f| f.leaves.len()).sum();
    let mut leaf = program.materials.len() - leaves;
    for (slot, material) in program.materials.iter().enumerate() {
        let Some(fields) = &material.fields else {
            continue;
        };
        let start = 4 * data.len();
        let map = [fields.steps.len() as f32, leaf as f32, -2.0 - start as f32, material.ior];
        data[slot][3] = map;
        for steps in fields.steps.chunks(4) {
            data.push(std::array::from_fn(|i| steps.get(i).copied().unwrap_or_default()));
        }
        leaf += fields.leaves.len();
    }
    data
}

/// The side of every layer of the image array, in pixels. The layers of an
/// array are all one size, so each image is brought to this one.
const IMAGE_SIDE: u32 = 1024;

/// The pixels of an image brought to another width and height. A larger image
/// is averaged down and a smaller one repeats its pixels.
pub fn resized(image: &crate::texture::Image, size: [u32; 2]) -> Vec<u8> {
    let [across, down] = size.map(|side| side as usize);
    let (width, height) = (image.width as usize, image.height as usize);
    if (width, height) == (across, down) {
        return image.rgba.clone();
    }
    // The source pixels that one pixel of the result covers along an axis.
    let covered = |at: usize, length: usize, side: usize| {
        let from = at * length / side;
        from..((at + 1) * length / side).max(from + 1).min(length)
    };
    let mut out = Vec::with_capacity(across * down * 4);
    for y in 0..down {
        for x in 0..across {
            let mut sum = [0u32; 4];
            let mut count = 0;
            for row in covered(y, height, down) {
                for column in covered(x, width, across) {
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

/// The height maps of a program on the GPU, for the interpreter.
struct Heights {
    buffer: wgpu::Buffer,
    /// What the buffer was made from.
    maps: Vec<Arc<HeightMap>>,
}

/// Whether two lists hold the very same things.
fn same<T>(a: &[Arc<T>], b: &[Arc<T>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
}

impl Heights {
    /// None for a program without a DISPLACE. The maps stay on the GPU if
    /// they are the same as in `last`.
    fn new(device: &wgpu::Device, program: &Program, last: Option<&Self>) -> Option<Self> {
        let maps = program.heights.clone();
        if maps.is_empty() {
            return None;
        }
        let buffer = match last.filter(|last| same(&last.maps, &maps)) {
            Some(last) => last.buffer.clone(),
            None => {
                // First where each one starts.
                let mut words = Vec::new();
                let mut start = maps.len();
                for map in &maps {
                    words.push(start as u32);
                    start += map.words.len();
                }
                for map in &maps {
                    words.extend(&map.words);
                }
                device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("Height maps"),
                    contents: bytemuck::cast_slice(&words),
                    usage: wgpu::BufferUsages::STORAGE,
                })
            }
        };
        Some(Self { buffer, maps })
    }

    /// Binding 3, in displace.wgsl.
    fn entry(&self) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry {
            binding: 3,
            resource: self.buffer.as_entire_binding(),
        }
    }
}

/// The materials of a program on the GPU, for the tracer and the mesh, and
/// its height maps, for the tracer.
struct Materials {
    heights: Option<Heights>,
    data: wgpu::Buffer,
    images: wgpu::TextureView,
    /// What `images` was made from, a layer for each.
    layers: Vec<Arc<crate::texture::Image>>,
    tiling: wgpu::Sampler,
}

impl Materials {
    /// The images stay on the GPU if they are the same as in `last`, the
    /// materials of the program before. Copying them takes longer than all
    /// the rest.
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        program: &Program,
        last: Option<&Self>,
    ) -> Self {
        let (layers, places) = program.layers();
        let data = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Materials"),
            contents: bytemuck::cast_slice(&material_data(program, &places)),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let images = match last.filter(|last| same(&last.layers, &layers)) {
            Some(last) => last.images.clone(),
            None => Self::upload(device, queue, &layers),
        };
        let tiling = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Material images"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            heights: Heights::new(device, program, last.and_then(|last| last.heights.as_ref())),
            data,
            images,
            layers,
            tiling,
        }
    }

    /// Sends the images to the GPU as the layers of one texture.
    fn upload(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layers: &[Arc<crate::texture::Image>],
    ) -> wgpu::TextureView {
        // An array cannot be empty, so without images there is one unused
        // layer.
        let mut pixels = Vec::new();
        for image in layers {
            pixels.extend(resized(image, [IMAGE_SIDE; 2]));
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
        texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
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

/// The program on the GPU.
struct Records {
    code: wgpu::Buffer,
}

impl Records {
    fn new(device: &wgpu::Device, program: &Program) -> Self {
        let code = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Slime instructions"),
            contents: bytemuck::cast_slice(&program.with_volumes(&program.ops)),
            usage: wgpu::BufferUsages::STORAGE,
        });
        Self { code }
    }

    /// What the render mode reads of a model with glass.
    fn parted(device: &wgpu::Device, program: &Program, glass: &crate::slime::Glass) -> Self {
        let code = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Slime instructions, opaque and clear"),
            contents: bytemuck::cast_slice(&program.with_volumes(&glass.ops)),
            usage: wgpu::BufferUsages::STORAGE,
        });
        Self { code }
    }
}

fn bind(
    device: &wgpu::Device,
    pipeline: &wgpu::RenderPipeline,
    frame: &wgpu::Buffer,
    records: &Records,
    materials: &Materials,
    sky: &sky::Sky,
    unused: &[u32],
) -> wgpu::BindGroup {
    let mut entries = materials.entries();
    entries.extend(materials.heights.as_ref().map(Heights::entry));
    entries.extend(sky.entries());
    entries.retain(|entry| !unused.contains(&entry.binding));
    for (binding, buffer) in [&records.code, frame].into_iter().enumerate() {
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

pub mod benchmark;
mod boxes;
mod cards;
mod coarse;
mod near_lamps;
pub mod denoise;
pub mod field;
mod paths;
mod sky;
pub use sky::Light;
#[cfg(test)]
mod tests;
mod work;

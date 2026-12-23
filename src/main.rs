mod gpu;
mod mesh;
mod png;
mod slime;

use std::{
    io::Write,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

struct App {
    path: PathBuf,
    /// The function to draw, when --shape named one.
    shape: Option<String>,
    program: slime::Program,
    renderer: Option<gpu::Renderer>,
    /// Turns window events into egui input. Made with the window.
    input: Option<egui_winit::State>,
    gui: egui::Context,
    camera: gpu::Camera,
    /// What the dropdown in the top left corner chose.
    view: gpu::View,
    /// A slider moved and the program has not been encoded with its value
    /// yet. That waits for the mouse button to come up.
    unapplied: bool,
    /// Cells along the longest side of the model's box when meshing.
    resolution: u32,
    /// The mesh of the program, for the mesh view and for export.
    mesh: Option<mesh::Mesh>,
    /// The program or the resolution changed since `mesh` was made.
    mesh_stale: bool,
    /// What the panel says about the last meshing and the last export.
    meshed: Option<String>,
    exported: Option<String>,
    minimized: bool,
    error: Option<String>,
    /// What the panel shows in red: why the last reload or parameter change
    /// failed.
    message: Option<String>,
    /// How long the last frame took to draw.
    frame_time: Duration,
    /// The file's modification time when it was last loaded or tried.
    modified: Option<SystemTime>,
    last_poll: Instant,
}

/// What session.slime holds each time the viewer starts without a file.
const SESSION: &str = "(defn session []\n  (rotate [0.5 0.6 0] (box)))\n";

/// The panel's only font. Its glyphs are 13 pixels tall when the em size,
/// which is what egui takes, is 16. At other sizes it blurs.
const FONT: &[u8] = include_bytes!("../resources/ProggyClean.ttf");
const FONT_SIZE: f32 = 16.0;

/// An egui context with the panel's font and square corners.
fn gui() -> egui::Context {
    let ctx = egui::Context::default();
    let mut fonts = egui::FontDefinitions::empty();
    let data = egui::FontData::from_static(FONT);
    fonts.font_data.insert("ProggyClean".into(), Arc::new(data));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.insert(family, vec!["ProggyClean".into()]);
    }
    ctx.set_fonts(fonts);
    ctx.style_mut(|style| {
        for font in style.text_styles.values_mut() {
            font.size = FONT_SIZE;
        }
        // Square corners everywhere.
        let none = egui::CornerRadius::ZERO;
        let look = &mut style.visuals;
        look.window_corner_radius = none;
        look.menu_corner_radius = none;
        let widgets = &mut look.widgets;
        for state in [
            &mut widgets.noninteractive,
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.open,
        ] {
            state.corner_radius = none;
        }
    });
    ctx
}

/// The mesh resolution until the slider or --resolution says otherwise.
const RESOLUTION: u32 = 96;

/// Writes the mesh as a binary glTF file and says what was written.
fn export(out: &std::path::Path, mesh: &mesh::Mesh) -> Result<String, String> {
    let name = out.file_stem().unwrap_or_default().to_string_lossy();
    let file = mesh::glb(mesh, &name)?;
    std::fs::write(out, &file).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(format!(
        "{}: {} vertices, {} triangles, {} bytes",
        out.display(),
        mesh.positions.len(),
        mesh.indices.len() / 3,
        file.len()
    ))
}

/// How often the viewer checks whether the file changed on disk.
const POLL: Duration = Duration::from_millis(200);

fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Encodes the file and prints what it came to. The function that is built
/// is `shape`, or without one the function that has the file's name.
/// Parameters named in `chosen` take their values from it.
fn load(
    path: &std::path::Path,
    shape: Option<&str>,
    chosen: &[slime::Parameter],
) -> Result<slime::Program, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let program = slime::encode_with(&source, shape.unwrap_or(&stem), chosen)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    write!(
        std::io::stdout().lock(),
        "{}: ok\n{program}",
        path.display()
    )
    .map_err(|e| e.to_string())?;
    Ok(program)
}

/// What the user asked for in the panel this frame.
#[derive(Default)]
struct Requests {
    /// A parameter changed and the mouse is up, so the program must be
    /// encoded again.
    refresh: bool,
    reload: bool,
    export: bool,
}

/// The slider's span for a parameter: from zero to twice its default. A
/// value typed into the box may go past it.
fn span(default: f32) -> std::ops::RangeInclusive<f32> {
    if default == 0.0 {
        -1.0..=1.0
    } else {
        (2.0 * default).min(0.0)..=(2.0 * default).max(0.0)
    }
}

impl App {
    /// Loads the file again. A file that fails to encode leaves the running
    /// program in place and reports the error in the console and the panel.
    /// `reset` puts the parameters back to their defaults. Otherwise they
    /// keep the values the sliders have.
    fn reload(&mut self, reset: bool) {
        let Some(gpu) = self.renderer.as_mut() else {
            return;
        };
        self.modified = modified(&self.path);
        let chosen = if reset { &[][..] } else { &self.program.params };
        match load(&self.path, self.shape.as_deref(), chosen) {
            Ok(program) => {
                gpu.replace_program(&program);
                self.program = program;
                self.message = None;
                self.mesh_stale = true;
            }
            Err(e) => {
                eprintln!("{e} (keeping previous program)");
                self.message = Some(e);
            }
        }
        gpu.window.request_redraw();
    }

    /// Lays out the panel, the frame time and the area that moves the camera.
    fn panel(&mut self, ctx: &egui::Context) -> Requests {
        let mut asked = Requests::default();
        egui::Window::new("Parameters")
            .anchor(egui::Align2::LEFT_BOTTOM, [8.0, -8.0])
            .default_open(false)
            .resizable(false)
            .show(ctx, |ui| {
                for p in &mut self.program.params {
                    ui.horizontal(|ui| {
                        let slider = egui::Slider::new(&mut p.value, span(p.default))
                            .clamping(egui::SliderClamping::Never)
                            .text(&p.name);
                        self.unapplied |= ui.add(slider).changed();
                        if ui.small_button("reset").clicked() {
                            p.value = p.default;
                            self.unapplied = true;
                        }
                    });
                }
                if self.program.params.is_empty() {
                    ui.weak(format!("{} has no numeric parameters", self.program.entry));
                }
                ui.separator();
                let finest = mesh::MAX_RESOLUTION;
                let resolution =
                    egui::Slider::new(&mut self.resolution, 16..=finest).text("mesh resolution");
                self.mesh_stale |= ui.add(resolution).changed();
                if let Some(meshed) = &self.meshed {
                    ui.weak(meshed);
                }
                asked.reload = ui.button("Reload (R)").clicked();
                if let Some(message) = &self.message {
                    ui.colored_label(egui::Color32::LIGHT_RED, message);
                }
            });
        // Dragging a slider only moves its number. The shape follows when
        // the button comes up.
        if self.unapplied && !ctx.input(|i| i.pointer.any_down()) {
            self.unapplied = false;
            asked.refresh = true;
        }
        egui::Area::new(egui::Id::new("view mode"))
            .anchor(egui::Align2::LEFT_TOP, [8.0, 8.0])
            .show(ctx, |ui| {
                egui::ComboBox::from_id_salt("view mode")
                    .selected_text(self.view.name())
                    .show_ui(ui, |ui| {
                        for view in gpu::View::ALL {
                            ui.selectable_value(&mut self.view, view, view.name());
                        }
                    });
            });
        egui::Window::new("Export")
            .anchor(egui::Align2::RIGHT_BOTTOM, [-8.0, -8.0])
            .default_open(false)
            .resizable(false)
            .show(ctx, |ui| {
                asked.export = ui.button("Export glTF").clicked();
                if let Some(exported) = &self.exported {
                    ui.label(exported);
                }
            });
        egui::Area::new(egui::Id::new("frame time"))
            .anchor(egui::Align2::RIGHT_TOP, [-8.0, 8.0])
            .interactable(false)
            .show(ctx, |ui| {
                let ms = self.frame_time.as_secs_f32() * 1000.0;
                ui.add(
                    egui::Label::new(egui::RichText::new(format!("{ms:.1} ms")).monospace())
                        .extend(),
                );
            });
        // Everything the panel does not cover moves the camera.
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let size = ui.available_size();
                let view = ui.allocate_response(size, egui::Sense::click_and_drag());
                let moved = view.drag_delta();
                if view.dragged_by(egui::PointerButton::Primary) {
                    self.camera.orbit(moved.x, moved.y);
                } else if view.dragged() {
                    self.camera.pan(moved.x, moved.y, size.min_elem());
                }
                if view.hovered() {
                    self.camera.zoom(ui.input(|i| i.smooth_scroll_delta.y));
                }
                if view.double_clicked() {
                    self.camera = gpu::Camera::default();
                }
            });
        asked
    }
}

impl ApplicationHandler for App {
    // Reload when the file is saved. Polling the modification time needs no
    // file watcher.
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        if now - self.last_poll >= POLL {
            self.last_poll = now;
            let current = modified(&self.path);
            if current.is_some() && current != self.modified {
                self.reload(false);
            }
        }
        events.set_control_flow(ControlFlow::WaitUntil(self.last_poll + POLL));
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        let file = self.path.file_stem().unwrap_or_default().to_string_lossy();
        let attrs = Window::default_attributes()
            .with_title(format!("Slime  |  {file}"))
            .with_inner_size(PhysicalSize::new(1280, 720))
            // Stay hidden while the shader compiles, so no blank window shows.
            .with_visible(false);
        let result = events
            .create_window(attrs)
            .map_err(|e| e.to_string())
            .and_then(|window| {
                pollster::block_on(gpu::Renderer::new(Arc::new(window), &self.program))
                    .map_err(|e| e.to_string())
            });
        match result {
            Ok(renderer) => {
                let id = self.gui.viewport_id();
                self.input = Some(egui_winit::State::new(
                    self.gui.clone(),
                    id,
                    &renderer.window,
                    Some(renderer.window.scale_factor() as f32),
                    None,
                    None,
                ));
                renderer.window.set_visible(true);
                renderer.window.request_redraw();
                self.renderer = Some(renderer);
            }
            Err(e) => {
                self.error = Some(e);
                events.exit();
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let (Some(gpu), Some(input)) = (self.renderer.as_mut(), self.input.as_mut()) else {
            return;
        };
        let seen = input.on_window_event(&gpu.window, &event);
        if seen.repaint {
            gpu.window.request_redraw();
        }
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => {
                self.minimized = size.width == 0 || size.height == 0;
                gpu.resize(size);
            }
            // Keys that a text box in the panel used are not shortcuts.
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat && !seen.consumed =>
            {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Escape) => events.exit(),
                    PhysicalKey::Code(KeyCode::KeyB) => {
                        self.view = match self.view {
                            gpu::View::SdfBox => gpu::View::Sdf,
                            _ => gpu::View::SdfBox,
                        }
                    }
                    PhysicalKey::Code(KeyCode::KeyM) => {
                        self.view = match self.view {
                            gpu::View::Mesh => gpu::View::Sdf,
                            _ => gpu::View::Mesh,
                        }
                    }
                    PhysicalKey::Code(KeyCode::KeyR) => self.reload(true),
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested if !self.minimized => {
                let raw = input.take_egui_input(&gpu.window);
                let ctx = self.gui.clone();
                let mut asked = Requests::default();
                let output = ctx.run(raw, |ctx| asked = self.panel(ctx));
                let (Some(gpu), Some(input)) = (self.renderer.as_mut(), self.input.as_mut()) else {
                    return;
                };
                input.handle_platform_output(&gpu.window, output.platform_output);
                if asked.refresh {
                    // The records hold the values, so encode again.
                    match self.program.refresh() {
                        Ok(()) => {
                            gpu.replace_program(&self.program);
                            self.message = None;
                            self.mesh_stale = true;
                        }
                        Err(e) => self.message = Some(format!("{e}. The last valid shape stays.")),
                    }
                }
                // Mesh when the mesh is looked at or exported, not before.
                if self.mesh_stale && (self.view.meshed() || asked.export) {
                    self.mesh_stale = false;
                    let started = Instant::now();
                    match gpu.mesh(&self.program, self.resolution) {
                        Ok(mesh) => {
                            gpu.show_mesh(&mesh);
                            self.meshed = Some(format!(
                                "{} triangles, meshed in {:.0?}",
                                mesh.indices.len() / 3,
                                started.elapsed()
                            ));
                            self.mesh = Some(mesh);
                        }
                        Err(e) => self.message = Some(e),
                    }
                }
                if asked.export {
                    let out = self.path.with_extension("glb");
                    let written = match &self.mesh {
                        Some(mesh) => export(&out, mesh),
                        None => Err("there is no mesh to export".into()),
                    };
                    self.exported = Some(written.unwrap_or_else(|e| e));
                }
                let again = output.viewport_output.values();
                if asked.refresh
                    || asked.export
                    || again.into_iter().any(|v| v.repaint_delay.is_zero())
                {
                    gpu.window.request_redraw();
                }
                let shapes = ctx.tessellate(output.shapes, output.pixels_per_point);
                gpu.update(&self.program, self.view, &self.camera);
                let drawn = gpu.draw(
                    self.view,
                    &shapes,
                    &output.textures_delta,
                    output.pixels_per_point,
                );
                match drawn {
                    // A frame that only showed the stored picture has no time.
                    Ok(time) => self.frame_time = time.unwrap_or(self.frame_time),
                    Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                        gpu.resize(gpu.window.inner_size());
                        gpu.window.request_redraw();
                    }
                    Err(wgpu::SurfaceError::Timeout) => gpu.window.request_redraw(),
                    Err(e) => {
                        self.error = Some(e.to_string());
                        events.exit();
                    }
                }
                if asked.reload {
                    self.reload(true);
                }
            }
            _ => {}
        }
    }
}

/// Reads the value of --camera-position or --camera-target.
fn point_from(option: &str, given: &str) -> Result<[f32; 3], String> {
    let numbers: Option<Vec<f32>> = given
        .split(',')
        .map(|n| n.trim().parse().ok().filter(|n: &f32| n.is_finite()))
        .collect();
    numbers
        .and_then(|n| <[f32; 3]>::try_from(n).ok())
        .ok_or_else(|| format!("{option} needs x,y,z, not '{given}'"))
}

/// The camera of a single rendered view, or none for the four views. A
/// position that is not given is where the viewer starts, and a target
/// that is not given is the origin. The view keeps +y up.
fn aim(
    position: Option<[f32; 3]>,
    target: Option<[f32; 3]>,
) -> Result<Option<gpu::Camera>, String> {
    if position.is_none() && target.is_none() {
        return Ok(None);
    }
    let position = position.unwrap_or([0.0, 0.0, -gpu::Camera::default().distance]);
    let target = target.unwrap_or_default();
    // The camera sits at target + distance * (-sin yaw cos pitch, sin pitch,
    // -cos yaw cos pitch), as orbit in trace.wgsl has it.
    let [x, y, z] = [0, 1, 2].map(|i| position[i] - target[i]);
    let distance = (x * x + y * y + z * z).sqrt();
    if distance < 1e-6 {
        return Err("--camera-position and --camera-target are the same point".into());
    }
    // Straight up or down, the turn around Y is free: keep it zero.
    let yaw = if x.hypot(z) < 1e-6 {
        0.0
    } else {
        (-x).atan2(-z)
    };
    Ok(Some(gpu::Camera {
        yaw,
        pitch: (y / distance).clamp(-1.0, 1.0).asin(),
        distance,
        target,
    }))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let started = Instant::now();
    let mut dump = false;
    let mut bounds = false;
    let mut overlay = gpu::Overlay::None;
    let mut render = None;
    let mut position = None;
    let mut target = None;
    let mut export_to = None;
    let mut resolution = RESOLUTION;
    let mut path = None;
    let mut shape = None;
    let mut chosen = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--dump" {
            dump = true;
        } else if arg == "--bounds" {
            bounds = true;
        } else if arg == "--uv" {
            overlay = gpu::Overlay::Uv;
        } else if arg == "--paint" {
            overlay = gpu::Overlay::Paint;
        } else if arg == "--no-cull" {
            slime::CULL.store(false, std::sync::atomic::Ordering::Relaxed);
        } else if arg == "--set" {
            let pair = args.next().ok_or("--set needs name=value")?;
            let pair = pair.to_string_lossy();
            let (name, value) = pair.split_once('=').ok_or("--set needs name=value")?;
            let value: f32 = value
                .parse()
                .map_err(|_| format!("--set {name}: '{value}' is not a number"))?;
            chosen.push(slime::Parameter {
                name: name.to_owned(),
                value,
                default: value,
            });
        } else if arg == "--shape" {
            let name = args.next().ok_or("--shape needs the name of a function")?;
            shape = Some(name.to_string_lossy().into_owned());
        } else if arg == "--render" {
            let out = args.next().ok_or("--render needs an output file")?;
            render = Some(PathBuf::from(out));
        } else if arg == "--camera-position" {
            let given = args.next().ok_or("--camera-position needs x,y,z")?;
            position = Some(point_from("--camera-position", &given.to_string_lossy())?);
        } else if arg == "--camera-target" {
            let given = args.next().ok_or("--camera-target needs x,y,z")?;
            target = Some(point_from("--camera-target", &given.to_string_lossy())?);
        } else if arg == "--export" {
            let out = args.next().ok_or("--export needs an output file")?;
            export_to = Some(PathBuf::from(out));
        } else if arg == "--resolution" {
            let cells = args.next().ok_or("--resolution needs a number")?;
            resolution = cells
                .to_string_lossy()
                .parse()
                .ok()
                .filter(|n| (4..=mesh::MAX_RESOLUTION).contains(n))
                .ok_or(format!(
                    "--resolution needs a whole number from 4 to {}",
                    mesh::MAX_RESOLUTION
                ))?;
        } else if arg == "--help" || arg == "-h" {
            println!(
                "slime [--dump] [--render out.png [--bounds] [--uv | --paint] [--camera-position x,y,z]\n      \
                 [--camera-target x,y,z]] [--export out.glb] [--resolution n] [--shape name] [--set name=value]... [--no-cull]\n      \
                 [file.slime]\n  \
                 --dump    Print bytecode and exit without opening a window.\n  \
                 --render  Write four views of the model to a PNG and exit without opening a window.\n  \
                 --bounds  Draw the bounding boxes of the model and of every union in the rendered views.\n  \
                 --uv      Draw a checkerboard of the texture coordinates in the rendered views.\n  \
                 --paint   Colour the material slots in the rendered views: grey, orange, blue, green.\n  \
                 --camera-position  Render one view from this position instead of four. 0,0,-5 unless given.\n  \
                 --camera-target    Render one view that looks at this point. The origin unless given.\n  \
                 --export  Mesh the model, write it as binary glTF and exit without opening a window.\n  \
                 --resolution  Cells along the model's longest side when meshing. 96 unless given.\n  \
                 --shape   Draw the function with this name. Without it, the function named as the file is.\n  \
                 --set     Give a parameter of that function a value. Repeat it for more parameters.\n  \
                 --no-cull Encode without SKIP records or a bounding box, for comparison."
            );
            return Ok(());
        } else if path.replace(PathBuf::from(arg)).is_some() {
            return Err("Expected one .slime file".into());
        }
    }
    let session = path.is_none();
    let path =
        path.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("session.slime"));
    // The viewer starts each session from the cube. --dump, --render and
    // --export read the file as it is, so they can use a session in progress.
    if session && !dump && render.is_none() && export_to.is_none() {
        std::fs::write(&path, SESSION).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    let program = load(&path, shape.as_deref(), &chosen)?;
    for set in &chosen {
        if !program.params.iter().any(|p| p.name == set.name) {
            let names: Vec<_> = program.params.iter().map(|p| p.name.as_str()).collect();
            return Err(format!(
                "--set {}: {} has no such numeric parameter. It has: {}",
                set.name,
                program.entry,
                names.join(", ")
            )
            .into());
        }
    }
    if (position.is_some() || target.is_some()) && render.is_none() {
        return Err("--camera-position and --camera-target need --render".into());
    }
    if overlay != gpu::Overlay::None && render.is_none() {
        return Err("--uv and --paint need --render".into());
    }
    let camera = aim(position, target)?;
    if let Some(out) = render {
        let image = pollster::block_on(gpu::render(&program, bounds, overlay, camera))?;
        png::write(&out, image.width, image.height, &image.rgb)
            .map_err(|e| format!("{}: {e}", out.display()))?;
        println!("{}: rendered in {:.0?}", out.display(), started.elapsed());
        return Ok(());
    }
    if let Some(out) = export_to {
        let mesh = pollster::block_on(gpu::mesh_headless(&program, resolution))?;
        println!("{} in {:.0?}", export(&out, &mesh)?, started.elapsed());
        return Ok(());
    }
    if dump {
        print!("{}", program.listing());
        return Ok(());
    }
    let mut app = App {
        program,
        renderer: None,
        input: None,
        gui: gui(),
        camera: gpu::Camera::default(),
        message: None,
        frame_time: Duration::ZERO,
        view: gpu::View::Sdf,
        unapplied: false,
        resolution,
        mesh: None,
        mesh_stale: true,
        meshed: None,
        exported: None,
        minimized: false,
        error: None,
        modified: modified(&path),
        last_poll: Instant::now(),
        path,
        shape,
    };
    EventLoop::new()?.run_app(&mut app)?;
    if let Some(e) = app.error {
        return Err(e.into());
    }
    Ok(())
}

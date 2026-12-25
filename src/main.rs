mod atlas;
mod benchmark;
mod drop;
mod gpu;
mod heights;
mod mesh;
mod png;
mod progress;
mod simplify;
mod skin;
mod slime;
mod texture;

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
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{KeyCode, PhysicalKey},
    platform::windows::{IconExtWindows, WindowAttributesExtWindows},
    window::{Icon, Window, WindowId},
};

/// Reading a file makes very many small lists and shapes, for which the
/// allocator of Windows is slow.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

struct App {
    path: PathBuf,
    /// Brings dropped files to `user_event`.
    dropped: EventLoopProxy<PathBuf>,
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
    /// How deeply nested a box the Box view shows. None: as deep as there are
    /// few enough to see through.
    box_depth: Option<u32>,
    /// Whether the SDF views show the sky behind the model.
    sky: bool,
    /// A slider moved and the program has not been encoded with its value
    /// yet. That waits for the mouse button to come up.
    unapplied: bool,
    /// Cells along the longest side of the model's box when meshing.
    resolution: u32,
    /// The program or one of the resolutions changed since the mesh view's
    /// mesh was last asked for.
    mesh_stale: bool,
    /// The longest side of the texture that occlusion is baked into, in
    /// texels.
    bake_resolution: u32,
    /// What the panel says about the last bake.
    baked: Option<String>,
    /// How the mesh view and an export change the colours.
    grade: skin::Grade,
    /// An export keeps the images of the materials instead of baking them.
    keep_images: bool,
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
    /// What the sides of the traced picture are divided by. More than 1 if a
    /// finer one is still to come.
    divisor: u32,
    /// How much of the sharp picture is there, in percent, while it is
    /// traced tile by tile.
    refined: Option<u32>,
    /// The file's modification time when it was last loaded or tried.
    modified: Option<SystemTime>,
    last_poll: Instant,
    /// When the progress of the meshing was last drawn.
    last_tick: Instant,
}

/// The file the viewer opens when it starts without one, from the project
/// directory. It is build output, so git ignores it.
const SESSION_FILE: &str = "target/session/scratchpad.slime";
/// What that file holds each time the viewer starts without a file.
const SESSION: &str = "(defn scratchpad []\n  (rotate [0.5 0.6 0] (box)))\n";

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
/// The same for the bake resolution.
const BAKE_RESOLUTION: u32 = 2048;

/// Writes the meshed objects and their textures as a binary glTF scene and
/// says what was written.
fn export(out: &std::path::Path, skinned: &gpu::Skinned) -> Result<String, String> {
    let name = out.file_stem().unwrap_or_default().to_string_lossy();
    let objects = &skinned.atlas.objects;
    let [width, height] = skinned.skin.size;
    let kept = match &skinned.skin.textures {
        skin::Textures::Baked { .. } => String::new(),
        skin::Textures::Tiled { images, .. } => {
            format!(" for the occlusion, {} images as they are", images.len())
        }
    };
    // Texels to a part of the picture. The copies share the first block.
    let places: Vec<Vec<[f32; 2]>> = objects
        .iter()
        .map(|object| {
            let [left, top] = object.blocks.first().copied().unwrap_or_default();
            let place = |[u, v]: &[f32; 2]| {
                [
                    (u + left as f32) / width as f32,
                    (v + top as f32) / height as f32,
                ]
            };
            object.places.iter().map(place).collect()
        })
        .collect();
    let pieces: Vec<_> = objects
        .iter()
        .zip(&skinned.offsets)
        .zip(&places)
        .map(|((object, offsets), places)| mesh::Piece {
            mesh: &object.mesh,
            offsets,
            places,
        })
        .collect();
    let file = mesh::scene(&pieces, &name, Some(&skinned.skin))?;
    std::fs::write(out, &file).map_err(|e| format!("{}: {e}", out.display()))?;
    let count =
        |of: &dyn Fn(&mesh::Mesh) -> usize| pieces.iter().map(|p| of(p.mesh)).sum::<usize>();
    Ok(format!(
        "{}: {} objects from {} meshes, {} vertices, {} triangles, textures of {width} x {height}{kept}, {} bytes",
        out.display(),
        pieces.iter().map(|p| p.offsets.len()).sum::<usize>(),
        pieces.len(),
        count(&|mesh| mesh.positions.len()),
        count(&|mesh| mesh.indices.len() / 3),
        file.len()
    ))
}

/// How often the viewer checks whether the file changed on disk.
const POLL: Duration = Duration::from_millis(200);
/// How often the window is drawn while the mesher works, to show how far it is.
const TICK: Duration = Duration::from_millis(50);

/// Says how far the work is, as in `meshing 40%`.
fn percent(what: &str, done: f32) -> String {
    format!("{what} {:.0}%", (done * 100.0).floor())
}

fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// The window's title for a file.
fn title(path: &std::path::Path) -> String {
    let file = path.file_stem().unwrap_or_default().to_string_lossy();
    format!("Slime  |  {file}")
}

/// The function that a file draws: the one that has its name, with a dash for
/// each underscore. my_shape.slime draws `my-shape`.
fn entry(path: &std::path::Path) -> String {
    let stem = path.file_stem().unwrap_or_default();
    stem.to_string_lossy().replace('_', "-")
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
    let folder = path.parent().unwrap_or(std::path::Path::new(""));
    let program = slime::encode_with(&source, shape.unwrap_or(&entry(path)), chosen, folder)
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
    /// Make the parameters' values their defaults in the file.
    save: bool,
    export: bool,
    /// Start to bake the shadows, stop that, or remove them.
    shadows: bool,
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
        let loaded = load(&self.path, self.shape.as_deref(), chosen);
        match loaded.and_then(|program| gpu.fits(&program).map(|()| program)) {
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

    /// Writes the parameters' values into the file as their defaults.
    fn save(&mut self) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("{}: {e}", self.path.display());
        let source = std::fs::read_to_string(&self.path).map_err(failed)?;
        let saved = self.program.with_defaults(&source)?;
        std::fs::write(&self.path, &saved).map_err(failed)?;
        // The model is the same, so there is nothing to build again. If
        // something else in the file has changed, the next poll reloads it.
        if self.program.settle(&source, saved) {
            self.modified = modified(&self.path);
        }
        Ok(())
    }

    /// Shows a file dropped on the window in place of the current one. It is
    /// drawn by the function that has its name, so --shape, which named a
    /// function of the first file, no longer applies. If it fails to encode,
    /// the old shape stays until the file is fixed.
    fn open(&mut self, path: PathBuf) {
        if let Some(gpu) = &self.renderer {
            gpu.window.set_title(&title(&path));
        }
        self.path = path;
        self.shape = None;
        self.exported = None;
        self.box_depth = None;
        self.reload(true);
    }

    /// Lays out the panel, the frame time and the area that moves the camera.
    fn panel(&mut self, ctx: &egui::Context) -> Requests {
        let mut asked = Requests::default();
        let [meshing, exporting] = match &self.renderer {
            Some(gpu) => gpu.progress(),
            None => [None, None],
        };
        let shadows = match &self.renderer {
            Some(gpu) => gpu.shadows(),
            None => gpu::Shadows::Off,
        };
        let bar = |ui: &mut egui::Ui, (step, done): (&str, f32)| {
            let bar = egui::ProgressBar::new(done).desired_width(ui.available_width().max(200.0));
            let text = format!("{:.0}%, {step}", (done * 100.0).floor());
            ui.add(bar.corner_radius(0).text(text));
        };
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
                ui.horizontal(|ui| {
                    asked.reload = ui.button("Reload (R)").clicked();
                    // Values that do not build stay out of the file.
                    let moved = self.program.params.iter().any(|p| p.value != p.default);
                    let able = moved && self.message.is_none();
                    asked.save = ui
                        .add_enabled(able, egui::Button::new("Save"))
                        .on_hover_text("Write the values into the file as the new defaults")
                        .clicked();
                });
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
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("view mode")
                        .selected_text(self.view.name())
                        .show_ui(ui, |ui| {
                            for view in gpu::View::ALL {
                                ui.selectable_value(&mut self.view, view, view.name());
                            }
                        });
                    if self.view == gpu::View::Boxes {
                        let depth = self.box_depth.unwrap_or(self.program.clear_depth());
                        let mut chosen = depth.min(self.program.deepest());
                        let slider = egui::Slider::new(&mut chosen, 0..=self.program.deepest());
                        if ui.add(slider.text("depth")).changed() {
                            self.box_depth = Some(chosen);
                        }
                        ui.weak(format!("{} boxes", self.program.boxes_to(chosen)));
                    }
                    if !self.view.traced() {
                        return;
                    }
                    let (does, note) = match shadows {
                        gpu::Shadows::Off => ("Bake shadows", None),
                        gpu::Shadows::Baking(_) => ("Stop baking", None),
                        gpu::Shadows::Baked => ("Remove shadows", None),
                        gpu::Shadows::Endless => (
                            "Bake shadows",
                            Some("The model has no box to bake shadows in"),
                        ),
                    };
                    asked.shadows = ui.button(does).clicked();
                    if let Some(note) = note {
                        ui.colored_label(egui::Color32::LIGHT_RED, note);
                    }
                });
            });
        egui::Window::new("Mesh")
            .anchor(egui::Align2::RIGHT_BOTTOM, [-8.0, -8.0])
            .default_open(false)
            .resizable(false)
            .show(ctx, |ui| {
                // The work waits for the mouse button to come up. A number typed
                // into the box counts at once.
                let set = |slider: egui::Response| {
                    slider.drag_stopped() || (slider.changed() && !slider.dragged())
                };
                let finest = mesh::MAX_RESOLUTION;
                let resolution =
                    egui::Slider::new(&mut self.resolution, 16..=finest).text("mesh resolution");
                self.mesh_stale |= set(ui.add(resolution));
                let side = egui::Slider::new(&mut self.bake_resolution, atlas::SIDES)
                    .logarithmic(true)
                    .text("bake resolution");
                self.mesh_stale |= set(ui.add(side));
                ui.separator();
                ui.label("Textures");
                let grade = &mut self.grade;
                for (name, value) in [
                    ("contrast", &mut grade.contrast),
                    ("saturation", &mut grade.saturation),
                    ("brightness", &mut grade.brightness),
                    ("AO strength", &mut grade.occlusion),
                ] {
                    ui.horizontal(|ui| {
                        ui.add(egui::Slider::new(value, 0.0..=2.0).text(name));
                        if ui.small_button("reset").clicked() {
                            *value = 1.0;
                        }
                    });
                }
                match meshing {
                    Some(now) => bar(ui, now),
                    None => {
                        for done in [&self.meshed, &self.baked].into_iter().flatten() {
                            ui.weak(done);
                        }
                    }
                }
                ui.separator();
                ui.checkbox(&mut self.keep_images, "keep original images")
                    .on_hover_text("Export the images at full size, and bake only the occlusion");
                let button = egui::Button::new("Export glTF");
                asked.export = ui.add_enabled(exporting.is_none(), button).clicked();
                if let Some(now) = exporting {
                    bar(ui, now);
                } else if let Some(exported) = &self.exported {
                    ui.label(exported);
                }
            });
        egui::Area::new(egui::Id::new("frame time"))
            .anchor(egui::Align2::RIGHT_TOP, [-8.0, 8.0])
            .interactable(false)
            .show(ctx, |ui| {
                let ms = self.frame_time.as_secs_f32() * 1000.0;
                let mut text = format!("{ms:.1} ms");
                if self.view.traced() {
                    if let Some(percent) = self.refined {
                        text = format!("refining {percent}%, {text}");
                    } else if self.divisor > 1 {
                        text = format!("1/{} resolution, {text}", self.divisor);
                    }
                    if let gpu::Shadows::Baking(percent) = shadows {
                        text = format!("shadows {percent}%, {text}");
                    }
                }
                for (what, now) in [("exporting", exporting), ("meshing", meshing)] {
                    if let Some((_, done)) = now {
                        text = format!("{}, {text}", percent(what, done));
                    }
                }
                ui.add(egui::Label::new(egui::RichText::new(text).monospace()).extend());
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
            });
        asked
    }

    /// Takes over what the mesher has finished, and has the window drawn again
    /// for that, or to show how far it is.
    fn collect(&mut self, now: Instant) {
        let Some(gpu) = self.renderer.as_mut() else {
            return;
        };
        while let Some(finished) = gpu.finished() {
            match finished {
                gpu::Finished::Shown(Ok([meshed, baked])) => {
                    (self.meshed, self.baked) = (Some(meshed), Some(baked));
                }
                gpu::Finished::Shown(Err(e)) => self.message = Some(e),
                gpu::Finished::Exported(written) => {
                    self.exported = Some(written.unwrap_or_else(|e| e));
                }
            }
            gpu.window.request_redraw();
        }
        if self.working() && now - self.last_tick >= TICK {
            self.last_tick = now;
            if let Some(gpu) = &self.renderer {
                gpu.window.request_redraw();
            }
        }
    }

    /// Whether the mesher has something to do.
    fn working(&self) -> bool {
        let gpu = self.renderer.as_ref();
        gpu.is_some_and(|gpu| gpu.progress().iter().any(Option::is_some))
    }
}

impl ApplicationHandler<PathBuf> for App {
    fn user_event(&mut self, _: &ActiveEventLoop, dropped: PathBuf) {
        self.open(dropped);
    }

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
        self.collect(now);
        let mut next = self.last_poll + POLL;
        if self.working() {
            next = next.min(self.last_tick + TICK);
        }
        events.set_control_flow(ControlFlow::WaitUntil(next));
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        // The title bar and the taskbar show the icon at different sizes.
        let scale = events.primary_monitor().map_or(1.0, |m| m.scale_factor());
        let icon = |size: f64| {
            let size = (size * scale).round() as u32;
            // build.rs put the icon in the executable as resource 1.
            Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok()
        };
        let attrs = Window::default_attributes()
            .with_title(title(&self.path))
            .with_window_icon(icon(16.0))
            .with_taskbar_icon(icon(32.0))
            .with_inner_size(PhysicalSize::new(1280, 720))
            // drop.rs takes the drops, since winit ignores those of editors.
            .with_drag_and_drop(false)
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
                if let Err(e) = drop::accept(&renderer.window, self.dropped.clone()) {
                    eprintln!("Files cannot be dropped on the window: {e}");
                }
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
                            gpu::View::Boxes => gpu::View::Sdf,
                            _ => gpu::View::Boxes,
                        }
                    }
                    PhysicalKey::Code(KeyCode::KeyM) => {
                        self.view = match self.view {
                            gpu::View::Mesh => gpu::View::Sdf,
                            _ => gpu::View::Mesh,
                        }
                    }
                    PhysicalKey::Code(KeyCode::Space) => self.sky = !self.sky,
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
                if asked.shadows {
                    gpu.switch_shadows(&self.program);
                }
                // Mesh when the mesh is looked at, not before. That goes on
                // in the background, and `collect` gets what it came to.
                if self.mesh_stale && self.view.meshed() {
                    self.mesh_stale = false;
                    gpu.show_meshes(&self.program, self.resolution, self.bake_resolution);
                }
                gpu.set_grade(self.grade);
                if asked.export {
                    self.exported = None;
                    gpu.export(
                        &self.program,
                        self.resolution,
                        self.bake_resolution,
                        self.path.with_extension("glb"),
                        self.grade,
                        self.keep_images,
                    );
                }
                let again = output.viewport_output.values();
                if asked.refresh
                    || asked.shadows
                    || asked.export
                    || again.into_iter().any(|v| v.repaint_delay.is_zero())
                {
                    gpu.window.request_redraw();
                }
                let shapes = ctx.tessellate(output.shapes, output.pixels_per_point);
                let depth = self.box_depth.unwrap_or(self.program.clear_depth());
                gpu.update(&self.program, self.view, &self.camera, self.sky, depth);
                let drawn = gpu.draw(
                    self.view,
                    &shapes,
                    &output.textures_delta,
                    output.pixels_per_point,
                );
                self.divisor = gpu.divisor();
                self.refined = gpu.refined();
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
                if asked.save {
                    self.message = self.save().err();
                    if let Some(gpu) = &self.renderer {
                        gpu.window.request_redraw();
                    }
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
    let mut boxes = None;
    let mut measure = false;
    let mut save_baseline = false;
    let mut bounds = false;
    let mut box_depth = None;
    let mut sky = false;
    let mut shadows = false;
    let mut as_mesh = None;
    let mut overlay = gpu::Overlay::None;
    let mut render = None;
    let mut position = None;
    let mut target = None;
    let mut export_to = None;
    let mut resolution = RESOLUTION;
    let mut bake_resolution = BAKE_RESOLUTION;
    let mut grade = skin::Grade::default();
    let mut keep_images = false;
    let mut path = None;
    let mut shape = None;
    let mut chosen = Vec::new();
    let mut args = std::env::args_os().skip(1).peekable();
    while let Some(arg) = args.next() {
        if arg == "--dump" {
            dump = true;
        } else if arg == "--boxes" {
            // The names can be left out, so what follows may be the file.
            let names = args.next_if(|next| {
                let next = next.to_string_lossy();
                !next.starts_with("--") && !next.to_lowercase().ends_with(".slime")
            });
            boxes = Some(names.unwrap_or_default().to_string_lossy().into_owned());
        } else if arg == "--benchmark" {
            measure = true;
        } else if arg == "--save-baseline" {
            measure = true;
            save_baseline = true;
        } else if arg == "--mesh" {
            as_mesh = Some(false);
        } else if arg == "--wireframe" {
            as_mesh = Some(true);
        } else if arg == "--bounds" {
            bounds = true;
        } else if arg == "--box-depth" {
            let given = args.next().ok_or("--box-depth needs a number")?;
            let depth = given.to_string_lossy().parse::<u32>();
            box_depth = Some(depth.map_err(|_| "--box-depth needs a whole number")?);
        } else if arg == "--sky" {
            sky = true;
        } else if arg == "--shadows" {
            shadows = true;
        } else if arg == "--uv" {
            overlay = gpu::Overlay::Uv;
        } else if arg == "--keep-images" {
            keep_images = true;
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
        } else if arg == "--bake-resolution" {
            let texels = args.next().ok_or("--bake-resolution needs a number")?;
            bake_resolution = texels
                .to_string_lossy()
                .parse()
                .ok()
                .filter(|n| atlas::SIDES.contains(n))
                .ok_or(format!(
                    "--bake-resolution needs a whole number from {} to {}",
                    atlas::SIDES.start(),
                    atlas::SIDES.end()
                ))?;
        } else if let Some((option, value)) = [
            ("--contrast", &mut grade.contrast),
            ("--saturation", &mut grade.saturation),
            ("--brightness", &mut grade.brightness),
            ("--ao", &mut grade.occlusion),
        ]
        .into_iter()
        .find(|(option, _)| arg == *option)
        {
            let given = args.next().ok_or(format!("{option} needs a number"))?;
            let number = given.to_string_lossy().parse().ok();
            *value = number
                .filter(|x: &f32| (0.0..=10.0).contains(x))
                .ok_or(format!("{option} needs a number from 0 to 10"))?;
        } else if arg == "--help" || arg == "-h" {
            println!(
                "slime [--dump] [--boxes [names]] [--render out.png [--bounds [--box-depth n]] [--uv] [--sky] [--shadows] [--mesh] [--wireframe] [--camera-position x,y,z]\n      \
                 [--camera-target x,y,z]] [--export out.glb] [--resolution n] [--bake-resolution n] [--keep-images] [--contrast x] [--saturation x] [--brightness x] [--ao x] [--shape name] [--set name=value]... [--no-cull]\n      \
                 [file.slime]\n\
                 slime --benchmark [--save-baseline]\n  \
                 --dump    Print bytecode and exit without opening a window.\n  \
                 --boxes   Print the boxes of the parts that these functions make, as in oven,bakery/lamp, and how they lie\n            \
                 to each other. Without names, the boxes of every part. Exit without opening a window.\n  \
                 --render  Write four views of the model to a PNG and exit without opening a window.\n  \
                 --bounds  Draw the bounding boxes of the model and of every union instead of the surface.\n  \
                 --box-depth  Show the boxes of unions nested this deeply. As many levels as fit in 5000 boxes unless given.\n  \
                 --uv      Draw a checkerboard of the texture coordinates in the rendered views, instead of the materials.\n  \
                 --sky     Show the sky behind the model in the rendered views, instead of black.\n  \
                 --shadows Bake the shadows of the sun for the rendered views, which can take long for a large model.\n  \
                 --mesh    Render the mesh of the model, at --resolution, instead of tracing its surface.\n  \
                 --wireframe  Render the edges of that mesh.\n  \
                 --camera-position  Render one view from this position instead of four. 0,0,-5 unless given.\n  \
                 --camera-target    Render one view that looks at this point. The origin unless given.\n  \
                 --export  Mesh the model, write it as binary glTF and exit without opening a window.\n  \
                 --resolution  Cells along the model's longest side when meshing. 96 unless given.\n  \
                 --bake-resolution  Longest side of the texture that --mesh and --export bake into. 2048 unless given.\n  \
                 --keep-images  Export the images of the materials at full size, tiling, and bake only the occlusion.\n  \
                 --contrast, --saturation, --brightness, --ao  Change the colours of --mesh and --export, and how strong the\n            \
                 baked occlusion is. 1 leaves them as they are.\n  \
                 --shape   Draw the function with this name. Without it, the function named as the file is, with - for each _.\n  \
                 --set     Give a parameter of that function a value. Repeat it for more parameters.\n  \
                 --no-cull Encode without SKIP records or a bounding box, for comparison.\n  \
                 --benchmark  Measure the scenes in the benchmark folder and compare them with the baseline.\n  \
                 --save-baseline  Do the same and make the numbers the baseline."
            );
            return Ok(());
        } else if path.replace(PathBuf::from(arg)).is_some() {
            return Err("Expected one .slime file".into());
        }
    }
    if measure {
        if path.is_some() {
            return Err(
                "--benchmark measures the scenes in the benchmark folder and takes no file".into(),
            );
        }
        return benchmark::run(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
            save_baseline,
        );
    }
    let session = path.is_none();
    let path = path.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(SESSION_FILE));
    // The viewer starts each session from the cube. --dump, --render and
    // --export read the file as it is, so they can use a session in progress.
    if session && !dump && boxes.is_none() && render.is_none() && export_to.is_none() {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        }
        std::fs::write(&path, SESSION).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if let Some(names) = boxes {
        if dump || render.is_some() || export_to.is_some() {
            return Err("--boxes does not go with --dump, --render or --export".into());
        }
        let source =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let folder = path.parent().unwrap_or(std::path::Path::new(""));
        let name = shape.unwrap_or_else(|| entry(&path));
        let found = slime::boxes(&source, &name, &chosen, folder, &names)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        std::io::stdout().lock().write_all(found.as_bytes())?;
        return Ok(());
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
        return Err("--uv needs --render".into());
    }
    let camera = aim(position, target)?;
    if let Some(out) = render {
        let image = pollster::block_on(gpu::render(
            &program,
            bounds.then(|| box_depth.unwrap_or(program.clear_depth())),
            overlay,
            sky,
            shadows,
            camera,
            as_mesh.map(|wire| gpu::MeshView {
                resolution,
                side: bake_resolution,
                wire,
                grade,
            }),
        ))?;
        png::write(&out, image.width, image.height, &image.rgb)
            .map_err(|e| format!("{}: {e}", out.display()))?;
        println!("{}: rendered in {:.0?}", out.display(), started.elapsed());
        if !image.spent.is_zero() {
            println!(
                "  traced in {:.0?}, the slowest tile in {:.0?}",
                image.spent, image.slowest
            );
        }
        return Ok(());
    }
    if let Some(out) = export_to {
        let meshed = pollster::block_on(gpu::skinned_headless(
            &program,
            resolution,
            bake_resolution,
            grade,
            keep_images,
        ))?;
        println!("{} in {:.0?}", export(&out, &meshed)?, started.elapsed());
        return Ok(());
    }
    if dump {
        print!("{}", program.listing());
        return Ok(());
    }
    let events = EventLoop::<PathBuf>::with_user_event().build()?;
    let mut app = App {
        dropped: events.create_proxy(),
        program,
        renderer: None,
        input: None,
        gui: gui(),
        camera: gpu::Camera::default(),
        message: None,
        frame_time: Duration::ZERO,
        divisor: 1,
        refined: None,
        view: gpu::View::Sdf,
        box_depth: None,
        sky: true,
        unapplied: false,
        resolution,
        mesh_stale: true,
        bake_resolution,
        baked: None,
        grade,
        keep_images,
        meshed: None,
        exported: None,
        minimized: false,
        error: None,
        modified: modified(&path),
        last_poll: Instant::now(),
        last_tick: Instant::now(),
        path,
        shape,
    };
    events.run_app(&mut app)?;
    if let Some(e) = app.error {
        return Err(e.into());
    }
    Ok(())
}

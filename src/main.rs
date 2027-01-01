mod atlas;
mod benchmark;
#[cfg(windows)]
mod drop;
mod fly;
mod gpu;
mod heights;
mod mesh;
mod png;
mod progress;
mod simplify;
#[cfg(test)]
mod skill;
mod skin;
mod slime;
mod texture;

use std::collections::HashMap;
use std::{
    io::Write,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{DeviceEvent, DeviceId, ElementState, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{CursorGrabMode, Window, WindowId},
};
#[cfg(windows)]
use winit::{
    event_loop::EventLoopProxy,
    platform::windows::{IconExtWindows, WindowAttributesExtWindows},
    window::Icon,
};

/// Reading a file makes very many small lists and shapes, for which the
/// allocator of Windows is slow.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

struct App {
    path: PathBuf,
    /// Brings dropped files to `user_event`.
    #[cfg(windows)]
    dropped: EventLoopProxy<PathBuf>,
    /// The function to draw, when --shape named one.
    shape: Option<String>,
    program: slime::Program,
    renderer: Option<gpu::Renderer>,
    /// Turns window events into egui input. Made with the window.
    input: Option<egui_winit::State>,
    gui: egui::Context,
    camera: gpu::Camera,
    /// The file is a new one, and the camera has not turned to its model yet.
    unfocused: bool,
    /// While the keyboard moves the camera and the mouse is locked and turns it. And how
    /// fast that is, in units a second.
    flight: Option<fly::Flight>,
    speed: f32,
    /// What the dropdown in the Display window chose.
    view: gpu::View,
    /// How deeply nested a box the Box view shows. None: as deep as there are
    /// few enough to see through.
    box_depth: Option<u32>,
    /// How the traced views shade the model.
    look: gpu::Look,
    /// Which sky picture was last looked for beside the file, and its
    /// modification time, if it was there.
    sky: (PathBuf, Option<SystemTime>),
    /// A slider moved and the program has not been encoded with its value
    /// yet. If that is slow, it waits for the mouse button to come up.
    unapplied: bool,
    /// The parameter that moved last, and how long the program took to follow
    /// each one the last time.
    moved: String,
    paces: HashMap<String, Duration>,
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
    /// The parameter that runs through its slider, and when it last moved.
    playing: Option<(String, Instant)>,
    /// How long the last frame took to draw.
    frame_time: Duration,
    /// What the sides of the traced picture are divided by. More than 1 if a
    /// finer one is still to come.
    divisor: u32,
    /// How much of the sharp picture is there, in percent, while it is
    /// traced tile by tile.
    refined: Option<u32>,
    /// How many samples a pixel has in the Render view.
    sampled: Option<u32>,
    /// How many it gets, and whether they are denoised.
    quality: gpu::Quality,
    /// Whether the picture is without noise now, and whether that can be had.
    cleaned: bool,
    can_denoise: bool,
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
const SESSION: &str = "(def grey (material :color [0.8 0.8 0.8]))\n\n(defn scratchpad []\n  (paint grey (rotate [0.5 0.6 0] (box))))\n";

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

/// Writes the mesh and its textures as a binary glTF file and
/// says what was written.
fn export(out: &std::path::Path, skinned: &gpu::Skinned) -> Result<String, String> {
    let name = out.file_stem().unwrap_or_default().to_string_lossy();
    let atlas = &skinned.atlas;
    let [width, height] = skinned.skin.size;
    let kept = match &skinned.skin.textures {
        skin::Textures::Baked { .. } => String::new(),
        skin::Textures::Tiled { images, .. } => {
            format!(" for the occlusion, {} images as they are", images.len())
        }
    };
    // Texels to a part of the picture.
    let place = |[u, v]: &[f32; 2]| [u / width as f32, v / height as f32];
    let places: Vec<_> = atlas.places.iter().map(place).collect();
    let file = mesh::scene(&atlas.mesh, &places, &name, Some(&skinned.skin))?;
    std::fs::write(out, &file).map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(format!(
        "{}: {} vertices, {} triangles, textures of {width} x {height}{kept}, {} bytes",
        out.display(),
        atlas.mesh.positions.len(),
        atlas.mesh.indices.len() / 3,
        file.len()
    ))
}

/// How often the viewer checks whether the file changed on disk.
const POLL: Duration = Duration::from_millis(200);
/// How often the window is drawn while the mesher works, to show how far it is.
const TICK: Duration = Duration::from_millis(50);
/// The most that a playing parameter moves between two pictures. It moves by
/// one a second, or slower if the pictures take longer than this.
const STEP: Duration = Duration::from_nanos(1_000_000_000 / 12);
/// The least time between two of those pictures.
const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60);

/// Says how far the work is, as in `meshing 40%`.
/// The options that print something about the parts of a model.
const MEASURES: [&str; 3] = ["--boxes", "--overlaps", "--floaters"];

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

/// The sky picture of a model: sky.hdr in its folder, if there is one.
fn sky_beside(path: &std::path::Path) -> PathBuf {
    path.with_file_name("sky.hdr")
}

fn own_sky(path: &std::path::Path) -> Result<Option<gpu::Light>, String> {
    let sky = sky_beside(path);
    if !sky.is_file() {
        return Ok(None);
    }
    gpu::Light::open(&sky).map(Some)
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
}

/// A checkbox for a boolean and a slider for a number.
fn adjust(ui: &mut egui::Ui, p: &mut slime::Parameter) -> egui::Response {
    if p.switch {
        let mut on = p.value != 0.0;
        let response = ui.checkbox(&mut on, &p.name);
        p.value = on as u8 as f32;
        return response;
    }
    let span = span(p);
    ui.add(
        egui::Slider::new(&mut p.value, span)
            .clamping(egui::SliderClamping::Never)
            .text(&p.name),
    )
}

/// The slider's span for a parameter: its :range, or without one from zero to
/// twice its default. A value typed into the box may go past it.
fn span(p: &slime::Parameter) -> std::ops::RangeInclusive<f32> {
    let default = p.default;
    if let Some([low, high]) = p.range {
        low..=high
    } else if default == 0.0 {
        -1.0..=1.0
    } else {
        (2.0 * default).min(0.0)..=(2.0 * default).max(0.0)
    }
}

/// Where a playing value goes next. It stops at the end of its slider for one
/// picture, and then starts again.
fn onward(value: f32, span: std::ops::RangeInclusive<f32>, by: Duration) -> f32 {
    let (low, high) = span.into_inner();
    if value < low || value >= high {
        low
    } else {
        (value + by.as_secs_f32()).min(high)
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
        let mut loads = false;
        match loaded.and_then(|program| gpu.fits(&program).map(|()| program)) {
            Ok(program) => {
                gpu.replace_program(&program);
                self.program = program;
                self.message = None;
                self.mesh_stale = true;
                self.paces.clear();
                loads = true;
            }
            Err(e) => {
                eprintln!("{e} (keeping previous program)");
                self.message = Some(e);
            }
        }
        // A sky that has changed, or that of another folder.
        let sky = sky_beside(&self.path);
        let found = (sky.clone(), modified(&sky));
        if self.sky != found {
            self.sky = found;
            let own = own_sky(&self.path).unwrap_or_else(|e| {
                eprintln!("{e} (using the stock sky)");
                self.message.get_or_insert(e);
                None
            });
            gpu.replace_sky(own);
        }
        gpu.window.request_redraw();
        if loads {
            self.focus();
        }
    }

    /// Has the camera look at the whole model, if its file is a new one.
    fn focus(&mut self) {
        if !std::mem::take(&mut self.unfocused) {
            return;
        }
        let Some(bound) = &self.program.bound else {
            self.camera = gpu::Camera::default();
            return;
        };
        let corners = bound.corners();
        self.camera = gpu::Camera::on(&corners);
        // Rays have to get to the far side of a very large one.
        let eye = self.camera.eye();
        let far = corners.iter().map(|corner| {
            let apart = [0, 1, 2].map(|i| corner[i] - eye[i]);
            apart[0].hypot(apart[1]).hypot(apart[2])
        });
        let far = far.fold(0.0, f32::max).ceil();
        let distance = &mut self.look.limits.distance;
        *distance = distance.max(far).min(*gpu::Limits::DISTANCES.end());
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
        self.playing = None;
        self.unfocused = true;
        self.reload(true);
    }

    /// Lays out the panel, the frame time and the area that moves the camera.
    fn panel(&mut self, ctx: &egui::Context) -> Requests {
        let mut asked = Requests::default();
        let [meshing, exporting] = match &self.renderer {
            Some(gpu) => gpu.progress(),
            None => [None, None],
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
                        if adjust(ui, p).changed() {
                            self.unapplied = true;
                            self.moved.clone_from(&p.name);
                        }
                        if ui.small_button("reset").clicked() {
                            p.value = p.default;
                            self.unapplied = true;
                            self.moved.clone_from(&p.name);
                        }
                        if p.switch {
                            return;
                        }
                        let plays = self.playing.as_ref().is_some_and(|(n, _)| *n == p.name);
                        let play = ui.small_button(if plays { "stop" } else { "play" });
                        let play = play.on_hover_text("Run through the slider, one unit a second");
                        if play.clicked() {
                            self.playing = (!plays).then(|| (p.name.clone(), Instant::now()));
                        }
                    });
                }
                if self.program.params.is_empty() {
                    ui.weak(format!(
                        "{} has no parameters to adjust",
                        self.program.entry
                    ));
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
                if let [first, more @ ..] = &self.program.missing[..] {
                    let others = match more.len() {
                        0 => String::new(),
                        n => format!(" and {n} more"),
                    };
                    ui.colored_label(
                        egui::Color32::LIGHT_GREEN,
                        format!("Not there: {first}{others}"),
                    )
                    .on_hover_text(self.program.missing.join("\n"));
                }
                if let Some(message) = &self.message {
                    ui.colored_label(egui::Color32::LIGHT_RED, message);
                }
            });
        // The shape follows while a slider is dragged if it can keep up, and
        // otherwise when the button comes up. So does a mesh, which would
        // start again at every step.
        let live =
            !self.view.meshed() && keeps_up(self.paces.get(&self.moved), self.program.ops.len());
        if self.unapplied && (live || !ctx.input(|i| i.pointer.any_down())) {
            self.unapplied = false;
            asked.refresh = true;
        }
        egui::Window::new("Display")
            .anchor(egui::Align2::LEFT_TOP, [8.0, 8.0])
            .resizable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    egui::ComboBox::from_id_salt("view mode")
                        .selected_text(self.view.name())
                        .show_ui(ui, |ui| {
                            for view in gpu::View::ALL {
                                ui.selectable_value(&mut self.view, view, view.name());
                            }
                        });
                    if self.renderer.as_ref().is_some_and(|gpu| gpu.preparing()) {
                        ui.weak("Preparing Render...").on_hover_text("The graphics driver compiles its shader. This can take some seconds, once");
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
                let usual = gpu::Look::for_window();
                let [azimuth, altitude] = self.renderer.as_ref().map_or([0.0; 2], |gpu| gpu.light());
                let look = &mut self.look;
                ui.checkbox(&mut look.sky, "sky behind");
                let render = self.view == gpu::View::Render;
                if render {
                    let samples = egui::Slider::new(&mut self.quality.samples, 1..=4096).logarithmic(true);
                    ui.add(samples.text("samples"))
                        .on_hover_text("How many random paths of light each pixel gets. More of them leave less noise");
                    let denoise = egui::Checkbox::new(&mut self.quality.denoise, "denoise");
                    ui.add_enabled(self.can_denoise, denoise)
                        .on_hover_text("Take the rest of the noise out, which can take fine detail with it")
                        .on_disabled_hover_text("Run scripts/get-oidn.ps1 in Slime's folder to download Open Image Denoise, and start Slime again");
                    if self.renderer.as_ref().is_some_and(|gpu| !gpu.renders()) {
                        ui.weak("The window is too large for Render on this GPU");
                    }
                } else {
                    ui.checkbox(&mut look.contact_shadows, "contact shadows")
                        .on_hover_text("Darker where something near keeps the light away");
                    ui.add_enabled_ui(look.contact_shadows, |ui| {
                        ui.horizontal(|ui| {
                            let slider = egui::Slider::new(&mut look.darkness, 0.0..=gpu::Look::MOST);
                            ui.add(slider.text("darkness"));
                            if ui.small_button("reset").clicked() {
                                look.darkness = usual.darkness;
                            }
                        });
                    });
                }
                for (name, value, range, reset, does) in [
                    ("light azimuth", &mut look.azimuth, gpu::Look::AZIMUTHS, azimuth, "The side that the light comes from: 0 is +Z, and 90 is +X. It starts at the brightest place of the sky picture"),
                    ("light altitude", &mut look.altitude, gpu::Look::ALTITUDES, altitude, "How high the light stands above the horizon. At 90 it shines straight down. It starts at the brightest place of the sky picture"),
                ] {
                    ui.horizontal(|ui| {
                        let mut angle = value.unwrap_or(reset);
                        let slider = egui::Slider::new(&mut angle, range).suffix("°").text(name);
                        if ui.add(slider).on_hover_text(does).changed() {
                            *value = Some(angle);
                        }
                        if ui.small_button("reset").clicked() {
                            *value = None;
                        }
                    });
                }
                for (name, value, range, unit, reset, does) in [
                    ("light strength", &mut look.strength, 0.0..=gpu::Look::MOST, "", usual.strength, "How strong the light is. A sky picture of your own gets darker by as much"),
                    ("soft shadow", &mut look.size, gpu::Look::SIZES, "°", usual.size, "How wide the light is. 0 makes hard shadows"),
                ] {
                    // The Fast view has no shadows.
                    if name == "soft shadow" && !render {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::Slider::new(value, range).suffix(unit).text(name))
                            .on_hover_text(does);
                        if ui.small_button("reset").clicked() {
                            *value = reset;
                        }
                    });
                }
                ui.separator();
                for (name, value, reset, does) in [
                    (
                        "sky contribution",
                        &mut look.ambient,
                        usual.ambient,
                        "Matte surfaces get the light of the sky picture. 1 is as bright as it is",
                    ),
                    (
                        "warm and cool",
                        &mut look.tint,
                        usual.tint,
                        "A warm sun and cool shadows",
                    ),
                ] {
                    if name == "warm and cool" && render {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.add(egui::Slider::new(value, 0.0..=gpu::Look::MOST).text(name))
                            .on_hover_text(does);
                        if ui.small_button("reset").clicked() {
                            *value = reset;
                        }
                    });
                }
                ui.separator();
                let limits = &mut look.limits;
                let normal = gpu::Limits::default();
                if render {
                    ui.horizontal(|ui| {
                        let slider = egui::Slider::new(&mut limits.bounces, gpu::Limits::BOUNCES);
                        ui.add(slider.text("bounces"))
                            .on_hover_text("How many times light goes on from a surface. Light that is known from before stands in for the rest, so fewer are faster and only less exact");
                        if ui.small_button("reset").clicked() {
                            limits.bounces = normal.bounces;
                        }
                    });
                }
                ui.horizontal(|ui| {
                    let slider = egui::Slider::new(&mut limits.steps, gpu::Limits::STEPS).logarithmic(true);
                    ui.add(slider.text("max steps"))
                        .on_hover_text("How many steps a ray takes before it gives up. With too few, holes and dark spots show where rays skim along surfaces");
                    if ui.small_button("reset").clicked() {
                        limits.steps = normal.steps;
                    }
                });
                ui.horizontal(|ui| {
                    let slider = egui::Slider::new(&mut limits.distance, gpu::Limits::DISTANCES).logarithmic(true);
                    ui.add(slider.text("max distance"))
                        .on_hover_text("How far a ray goes, from the camera and from each surface. What is farther away is not there: the sky shows, and shines in, instead");
                    if ui.small_button("reset").clicked() {
                        limits.distance = normal.distance;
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
                    } else if let Some(sampled) = self.sampled {
                        let clean = if self.cleaned { ", denoised" } else { "" };
                        text = format!("{sampled} of {} samples{clean}, {text}", self.quality.samples);
                    }
                }
                for (what, now) in [("exporting", exporting), ("meshing", meshing)] {
                    if let Some((_, done)) = now {
                        text = format!("{}, {text}", percent(what, done));
                    }
                }
                ui.add(egui::Label::new(egui::RichText::new(text).monospace()).extend());
                if self.flight.is_some() {
                    let speed = self.speed;
                    let text = format!("flying, {speed:.2} units/s. Space: stop");
                    ui.add(egui::Label::new(egui::RichText::new(text).monospace()).extend());
                }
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

    /// Moves the parameter that plays, once the picture of where it was is
    /// finished. Says whether it did.
    fn play(&mut self) -> bool {
        let done = match &self.renderer {
            Some(gpu) if self.view.traced() => gpu.sharp(),
            _ => !self.view.meshed() || !self.mesh_stale && !self.working(),
        };
        let Some((name, last)) = self.playing.as_mut().filter(|_| done) else {
            return false;
        };
        let mut params = self.program.params.iter_mut();
        let Some(p) = params.find(|p| p.name == *name && !p.switch) else {
            self.playing = None;
            return false;
        };
        let now = Instant::now();
        if now - *last < FRAME {
            return false;
        }
        p.value = onward(p.value, span(p), (now - *last).min(STEP));
        *last = now;
        self.moved.clone_from(name);
        true
    }

    /// Starts to fly, or stops.
    fn fly(&mut self, on: bool) {
        let Some(gpu) = &self.renderer else {
            return;
        };
        self.flight = None;
        let mode = if on {
            CursorGrabMode::Locked
        } else {
            CursorGrabMode::None
        };
        match gpu.window.set_cursor_grab(mode) {
            Ok(()) if on => self.flight = Some(fly::Flight::new()),
            Ok(()) => {}
            Err(e) => self.message = Some(format!("The mouse cannot be locked: {e}")),
        }
        gpu.window.set_cursor_visible(self.flight.is_none());
        gpu.window.request_redraw();
    }

    /// Starts the time, the parameter t, if there is one, or stops it.
    fn run_time(&mut self) {
        let plays = self.playing.as_ref().is_some_and(|(name, _)| name == "t");
        if plays {
            self.playing = None;
        } else if self.program.params.iter().any(|p| p.name == "t" && !p.switch) {
            self.playing = Some(("t".into(), Instant::now()));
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

    // The mouse as it moves, also while it is locked.
    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (Some(_), Some(gpu), DeviceEvent::MouseMotion { delta: (x, y) }) =
            (&self.flight, &self.renderer, event)
        {
            self.camera.look(x as f32, y as f32);
            gpu.window.request_redraw();
        }
    }

    // Reload when the file is saved. Polling the modification time needs no
    // file watcher.
    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let now = Instant::now();
        if now - self.last_poll >= POLL {
            self.last_poll = now;
            let current = modified(&self.path);
            let sky = modified(&self.sky.0);
            if (current.is_some() && current != self.modified) || sky != self.sky.1 {
                self.reload(false);
            }
        }
        self.collect(now);
        let mut next = self.last_poll + POLL;
        if self.working() {
            next = next.min(self.last_tick + TICK);
        }
        // While the mesher works, its progress is drawn now and then.
        if let (Some((_, last)), false, Some(gpu)) = (
            &self.playing,
            self.minimized || self.working(),
            &self.renderer,
        ) {
            if now - *last >= FRAME {
                gpu.window.request_redraw();
            } else {
                next = next.min(*last + FRAME);
            }
        }
        events.set_control_flow(ControlFlow::WaitUntil(next));
    }

    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(title(&self.path))
            .with_inner_size(PhysicalSize::new(1280, 720))
            // Stay hidden while the shader compiles, so no blank window shows.
            .with_visible(false);
        #[cfg(windows)]
        let attrs = {
            // The title bar and the taskbar show the icon at different sizes.
            let scale = events.primary_monitor().map_or(1.0, |m| m.scale_factor());
            let icon = |size: f64| {
                let size = (size * scale).round() as u32;
                // build.rs put the icon in the executable as resource 1.
                Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok()
            };
            attrs
                .with_window_icon(icon(16.0))
                .with_taskbar_icon(icon(32.0))
                // drop.rs takes the drops, since winit ignores those of editors.
                .with_drag_and_drop(false)
        };
        let result = events
            .create_window(attrs)
            .map_err(|e| e.to_string())
            .and_then(|window| {
                {
                    let sky = own_sky(&self.path).unwrap_or_else(|e| {
                        eprintln!("{e} (using the stock sky)");
                        self.message = Some(e);
                        None
                    });
                    pollster::block_on(gpu::Renderer::new(Arc::new(window), &self.program, sky))
                }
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
                #[cfg(windows)]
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
        // While it flies, the panels get no keys and no mouse. What comes up goes to them,
        // since it may have gone down before. Tab would move between their controls.
        let kept = match &event {
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.flight.is_some()
                    || event.physical_key == PhysicalKey::Code(KeyCode::Tab)
                        && !self.gui.wants_keyboard_input()
            }
            WindowEvent::MouseInput { state, .. } => {
                self.flight.is_some() && *state == ElementState::Pressed
            }
            WindowEvent::CursorMoved { .. } | WindowEvent::MouseWheel { .. } => {
                self.flight.is_some()
            }
            _ => false,
        };
        let consumed = !kept && {
            let seen = input.on_window_event(&gpu.window, &event);
            if seen.repaint {
                gpu.window.request_redraw();
            }
            seen.consumed
        };
        if kept {
            gpu.window.request_redraw();
        }
        if let (Some(flight), WindowEvent::KeyboardInput { event, .. }) = (&mut self.flight, &event)
        {
            if let PhysicalKey::Code(key) = event.physical_key {
                if flight.key(key, event.state == ElementState::Pressed) {
                    return;
                }
            }
        }
        match event {
            WindowEvent::CloseRequested => events.exit(),
            // Where drop.rs does not take the drops.
            WindowEvent::DroppedFile(path) => self.open(path),
            WindowEvent::Resized(size) => {
                self.minimized = size.width == 0 || size.height == 0;
                gpu.resize(size);
            }
            // Another window has the mouse now.
            WindowEvent::Focused(false) if self.flight.is_some() => self.fly(false),
            WindowEvent::MouseWheel { delta, .. } if self.flight.is_some() => {
                let notches = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(by) => by.y as f32 / 50.0,
                };
                self.speed = fly::faster(self.speed, notches);
            }
            // Keys that a text box in the panel used are not shortcuts.
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat && !consumed =>
            {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Escape) if self.flight.is_some() => self.fly(false),
                    PhysicalKey::Code(KeyCode::Escape) => events.exit(),
                    PhysicalKey::Code(KeyCode::Space) => self.fly(self.flight.is_none()),
                    PhysicalKey::Code(KeyCode::Enter | KeyCode::NumpadEnter) => self.run_time(),
                    PhysicalKey::Code(KeyCode::Tab) => {
                        self.view = match self.view {
                            gpu::View::Render => gpu::View::Fast,
                            _ => gpu::View::Render,
                        }
                    }
                    PhysicalKey::Code(KeyCode::KeyB) => {
                        self.view = match self.view {
                            gpu::View::Boxes => gpu::View::Fast,
                            _ => gpu::View::Boxes,
                        }
                    }
                    PhysicalKey::Code(KeyCode::KeyM) => {
                        self.view = match self.view {
                            gpu::View::Mesh => gpu::View::Fast,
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
                let played = self.play();
                if let Some(flight) = &mut self.flight {
                    flight.go(&mut self.camera, self.speed);
                }
                let mut output = ctx.run(raw, |ctx| asked = self.panel(ctx));
                if let Some(flight) = &self.flight {
                    output.platform_output.cursor_icon = egui::CursorIcon::None;
                    if let (true, Some(gpu)) = (flight.moves(), &self.renderer) {
                        gpu.window.request_redraw();
                    }
                }
                asked.refresh |= played;
                let (Some(gpu), Some(input)) = (self.renderer.as_mut(), self.input.as_mut()) else {
                    return;
                };
                input.handle_platform_output(&gpu.window, output.platform_output);
                if asked.refresh {
                    // The records hold the values, so encode again.
                    let began = Instant::now();
                    match self.program.refresh() {
                        Ok(()) => {
                            gpu.replace_program(&self.program);
                            self.message = None;
                            self.mesh_stale = true;
                        }
                        Err(e) => {
                            self.message = Some(format!("{e}. The last valid shape stays."));
                            self.playing = None;
                        }
                    }
                    self.paces.insert(self.moved.clone(), began.elapsed());
                }
                // The same goes for the boxes. While a slider moves, the values
                // are not those of the program yet.
                if self.view == gpu::View::Boxes
                    && self.program.outlines.is_empty()
                    && self.program.bound.is_some()
                    && !self.unapplied
                {
                    match self.program.outline() {
                        // The panel has shown a slider without them.
                        Ok(()) => gpu.window.request_redraw(),
                        Err(e) => self.message = Some(e),
                    }
                }
                // The same goes for the lamps and the glass.
                if self.view == gpu::View::Render && !self.unapplied {
                    if let Err(e) = self.program.light() {
                        self.message = Some(e);
                    }
                }
                // Mesh when the mesh is looked at, not before. That goes on
                // in the background, and `collect` gets what it came to.
                if self.mesh_stale && self.view.meshed() {
                    self.mesh_stale = false;
                    gpu.show_meshes(&self.program, self.resolution, self.bake_resolution);
                }
                if asked.export {
                    self.exported = None;
                    gpu.export(
                        &self.program,
                        self.resolution,
                        self.bake_resolution,
                        self.path.with_extension("glb"),
                        self.keep_images,
                    );
                }
                let again = output.viewport_output.values();
                if asked.refresh
                    || asked.export
                    || again.into_iter().any(|v| v.repaint_delay.is_zero())
                {
                    gpu.window.request_redraw();
                }
                let shapes = ctx.tessellate(output.shapes, output.pixels_per_point);
                let depth = self.box_depth.unwrap_or(self.program.clear_depth());
                gpu.update(
                    &self.program,
                    self.view,
                    &self.camera,
                    self.look,
                    depth,
                    self.quality,
                );
                match gpu.denoise() {
                    // Another frame shows it when it is there.
                    Ok(true) => gpu.window.request_redraw(),
                    Ok(false) => {}
                    Err(e) => {
                        self.message = Some(e);
                        (self.quality.denoise, self.can_denoise) = (false, false);
                    }
                }
                self.cleaned = gpu.cleaned();
                let drawn = gpu.draw(
                    self.view,
                    &shapes,
                    &output.textures_delta,
                    output.pixels_per_point,
                );
                self.divisor = gpu.divisor();
                self.refined = gpu.refined();
                self.sampled = gpu.sampled();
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

/// Whether the program can follow a slider while it is dragged: if it took a
/// short time the last time, or if a try cannot take long.
fn keeps_up(pace: Option<&Duration>, records: usize) -> bool {
    const LIVE: Duration = Duration::from_millis(150);
    const SMALL: usize = 2_000_000;
    pace.map_or(records < SMALL, |pace| *pace < LIVE)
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

/// Reads the value of --size. Four views need an even number of pixels.
fn size_from(given: &str) -> Result<[u32; 2], String> {
    let side = |n: &str| {
        n.parse()
            .ok()
            .filter(|n: &u32| (16..=8192).contains(n) && n.is_multiple_of(2))
    };
    given
        .split_once('x')
        .and_then(|(wide, high)| Some([side(wide)?, side(high)?]))
        .ok_or_else(|| {
            format!("--size needs two even numbers from 16 to 8192, as in 1280x720, not '{given}'")
        })
}

/// Reads name=value.
fn setting(pair: &str) -> Result<slime::Parameter, String> {
    let (name, value) = pair.split_once('=').ok_or("--set needs name=value")?;
    let (value, switch) = match value {
        "true" => (1.0, true),
        "false" => (0.0, true),
        _ => match value.parse::<f32>() {
            Ok(x) if x.is_finite() => (x, false),
            _ => {
                return Err(format!(
                    "--set {name}: '{value}' is not a number, true or false"
                ))
            }
        },
    };
    Ok(slime::Parameter {
        name: name.to_owned(),
        value,
        default: value,
        switch,
        range: None,
    })
}

/// One picture of many: a line of the file that --frames names.
#[derive(Debug, Default)]
struct Shot {
    /// Where the line is, from 1.
    line: usize,
    position: Option<[f32; 3]>,
    target: Option<[f32; 3]>,
    chosen: Vec<slime::Parameter>,
}

/// Reads a picture from each line, which has the options of the command line
/// that differ from picture to picture. Empty lines and those after a # are
/// left out.
fn shots(text: &str) -> Result<Vec<Shot>, String> {
    let mut all = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let mut words = line.split_whitespace();
        let mut shot = Shot {
            line: i + 1,
            ..Default::default()
        };
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        while let Some(option) = words.next() {
            let mut given = || words.next().ok_or(format!("{option} needs a value"));
            let read = match option {
                "--camera-position" => given()
                    .and_then(|v| point_from(option, v))
                    .map(|p| shot.position = Some(p)),
                "--camera-target" => given()
                    .and_then(|v| point_from(option, v))
                    .map(|p| shot.target = Some(p)),
                "--set" => given().and_then(setting).map(|p| shot.chosen.push(p)),
                _ => Err(format!(
                    "'{option}' is not --camera-position, --camera-target or --set"
                )),
            };
            read.map_err(|e| format!("line {}: {e}", i + 1))?;
        }
        all.push(shot);
    }
    if all.is_empty() {
        return Err("there are no pictures in it".into());
    }
    Ok(all)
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

/// The number after an option, if it is one in this range.
fn within<T>(
    option: &str,
    given: Option<std::ffi::OsString>,
    range: std::ops::RangeInclusive<T>,
) -> Result<T, String>
where
    T: std::str::FromStr + PartialOrd + std::fmt::Display,
{
    given
        .and_then(|given| given.to_string_lossy().parse().ok())
        .filter(|number| range.contains(number))
        .ok_or(format!(
            "{option} needs a number from {} to {}",
            range.start(),
            range.end()
        ))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let started = Instant::now();
    let mut dump = false;
    let mut boxes = None;
    let mut margin = None;
    let mut measure = false;
    let mut save_baseline = false;
    let mut bounds = false;
    let mut box_depth = None;
    let mut look = gpu::Look::default();
    let mut as_mesh = None;
    let mut overlay = gpu::Overlay::None;
    let mut render = None;
    let mut frames = None;
    let mut size = None;
    let mut samples = None;
    let mut denoise = false;
    let mut position = None;
    let mut target = None;
    let mut export_to = None;
    let mut resolution = RESOLUTION;
    let mut bake_resolution = BAKE_RESOLUTION;
    let mut keep_images = false;
    let mut path = None;
    let mut shape = None;
    let mut chosen = Vec::new();
    let mut args = std::env::args_os().skip(1).peekable();
    while let Some(arg) = args.next() {
        if arg == "--dump" {
            dump = true;
        } else if let Some(&option) = MEASURES.iter().find(|option| arg == **option) {
            // The names can be left out, so what follows may be the file.
            let names = args.next_if(|next| {
                let next = next.to_string_lossy();
                !next.starts_with("--") && !next.to_lowercase().ends_with(".slime")
            });
            let names = names.unwrap_or_default().to_string_lossy().into_owned();
            if let Some((other, _)) = boxes.replace((option, names)) {
                return Err(format!("{option} does not go with {other}").into());
            }
        } else if arg == "--margin" {
            margin = Some(within("--margin", args.next(), 0.001..=1000.0)?);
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
            look.sky = true;
        } else if arg == "--uv" {
            overlay = gpu::Overlay::Uv;
        } else if arg == "--keep-images" {
            keep_images = true;
        } else if arg == "--no-cull" {
            slime::CULL.store(false, std::sync::atomic::Ordering::Relaxed);
        } else if arg == "--set" {
            let pair = args.next().ok_or("--set needs name=value")?;
            chosen.push(setting(&pair.to_string_lossy())?);
        } else if arg == "--frames" {
            let list = args.next().ok_or("--frames needs a file")?;
            frames = Some(PathBuf::from(list));
        } else if arg == "--size" {
            let given = args.next().ok_or("--size needs a width and a height")?;
            size = Some(size_from(&given.to_string_lossy())?);
        } else if arg == "--denoise" {
            denoise = true;
        } else if arg == "--samples" {
            let given = args.next().ok_or("--samples needs a number")?;
            let number = given.to_string_lossy().parse().ok();
            samples = Some(
                number
                    .filter(|n: &u32| (1..=65536).contains(n))
                    .ok_or("--samples needs a whole number from 1 to 65536")?,
            );
        } else if arg == "--gpu-share" {
            gpu::share(within("--gpu-share", args.next(), 5..=100)?);
        } else if arg == "--bounces" {
            look.limits.bounces = within("--bounces", args.next(), gpu::Limits::BOUNCES)?;
        } else if arg == "--max-steps" {
            look.limits.steps = within("--max-steps", args.next(), gpu::Limits::STEPS)?;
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
        } else if let Some((option, value, range)) = [
            ("--light-azimuth", &mut look.azimuth, gpu::Look::AZIMUTHS),
            ("--light-altitude", &mut look.altitude, gpu::Look::ALTITUDES),
        ]
        .into_iter()
        .find(|(option, ..)| arg == *option)
        {
            *value = Some(within(option, args.next(), range)?);
        } else if let Some((option, value, range)) = [
            ("--sky-light", &mut look.ambient, 0.0..=gpu::Look::MOST),
            ("--warm-cool", &mut look.tint, 0.0..=gpu::Look::MOST),
            (
                "--contact-shadows",
                &mut look.darkness,
                0.0..=gpu::Look::MOST,
            ),
            ("--light", &mut look.strength, 0.0..=gpu::Look::MOST),
            ("--light-size", &mut look.size, gpu::Look::SIZES),
            (
                "--max-distance",
                &mut look.limits.distance,
                gpu::Limits::DISTANCES,
            ),
        ]
        .into_iter()
        .find(|(option, ..)| arg == *option)
        {
            *value = within(option, args.next(), range)?;
            look.contact_shadows |= option == "--contact-shadows";
        } else if arg == "--help" || arg == "-h" {
            println!(
                "slime [--dump] [--boxes [names]] [--overlaps [names]] [--floaters [names]] [--margin x] [--render out.png [--frames list.txt] [--size WxH] [--samples n [--denoise]] [--gpu-share percent] [--bounds [--box-depth n]] [--uv] [--sky] [--contact-shadows x] [--light x] [--light-azimuth x] [--light-altitude x] [--light-size x] [--bounces n] [--max-steps n] [--max-distance x] [--sky-light x] [--warm-cool x] [--mesh] [--wireframe] [--camera-position x,y,z]\n      \
                 [--camera-target x,y,z]] [--export out.glb] [--resolution n] [--bake-resolution n] [--keep-images] [--shape name] [--set name=value]... [--no-cull]\n      \
                 [file.slime]\n\
                 slime --benchmark [--save-baseline]\n  \
                 --dump    Print bytecode and exit without opening a window.\n  \
                 --boxes   Print the boxes of the parts that these functions make, as in oven,bakery/lamp, and how they lie\n            \
                 to each other. Without names, the boxes of every part. Exit without opening a window.\n  \
                 --overlaps  Print which of these parts are inside each other, how deep and where, by their shapes and\n            \
                 not their boxes. Without names, compare every function that adds a shape of its own.\n  \
                 --floaters  Print which of these parts touch nothing, how far the nearest other thing is and what it is.\n            \
                 There is a floor at the lowest point of the model, which counts as a thing.\n  \
                 --margin  Leave out overlaps that are no deeper, or gaps that are no wider, in units of the scene.\n            \
                 0.001 for --overlaps and 0.002 for --floaters unless given.\n  \
                 --render  Write four views of the model to a PNG and exit without opening a window.\n  \
                 --frames  Render many views into the folder that --render names, as 0000.png and so on: one for each line\n            \
                 of this file. A line has --camera-position, --camera-target and --set, as here. What it leaves\n            \
                 out is as the command line has it.\n  \
                 --size    How many pixels wide and high a rendered picture is, as in 1280x720. 768x768 unless given.\n  \
                 --samples  Follow light through the model, with so many random paths for each pixel, so that lamps light\n            \
                 what is around them. 16 is a rough preview, and 256 or more a clean picture.\n  \
                 --denoise  Take the noise out of that picture, so that 32 samples or so are enough. Needs Open Image\n            \
                 Denoise, which scripts/get-oidn.ps1 downloads.\n  \
                 --gpu-share  Rest between the tiles of rendered pictures, so that they keep the GPU for at most this many\n            \
                 percent of the time and the screen does not freeze. 100 unless given.\n  \
                 --bounds  Draw the bounding boxes of the model and of every union instead of the surface.\n  \
                 --box-depth  Show the boxes of unions nested this deeply. As many levels as fit in 5000 boxes unless given.\n  \
                 --uv      Draw a checkerboard of the texture coordinates in the rendered views, instead of the materials.\n  \
                 --sky     Show the sky behind the model in the rendered views, instead of black.\n  \
                 --contact-shadows  Darken the rendered views where something near keeps the light away: 1 is normal, and 3 the most.\n  \
                 --light   How strong the light from one direction is. It casts shadows with --samples. 1 unless given, and 3 the most.\n  \
                 --light-azimuth, --light-altitude, --light-size  Where that light stands, in degrees around the Y axis and above the\n            \
                 horizon, and how wide it is. At the brightest place of the sky picture, and 5 wide, unless given. Size 0 makes hard shadows.\n  \
                 --sky-light, --warm-cool  How the surface is shaded, each from 0, the plain look, to 3:\n            \
                 light from the sky, and a warm sun with cool shadows.\n  \
                 --bounces, --max-steps, --max-distance  Where rays give up: how many times a path of --samples goes on from\n            \
                 a surface, 2 unless given, and for every ray its steps, 512 unless given, and how far it goes, 1000 unless given.\n  \
                 --mesh    Render the mesh of the model, at --resolution, instead of tracing its surface.\n  \
                 --wireframe  Render the edges of that mesh.\n  \
                 --camera-position  Render one view from this position instead of four. 0,0,-5 unless given.\n  \
                 --camera-target    Render one view that looks at this point. The origin unless given.\n  \
                 --export  Mesh the model, write it as binary glTF and exit without opening a window.\n  \
                 --resolution  Cells along the model's longest side when meshing. 96 unless given.\n  \
                 --bake-resolution  Longest side of the texture that --mesh and --export bake into. 2048 unless given.\n  \
                 --keep-images  Export the images of the materials at full size, tiling, and bake only the occlusion.\n  \
                 --shape   Draw the function with this name. Without it, the function named as the file is, with - for each _.\n  \
                 --set     Give a parameter of that function a number, true or false. Repeat it for more parameters.\n  \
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
    if margin.is_some() && !matches!(boxes, Some(("--overlaps" | "--floaters", _))) {
        return Err("--margin needs --overlaps or --floaters".into());
    }
    if let Some((option, names)) = boxes {
        if dump || render.is_some() || export_to.is_some() {
            return Err(format!("{option} does not go with --dump, --render or --export").into());
        }
        let source =
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let folder = path.parent().unwrap_or(std::path::Path::new(""));
        let name = shape.unwrap_or_else(|| entry(&path));
        let found = match option {
            "--overlaps" => slime::overlaps(&source, &name, &chosen, folder, &names, margin),
            "--floaters" => slime::floaters(&source, &name, &chosen, folder, &names, margin),
            _ => slime::boxes(&source, &name, &chosen, folder, &names),
        };
        let found = found.map_err(|e| format!("{}: {e}", path.display()))?;
        std::io::stdout().lock().write_all(found.as_bytes())?;
        return Ok(());
    }
    let mut program = load(&path, shape.as_deref(), &chosen)?;
    slime::known(&program.entry, &program.params, &chosen)?;
    if (position.is_some() || target.is_some()) && render.is_none() {
        return Err("--camera-position and --camera-target need --render".into());
    }
    if overlay != gpu::Overlay::None && render.is_none() {
        return Err("--uv needs --render".into());
    }
    if frames.is_some() && render.is_none() {
        return Err("--frames needs --render and a folder".into());
    }
    if size.is_some() && render.is_none() {
        return Err("--size needs --render".into());
    }
    if denoise && samples.is_none() {
        return Err("--denoise needs --samples".into());
    }
    if samples.is_some() {
        if render.is_none() {
            return Err("--samples needs --render".into());
        }
        if as_mesh.is_some() || bounds || overlay != gpu::Overlay::None {
            return Err("--samples does not go with --mesh, --wireframe, --bounds or --uv".into());
        }
    }
    let camera = aim(position, target)?;
    if !dump && !program.missing.is_empty() {
        eprintln!("not there, so green: {}", program.missing.join(", "));
    }
    if let Some(out) = render {
        let mut studio = pollster::block_on(gpu::Studio::new(own_sky(&path)?.as_ref()))?;
        let draw = |studio: &mut gpu::Studio, program: &mut slime::Program, camera| {
            if bounds {
                program.outline()?;
            }
            if samples.is_some() {
                program.light()?;
            }
            gpu::render(
                studio,
                program,
                size.unwrap_or([768; 2]),
                bounds.then(|| box_depth.unwrap_or(program.clear_depth())),
                overlay,
                look,
                camera,
                as_mesh.map(|wire| gpu::MeshView {
                    resolution,
                    side: bake_resolution,
                    wire,
                }),
                samples.map(|samples| gpu::Quality { samples, denoise }),
            )
        };
        if let Some(list) = frames {
            let named = |e: String| format!("{}: {e}", list.display());
            let text = std::fs::read_to_string(&list).map_err(|e| named(e.to_string()))?;
            let shots = shots(&text).map_err(named)?;
            // All mistakes come out before the first picture is drawn.
            let mut cameras = Vec::new();
            for shot in &shots {
                let camera = aim(shot.position.or(position), shot.target.or(target));
                slime::known(&program.entry, &program.params, &shot.chosen)
                    .and(camera)
                    .map(|camera| cameras.push(camera))
                    .map_err(|e| named(format!("line {}: {e}", shot.line)))?;
            }
            std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
            let usual: Vec<f32> = program.params.iter().map(|p| p.value).collect();
            studio.load(&program)?;
            for (i, (shot, camera)) in shots.iter().zip(cameras).enumerate() {
                let began = Instant::now();
                // What a line does not set is as the command line has it.
                let mut changed = false;
                for (p, usual) in program.params.iter_mut().zip(&usual) {
                    let set = shot.chosen.iter().rev().find(|set| set.name == p.name);
                    let value = set.map_or(*usual, |set| set.value);
                    changed |= p.value != value;
                    p.value = value;
                }
                if changed {
                    program
                        .refresh()
                        .map_err(|e| named(format!("line {}: {e}", shot.line)))?;
                    studio.load(&program)?;
                }
                let image = draw(&mut studio, &mut program, camera)?;
                let file = out.join(format!("{i:04}.png"));
                png::write(&file, image.width, image.height, &image.rgb)
                    .map_err(|e| format!("{}: {e}", file.display()))?;
                println!(
                    "{}: {} of {} in {:.0?}",
                    file.display(),
                    i + 1,
                    shots.len(),
                    began.elapsed()
                );
            }
            println!("rendered in {:.0?}", started.elapsed());
            return Ok(());
        }
        studio.load(&program)?;
        let image = draw(&mut studio, &mut program, camera)?;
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
    let usual = gpu::Look::for_window();
    let can_denoise = gpu::denoise::library().is_some();
    let mut app = App {
        #[cfg(windows)]
        dropped: events.create_proxy(),
        program,
        renderer: None,
        input: None,
        gui: gui(),
        camera: gpu::Camera::default(),
        unfocused: true,
        flight: None,
        speed: 4.0,
        message: None,
        playing: None,
        frame_time: Duration::ZERO,
        divisor: 1,
        refined: None,
        sampled: None,
        quality: gpu::Quality {
            denoise: can_denoise,
            ..Default::default()
        },
        cleaned: false,
        can_denoise,
        view: gpu::View::Fast,
        box_depth: None,
        // Limits alone do not make the look plain.
        look: if look
            == (gpu::Look {
                limits: look.limits,
                ..Default::default()
            }) {
            gpu::Look {
                limits: look.limits,
                ..usual
            }
        } else {
            gpu::Look { sky: true, ..look }
        },
        sky: (sky_beside(&path), modified(&sky_beside(&path))),
        unapplied: false,
        moved: String::new(),
        paces: HashMap::new(),
        resolution,
        mesh_stale: true,
        bake_resolution,
        baked: None,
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
    app.focus();
    events.run_app(&mut app)?;
    if let Some(e) = app.error {
        return Err(e.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_plays_from_one_end_to_the_other_and_again() {
        let step = |value| onward(value, 2.0..=4.0, Duration::from_millis(750));
        let mut value = 3.0;
        let seen = [(); 5].map(|()| {
            value = step(value);
            value
        });
        assert_eq!(seen, [3.75, 4.0, 2.0, 2.75, 3.5]);
        // One that was typed in beside the slider comes back to it.
        assert_eq!((step(-7.0), step(9.0)), (2.0, 2.0));
    }

    #[test]
    fn a_click_turns_a_boolean_over() {
        let source = "(defn myshape [[open :default true]] (paint (material) (if open (sphere) (box))))";
        let mut program = slime::encode_with(source, "myshape", &[], "".as_ref()).unwrap();
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>, p: &mut slime::Parameter| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut found = None;
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| found = Some(adjust(ui, p)));
            });
            found.unwrap()
        };
        let p = &mut program.params[0];
        let pos = frame(vec![], p).rect.center();
        for on in [0.0, 1.0] {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(vec![egui::Event::PointerMoved(pos), button(true)], p);
            assert!(frame(vec![button(false)], p).changed());
            assert_eq!(p.value, on);
        }
    }

    #[test]
    fn a_line_is_a_picture() {
        let text =
            "# a sip\n\n--camera-position 1,2,3 --set t=0.5 --set size=2\n--camera-target 0,1,0\n";
        let all = shots(text).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].line, all[1].line), (3, 4));
        assert_eq!(all[0].position, Some([1.0, 2.0, 3.0]));
        assert_eq!(all[0].target, None);
        let chosen = all[0].chosen.iter().map(|p| (p.name.as_str(), p.value));
        assert_eq!(chosen.collect::<Vec<_>>(), [("t", 0.5), ("size", 2.0)]);
        assert_eq!(all[1].target, Some([0.0, 1.0, 0.0]));
        assert!(all[1].chosen.is_empty());
        for (wrong, why) in [
            ("# nothing", "no pictures"),
            ("--set t=0\n--set t", "line 2: --set needs"),
            ("--set t=yes", "not a number, true or false"),
            ("--camera-position 1,2", "line 1: --camera-position"),
            ("--camera-target", "needs a value"),
            ("--light 1", "'--light' is not"),
        ] {
            let error = shots(wrong).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
    }

    #[test]
    fn a_slow_slider_waits_for_the_button() {
        let took = Duration::from_millis;
        assert!(keeps_up(Some(&took(70)), 1_300_000));
        assert!(!keeps_up(Some(&took(650)), 1_300_000));
        // Nobody knows yet how long it takes.
        assert!(keeps_up(None, 1_300_000));
        assert!(!keeps_up(None, 11_700_000));
    }

    #[test]
    fn a_size_is_two_even_numbers() {
        assert_eq!(size_from("1280x720"), Ok([1280, 720]));
        for wrong in ["1280", "1280x", "1281x720", "0x0", "9000x100", "1280 x 720"] {
            assert!(size_from(wrong).is_err(), "{wrong}");
        }
    }
}

mod gpu;
mod slime;

use std::{io::Write, path::PathBuf, sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    dpi::PhysicalSize,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Window, WindowId},
};

struct App {
    path: PathBuf,
    program: slime::Program,
    renderer: Option<gpu::Renderer>,
    angle: f32,
    selected: usize,
    zoom: f32,
    last_tick: Instant,
    paused: bool,
    minimized: bool,
    error: Option<String>,
}

fn controls(program: &slime::Program) -> impl Iterator<Item = usize> + '_ {
    program
        .runtime
        .params
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.animated)
        .map(|(i, _)| i)
}

fn title(gpu: &gpu::Renderer, program: &slime::Program, path: &std::path::Path, selected: usize) {
    let file = path.file_stem().unwrap_or_default().to_string_lossy();
    let control = controls(program)
        .nth(selected)
        .map(|i| {
            let p = &program.runtime.params[i];
            format!(
                "{} = {:.3}   Tab select   Left/Right adjust   |   ",
                p.name, p.value
            )
        })
        .unwrap_or_default();
    gpu.window.set_title(&format!(
        "Slime  |  {file}  |  {control}Up/Down zoom   Space pause   R reload   Esc quit"
    ));
}

fn load(path: &std::path::Path) -> Result<slime::Program, String> {
    let source = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let program = slime::compile(&source).map_err(|e| format!("{}: {e}", path.display()))?;
    write!(std::io::stdout().lock(), "{}: {program}", path.display()).map_err(|e| e.to_string())?;
    Ok(program)
}

impl ApplicationHandler for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.renderer.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Slime  |  DX12  |  Space pause   R reload   Esc quit")
            .with_inner_size(PhysicalSize::new(1280, 512));
        let result = events
            .create_window(attrs)
            .map_err(|e| e.to_string())
            .and_then(|window| {
                pollster::block_on(gpu::Renderer::new(Arc::new(window), &self.program))
                    .map_err(|e| e.to_string())
            });
        match result {
            Ok(renderer) => {
                self.last_tick = Instant::now();
                title(&renderer, &self.program, &self.path, self.selected);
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
        let Some(gpu) = self.renderer.as_mut() else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::Resized(size) => {
                self.minimized = size.width == 0 || size.height == 0;
                gpu.resize(size);
                self.last_tick = Instant::now();
                gpu.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.physical_key {
                    PhysicalKey::Code(KeyCode::Escape) => events.exit(),
                    PhysicalKey::Code(KeyCode::Space) if !event.repeat => {
                        self.paused = !self.paused;
                        self.last_tick = Instant::now();
                        gpu.window.request_redraw();
                    }
                    PhysicalKey::Code(KeyCode::Tab) if !event.repeat => {
                        self.selected =
                            (self.selected + 1) % controls(&self.program).count().max(1);
                        title(gpu, &self.program, &self.path, self.selected);
                    }
                    PhysicalKey::Code(
                        key @ (KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::Home),
                    ) => {
                        let selected = controls(&self.program).nth(self.selected);
                        if let Some(j) = selected {
                            let p = &mut self.program.runtime.params[j];
                            if key == KeyCode::Home {
                                p.value = p.default
                            } else {
                                p.adjust(if key == KeyCode::ArrowRight {
                                    1.0
                                } else {
                                    -1.0
                                })
                            }
                            title(gpu, &self.program, &self.path, self.selected);
                            gpu.window.request_redraw();
                        }
                    }
                    PhysicalKey::Code(key @ (KeyCode::ArrowUp | KeyCode::ArrowDown)) => {
                        self.zoom = (self.zoom
                            * if key == KeyCode::ArrowUp {
                                1.1
                            } else {
                                1.0 / 1.1
                            })
                        .clamp(0.01, 100.0);
                        gpu.window.request_redraw();
                    }
                    PhysicalKey::Code(KeyCode::KeyR) if !event.repeat => match load(&self.path) {
                        Ok(program) => {
                            gpu.replace_program(&program);
                            self.program = program;
                            self.selected = 0;
                            self.zoom = 1.0;
                            title(gpu, &self.program, &self.path, self.selected);
                            gpu.window.request_redraw();
                        }
                        Err(e) => eprintln!("{e} (keeping previous program)"),
                    },
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested if !self.minimized => {
                let now = Instant::now();
                if !self.paused {
                    self.angle = (self.angle + 0.55 * (now - self.last_tick).as_secs_f32())
                        % std::f32::consts::TAU;
                }
                self.last_tick = now;
                if let Err(e) = gpu.update(&self.program, self.angle, self.zoom) {
                    eprintln!("{e} (paused, adjust parameters or reload)");
                    self.paused = true;
                    return;
                }
                match gpu.draw() {
                    Ok(()) => {}
                    Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                        gpu.resize(gpu.window.inner_size());
                        gpu.window.request_redraw();
                    }
                    Err(wgpu::SurfaceError::Timeout) => gpu.window.request_redraw(),
                    Err(e) => {
                        self.error = Some(e.to_string());
                        events.exit();
                        return;
                    }
                }
                if !self.paused {
                    gpu.window.request_redraw();
                }
            }
            _ => {}
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut dump = false;
    let mut path = None;
    for arg in std::env::args_os().skip(1) {
        if arg == "--dump" {
            dump = true;
        } else if arg == "--help" || arg == "-h" {
            println!("slime [--dump] [file.slime]\n  --dump  Print bytecode and exit without opening a window.");
            return Ok(());
        } else if path.replace(PathBuf::from(arg)).is_some() {
            return Err("Expected one .slime file".into());
        }
    }
    let path =
        path.unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("gallery.slime"));
    let program = load(&path)?;
    if dump {
        return Ok(());
    }
    let mut app = App {
        selected: 0,
        zoom: 1.0,
        program,
        path,
        renderer: None,
        angle: 0.55,
        last_tick: Instant::now(),
        paused: false,
        minimized: false,
        error: None,
    };
    EventLoop::new()?.run_app(&mut app)?;
    if let Some(e) = app.error {
        return Err(e.into());
    }
    Ok(())
}

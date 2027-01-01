//! Takes the noise out of a picture of the render mode with Intel's Open Image
//! Denoise, a trained network. It is a library of its own that scripts/get-oidn.ps1
//! downloads. Slime runs without it, and loads it when it is first needed.
use super::*;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

#[cfg(windows)]
const FILE: &str = "OpenImageDenoise.dll";
/// It looks for the libraries that it needs in `../lib`, so the folder has to have that name.
#[cfg(not(windows))]
const FILE: &str = "lib/libOpenImageDenoise.so";

/// Where the library is, if it is there: in a folder `oidn` beside the program,
/// or up to two folders above, which is the project's when cargo built it.
pub fn library() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    let mut folders = program.ancestors().skip(1).take(3);
    folders.find_map(|folder| Some(folder.join("oidn").join(FILE)).filter(|file| file.is_file()))
}

/// The light, the colour of the surface and its normal, one after the other.
const NUMBERS: usize = 9;

/// A picture of the render mode, as light and not yet as the screen shows it.
pub(super) struct Noisy {
    pub size: [u32; 2],
    pub pixels: Vec<[f32; NUMBERS]>,
}

/// The same without noise: red, green, blue and nothing, as half floats.
pub(super) struct Clean {
    size: [u32; 2],
    pixels: Vec<u8>,
}

type Handle = *mut c_void;

/// The functions of the library that are used here, as its oidn.h has them.
struct Calls {
    new_device: unsafe extern "C" fn(c_int) -> Handle,
    commit_device: unsafe extern "C" fn(Handle),
    device_error: unsafe extern "C" fn(Handle, *mut *const c_char) -> c_int,
    new_buffer: unsafe extern "C" fn(Handle, usize) -> Handle,
    write_buffer: unsafe extern "C" fn(Handle, usize, usize, *const c_void),
    read_buffer: unsafe extern "C" fn(Handle, usize, usize, *mut c_void),
    release_buffer: unsafe extern "C" fn(Handle),
    new_filter: unsafe extern "C" fn(Handle, *const c_char) -> Handle,
    #[allow(clippy::type_complexity)]
    set_image: unsafe extern "C" fn(
        Handle,
        *const c_char,
        Handle,
        c_int,
        usize,
        usize,
        usize,
        usize,
        usize,
    ),
    set_bool: unsafe extern "C" fn(Handle, *const c_char, bool),
    commit_filter: unsafe extern "C" fn(Handle),
    execute: unsafe extern "C" fn(Handle),
    release_filter: unsafe extern "C" fn(Handle),
}

/// The library, ready to work on the fastest device it finds.
pub(super) struct Filter {
    calls: Calls,
    device: Handle,
}

impl Filter {
    pub fn load() -> Result<Self, String> {
        let file = library().ok_or("Open Image Denoise is not there. scripts/get-oidn.ps1 downloads it")?;
        let named = |e: libloading::Error| format!("{}: {e}", file.display());
        // SAFETY: the types in Calls are those of the library's header, which
        // stay the same within a major version. It is never unloaded, since its
        // threads can outlive a use of it.
        unsafe {
            // It finds the libraries beside it only when told to look there.
            #[cfg(windows)]
            let library: libloading::Library = {
                use libloading::os::windows::{Library, LOAD_WITH_ALTERED_SEARCH_PATH};
                let library = Library::load_with_flags(&file, LOAD_WITH_ALTERED_SEARCH_PATH);
                library.map_err(named)?.into()
            };
            #[cfg(not(windows))]
            let library = libloading::Library::new(&file).map_err(named)?;
            let library: &'static _ = Box::leak(Box::new(library));
            macro_rules! call {
                ($name:literal) => {
                    *library.get(concat!($name, "\0").as_bytes()).map_err(named)?
                };
            }
            let calls = Calls {
                new_device: call!("oidnNewDevice"),
                commit_device: call!("oidnCommitDevice"),
                device_error: call!("oidnGetDeviceError"),
                new_buffer: call!("oidnNewBuffer"),
                write_buffer: call!("oidnWriteBuffer"),
                read_buffer: call!("oidnReadBuffer"),
                release_buffer: call!("oidnReleaseBuffer"),
                new_filter: call!("oidnNewFilter"),
                set_image: call!("oidnSetFilterImage"),
                set_bool: call!("oidnSetFilterBool"),
                commit_filter: call!("oidnCommitFilter"),
                execute: call!("oidnExecuteFilter"),
                release_filter: call!("oidnReleaseFilter"),
            };
            // 0 is whichever device is the fastest.
            let device = (calls.new_device)(0);
            if !device.is_null() {
                (calls.commit_device)(device);
            }
            let filter = Self { calls, device };
            filter.error()?;
            Ok(filter)
        }
    }

    /// What went wrong since the last time, if anything did.
    fn error(&self) -> Result<(), String> {
        let mut message = std::ptr::null();
        // SAFETY: the message stays there until the next call on this thread.
        unsafe {
            if (self.calls.device_error)(self.device, &mut message) == 0 && !self.device.is_null() {
                return Ok(());
            }
            let message = if message.is_null() {
                "no device".into()
            } else {
                CStr::from_ptr(message).to_string_lossy()
            };
            Err(format!("Open Image Denoise: {message}"))
        }
    }

    pub fn clean(&self, noisy: &Noisy) -> Result<Clean, String> {
        const FLOAT3: c_int = 3;
        const HALF3: c_int = 259;
        const HALVES: usize = 8;
        let calls = &self.calls;
        let [width, height] = noisy.size.map(|side| side as usize);
        if width * height != noisy.pixels.len() {
            return Err("Open Image Denoise: a picture of the wrong size".into());
        }
        let given: &[u8] = bytemuck::cast_slice(&noisy.pixels);
        let mut pixels = vec![0u8; width * height * HALVES];
        // SAFETY: both buffers have room for every pixel at the strides given,
        // and are released after the filter that uses them.
        unsafe {
            let from = (calls.new_buffer)(self.device, given.len());
            let to = (calls.new_buffer)(self.device, pixels.len());
            let filter = (calls.new_filter)(self.device, c"RT".as_ptr());
            let mut done = self.error();
            if done.is_ok() {
                (calls.write_buffer)(from, 0, given.len(), given.as_ptr().cast());
                let float = std::mem::size_of::<f32>();
                for (i, name) in [c"color", c"albedo", c"normal"].into_iter().enumerate() {
                    let (start, stride) = (3 * i * float, NUMBERS * float);
                    let name = name.as_ptr();
                    (calls.set_image)(filter, name, from, FLOAT3, width, height, start, stride, 0);
                }
                let name = c"output".as_ptr();
                (calls.set_image)(filter, name, to, HALF3, width, height, 0, HALVES, 0);
                (calls.set_bool)(filter, c"hdr".as_ptr(), true);
                (calls.commit_filter)(filter);
                (calls.execute)(filter);
                (calls.read_buffer)(to, 0, pixels.len(), pixels.as_mut_ptr().cast());
                done = self.error();
            }
            for (handle, release) in [
                (filter, calls.release_filter),
                (from, calls.release_buffer),
                (to, calls.release_buffer),
            ] {
                if !handle.is_null() {
                    release(handle);
                }
            }
            done?;
        }
        Ok(Clean {
            size: noisy.size,
            pixels,
        })
    }
}

/// SHOW, for a picture of light.
pub(super) fn toning() -> String {
    let read = "textureSampleLevel(picture, stretch, corner.uv, 0.0)";
    let shown = format!("vec4f(on_screen({read}.rgb), 1.0)");
    format!("{ON_SCREEN}\n{}", SHOW.replace(read, &shown))
}

/// Draws a clean picture as the screen shows light.
pub(super) struct Toner(wgpu::RenderPipeline);

impl Toner {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self(fullscreen(device, format, &toning(), "Show light"))
    }

    pub fn paint(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        clean: &Clean,
        view: &wgpu::TextureView,
    ) {
        let format = wgpu::TextureFormat::Rgba16Float;
        let light = picture(device, format, clean.size, &self.0);
        let [width, height] = clean.size;
        queue.write_texture(
            light.texture.as_image_copy(),
            &clean.pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8 * width),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let mut encoder = device.create_command_encoder(&Default::default());
        paint(&mut encoder, view, &self.0, &light.bindings, None);
        queue.submit([encoder.finish()]);
    }
}

/// Cleans the pictures of the window on a thread of its own, so that the window
/// stays alive meanwhile. One at a time.
pub(super) struct Denoiser {
    ask: Sender<(Instant, Noisy)>,
    done: Receiver<(Instant, Result<Clean, String>)>,
    pub busy: bool,
    pub toner: Toner,
}

impl Denoiser {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let (ask, asked) = channel::<(Instant, Noisy)>();
        let (tell, done) = channel();
        std::thread::spawn(move || {
            let filter = Filter::load();
            for (of, noisy) in asked {
                let clean = match &filter {
                    Ok(filter) => filter.clean(&noisy),
                    Err(e) => Err(e.clone()),
                };
                if tell.send((of, clean)).is_err() {
                    break;
                }
            }
        });
        Self {
            ask,
            done,
            busy: false,
            toner: Toner::new(device, format),
        }
    }

    /// `of` says which view it is of, and comes back with the clean one.
    pub fn send(&mut self, of: Instant, noisy: Noisy) {
        self.busy = self.ask.send((of, noisy)).is_ok();
    }

    /// The clean picture, once after it is done.
    pub fn receive(&mut self) -> Option<(Instant, Result<Clean, String>)> {
        match self.done.try_recv() {
            Ok(done) => {
                self.busy = false;
                Some(done)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                let lost = std::mem::take(&mut self.busy);
                let e = "Open Image Denoise stopped".to_string();
                lost.then(|| (Instant::now(), Err(e)))
            }
        }
    }
}

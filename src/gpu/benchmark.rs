//! Draws the scenes of the benchmark and times it.
use super::*;

/// The side of the tiles that a picture is traced in. The same for every
/// scene and run, unlike those of Refining, so that times can be compared.
/// Small enough that no tile comes near TIMEOUT.
const PART: u32 = 128;

/// What drawing needs, set up once for all scenes.
pub struct Bench {
    device: wgpu::Device,
    queue: wgpu::Queue,
    tracers: Tracers,
    frame: wgpu::Buffer,
    /// Of the program shown last.
    materials: Option<Materials>,
    /// The graphics card and the API it is used through.
    pub adapter: String,
}

impl Bench {
    pub async fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let (_, adapter) = adapter(None).await?;
        let (device, queue) = adapter.request_device(&Default::default(), None).await?;
        let info = adapter.get_info();
        Ok(Self {
            tracers: Tracers::new(&device, FORMAT),
            frame: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Viewport and bounding box"),
                size: std::mem::size_of::<Frame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            materials: None,
            adapter: format!("{} ({:?})", info.name, info.backend),
            device,
            queue,
        })
    }

    /// A picture for `show` to draw on.
    pub fn picture(&self, [width, height]: [u32; 2]) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Benchmark picture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// Does what the viewer does with a reloaded program in the SDF view,
    /// and returns when the picture is finished: how long drawing it took,
    /// without sending the program and its images to the GPU.
    pub fn show(
        &mut self,
        program: &Program,
        camera: &Camera,
        picture: &wgpu::Texture,
    ) -> Duration {
        let (device, queue) = (&self.device, &self.queue);
        let materials = Materials::new(device, queue, program, self.materials.as_ref());
        let pipeline = self.tracers.of(device, program);
        let bindings = bind(device, &pipeline, &self.frame, program, &materials);
        let began = Instant::now();
        let (width, height) = (picture.width(), picture.height());
        let view = picture.create_view(&Default::default());
        let mut values = program.frame(width, height, false);
        Overlay::None.write(&mut values);
        camera.write(&mut values);
        queue.write_buffer(&self.frame, 0, bytemuck::cast_slice(&values));
        for tile in tiles(width, height, PART) {
            trace_tile(device, queue, &view, &pipeline, &bindings, tile);
        }
        let took = began.elapsed();
        self.materials = Some(materials);
        took
    }

    /// Reads a picture back: three bytes per pixel, top row first.
    pub fn pixels(&self, picture: &wgpu::Texture) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        // Rows are padded to what a copy needs.
        let row = (picture.width() * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Benchmark pixels"),
            size: (row * picture.height()) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            picture.size(),
        );
        self.queue.submit([encoder.finish()]);
        let (sender, mapped) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
        self.device.poll(wgpu::Maintain::Wait);
        mapped.recv()??;
        let bytes = buffer.slice(..).get_mapped_range();
        let rows = bytes.chunks(row as usize);
        let pixels = rows.flat_map(|row| &row.as_chunks::<4>().0[..picture.width() as usize]);
        Ok(pixels.flat_map(|[r, g, b, _]| [*r, *g, *b]).collect())
    }
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

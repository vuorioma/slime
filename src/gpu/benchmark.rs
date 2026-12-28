//! Draws the scenes of the benchmark and times it.
use super::*;

/// The side of the tiles that a picture is traced in. The same for every
/// scene and run, unlike those of Refining, so that times can be compared.
/// Small enough that no tile comes near TIMEOUT.
const PART: u32 = 128;

/// Takes the place of the tracer's fs to find shapes instead of colours.
const SHAPE: &str = include_str!("shape.wgsl");

/// What drawing needs, set up once for all scenes.
pub struct Bench {
    device: wgpu::Device,
    queue: wgpu::Queue,
    tracers: Tracers,
    frame: wgpu::Buffer,
    sky: sky::Sky,
    /// Of the program shown last.
    materials: Option<Materials>,
    cards: Option<Cards>,
    /// The graphics card and the API it is used through.
    pub adapter: String,
}

impl Bench {
    pub async fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let (_, adapter) = adapter(None).await?;
        let (device, queue) = device(&adapter).await?;
        let info = adapter.get_info();
        Ok(Self {
            tracers: Tracers::new(&device, FORMAT),
            frame: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Viewport and bounding box"),
                size: std::mem::size_of::<Frame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            sky: sky::Sky::new(&device, &queue, None),
            materials: None,
            cards: None,
            adapter: format!("{} ({:?})", info.name, info.backend),
            device,
            queue,
        })
    }

    /// A picture for `show` to draw on.
    pub fn picture(&self, size: [u32; 2]) -> wgpu::Texture {
        self.target(size, FORMAT)
    }

    fn target(&self, [width, height]: [u32; 2], format: wgpu::TextureFormat) -> wgpu::Texture {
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
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        })
    }

    /// Does what the viewer does with a reloaded program in the SDF view,
    /// and returns when the picture is finished: how long drawing it took,
    /// without sending the program and its images to the GPU. The
    /// shading is plain, as in the viewer before anything is chosen.
    pub fn show(
        &mut self,
        program: &Program,
        camera: &Camera,
        picture: &wgpu::Texture,
    ) -> Duration {
        let (device, queue) = (&self.device, &self.queue);
        let materials = Materials::new(device, queue, program, self.materials.as_ref());
        let pipeline = self.tracers.of(device, program);
        let (code, sky) = (Records::new(device, program), &self.sky);
        let bindings = bind(
            device,
            &pipeline,
            &self.frame,
            &code,
            &materials,
            sky,
            false,
        );
        let last = self.cards.as_ref();
        let mut cards = Cards::new(
            device,
            queue,
            program,
            &self.frame,
            sky,
            Shows::Colour,
            last,
        );
        let began = Instant::now();
        let (width, height) = (picture.width(), picture.height());
        let view = picture.create_view(&Default::default());
        let mut values = program.frame(width, height);
        Overlay::None.write(&mut values);
        camera.write(&mut values);
        sky.write(&mut values);
        queue.write_buffer(&self.frame, 0, bytemuck::cast_slice(&values));
        if let Some(cards) = &mut cards {
            cards.draw(device, queue, &pipeline, [width, height]);
        }
        let layer = cards.as_ref().and_then(Cards::layer);
        for tile in tiles(width, height, PART) {
            trace_tile(device, queue, &view, &pipeline, &bindings, layer, tile);
        }
        let took = began.elapsed();
        self.materials = Some(materials);
        self.cards = cards;
        took
    }

    /// The shape that the camera sees in the program shown last. Each pixel
    /// has four numbers: where the surface faces, with x to the right, y up
    /// and z away from the camera, and how far in front of the camera it is.
    /// All are 0 where there is nothing.
    pub fn shape(
        &self,
        program: &Program,
        camera: &Camera,
        size: [u32; 2],
    ) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
        let (device, queue) = (&self.device, &self.queue);
        let extras = Extras::of(program);
        let carded = !program.cards.is_empty();
        let mut own = without(SHAPE, &[extras.unused()]);
        if !carded {
            own = without(&own, &["// cards"]);
        }
        let tracer = tracer(extras, carded, false, false).replace("fn fs(", "fn fs_traced(");
        let format = wgpu::TextureFormat::Rgba32Float;
        let pipeline = fullscreen(device, format, &format!("{tracer}\n{own}"), "Shape");
        let code = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Slime instructions"),
            contents: bytemuck::cast_slice(&program.ops),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let buffers = [&code, &self.frame].into_iter().enumerate();
        let mut entries: Vec<_> = buffers
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let heights = self.materials.as_ref().and_then(|m| m.heights.as_ref());
        entries.extend(heights.map(Heights::entry));
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Shape"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let picture = self.target(size, format);
        let view = picture.create_view(&Default::default());
        let mut values = program.frame(size[0], size[1]);
        Overlay::None.write(&mut values);
        camera.write(&mut values);
        queue.write_buffer(&self.frame, 0, bytemuck::cast_slice(&values));
        let mut cards = Cards::new(
            device,
            queue,
            program,
            &self.frame,
            &self.sky,
            Shows::Shape,
            None,
        );
        if let Some(cards) = &mut cards {
            cards.draw(device, queue, &pipeline, size);
        }
        let layer = cards.as_ref().and_then(Cards::layer);
        for tile in tiles(size[0], size[1], PART) {
            trace_tile(device, queue, &view, &pipeline, &bindings, layer, tile);
        }
        let bytes = self.read(&picture, 16)?;
        let numbers = bytes.as_chunks::<4>().0.iter();
        Ok(numbers.map(|n| f32::from_le_bytes(*n)).collect())
    }

    /// Reads a picture back: three bytes per pixel, top row first.
    pub fn pixels(&self, picture: &wgpu::Texture) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let bytes = self.read(picture, 4)?;
        let pixels = bytes.as_chunks::<4>().0.iter();
        Ok(pixels.flat_map(|[r, g, b, _]| [*r, *g, *b]).collect())
    }

    /// The bytes of a texture with `size` of them per pixel, top row first.
    fn read(
        &self,
        picture: &wgpu::Texture,
        size: u32,
    ) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        // Rows are padded to what a copy needs.
        let filled = picture.width() * size;
        let row = filled.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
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
        Ok(rows
            .flat_map(|row| &row[..filled as usize])
            .copied()
            .collect())
    }
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

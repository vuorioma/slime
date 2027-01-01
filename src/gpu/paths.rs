//! The render mode: a program drawn by following light through it, one random
//! path for each pixel at a time.
use super::*;

/// What draws a program in the render mode, and how far that is.
pub(super) struct Paths {
    pub pipeline: wgpu::RenderPipeline,
    /// Groups 0 and 1 of the pipeline.
    pub bindings: wgpu::BindGroup,
    pub layer: wgpu::BindGroup,
    /// The sums of the light, the colours and the normals of the samples.
    sums: [wgpu::Buffer; 3],
    /// How many samples each pixel has.
    pub taken: u32,
    /// The next one, while its tiles are traced.
    refining: Option<Refining>,
    /// Seconds for a pixel in the last one, where that took longest.
    each: Option<f64>,
    /// The time that all of them took so far, and the slowest tile.
    pub spent: Duration,
    pub slowest: Duration,
}

/// What each of the sums of the samples takes for a picture of this size, in bytes.
fn space([width, height]: [u32; 2]) -> u64 {
    16 * width as u64 * height as u64
}

/// An error if a picture is too large for the render mode on this GPU.
pub(super) fn fits(device: &wgpu::Device, size: [u32; 2]) -> Result<(), String> {
    let most = device.limits().max_storage_buffer_binding_size as u64;
    if space(size) > most {
        return Err(format!(
            "with samples this GPU takes {} pixels at most",
            most / 16
        ));
    }
    Ok(())
}

impl Paths {
    /// For a picture of this size, which `fits`, and a program that
    /// `Program::light` has been called on.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        tracers: &mut Tracers,
        program: &Program,
        frame: &wgpu::Buffer,
        code: &Records,
        materials: &Materials,
        sky: &sky::Sky,
        size: [u32; 2],
    ) -> Self {
        let pipeline = tracers.path(device, program);
        let parted = program.glass.as_ref();
        let parted = parted.map(|glass| Records::parted(device, program, glass));
        let code = parted.as_ref().unwrap_or(code);
        // A blurred sky is only of use for the cards, which no rays go on from.
        let unused: &[u32] = if program.cards.is_empty() { &[8, 14] } else { &[8] };
        let bindings = bind(device, &pipeline, frame, code, materials, sky, unused);
        let sums = [(); 3].map(|()| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Sums of the samples"),
                size: space(size),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        });
        let filled = |label, contents: &[u8], usage| {
            let contents = wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            };
            device.create_buffer_init(&contents)
        };
        let mut buffers = Vec::new();
        if !program.lamps.is_empty() {
            let lamps = near_lamps::listed(program);
            let lamps = bytemuck::cast_slice(&lamps);
            buffers.push((1, filled("Lamps", lamps, wgpu::BufferUsages::STORAGE)));
        }
        if let Some(glass) = &program.glass {
            let ([x, y, z], [w, h, d]) = (glass.centre, glass.half);
            let first = f32::from_bits(glass.first as u32);
            let count = f32::from_bits(glass.pieces.len() as u32);
            let mut numbers = vec![[x, y, z, first], [w, h, d, count]];
            numbers.extend(glass.pieces.iter().map(|(records, ior)| {
                let [first, end] = [records.start, records.end].map(|i| f32::from_bits(i as u32));
                [first, end, *ior, 0.0]
            }));
            numbers.resize(2 + crate::slime::MOST_PIECES, [0.0; 4]);
            let numbers = bytemuck::cast_slice(&numbers);
            buffers.push((2, filled("Glass", numbers, wgpu::BufferUsages::UNIFORM)));
        }
        let [light, colours, normals] = &sums;
        let heights = materials.heights.as_ref();
        let filler = || tracers.filler(device, program);
        let coarse = coarse::Coarse::new(device, queue, filler, program, code, heights);
        let mut entries: Vec<_> = [(0, light), (3, colours), (4, normals)]
            .into_iter()
            .chain(buffers.iter().map(|(binding, buffer)| (*binding, buffer)))
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        entries.extend(coarse.entries());
        let cards = cards::Traced::new(device, queue, program);
        entries.extend(cards.iter().flat_map(cards::Traced::entries));
        let layer = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Sums of the samples"),
            layout: &pipeline.get_bind_group_layout(1),
            entries: &entries,
        });
        Self {
            pipeline,
            bindings,
            layer,
            sums,
            taken: 0,
            refining: None,
            each: None,
            spent: Duration::ZERO,
            slowest: Duration::ZERO,
        }
    }

    /// Starts another picture. `taken` samples of it are there already, the
    /// last of which took `each` seconds for a pixel.
    pub fn restart(&mut self, taken: u32, each: Option<f64>) {
        self.taken = taken;
        self.each = each;
        self.refining = None;
        self.spent = Duration::ZERO;
    }

    /// Adds samples to the picture in `view`, tile by tile, until each pixel
    /// has `most` or this has gone on for `time`. `values` is what the
    /// picture shows, and goes into the buffer `frame`.
    pub fn sample(
        &mut self,
        (device, queue): (&wgpu::Device, &wgpu::Queue),
        view: &wgpu::TextureView,
        frame: &wgpu::Buffer,
        mut values: Frame,
        most: u32,
        time: Duration,
    ) {
        let started = Instant::now();
        let [width, height] = [values[0][0], values[0][1]].map(|side| side as u32);
        while self.taken < most && started.elapsed() < time {
            let refining = self.refining.get_or_insert_with(|| {
                values[0][3] = self.taken as f32;
                queue.write_buffer(frame, 0, bytemuck::cast_slice(&values));
                Refining::new(width, height, self.each)
            });
            if let Some(tile) = refining.next() {
                let layer = Some(&self.layer);
                let (pipeline, bindings) = (&self.pipeline, &self.bindings);
                let took = trace_tile(device, queue, view, pipeline, bindings, layer, tile);
                refining.took(tile, took);
                self.spent += took;
                self.slowest = self.slowest.max(took);
            } else {
                // The next one takes about as long.
                self.each = Some(refining.worst);
                self.refining = None;
                self.taken += 1;
            }
        }
    }

    /// The averages of the samples so far, for a picture of this size.
    pub fn read(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: [u32; 2],
    ) -> Result<denoise::Noisy, String> {
        let bytes = space(size);
        let mut encoder = device.create_command_encoder(&Default::default());
        let copies = self.sums.each_ref().map(|sums| {
            let copy = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Sums of the samples, to read"),
                size: bytes,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_buffer_to_buffer(sums, 0, &copy, 0, bytes);
            copy
        });
        queue.submit([encoder.finish()]);
        let (sender, mapped) = std::sync::mpsc::channel();
        for copy in &copies {
            let sender = sender.clone();
            copy.slice(..).map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
        }
        device.poll(wgpu::Maintain::Wait);
        for _ in &copies {
            let result = mapped.recv().map_err(|e| e.to_string())?;
            result.map_err(|e| e.to_string())?;
        }
        let views = copies.each_ref().map(|copy| copy.slice(..).get_mapped_range());
        let [light, colours, normals] = views
            .each_ref()
            .map(|view| bytemuck::cast_slice::<u8, [f32; 4]>(view));
        let pixels = light.iter().zip(colours).zip(normals);
        let pixels = pixels.map(|((light, colour), normal)| {
            // The last number counts the samples.
            let part = 1.0 / light[3].max(1.0);
            let [[r, g, b, _], [cr, cg, cb, _], [x, y, z, _]] = [light, colour, normal];
            [r, g, b, cr, cg, cb, x, y, z].map(|sum| sum * part)
        });
        Ok(denoise::Noisy {
            size,
            pixels: pixels.collect(),
        })
    }
}

//! What the sun reaches. The model is traced once along parallel rays from
//! the sun, and the tracer looks up how far each of them came.
use super::*;

const SUNLIGHT: &str = include_str!("sunlight.wgsl");
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

/// The longer side of the map in texels. A short program is traced again with
/// every move of a slider, so it gets a smaller one.
const SIDE: u32 = 4096;
const SHORT_SIDE: u32 = 2048;
const SHORT: usize = 4000;

/// The side of the first tiles. The time of a smaller one is mostly that of
/// starting it, and says little about how large the next ones may be.
const FIRST_TILE: u32 = 64;

/// How far a map is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shadows {
    /// There is none, and nothing casts a shadow.
    Off,
    /// How much of it has been traced, in percent.
    Baking(u32),
    Baked,
    /// The model has no box around it that a map could cover.
    Endless,
}

/// The box around the model that the map covers, on the sun's own axes.
#[derive(Clone, Copy)]
struct Fit {
    centre: [f32; 3],
    /// Half its size: to the right, up, and toward the sun.
    half: [f32; 3],
}

impl Fit {
    /// None if there is nothing to cover.
    fn new([low, high]: [[f32; 3]; 2], [x, y, z]: [f32; 3]) -> Option<Self> {
        let level = x.hypot(z).max(1e-6);
        // As in trace.wgsl: right is sun_right, and up is across both.
        let right = [z / level, 0.0, -x / level];
        let up = [y * right[2], z * right[0] - x * right[2], -y * right[0]];
        let side: [f32; 3] = std::array::from_fn(|i| 0.5 * (high[i] - low[i]));
        let half = [right, up, [x, y, z]].map(|axis| {
            let reach: f32 = (0..3).map(|i| axis[i].abs() * side[i]).sum();
            1.02 * reach
        });
        let fits = half.iter().all(|h| h.is_finite() && *h > 0.0);
        fits.then(|| Self {
            centre: std::array::from_fn(|i| 0.5 * (high[i] + low[i])),
            half,
        })
    }

    fn write(&self, frame: &mut Frame) {
        let ([x, y, z], [across, up, deep]) = (self.centre, self.half);
        frame[7] = [x, y, z, deep];
        frame[8][0] = across;
        frame[8][1] = up;
    }
}

/// A finished map.
pub struct Shadow {
    pub view: wgpu::TextureView,
    /// None: everything is in the sun.
    fit: Option<Fit>,
}

fn map(device: &wgpu::Device, [width, height]: [u32; 2]) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Shadow map"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    texture.create_view(&Default::default())
}

impl Shadow {
    /// No shadows.
    pub fn none(device: &wgpu::Device) -> Self {
        Self {
            view: map(device, [1, 1]),
            fit: None,
        }
    }

    /// Says where the map lies, if there is one.
    pub fn write(&self, frame: &mut Frame) {
        if let Some(fit) = &self.fit {
            fit.write(frame);
            frame[6][3] = 1.0;
        }
    }
}

/// The pipelines that trace the map: for a plain model and for one with a
/// DISPLACE. Each is made when the first model comes that needs it.
#[derive(Default)]
pub struct Suns([Option<wgpu::RenderPipeline>; 2]);

pub fn shader(displaced: bool) -> String {
    let own = without(
        SUNLIGHT,
        &[if displaced { "// plain" } else { "// displace" }],
    );
    let tracer = tracer(displaced, false, false).replace("fn fs(", "fn fs_traced(");
    format!("{tracer}\n{own}")
}

/// A map that is being traced, tile by tile.
pub struct Making {
    size: [u32; 2],
    view: wgpu::TextureView,
    fit: Fit,
    pipeline: wgpu::RenderPipeline,
    bindings: wgpu::BindGroup,
    refining: Refining,
    tiles: u32,
    slowest: Duration,
}

impl Making {
    /// None for a program that has no box to cover.
    pub fn new(
        device: &wgpu::Device,
        suns: &mut Suns,
        program: &Program,
        records: &Records,
        materials: &Materials,
        sun: [f32; 3],
    ) -> Option<Self> {
        program.bound.as_ref()?;
        let fit = Fit::new(program.span, sun)?;
        let longest = if program.ops.len() < SHORT {
            SHORT_SIDE
        } else {
            SIDE
        };
        let [across, up, _] = fit.half;
        let size = [across, up].map(|h| {
            let side = longest as f32 * h / across.max(up);
            (side.ceil() as u32).clamp(16, longest)
        });
        let displaced = !program.heights.is_empty();
        let pipeline = suns.0[displaced as usize]
            .get_or_insert_with(|| fullscreen(device, FORMAT, &shader(displaced), "Shadow map"))
            .clone();
        let mut values = program.frame(size[0], size[1]);
        let [x, y, z] = sun;
        values[6] = [x, y, z, 0.0];
        fit.write(&mut values);
        let frame = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Sun"),
            contents: bytemuck::cast_slice(&values),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let mut entries: Vec<_> = [&records.code, &frame]
            .into_iter()
            .enumerate()
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        entries.extend(materials.heights.as_ref().map(Heights::entry));
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Shadow map"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        Some(Self {
            size,
            view: map(device, size),
            fit,
            pipeline,
            bindings,
            refining: Refining {
                side: FIRST_TILE,
                ..Refining::new(size[0], size[1], None)
            },
            tiles: 0,
            slowest: Duration::ZERO,
        })
    }

    /// Traces tiles until TILES has passed. Says whether the map is finished.
    pub fn work(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Shadows {
        // The window may still be on its way to the screen.
        settle(device, queue);
        let began = Instant::now();
        while began.elapsed() < TILES {
            let Some(tile) = self.refining.next() else {
                return Shadows::Baked;
            };
            let (pipeline, bindings) = (&self.pipeline, &self.bindings);
            let took = trace_tile(device, queue, &self.view, pipeline, bindings, None, tile);
            self.refining.took(tile, took);
            self.tiles += 1;
            self.slowest = self.slowest.max(took);
        }
        Shadows::Baking(self.percent())
    }

    /// What it took so far, in words.
    pub fn summary(&self) -> String {
        let ([width, height], spent) = (self.size, self.refining.spent);
        format!(
            "{width} x {height}, {}% in {spent:.0?}, {} tiles, the slowest in {:.0?}",
            self.percent(),
            self.tiles,
            self.slowest
        )
    }

    /// How much of it is done.
    fn percent(&self) -> u32 {
        let [width, height] = self.size.map(u64::from);
        let left: u64 = self
            .refining
            .left
            .iter()
            .map(|[_, _, w, h]| (w * h) as u64)
            .sum();
        ((width * height - left) * 100 / (width * height)) as u32
    }

    /// The finished map.
    pub fn finish(self) -> Shadow {
        Shadow {
            view: self.view,
            fit: Some(self.fit),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_map_covers_the_box_from_the_sun() {
        let unit = [[-1.0; 3], [1.0; 3]];
        // From straight ahead the box is as wide and high as it is.
        let fit = Fit::new(unit, [0.0, 0.0, 1.0]).unwrap();
        assert!(
            fit.half.iter().all(|h| (h - 1.02).abs() < 1e-4),
            "{:?}",
            fit.half
        );
        // From a corner no part is farther than half the diagonal.
        let s = 1.0 / 3f32.sqrt();
        let fit = Fit::new(unit, [s; 3]).unwrap();
        assert!(
            (fit.half[2] - 1.02 * 3f32.sqrt()).abs() < 1e-4,
            "{:?}",
            fit.half
        );
        assert!(
            (fit.half[0] - 1.02 * 2f32.sqrt()).abs() < 1e-4,
            "{:?}",
            fit.half
        );
        assert!(Fit::new([[0.0; 3]; 2], [0.0, 1.0, 0.0]).is_none());
        assert!(Fit::new([[f32::NEG_INFINITY; 3], [1.0; 3]], [s; 3]).is_none());
    }
}

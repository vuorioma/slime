//! The light of the model: a photographed sky all around it, and the sun in it,
//! or a picture of one's own.
//!
//! resources/sky.hdr is "Kloofendal 48d Partly Cloudy (Pure Sky)" from Poly
//! Haven, CC0. Its columns go once around the horizon and its rows from
//! straight up to straight down.
use super::{fullscreen, paint, Frame, Look};
use wgpu::util::DeviceExt;

const FILE: &[u8] = include_bytes!("../../resources/sky.hdr");

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// The width of the sharpest reflections. The height is half of it.
const WIDTH: u32 = 1024;
/// How many times the reflections are blurred, for a roughness from 0 to 1.
/// SHEEN reads the number from the texture.
const LEVELS: u32 = 7;
/// The width of the light that a matte surface gets from each direction.
const SOFT_WIDTH: u32 = 64;
/// How bright a white surface that faces up is, where 1 is the brightest a
/// screen shows.
const WHITE: f32 = 0.8;
/// Where the sun stands around the model: behind the default camera, to its
/// left. Its height is that in the photo.
const SUN: [f32; 2] = [-0.45, -0.62];

/// Light in linear red, green and blue, top row first.
#[derive(Clone)]
pub struct Light {
    width: usize,
    height: usize,
    rgb: Vec<[f32; 3]>,
}

fn brightness([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

impl Light {
    /// The picture in a Radiance file, for a model that has its own.
    pub fn open(path: &std::path::Path) -> Result<Self, String> {
        let failed = |why: &str| format!("{}: {why}", path.display());
        let file = std::fs::read(path).map_err(|e| failed(&e.to_string()))?;
        let light = Self::read(&file).ok_or(failed("not a Radiance file with packed rows"))?;
        let fits = light.width.is_power_of_two() && (64..=8192).contains(&light.width);
        if !fits || light.width != 2 * light.height {
            return Err(failed(
                "a sky is twice as wide as high, and 64, 128, 256 and so on up to 8192 pixels wide",
            ));
        }
        Ok(light)
    }

    /// Reads a Radiance file whose rows are run-length encoded.
    fn read(file: &[u8]) -> Option<Self> {
        // Lines of text, an empty one, and the size.
        let end = file.windows(2).position(|pair| pair == b"\n\n")? + 2;
        let line = end + file[end..].iter().position(|byte| *byte == b'\n')?;
        let size = std::str::from_utf8(&file[end..line]).ok()?;
        let words: Vec<&str> = size.split_whitespace().collect();
        let ["-Y", height, "+X", width] = words[..] else {
            return None;
        };
        let (width, height): (usize, usize) = (width.parse().ok()?, height.parse().ok()?);
        let mut bytes = file[line + 1..].iter().copied();
        let mut rgb = Vec::with_capacity(width * height);
        for _ in 0..height {
            let start = [bytes.next()?, bytes.next()?, bytes.next()?, bytes.next()?];
            if start != [2, 2, (width >> 8) as u8, width as u8] {
                return None;
            }
            // All the reds of the row, then the greens, blues and exponents.
            let mut row = Vec::with_capacity(width * 4);
            while row.len() < width * 4 {
                let count = bytes.next()? as usize;
                if count > 128 {
                    let byte = bytes.next()?;
                    row.extend(std::iter::repeat_n(byte, count - 128));
                } else {
                    for _ in 0..count.max(1) {
                        row.push(bytes.next()?);
                    }
                }
            }
            rgb.extend((0..width).map(|x| {
                let scale = match row[3 * width + x] {
                    0 => 0.0,
                    exponent => 2f32.powi(exponent as i32 - 136),
                };
                [0, 1, 2].map(|i| row[i * width + x] as f32 * scale)
            }));
        }
        Some(Self { width, height, rgb })
    }

    /// The same light at half the width and height.
    fn half(&self) -> Self {
        let (width, height) = ((self.width / 2).max(1), (self.height / 2).max(1));
        let at = |x: usize, y: usize| {
            self.rgb[y.min(self.height - 1) * self.width + x.min(self.width - 1)]
        };
        let average = |x: usize, y: usize| {
            let four = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)];
            [0, 1, 2].map(|i| four.iter().map(|rgb| rgb[i]).sum::<f32>() / 4.0)
        };
        let rgb = (0..width * height).map(|i| average(i % width * 2, i / width * 2));
        Self {
            width,
            height,
            rgb: rgb.collect(),
        }
    }

    /// The direction of a pixel, as `direction` in SKY has it.
    fn direction(&self, x: usize, y: usize) -> [f32; 3] {
        let down = (y as f32 + 0.5) / self.height as f32 * std::f32::consts::PI;
        let around = ((x as f32 + 0.5) / self.width as f32 - 0.5) * std::f32::consts::TAU;
        let level = down.sin();
        [level * around.sin(), down.cos(), level * around.cos()]
    }

    /// Toward the brightest place.
    fn sun(&self) -> [f32; 3] {
        let brightest = self.brightest();
        self.direction(brightest % self.width, brightest / self.width)
    }

    /// What the sun adds to the light on a matte surface that faces it: how much
    /// brighter the sky is within a few degrees of it than just around that.
    fn sunshine(&self) -> [f32; 3] {
        let sun = self.sun();
        let [mut near, mut ring] = [([0.0f32; 3], 0.0f32); 2];
        for y in 0..self.height {
            for x in 0..self.width {
                let way = self.direction(x, y);
                let along: f32 = (0..3).map(|i| way[i] * sun[i]).sum();
                let (sum, whole) = match along.clamp(-1.0, 1.0).acos().to_degrees() {
                    apart if apart < 4.0 => &mut near,
                    apart if apart < 6.0 => &mut ring,
                    _ => continue,
                };
                // How much of the sky the pixel is.
                let part = (1.0 - way[1] * way[1]).max(0.0).sqrt() * std::f32::consts::TAU
                    / self.width as f32
                    * std::f32::consts::PI
                    / self.height as f32;
                *whole += part;
                for (sum, light) in sum.iter_mut().zip(self.rgb[y * self.width + x]) {
                    *sum += part * light;
                }
            }
        }
        let share = near.1 / ring.1.max(1e-9);
        [0, 1, 2].map(|i| (near.0[i] - share * ring.0[i]).max(0.0) / std::f32::consts::PI)
    }

    fn brightest(&self) -> usize {
        (0..self.rgb.len())
            .max_by(|a, b| brightness(self.rgb[*a]).total_cmp(&brightness(self.rgb[*b])))
            .unwrap_or(0)
    }

    /// Turns the sky so that its brightest place stands at SUN.
    fn turned(mut self) -> Self {
        let brightest = self.brightest();
        let wanted = SUN[0].atan2(SUN[1]) / std::f32::consts::TAU + 0.5;
        let column = (wanted * self.width as f32) as usize % self.width;
        let by = (column + self.width - brightest % self.width) % self.width;
        for row in self.rgb.chunks_mut(self.width) {
            row.rotate_right(by);
        }
        self
    }

    /// Sets the exposure by WHITE.
    fn exposed(mut self) -> Self {
        // What a white surface that faces up sends back.
        let (mut sum, mut whole) = (0.0, 0.0);
        for y in 0..self.height / 2 {
            let up = self.direction(0, y)[1];
            let weight = up * (1.0 - up * up).max(0.0).sqrt();
            let row = &self.rgb[y * self.width..][..self.width];
            sum += weight * row.iter().map(|rgb| brightness(*rgb)).sum::<f32>();
            whole += weight * self.width as f32;
        }
        let exposure = WHITE * whole / sum.max(1e-9);
        for channel in self.rgb.iter_mut().flatten() {
            *channel *= exposure;
        }
        self
    }
}

/// The azimuth and the altitude of a direction in degrees, as Look has them.
pub(super) fn angles([x, y, z]: [f32; 3]) -> [f32; 2] {
    let up = y.clamp(-1.0, 1.0).asin().to_degrees();
    let (least, most) = Look::ALTITUDES.into_inner();
    [x.atan2(z).to_degrees(), up.clamp(least, most)]
}

/// The direction with these angles.
pub(super) fn toward([azimuth, altitude]: [f32; 2]) -> [f32; 3] {
    let (up, across) = altitude.to_radians().sin_cos();
    let (x, z) = azimuth.to_radians().sin_cos();
    [x * across, up, z * across]
}

/// The bits of a 16-bit float. Too large a number becomes the largest one.
fn half_float(x: f32) -> u16 {
    let x = x.clamp(0.0, 65504.0);
    if x < 6.104e-5 {
        // Too small for an exponent of its own.
        return (x * 16777216.0) as u16;
    }
    ((x.to_bits() - (112 << 23)) >> 13) as u16
}

/// How the pixels of the sky lie around the model. The tracer and the mesh
/// view read its pictures with this too.
pub(super) const SKY: &str = r#"
fn sky_direction(uv: vec2f) -> vec3f {
    let down = uv.y * 3.14159265;
    let around = (uv.x - 0.5) * 6.2831853;
    return vec3f(sin(down) * sin(around), cos(down), sin(down) * cos(around));
}
fn sky_uv(way: vec3f) -> vec2f {
    return vec2f(
        atan2(way.x, way.z) / 6.2831853 + 0.5,
        acos(clamp(way.y, -1.0, 1.0)) / 3.14159265
    );
}
"#;

/// Before each of the two shaders that blur the sky.
const BLUR: &str = r#"
@group(0) @binding(0) var sky: texture_2d<f32>;
@group(0) @binding(1) var smoothly: sampler;
// Width and height of the target, and the roughness.
@group(0) @binding(2) var<uniform> target_size: vec4f;
@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4f(2.0 * x - 1.0, 2.0 * y - 1.0, 0.0, 1.0);
}
"#;

/// What a surface of this roughness reflects towards someone right above it.
const SHINY: &str = r#"
@fragment
fn fs(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let normal = sky_direction(pixel.xy / target_size.xy);
    let roughness = target_size.z;
    if roughness == 0.0 { return textureSampleLevel(sky, smoothly, sky_uv(normal), 0.0); }
    let up = select(vec3f(0.0, 1.0, 0.0), vec3f(1.0, 0.0, 0.0), abs(normal.y) > 0.9);
    let right = normalize(cross(up, normal));
    let ahead = cross(normal, right);
    let alpha2 = pow(roughness, 4.0);
    let size = vec2f(textureDimensions(sky));
    let count = 512u;
    var sum = vec3f(0.0);
    var weights = 0.0;
    for (var i = 0u; i < count; i++) {
        // Evenly spread, and then gathered where GGX has its microfacets.
        let a = (f32(i) + 0.5) / f32(count);
        let b = f32(reverseBits(i)) / 4294967296.0;
        let cosine = sqrt((1.0 - a) / (1.0 + (alpha2 - 1.0) * a));
        let sine = sqrt(1.0 - cosine * cosine);
        let facet = normal * cosine + sine * (right * cos(6.2831853 * b) + ahead * sin(6.2831853 * b));
        let way = 2.0 * dot(normal, facet) * facet - normal;
        let facing = dot(normal, way);
        if facing <= 0.0 { continue; }
        // Each sample stands for a part of the sky, and reads the pictures
        // whose pixels are about as large as that part.
        let bend = cosine * cosine * (alpha2 - 1.0) + 1.0;
        let density = alpha2 / (3.14159265 * bend * bend) / 4.0;
        let part = 1.0 / (f32(count) * density);
        let pixel_size = 19.7392088 / (size.x * size.y) * max(sqrt(1.0 - way.y * way.y), 0.01);
        let level = max(0.5 * log2(part / pixel_size) + 1.0, 0.0);
        sum += facing * textureSampleLevel(sky, smoothly, sky_uv(way), level).rgb;
        weights += facing;
    }
    return vec4f(sum / max(weights, 0.0001), 1.0);
}
"#;

/// The light that a matte white surface sends back, facing each way.
const MATTE: &str = r#"
@fragment
fn fs(@builtin(position) pixel: vec4f) -> @location(0) vec4f {
    let normal = sky_direction(pixel.xy / target_size.xy);
    // Every pixel of the sky at 128 by 64.
    let level = 3;
    let size = textureDimensions(sky, level);
    var sum = vec3f(0.0);
    var weights = 0.0;
    for (var y = 0u; y < size.y; y++) {
        for (var x = 0u; x < size.x; x++) {
            let way = sky_direction((vec2f(f32(x), f32(y)) + 0.5) / vec2f(size));
            let weight = max(dot(normal, way), 0.0) * sqrt(max(1.0 - way.y * way.y, 0.0));
            sum += weight * textureLoad(sky, vec2u(x, y), level).rgb;
            weights += weight;
        }
    }
    return vec4f(sum / weights, 1.0);
}
"#;

pub(super) fn shiny_shader() -> String {
    format!("{SKY}{BLUR}{SHINY}")
}
pub(super) fn matte_shader() -> String {
    format!("{SKY}{BLUR}{MATTE}")
}

/// The sky on the GPU, blurred for every roughness.
pub(super) struct Sky {
    /// Whether this is a picture of one's own. It is used as it is: its sun, if it
    /// has one, stays in it.
    pub(super) own: bool,
    /// Toward the sun.
    sun: [f32; 3],
    /// Toward the brightest place of the picture, where the light stands unless
    /// it is moved.
    light: [f32; 3],
    /// What the sun adds to the light on a matte surface that faces it.
    sunshine: [f32; 3],
    /// As it is in the file, for the background.
    clear: wgpu::TextureView,
    shiny: wgpu::TextureView,
    matte: wgpu::TextureView,
    smoothly: wgpu::Sampler,
}

impl Sky {
    pub(super) fn new(device: &wgpu::Device, queue: &wgpu::Queue, own: Option<&Light>) -> Self {
        if let Some(own) = own {
            // The views without materials still shade by a direction.
            let [x, z] = SUN;
            let far = (x * x + z * z + 1.0).sqrt();
            let sun = [x / far, 1.0 / far, z / far];
            // Never from below, where no slider could put it.
            let light = toward(angles(own.sun()));
            return Self::from(device, queue, own.clone().exposed(), sun, light, None);
        }
        let light = Light::read(FILE).expect("resources/sky.hdr is a Radiance file");
        let light = light.turned().exposed();
        let (sun, sunshine) = (light.sun(), light.sunshine());
        Self::from(device, queue, light, sun, sun, Some(sunshine))
    }

    /// Without sunshine it is a picture of one's own.
    fn from(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        mut light: Light,
        sun: [f32; 3],
        toward_light: [f32; 3],
        sunshine: Option<[f32; 3]>,
    ) -> Self {
        let texels = |light: &Light| -> Vec<u16> {
            let rgba = light.rgb.iter().map(|[r, g, b]| [*r, *g, *b, 1.0]);
            rgba.flat_map(|rgba| rgba.map(half_float)).collect()
        };
        let clear = texels(&light);
        let clear_size = [light.width as u32, light.height as u32];
        while light.width > WIDTH as usize {
            light = light.half();
        }
        // The sky and ever smaller copies of it.
        let size = [light.width as u32, light.height as u32];
        let levels = size[0].ilog2() + 1;
        let mut pixels: Vec<u16> = Vec::new();
        for level in 0..levels {
            if level > 0 {
                light = light.half();
            }
            pixels.extend(texels(&light));
        }
        let describe = |label, [width, height]: [u32; 2], levels, usage| wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        let upload = |label, size, levels, pixels: &[u16]| {
            let texture = device.create_texture_with_data(
                queue,
                &describe(label, size, levels, wgpu::TextureUsages::empty()),
                wgpu::util::TextureDataOrder::LayerMajor,
                bytemuck::cast_slice(pixels),
            );
            texture.create_view(&Default::default())
        };
        let clear = upload("Clear sky", clear_size, 1, &clear);
        let sky = upload("Sky", size, levels, &pixels);
        let smoothly = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Sky"),
            address_mode_u: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let mut encoder = device.create_command_encoder(&Default::default());
        let mut blur = |label, shader: String, size: [u32; 2], levels: u32| {
            let target = wgpu::TextureUsages::RENDER_ATTACHMENT;
            let texture = device.create_texture(&describe(label, size, levels, target));
            let pipeline = fullscreen(device, FORMAT, &shader, label);
            for level in 0..levels {
                let [width, height] = size.map(|side| (side >> level) as f32);
                let roughness = level as f32 / (levels - 1).max(1) as f32;
                let about = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some(label),
                    contents: bytemuck::cast_slice(&[width, height, roughness, 0.0]),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                let mut entries = vec![
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&sky),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&smoothly),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: about.as_entire_binding(),
                    },
                ];
                // The matte one counts pixels and has no use for a sampler.
                if levels == 1 {
                    entries.remove(1);
                }
                let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &entries,
                });
                let view = texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                });
                paint(&mut encoder, &view, &pipeline, &bindings, None);
            }
            texture.create_view(&Default::default())
        };
        let shiny = blur("Reflected sky", shiny_shader(), size, LEVELS.min(levels));
        let matte = blur(
            "Light of the sky",
            matte_shader(),
            [SOFT_WIDTH, SOFT_WIDTH / 2],
            1,
        );
        queue.submit([encoder.finish()]);
        Self {
            own: sunshine.is_none(),
            sun,
            light: toward_light,
            sunshine: sunshine.unwrap_or_default(),
            clear,
            shiny,
            matte,
            smoothly,
        }
    }

    /// Where the light stands unless it is moved, as `angles` has it.
    pub(super) fn angles(&self) -> [f32; 2] {
        angles(self.light)
    }

    /// Says where the sun and the light are, and how bright.
    pub(super) fn write(&self, frame: &mut Frame) {
        let [x, y, z] = self.sun;
        frame[6] = [x, y, z, !self.own as u8 as f32];
        let [r, g, b] = self.sunshine;
        frame[8] = [r, g, b, 0.0];
        let [x, y, z] = self.light;
        frame[9] = [x, y, z, 1.0];
    }

    /// What the tracer reads: the background, the reflections and the light on
    /// matte surfaces.
    pub(super) fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 4] {
        let picture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let [evenly, soft] = self.soft_entries();
        [
            picture(7, &self.clear),
            picture(8, &self.shiny),
            evenly,
            soft,
        ]
    }

    /// The part of them that lights a matte surface.
    pub(super) fn soft_entries(&self) -> [wgpu::BindGroupEntry<'_>; 2] {
        [
            wgpu::BindGroupEntry {
                binding: 13,
                resource: wgpu::BindingResource::Sampler(&self.smoothly),
            },
            wgpu::BindGroupEntry {
                binding: 14,
                resource: wgpu::BindingResource::TextureView(&self.matte),
            },
        ]
    }

    /// Group 1 of a pipeline that lights the mesh with the sky.
    pub(super) fn bind(
        &self,
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
    ) -> wgpu::BindGroup {
        let picture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Sky"),
            layout: &pipeline.get_bind_group_layout(1),
            entries: &[
                picture(0, &self.shiny),
                picture(1, &self.matte),
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.smoothly),
                },
            ],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_stands_where_it_should() {
        let light = Light::read(FILE).unwrap();
        assert_eq!((light.width, light.height), (2048, 1024));
        let light = light.half().turned().exposed();
        let [x, y, z] = light.sun();
        assert!(y > 0.5, "the sun is {y} up");
        let along = (x * SUN[0] + z * SUN[1]) / x.hypot(z) / SUN[0].hypot(SUN[1]);
        assert!(along > 0.999, "{x} {z}");
        // It gives a surface that faces up more than the rest of the sky does,
        // and not more than all of it.
        let up = brightness(light.sunshine()) * y;
        assert!(up > 0.5 * WHITE && up < WHITE, "{up}");
        assert!(Light::read(&FILE[..5000]).is_none());
        assert!(Light::read(b"not a sky").is_none());
    }

    #[test]
    fn angles_and_directions_agree() {
        for given in [[-144.0, 48.0], [90.0, 5.0], [0.0, 30.0], [170.0, 80.0]] {
            let back = angles(toward(given));
            assert!((0..2).all(|i| (back[i] - given[i]).abs() < 0.01), "{back:?}");
        }
        // The light never comes from below.
        assert_eq!(angles([0.0, -1.0, 0.0])[1], 5.0);
    }

    #[test]
    fn a_sky_of_ones_own_has_the_right_shape() {
        let folder = std::env::temp_dir().join(format!("slime-sky-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let open = |width: usize, height: usize| {
            let mut file = format!("#?RADIANCE\n\n-Y {height} +X {width}\n").into_bytes();
            for _ in 0..height {
                file.extend([2, 2, (width >> 8) as u8, width as u8]);
                for _ in 0..4 {
                    file.extend([128 + (width / 2) as u8, 128].repeat(2));
                }
            }
            let path = folder.join(format!("{width}.hdr"));
            std::fs::write(&path, file).unwrap();
            Light::open(&path)
        };
        assert_eq!(open(64, 32).unwrap().rgb[0], [0.5; 3]);
        assert!(open(64, 64).is_err());
        assert!(open(96, 48).is_err());
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(Light::open(&folder.join("64.hdr")).is_err());
    }

    #[test]
    fn half_floats_keep_eleven_bits() {
        assert_eq!(
            [0.0, 1.0, 0.5, 65504.0, 1e9].map(half_float),
            [0, 0x3c00, 0x3800, 0x7bff, 0x7bff]
        );
        assert_eq!(half_float(5.9604645e-8), 1);
    }
}

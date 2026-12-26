//! Bakes the materials of a mesh into the textures that an export carries, on
//! the places that the atlas gives its parts.
use crate::atlas::Atlas;
use crate::mesh::Mesh;
use crate::slime::{Color, Program};
use crate::texture::Image;

type Rgb = [f32; 3];

/// From light to the numbers of an image, and back.
fn encoded(x: f32) -> f32 {
    if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}
fn decoded(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

/// An image at its own size and at every half of it, as light, or as the
/// numbers in the file.
struct Levels(Vec<(usize, usize, Vec<Rgb>)>);

impl Levels {
    fn new(image: &Image, light: bool) -> Self {
        let value = |x| if light { decoded(x) } else { x };
        let table: Vec<f32> = (0..256).map(|i| value(i as f32 / 255.0)).collect();
        let pixels = image.rgba.as_chunks::<4>().0;
        let pixels: Vec<Rgb> = pixels
            .iter()
            .map(|p| [0, 1, 2].map(|i| table[p[i] as usize]))
            .collect();
        let mut levels = vec![(image.width as usize, image.height as usize, pixels)];
        while let Some((w, h, from)) = levels.last().filter(|(w, h, _)| *w > 1 || *h > 1) {
            let (half_w, half_h) = ((w / 2).max(1), (h / 2).max(1));
            let mut pixels = Vec::with_capacity(half_w * half_h);
            for y in 0..half_h {
                for x in 0..half_w {
                    let mut sum = [0.0; 3];
                    for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let at = (2 * y + j).min(h - 1) * w + (2 * x + i).min(w - 1);
                        sum = [0, 1, 2].map(|k| sum[k] + from[at][k] / 4.0);
                    }
                    pixels.push(sum);
                }
            }
            levels.push((half_w, half_h, pixels));
        }
        Self(levels)
    }

    fn sample(&self, level: usize, [u, v]: [f32; 2]) -> Rgb {
        let (w, h, pixels) = &self.0[level];
        let (x, y) = (u * *w as f32 - 0.5, v * *h as f32 - 0.5);
        let (left, top) = (x.floor(), y.floor());
        let (along, down) = (x - left, y - top);
        let pixel = |i: i64, j: i64| {
            let column = (left as i64 + i).rem_euclid(*w as i64) as usize;
            let row = (top as i64 + j).rem_euclid(*h as i64) as usize;
            pixels[row * w + column]
        };
        let (a, b, c, d) = (pixel(0, 0), pixel(1, 0), pixel(0, 1), pixel(1, 1));
        [0, 1, 2].map(|k| {
            let above = a[k] + (b[k] - a[k]) * along;
            let below = c[k] + (d[k] - c[k]) * along;
            above + (below - above) * down
        })
    }

    /// The image around a place, averaged over `width` of it.
    fn at(&self, place: [f32; 2], width: f32) -> Rgb {
        let across = self.0[0].0.max(self.0[0].1) as f32 * width;
        let level = across.max(1.0).log2().min((self.0.len() - 1) as f32);
        let (low, part) = (level as usize, level.fract());
        let a = self.sample(low, place);
        if part < 0.01 {
            return a;
        }
        let b = self.sample((low + 1).min(self.0.len() - 1), place);
        [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * part)
    }
}

/// Gives the pixels without a colour, whose last byte is 0, one from around
/// them, so that a picture made smaller has no dark rims.
fn fill(pixels: &mut [[u8; 4]], width: usize, height: usize) {
    if width * height <= 1 || pixels.iter().all(|p| p[3] > 0) {
        return;
    }
    let (half_w, half_h) = (width.div_ceil(2), height.div_ceil(2));
    let mut half = vec![[0; 4]; half_w * half_h];
    for (at, out) in half.iter_mut().enumerate() {
        let (x, y) = (at % half_w * 2, at / half_w * 2);
        let (mut sum, mut count) = ([0u32; 3], 0);
        for row in y..(y + 2).min(height) {
            for p in &pixels[row * width + x..row * width + (x + 2).min(width)] {
                if p[3] > 0 {
                    sum = [0, 1, 2].map(|k| sum[k] + p[k] as u32);
                    count += 1;
                }
            }
        }
        if count > 0 {
            let [r, g, b] = sum.map(|x| (x / count) as u8);
            *out = [r, g, b, 255];
        }
    }
    fill(&mut half, half_w, half_h);
    for (at, p) in pixels.iter_mut().enumerate() {
        if p[3] == 0 {
            *p = half[at / width / 2 * half_w + at % width / 2];
        }
    }
}

/// A PNG file of the pixels, without their last byte.
fn png(pixels: &[[u8; 4]], [width, height]: [u32; 2]) -> Result<Vec<u8>, String> {
    let mut file = Vec::new();
    let mut encoder = png::Encoder::new(&mut file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&bytes).map_err(|e| e.to_string())?;
    writer.finish().map_err(|e| e.to_string())?;
    Ok(file)
}

/// The textures of an export, as PNG files.
pub struct Skin {
    /// Of the textures that something is baked into.
    pub size: [u32; 2],
    pub textures: Textures,
}

pub enum Textures {
    /// One look for the whole model.
    Baked {
        /// The colour, darkened by the occlusion.
        colour: Vec<u8>,
        /// Roughness in green and metalness in blue, as glTF has them.
        finish: Vec<u8>,
        /// The light that the surface gives off. None when nothing does.
        emission: Option<Vec<u8>>,
    },
    /// The materials as the file has them, whose images tile. Only the
    /// occlusion is baked.
    Tiled {
        open: Vec<u8>,
        images: Vec<Vec<u8>>,
        looks: Vec<Look>,
    },
}

/// One material of the model.
pub struct Look {
    /// Its number in the program.
    pub material: usize,
    /// As light. White where there is an image.
    pub colour: Rgb,
    /// Its place in the list of images.
    pub image: Option<usize>,
    /// The place of its ORM map there.
    pub orm: Option<usize>,
    pub roughness: f32,
    pub metallic: f32,
    /// How many units wide and high the image is.
    pub scale: f32,
    /// The point of the image that it starts at.
    pub offset: [f32; 2],
    pub emission: Rgb,
}

/// The material that weighs most on a triangle.
pub fn heaviest(mesh: &Mesh, triangle: &[u32; 3]) -> usize {
    let mut all: Vec<(usize, f32)> = Vec::new();
    for paint in triangle.iter().filter_map(|i| mesh.paints.get(*i as usize)) {
        for k in 0..4 {
            let (material, weight) = (paint[k] as usize, paint[4 + k]);
            match all.iter_mut().find(|(known, _)| *known == material) {
                Some(entry) => entry.1 += weight,
                None => all.push((material, weight)),
            }
        }
    }
    let most = all.into_iter().filter(|(_, weight)| *weight > 0.0);
    most.max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
        .map_or(0, |(material, _)| material)
}

/// The places in a triplanar image that a point of the surface shows, with u
/// to the right and v up, and the weight of each. As `triplanar` in trace.wgsl.
fn planes(p: [f32; 3], normal: [f32; 3]) -> [([f32; 2], f32); 3] {
    let toward = normal.map(|x| x.powi(4));
    let all = toward.iter().sum::<f32>().max(1e-6);
    let [x, y, z] = normal.map(f32::signum);
    let places = [[x * p[2], p[1]], [p[0], y * p[2]], [-z * p[0], p[1]]];
    [0, 1, 2].map(|k| (places[k], toward[k] / all))
}

/// What the materials come to at a texel: the colour as light, how open the ORM
/// maps say it is with roughness and metalness, and the emission.
fn material(
    program: &Program,
    images: &[Option<&Levels>],
    maps: &[Option<&Levels>],
    atlas: &Atlas,
    texel: &crate::atlas::Texel,
) -> (Rgb, [f32; 3], Rgb) {
    let corners = atlas.corners(texel);
    let uv = [0, 1].map(|k| {
        let uvs = corners.iter();
        uvs.map(|(i, part)| atlas.mesh.uvs.get(*i).map_or(0.0, |uv| uv[k]) * part)
            .sum::<f32>()
    });
    let (mut colour, mut finish, mut all) = ([0.0; 3], [0.0; 3], 0.0);
    let mut emission = [0.0; 3];
    for (i, part) in corners {
        let paint = atlas.mesh.paints.get(i);
        let paint = paint.copied().unwrap_or([0., 0., 0., 0., 1., 0., 0., 0.]);
        for k in 0..4 {
            let weight = part * paint[4 + k];
            let Some(material) = program.materials.get(paint[k] as usize) else {
                continue;
            };
            if weight <= 0.0 {
                continue;
            }
            let [right, down] = material.offset;
            let scale = material.scale;
            let seen = |image: &Levels| {
                if !material.triplanar {
                    let place = [right + uv[0] / scale, down - uv[1] / scale];
                    return image.at(place, atlas.texel / scale.abs());
                }
                let mut own = [0.0; 3];
                for ([u, v], share) in planes(atlas.position(texel), atlas.normal(texel)) {
                    if share > 0.001 {
                        let seen =
                            image.at([right + u / scale, down - v / scale], atlas.texel / scale);
                        own = [0, 1, 2].map(|k| own[k] + seen[k] * share);
                    }
                }
                own
            };
            let own = match (&material.color, images[paint[k] as usize]) {
                (Color::Rgb(rgb), _) => *rgb,
                (_, Some(image)) => seen(image),
                (_, None) => [1.0; 3],
            };
            let map = maps[paint[k] as usize].map_or([1.0; 3], seen);
            let made = [1.0, material.roughness, material.metallic];
            colour = [0, 1, 2].map(|k| colour[k] + own[k] * weight);
            finish = [0, 1, 2].map(|k| finish[k] + made[k] * map[k] * weight);
            emission = [0, 1, 2].map(|k| emission[k] + material.emission[k] * weight);
            all += weight;
        }
    }
    let all = f32::max(all, 1e-6);
    (
        colour.map(|x| x / all),
        finish.map(|x| x / all),
        emission.map(|x| x / all),
    )
}

impl Skin {
    /// `open` has how open the surface is at each texel, from 0 to 255.
    pub fn new(program: &Program, atlas: &Atlas, open: &[u8]) -> Result<Self, String> {
        let [width, height] = atlas.size.map(|x| x as usize);
        let levels = |images, light| -> Vec<Option<std::sync::Arc<Levels>>> {
            let (layers, places) = crate::texture::layers(images);
            let layers: Vec<_> = layers
                .iter()
                .map(|image| std::sync::Arc::new(Levels::new(image, light)))
                .collect();
            places
                .iter()
                .map(|at| at.map(|at| layers[at].clone()))
                .collect()
        };
        let (images, maps) = (levels(&program.images, true), levels(&program.maps, false));
        let images: Vec<_> = images.iter().map(Option::as_deref).collect();
        let maps: Vec<_> = maps.iter().map(Option::as_deref).collect();
        let mut colour = vec![[0u8; 4]; width * height];
        let mut finish = vec![[0u8; 4]; width * height];
        let emits = program.materials.iter().any(|m| m.emission != [0.0; 3]);
        let mut emission = vec![[0u8; 4]; if emits { width * height } else { 0 }];
        let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let paint = |texel: &crate::atlas::Texel| {
            let at = texel.at[1] as usize * width + texel.at[0] as usize;
            let (rgb, [left, roughness, metallic], own) =
                material(program, &images, &maps, atlas, texel);
            let light = left * open[at] as f32 / 255.0;
            let [r, g, b] = rgb.map(|x| byte(encoded(x * light)));
            let [own_r, own_g, own_b] = own.map(|x| byte(encoded(x)));
            (
                at,
                [r, g, b, 255],
                [255, byte(roughness), byte(metallic), 255],
                [own_r, own_g, own_b, 255],
            )
        };
        let share = atlas.texels.len().div_ceil(threads).max(1);
        std::thread::scope(|scope| {
            let parts: Vec<_> = atlas
                .texels
                .chunks(share)
                .map(|part| scope.spawn(move || part.iter().map(paint).collect::<Vec<_>>()))
                .collect();
            for part in parts {
                for (at, c, f, e) in part.join().expect("baking a texel does not panic") {
                    colour[at] = c;
                    finish[at] = f;
                    if emits {
                        emission[at] = e;
                    }
                }
            }
        });
        fill(&mut colour, width, height);
        fill(&mut finish, width, height);
        let emission = if emits {
            fill(&mut emission, width, height);
            Some(png(&emission, atlas.size)?)
        } else {
            None
        };
        Ok(Self {
            size: atlas.size,
            textures: Textures::Baked {
                colour: png(&colour, atlas.size)?,
                finish: png(&finish, atlas.size)?,
                emission,
            },
        })
    }

    /// The same with the images of the materials at their own size, for
    /// surfaces that stay sharp up close. A triangle has one material, so a
    /// blend of two becomes an edge. A triplanar image follows the texture
    /// coordinates here, since glTF has nothing like it.
    pub fn tiled(program: &Program, atlas: &Atlas, open: &[u8]) -> Result<Self, String> {
        let width = atlas.size[0] as usize;
        let mut baked = vec![[0u8; 4]; width * atlas.size[1] as usize];
        let mut used = std::collections::BTreeSet::new();
        let triangles = atlas.mesh.indices.as_chunks::<3>().0;
        used.extend(triangles.iter().map(|t| heaviest(&atlas.mesh, t)));
        for texel in &atlas.texels {
            let at = texel.at[1] as usize * width + texel.at[0] as usize;
            let light = open[at];
            baked[at] = [light, light, light, 255];
        }
        fill(&mut baked, width, atlas.size[1] as usize);

        let (mut files, mut images, mut looks) = (Vec::new(), Vec::new(), Vec::new());
        for number in used {
            let Some(material) = program.materials.get(number) else {
                continue;
            };
            // Materials that share an image share it here too.
            let mut place = |path: &String, image: Option<&std::sync::Arc<Image>>| {
                let Some(image) = image else {
                    return Ok(None);
                };
                if let Some(place) = files.iter().position(|file| file == path) {
                    return Ok(Some(place));
                }
                files.push(path.clone());
                let pixels = image.rgba.as_chunks::<4>().0;
                images.push(png(pixels, [image.width, image.height])?);
                Ok::<_, String>(Some(images.len() - 1))
            };
            let image = match &material.color {
                Color::Texture(path) => {
                    place(path, program.images.get(number).and_then(Option::as_ref))?
                }
                Color::Rgb(_) => None,
            };
            let orm = match &material.orm {
                Some(path) => place(path, program.maps.get(number).and_then(Option::as_ref))?,
                None => None,
            };
            looks.push(Look {
                material: number,
                colour: match material.color {
                    Color::Rgb(rgb) => rgb.map(|x| x.clamp(0.0, 1.0)),
                    Color::Texture(_) => [1.0; 3],
                },
                image,
                orm,
                roughness: material.roughness.clamp(0.0, 1.0),
                metallic: material.metallic.clamp(0.0, 1.0),
                scale: material.scale,
                offset: material.offset,
                emission: material.emission.map(|x| x.clamp(0.0, 1.0)),
            });
        }
        Ok(Self {
            size: atlas.size,
            textures: Textures::Tiled {
                open: png(&baked, atlas.size)?,
                images,
                looks,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_triplanar_image_lies_flat_on_a_face_and_mixes_between() {
        let p = [0.1, 0.2, 0.3];
        let on = |normal| {
            let all = planes(p, normal).into_iter();
            all.filter(|(_, share)| *share > 0.0).collect::<Vec<_>>()
        };
        // As the texture coordinates of a box have it.
        assert_eq!(on([1.0, 0.0, 0.0]), [([0.3, 0.2], 1.0)]);
        assert_eq!(on([0.0, -1.0, 0.0]), [([0.1, -0.3], 1.0)]);
        assert_eq!(on([0.0, 0.0, -1.0]), [([0.1, 0.2], 1.0)]);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let both = on([half, half, 0.0]);
        assert!(both.len() == 2 && both.iter().all(|(_, share)| (share - 0.5).abs() < 1e-6));
    }

    #[test]
    fn empty_pixels_take_a_colour_from_around_them() {
        let mut pixels = vec![[0; 4]; 7 * 5];
        pixels[0] = [10, 20, 30, 255];
        fill(&mut pixels, 7, 5);
        assert!(pixels.iter().all(|p| *p == [10, 20, 30, 255]));
    }

    #[test]
    fn a_far_image_is_its_average() {
        // Black and white squares.
        let rgba = (0..64).flat_map(|i| [[0, 0, 0, 255], [255; 4]][(i / 8 + i) % 2]);
        let image = Levels::new(
            &Image {
                width: 8,
                height: 8,
                rgba: rgba.collect(),
            },
            true,
        );
        assert!(image
            .at([0.3, 0.7], 1.0)
            .iter()
            .all(|x| (x - 0.5).abs() < 1e-3));
        assert_eq!(image.at([0.5 / 8.0, 0.5 / 8.0], 0.0), [0.0; 3]);
        assert_eq!(image.at([1.5 / 8.0 - 3.0, 0.5 / 8.0], 0.0), [1.0; 3]);
    }
}

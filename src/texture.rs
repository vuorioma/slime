//! Reads the image of a textured material.
use std::{fs::File, path::Path};

/// The longest side a texture may have, which is what every GPU takes.
const MAX_SIDE: u32 = 8192;

/// An image as the GPU wants it: four bytes a pixel, top row first.
#[derive(Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({} x {})", self.width, self.height)
    }
}

/// Reads a PNG file.
pub fn read(path: &Path) -> Result<Image, String> {
    let failed = |why: String| format!("cannot read the texture {}: {why}", path.display());
    let file = File::open(path).map_err(|e| failed(e.to_string()))?;
    let mut decoder = png::Decoder::new(file);
    // Palettes become colours and every sample becomes one byte.
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|e| failed(format!("{e}. A texture must be a PNG image")))?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut pixels)
        .map_err(|e| failed(e.to_string()))?;
    if info.width > MAX_SIDE || info.height > MAX_SIDE {
        return Err(failed(format!(
            "it is {} x {} pixels and the limit is {MAX_SIDE}",
            info.width, info.height
        )));
    }
    let pixels = &pixels[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => pixels.to_vec(),
        png::ColorType::Rgb => pixels
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => pixels
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return Err(failed("its palette was not expanded".into())),
    };
    Ok(Image {
        width: info.width,
        height: info.height,
        rgba,
    })
}

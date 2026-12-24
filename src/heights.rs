//! Reads the image of a DISPLACE and prepares it for the interpreter.
use crate::texture::Cache;
use std::{fs::File, path::Path, sync::Arc};

/// The longest side a height map may have. A larger one would not fit in
/// the buffer that every GPU allows.
const MAX_SIDE: u32 = 4096;

/// The most pixels that the height maps of one model may have together.
pub const MAX_PIXELS: usize = 28_000_000;

/// Words before the pixels: width, height, how many levels there are, one
/// unused, and then for each level where its cells start and how many there
/// are across and down.
const HEADER: usize = 32;

/// The sides of the smallest cells, in pixels. Those of each level are four
/// times as long as those of the one before.
const CELL: usize = 8;

/// A height map as the interpreter reads it. The heights go from 0 to 1, top
/// row first. Then come levels of ever larger cells, down to a single one.
/// A cell has three numbers about itself and the cells around it: the
/// highest height, the lowest, and the most that the height changes in a
/// pixel. They say how far a sample can safely go.
pub struct HeightMap {
    pub width: u32,
    pub height: u32,
    pub words: Vec<u32>,
}

impl std::fmt::Debug for HeightMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HeightMap({} x {})", self.width, self.height)
    }
}

/// The highest and the lowest height, and the most that it changes in a
/// pixel across and down.
type Range = [f32; 4];

fn join(a: Range, b: Range) -> Range {
    [
        a[0].max(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

const NOTHING: Range = [f32::MIN, f32::MAX, 0.0, 0.0];

/// How many cells of about this size a side is cut into, all equal.
fn cells(side: usize, size: usize) -> usize {
    side.div_ceil(size)
}

/// For each of `count` cells along a side, the smallest cells that are in
/// it, in the one before it or in the one after. The image repeats.
fn around(side: usize, count: usize) -> Vec<Vec<usize>> {
    let blocks = cells(side, CELL);
    let long = side as f64 / count as f64;
    let near = |cell: usize| {
        // Two pixels more, for those that a height is blended from.
        let from = ((cell as f64 - 1.0) * long).floor() as i64 - 2;
        let to = ((cell as f64 + 2.0) * long).ceil() as i64 + 2;
        if to - from >= side as i64 {
            return (0..blocks).collect();
        }
        let pixels = (from..=to).map(|at| at.rem_euclid(side as i64) as usize);
        let mut found: Vec<usize> = pixels.map(|at| at * blocks / side).collect();
        found.dedup();
        found
    };
    (0..count).map(near).collect()
}

impl HeightMap {
    /// From heights between 0 and 1, top row first.
    pub fn new(width: usize, height: usize, heights: &[f32]) -> Self {
        let blocks = [cells(width, CELL), cells(height, CELL)];
        let mut smallest = vec![NOTHING; blocks[0] * blocks[1]];
        for (y, row) in heights.chunks_exact(width).enumerate() {
            let below = &heights[(y + 1) % height * width..][..width];
            let first = y * blocks[1] / height * blocks[0];
            for (x, h) in row.iter().enumerate() {
                let (across, down) = (row[(x + 1) % width] - h, below[x] - h);
                let block = &mut smallest[first + x * blocks[0] / width];
                *block = join(*block, [*h, *h, across.abs(), down.abs()]);
            }
        }
        let mut words = vec![0; HEADER];
        words.extend(heights.iter().map(|h| h.to_bits()));
        let (mut levels, mut size) = (0, CELL);
        loop {
            let count = [cells(width, size), cells(height, size)];
            let head = [words.len(), count[0], count[1]].map(|n| n as u32);
            words[4 + 3 * levels..][..3].copy_from_slice(&head);
            levels += 1;
            let columns = around(width, count[0]);
            for rows in around(height, count[1]) {
                for columns in &columns {
                    let mut all = NOTHING;
                    for y in &rows {
                        for x in columns {
                            all = join(all, smallest[y * blocks[0] + x]);
                        }
                    }
                    let [high, low, across, down] = all;
                    words.extend([high, low, across.hypot(down)].map(f32::to_bits));
                }
            }
            if count == [1, 1] {
                break;
            }
            size *= 4;
        }
        words[..3].copy_from_slice(&[width as u32, height as u32, levels as u32]);
        Self {
            width: width as u32,
            height: height as u32,
            words,
        }
    }
}

/// Reads a height map, unless a model in memory still has it.
pub fn shared(path: &Path) -> Result<Arc<HeightMap>, String> {
    static LOADED: Cache<HeightMap> = Cache::new();
    LOADED.get(path, read)
}

/// Reads a PNG file with all of its 16 bits, if it has as many. Of an image
/// in colour, the height is the average of red, green and blue.
fn read(path: &Path) -> Result<HeightMap, String> {
    let failed = |why: String| format!("cannot read the height map {}: {why}", path.display());
    let file = File::open(path).map_err(|e| failed(e.to_string()))?;
    let mut decoder = png::Decoder::new(file);
    // Palettes become colours, and a sample is one byte or two.
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder
        .read_info()
        .map_err(|e| failed(format!("{e}. A height map must be a PNG image")))?;
    let (width, height) = reader.info().size();
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(failed(format!(
            "it is {width} x {height} pixels and the limit is {MAX_SIDE}"
        )));
    }
    let mut bytes = vec![0; reader.output_buffer_size()];
    let info = reader
        .next_frame(&mut bytes)
        .map_err(|e| failed(e.to_string()))?;
    let bytes = &bytes[..info.buffer_size()];
    let samples: Vec<f32> = if info.bit_depth == png::BitDepth::Sixteen {
        let pairs = bytes.as_chunks::<2>().0.iter();
        pairs
            .map(|pair| u16::from_be_bytes(*pair) as f32 / 65535.0)
            .collect()
    } else {
        bytes.iter().map(|byte| *byte as f32 / 255.0).collect()
    };
    // Without what says how opaque a pixel is.
    let (channels, colours) = match info.color_type {
        png::ColorType::Grayscale => (1, 1),
        png::ColorType::GrayscaleAlpha => (2, 1),
        png::ColorType::Rgb => (3, 3),
        png::ColorType::Rgba => (4, 3),
        png::ColorType::Indexed => return Err(failed("its palette was not expanded".into())),
    };
    let pixels = samples.chunks_exact(channels);
    let heights: Vec<f32> = pixels
        .map(|pixel| pixel[..colours].iter().sum::<f32>() / colours as f32)
        .collect();
    Ok(HeightMap::new(width as usize, height as usize, &heights))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_height_map_keeps_16_bits() {
        let path = std::env::temp_dir().join(format!("slime-heights-{}.png", std::process::id()));
        let mut encoder = png::Encoder::new(File::create(&path).unwrap(), 2, 1);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[0x80, 0x00, 0x80, 0x01]).unwrap();
        writer.finish().unwrap();
        let map = shared(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let pixels = [HEADER, HEADER + 1].map(|i| f32::from_bits(map.words[i]) * 65535.0);
        assert_eq!(pixels.map(f32::round), [32768.0, 32769.0]);
    }

    #[test]
    fn a_cell_knows_the_heights_around_it() {
        // One high pixel on a plain, in the first cell of 13 by 10.
        let (width, height) = (100, 75);
        let mut heights = vec![0.25; width * height];
        heights[3 * width + 2] = 1.0;
        let words = HeightMap::new(width, height, &heights).words;
        assert_eq!(words[..3], [100, 75, 3]);
        let [start, across, down] = [4, 5, 6].map(|i| words[i] as usize);
        assert_eq!((start, across, down), (HEADER + width * height, 13, 10));
        let cell = |x: usize, y: usize| {
            [0, 1, 2].map(|i| f32::from_bits(words[start + 3 * (x + across * y) + i]))
        };
        let steep = 0.75f32.hypot(0.75);
        assert_eq!(cell(0, 0), [1.0, 0.25, steep]);
        // The image repeats, so the last cells are next to the first.
        assert_eq!(cell(12, 9), [1.0, 0.25, steep]);
        assert_eq!(cell(5, 5), [0.25, 0.25, 0.0]);
    }
}

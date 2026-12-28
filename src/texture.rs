//! Reads the image of a textured material.
use std::{
    collections::HashMap,
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, Weak},
    time::SystemTime,
};

/// The longest side a texture may have, which is what every GPU takes.
const MAX_SIDE: u32 = 8192;

/// An image as the GPU wants it: four bytes a pixel, top row first.
#[derive(Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    /// One bright green pixel, in the place of an image that is not there.
    pub fn missing() -> Self {
        Self {
            width: 1,
            height: 1,
            rgba: vec![80, 249, 48, 255],
        }
    }
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({} x {})", self.width, self.height)
    }
}

/// Something read from a file that some model still uses, and what the file
/// was like then.
struct Loaded<T> {
    modified: SystemTime,
    length: u64,
    content: Weak<T>,
}

/// What the models in memory have read from files. Decoding an image takes
/// most of the time of a reload, and the model on the screen has nearly
/// always the same images as the next.
pub struct Cache<T>(Mutex<Option<HashMap<PathBuf, Loaded<T>>>>);

impl<T> Cache<T> {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Reads a file, unless a model in memory still has it and the file has
    /// not changed since.
    pub fn get(
        &self,
        path: &Path,
        read: impl FnOnce(&Path) -> Result<T, String>,
    ) -> Result<Arc<T>, String> {
        // Without a time to compare, the file is read every time.
        let file = std::fs::metadata(path).ok();
        let state = file.and_then(|file| Some((file.modified().ok()?, file.len())));
        let mut loaded = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let loaded = loaded.get_or_insert_default();
        if let Some(known) = loaded.get(path) {
            if state == Some((known.modified, known.length)) {
                if let Some(content) = known.content.upgrade() {
                    return Ok(content);
                }
            }
        }
        let content = Arc::new(read(path)?);
        if let Some((modified, length)) = state {
            loaded.retain(|_, known| known.content.strong_count() > 0);
            let known = Loaded {
                modified,
                length,
                content: Arc::downgrade(&content),
            };
            loaded.insert(path.to_owned(), known);
        }
        Ok(content)
    }
}

/// Reads a PNG file, unless a model in memory still has the image.
pub fn shared(path: &Path) -> Result<Arc<Image>, String> {
    static LOADED: Cache<Image> = Cache::new();
    LOADED.get(path, read)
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
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => pixels
            .as_chunks::<2>()
            .0
            .iter()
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

/// The different images of a list, and the place in them of each one of it.
pub fn layers(images: &[Option<Arc<Image>>]) -> (Vec<Arc<Image>>, Vec<Option<usize>>) {
    let mut layers: Vec<Arc<Image>> = Vec::new();
    let places = images.iter().map(|image| {
        let image = image.as_ref()?;
        let known = layers.iter().position(|layer| Arc::ptr_eq(layer, image));
        Some(known.unwrap_or_else(|| {
            layers.push(image.clone());
            layers.len() - 1
        }))
    });
    let places = places.collect();
    (layers, places)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materials_with_one_image_share_its_layer() {
        let image = |width| {
            Some(Arc::new(Image {
                width,
                height: 1,
                rgba: vec![0; 4 * width as usize],
            }))
        };
        let (a, b) = (image(1), image(2));
        let (all, places) = layers(&[None, a.clone(), b.clone(), None, a, b]);
        assert_eq!(all.iter().map(|i| i.width).collect::<Vec<_>>(), [1, 2]);
        let expected = [None, Some(0), Some(1), None, Some(0), Some(1)];
        assert_eq!(places, expected);
    }

    #[test]
    fn an_image_is_kept_while_it_is_used_and_unchanged() {
        let path = std::env::temp_dir().join(format!("slime-shared-{}.png", std::process::id()));
        let save = |width: u32, rgb: &[u8]| {
            std::fs::write(&path, crate::png::bytes(width, 1, rgb)).unwrap();
        };
        save(1, &[255, 0, 0]);
        let red = shared(&path).unwrap();
        assert!(Arc::ptr_eq(&red, &shared(&path).unwrap()));
        // A changed file is read again, though the old image is in use.
        save(2, &[0, 0, 255, 0, 0, 255]);
        let blue = shared(&path).unwrap();
        assert_eq!((red.width, blue.width), (1, 2));
        assert_eq!(blue.rgba[..4], [0, 0, 255, 255]);
        // Nothing keeps an image that no model uses.
        let unused = Arc::downgrade(&blue);
        drop(blue);
        assert!(unused.upgrade().is_none());
        std::fs::remove_file(&path).unwrap();
        assert!(shared(&path).is_err());
    }
}

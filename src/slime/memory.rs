//! What building a model leaves behind for the next time. A function with the
//! same arguments always gives the same result, so after a parameter has
//! changed only the calls that it reaches have to be worked out again.
use super::eval::{Quickly, Value};
use super::syntax::{self, Form};
use super::*;

/// What a call or a definition came to.
pub struct Known {
    pub result: Value,
    /// The work it took.
    pub work: usize,
    /// Its arguments. The key of the call holds addresses of what is in
    /// them, which must not be used for anything else.
    pub _arguments: Vec<Value>,
    /// The build that it was made in, and the last one that asked for it.
    pub born: u32,
    pub used: u32,
}

/// A source file and everything that has been worked out from it.
pub struct Memory {
    pub source: String,
    /// Where paths start.
    pub folder: PathBuf,
    /// Kept as long as `known`, whose keys hold addresses in it.
    pub forms: Rc<[Form]>,
    pub known: Quickly<Vec<usize>, Known>,
    /// Every material that a paint has used so far. Shapes name them by
    /// place, so they stay where they are.
    pub materials: Vec<Material>,
    /// The paths of the height maps, each once.
    pub maps: Vec<Rc<str>>,
    /// The paths of the images on cards, each once.
    pub pictures: Vec<Rc<str>>,
    /// The height maps that a scatter had to read, the first ones of `maps`.
    pub heights: Vec<Arc<HeightMap>>,
    /// The number of this build. The first is 0.
    pub now: u32,
    /// The work of each build that is remembered, without what was known.
    pub made: Vec<(u32, usize)>,
    /// How many materials the first build had.
    first: usize,
    /// The last shape, and the number of its program.
    pub shape: Option<(u64, Shape)>,
}

/// Later builds together may leave this much work behind, or as much as the
/// first build took if that is more.
const LEAST: usize = 1_000_000;

impl Memory {
    pub fn new(source: &str, folder: &Path) -> Result<Self> {
        Ok(Self {
            source: source.to_owned(),
            folder: folder.to_owned(),
            forms: syntax::parse(source)?.into(),
            known: Default::default(),
            // Slot 0 is what nothing painted.
            materials: vec![Material::default()],
            maps: Vec::new(),
            pictures: Vec::new(),
            heights: Vec::new(),
            now: 0,
            made: Vec::new(),
            first: 0,
            shape: None,
        })
    }

    /// Gets ready for another build. False if it is better to start anew: a
    /// height map has changed, or too many materials are out of use.
    pub fn next(&mut self) -> bool {
        if self.now == 0 {
            self.first = self.materials.len();
        }
        let same = |(path, map): (&Rc<str>, &Arc<HeightMap>)| {
            let now = heights::shared(&self.folder.join(&**path));
            now.is_ok_and(|now| Arc::ptr_eq(&now, map))
        };
        if self.materials.len() > 2 * self.first + 256
            || !self.maps.iter().zip(&self.heights).all(same)
        {
            return false;
        }
        self.now += 1;
        self.forget();
        true
    }

    /// Lets go of what builds left behind long ago. The first build stays: a
    /// parameter usually comes back to where it was, and most of the model
    /// never depended on it.
    fn forget(&mut self) {
        let Some(((_, base), later)) = self.made.split_first() else {
            return;
        };
        let (mut left, mut kept) = ((*base).max(LEAST), 0);
        for (_, work) in later.iter().rev() {
            if *work > left {
                break;
            }
            left -= work;
            kept += 1;
        }
        let gone = later.len() - kept;
        if gone > 0 {
            self.made.drain(1..=gone);
            let oldest = self.made.get(1).map_or(self.now, |(build, _)| *build);
            self.known
                .retain(|_, known| known.born == 0 || known.used >= oldest);
        }
    }
}

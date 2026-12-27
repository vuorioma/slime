//! What building a model leaves behind for the next time. A function with the
//! same arguments always gives the same result, so after a parameter or the
//! file has changed only the calls that this reaches are worked out again.
use super::eval::{Quickly, Value};
use super::syntax::{self, Form};
use super::*;
use std::cell::OnceCell;
use std::ops::Range;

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
    pub parts: Rc<Vec<Part>>,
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
    /// The records of the last build. Material and map numbers in them hold as
    /// long as `materials` and `maps`.
    pub written: Option<Written>,
}

/// Later builds together may leave this much work behind, or as much as the
/// first build took if that is more.
const LEAST: usize = 1_000_000;

/// A definition of the file.
pub struct Part {
    pub form: Form,
    /// Where its text is in the source.
    place: Range<usize>,
    /// Every word in it that could be a name, each once. Only an edit asks.
    words: OnceCell<Vec<Box<str>>>,
}

impl Part {
    fn new(form: Form, place: Range<usize>) -> Self {
        let words = OnceCell::new();
        Self { form, place, words }
    }
    fn words(&self) -> &[Box<str>] {
        self.words.get_or_init(|| {
            let mut words: Quickly<&str, ()> = Default::default();
            self.form.words(&mut |word| {
                words.insert(word, ());
            });
            words.into_keys().map(Box::from).collect()
        })
    }
}

/// The definitions of a file. Whatever else is in it is a part too, and an
/// error later on.
fn parts(source: &str) -> Result<Vec<Part>> {
    let apart = syntax::pieces(source).and_then(|pieces| {
        let part = |(place, line): (Range<usize>, usize)| {
            let form = syntax::parse_from(line, &source[place.clone()])
                .ok()?
                .pop()?;
            Some(Part::new(form, place))
        };
        pieces.into_iter().map(part).collect()
    });
    match apart {
        Some(parts) => Ok(parts),
        None => {
            let forms = syntax::parse(source)?;
            Ok(forms
                .into_iter()
                .map(|form| Part::new(form, 0..0))
                .collect())
        }
    }
}

/// A definition of the new file: the place of the old one with its name if
/// that says the same, and what has to be read of it.
struct Found {
    was: Option<usize>,
    read: Option<Part>,
}

/// Finds the definitions of a new file in the old one, and reads only those
/// whose text is not there. Says of each whether all that is remembered of it
/// still holds: it says the same, and so does all that it uses. None if that
/// cannot be told.
fn compared(
    old_source: &str,
    old: &[Part],
    source: &str,
) -> Option<Vec<(Found, Range<usize>, bool)>> {
    let pieces = syntax::pieces(source)?;
    // Each name, and where it is in the old and in the new file.
    let mut places: Quickly<&str, [Option<usize>; 2]> = Default::default();
    let texts = old.iter().map(|part| &old_source[part.place.clone()]);
    let new_texts = pieces.iter().map(|(place, _)| &source[place.clone()]);
    let both = texts.enumerate().map(|text| (0, text));
    for (file, (i, text)) in both.chain(new_texts.enumerate().map(|text| (1, text))) {
        let place = &mut places.entry(syntax::title(text)?).or_default()[file];
        if place.replace(i).is_some() {
            return None;
        }
    }
    let mut found = Vec::with_capacity(pieces.len());
    for (place, line) in &pieces {
        let text = &source[place.clone()];
        let named = places[syntax::title(text)?][0];
        let same = named.filter(|i| &old_source[old[*i].place.clone()] == text);
        found.push(if same.is_some() {
            Found {
                was: same,
                read: None,
            }
        } else {
            let form = syntax::parse_from(*line, text).ok()?.pop()?;
            form.definition()?;
            // Only its lines or a comment may have changed.
            let was = named.filter(|i| old[*i].form.same(&form));
            let read = was.is_none().then(|| Part::new(form, place.clone()));
            Found { was, read }
        });
    }
    let mut holds: Vec<bool> = found.iter().map(|f| f.was.is_some()).collect();
    let mut uses = Vec::with_capacity(found.len());
    for (i, f) in found.iter().enumerate() {
        let part = f.read.as_ref().or(f.was.map(|i| &old[i]))?;
        // A word can also be a local name. Then this finds too much, which
        // costs time but is never wrong.
        let mut used = Vec::new();
        for word in part.words() {
            match places.get(&**word) {
                Some([_, Some(j)]) => used.push(*j),
                Some(_) => holds[i] = false,
                None => {}
            }
        }
        uses.push(used);
    }
    // The last definition that each one needs, by itself or through others.
    let mut last = vec![0; found.len()];
    loop {
        let mut settled = true;
        for (i, used) in uses.iter().enumerate() {
            if holds[i] && used.iter().any(|j| !holds[*j]) {
                holds[i] = false;
                settled = false;
            }
            let most = used.iter().map(|j| last[*j].max(*j)).max().unwrap_or(0);
            if most > last[i] {
                last[i] = most;
                settled = false;
            }
        }
        if settled {
            break;
        }
    }
    // A def only sees what is before it. If one may need more, what is
    // remembered could hide that error.
    for (i, f) in found.iter().enumerate() {
        let part = f.read.as_ref().or(f.was.map(|i| &old[i]))?;
        if last[i] > i && matches!(part.form.call(), Ok(("def", _))) {
            return None;
        }
    }
    let places = pieces.into_iter().map(|(place, _)| place);
    let all = found.into_iter().zip(places).zip(holds);
    Some(
        all.map(|((found, place), holds)| (found, place, holds))
            .collect(),
    )
}

impl Memory {
    pub fn new(source: &str, folder: &Path) -> Result<Self> {
        Ok(Self {
            source: source.to_owned(),
            folder: folder.to_owned(),
            parts: parts(source)?.into(),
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
            written: None,
        })
    }

    /// Goes over to another version of the file, and forgets the calls that
    /// may give something else in it. False if it is better to start anew. If
    /// the file cannot be read, everything stays as it was.
    pub fn edit(&mut self, source: &str) -> Result<bool> {
        if self.source == source {
            return Ok(true);
        }
        let Some(found) = compared(&self.source, &self.parts, source) else {
            // Without its brackets in order it is no other version yet.
            return syntax::parse(source).map(|_| false);
        };
        let Ok(old) = Rc::try_unwrap(std::mem::take(&mut self.parts)) else {
            return Ok(false);
        };
        // The keys of the calls hold addresses in the old forms, so those are
        // used on. Moving a form leaves what is in it where it is.
        let mut old: Vec<_> = old.into_iter().map(Some).collect();
        let mut alive: Quickly<usize, ()> = Default::default();
        let mut parts = Vec::with_capacity(found.len());
        for (found, place, holds) in found {
            let was = found.was.and_then(|i| old[i].take());
            let Some(mut part) = found.read.or(was) else {
                return Ok(false);
            };
            part.place = place;
            if let (true, Some((_, body))) = (holds, part.form.definition()) {
                alive.insert(std::ptr::from_ref(body) as usize, ());
            }
            parts.push(part);
        }
        // Before the rest of the old forms goes, whose addresses are in them.
        self.known.retain(|key, _| alive.contains_key(&key[0]));
        self.parts = Rc::new(parts);
        self.source = source.to_owned();
        Ok(!alive.is_empty())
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

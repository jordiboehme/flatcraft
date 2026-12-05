//! The font handle a session has: the faces FlatCraft ships, ready at once,
//! and the fonts of this computer, loaded on a thread.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
#[cfg(feature = "testing")]
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};

use flatcraft_core::text::{Coord, FontId};
use skrifa::raw::TableProvider as _;
use skrifa::raw::types::NameId;
use usvg::fontdb::{Database, ID, Source};

/// How many loaded faces a library keeps.
const FACE_CACHE: usize = 32;

/// How many font files a library keeps read beyond those its faces use:
/// the styles of one family usually come from one file, read once. Only
/// one, so a big collection the picker showed is not held.
const FILE_CACHE: usize = 1;

/// A family of fonts and its styles.
#[derive(Debug, Clone, PartialEq)]
pub struct Family {
    pub name: String,
    /// By weight, then upright before italic, then stretch.
    pub styles: Vec<StyleEntry>,
}

/// One style of a family.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleEntry {
    pub id: FontId,
    /// The font file and the face index in it, for faces read from a file.
    pub file: Option<(PathBuf, u32)>,
}

/// Whether the fonts of this computer are loaded yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadState {
    Loading,
    Ready,
}

/// Identifies a loaded face: its source, face index and variation
/// coordinates.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct FaceKey(pub u64);

/// A face, ready to shape and draw.
#[derive(Clone)]
pub struct Face {
    pub id: FontId,
    pub key: FaceKey,
    /// Already at the coordinates of `id`.
    pub font: skrifa::Font,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Face")
            .field("id", &self.id)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

/// The answer of [`FontLibrary::try_find`].
#[derive(Debug, Clone)]
pub enum Lookup {
    Found(Face),
    /// Not shipped and not on this computer.
    Missing,
    /// Not shipped, and the fonts of this computer are still loading.
    Loading,
}

/// The fonts a session can set text in. Cloning shares one library.
#[derive(Clone)]
pub struct FontLibrary(Arc<Inner>);

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<FontLibrary>();
};

impl std::fmt::Debug for FontLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FontLibrary").finish_non_exhaustive()
    }
}

struct Inner {
    state: Mutex<State>,
    ready: Condvar,
    /// Loaded faces, the most recently used last.
    faces: Mutex<Vec<Face>>,
    /// The bytes of the font files faces were read from.
    files: Mutex<Files>,
}

/// The bytes of font files, shared by every face read from one file, so a
/// collection of many faces is read and held once.
#[derive(Default)]
struct Files {
    /// The file read last (at most [`FILE_CACHE`]), the most recently
    /// used last.
    recent: Vec<(PathBuf, Arc<Vec<u8>>)>,
    /// Every file still held by a face.
    held: HashMap<PathBuf, Weak<Vec<u8>>>,
}

impl Files {
    fn get(&mut self, path: &Path) -> Option<Arc<Vec<u8>>> {
        let data = match self.recent.iter().position(|(p, _)| p == path) {
            Some(at) => self.recent.remove(at).1,
            None => self.held.get(path)?.upgrade()?,
        };
        self.keep(path, data.clone());
        Some(data)
    }

    fn keep(&mut self, path: &Path, data: Arc<Vec<u8>>) {
        self.recent.retain(|(p, _)| p != path);
        if self.recent.len() == FILE_CACHE {
            self.recent.remove(0);
        }
        self.held.retain(|_, w| w.strong_count() > 0);
        self.held.insert(path.to_path_buf(), Arc::downgrade(&data));
        self.recent.push((path.to_path_buf(), data));
    }
}

struct State {
    /// The faces beyond the shipped ones, once they are loaded.
    rest: Option<Arc<Tier>>,
    /// Every family: the shipped ones, and the rest once loaded.
    families: Arc<Vec<Family>>,
    /// Loads the rest on a thread once `start_loading` is called.
    pending: Option<Loader>,
}

/// Loads the faces beyond the shipped ones.
type Loader = Box<dyn FnOnce() -> Tier + Send>;

/// Faces of one font database.
struct Tier {
    db: Arc<Database>,
    entries: Vec<Entry>,
}

/// One style of a face of a database.
struct Entry {
    style: StyleEntry,
    /// The PostScript name of the face itself, for a named instance too.
    face_postscript: String,
    face: ID,
    key: FaceKey,
}

impl FontLibrary {
    /// The three IBM Plex Sans faces FlatCraft ships, ready at once. Never
    /// the fonts of this computer.
    pub fn shipped() -> Self {
        Self::with(Some(empty_tier()), None)
    }

    /// The shipped faces at once, and the fonts of this computer on a
    /// thread named `flatcraft-fonts` after [`start_loading`](Self::start_loading).
    pub fn shipped_and_system() -> Self {
        Self::with(
            None,
            Some(Box::new(|| {
                tier(crate::fonts::system_fonts(), Origin::Database)
            })),
        )
    }

    /// The shipped faces plus these font files, ready at once.
    pub fn fixed(extra: Vec<Vec<u8>>) -> Self {
        Self::with(Some(Arc::new(bytes_tier(extra))), None)
    }

    /// The shipped faces plus the fonts in these folders, ready at once.
    #[cfg(feature = "testing")]
    pub fn fixed_dirs(dirs: Vec<PathBuf>) -> Self {
        let mut db = Database::new();
        for dir in dirs {
            db.load_fonts_dir(dir);
        }
        Self::with(Some(Arc::new(tier(Arc::new(db), Origin::Database))), None)
    }

    /// Loading until `release` receives (or its sender is gone), then
    /// ready with the shipped faces plus `extra`.
    #[cfg(feature = "testing")]
    pub fn loading_until(extra: Vec<Vec<u8>>, release: Receiver<()>) -> Self {
        let lib = Self::with(None, None);
        spawn_loader(
            Arc::downgrade(&lib.0),
            Box::new(move || {
                let _ = release.recv();
                bytes_tier(extra)
            }),
        );
        lib
    }

    /// The shipped faces plus one copy of the font `bytes` per name of
    /// `names`, each listed as a family of that name, ready at once: a
    /// long font list for tests. A copy is found by its family and style;
    /// its faces are those of `bytes`.
    #[cfg(feature = "testing")]
    pub fn fixed_copies(bytes: Vec<u8>, names: &[String]) -> Self {
        let base = bytes_tier(vec![bytes]);
        let mut entries = Vec::new();
        for (n, name) in names.iter().enumerate() {
            for e in &base.entries {
                let mut style = e.style.clone();
                style.id.family.clone_from(name);
                style.id.postscript_name = format!("{}-{n}", style.id.postscript_name);
                let mut h = DefaultHasher::new();
                (e.key.0, n).hash(&mut h);
                entries.push(Entry {
                    style,
                    face_postscript: String::new(),
                    face: e.face,
                    key: FaceKey(h.finish()),
                });
            }
        }
        Self::with(
            Some(Arc::new(Tier {
                db: base.db,
                entries,
            })),
            None,
        )
    }

    /// Like [`shipped_and_system`](Self::shipped_and_system), but
    /// [`start_loading`](Self::start_loading) runs `load` in place of the
    /// system font load: the font files it returns become the rest.
    #[cfg(feature = "testing")]
    pub fn loading_with(load: impl FnOnce() -> Vec<Vec<u8>> + Send + 'static) -> Self {
        Self::with(None, Some(Box::new(move || bytes_tier(load()))))
    }

    fn with(rest: Option<Arc<Tier>>, pending: Option<Loader>) -> Self {
        let families = match &rest {
            Some(rest) => Arc::new(families_of(&[shipped_tier(), rest])),
            None => shipped_families(),
        };
        FontLibrary(Arc::new(Inner {
            state: Mutex::new(State {
                rest,
                families,
                pending,
            }),
            ready: Condvar::new(),
            faces: Mutex::new(Vec::new()),
            files: Mutex::default(),
        }))
    }

    /// Starts loading the fonts of this computer, once. Does nothing for a
    /// library that does not load them.
    pub fn start_loading(&self) {
        let pending = lock(&self.0.state).pending.take();
        if let Some(load) = pending {
            spawn_loader(Arc::downgrade(&self.0), load);
        }
    }

    pub fn state(&self) -> LoadState {
        if lock(&self.0.state).rest.is_some() {
            LoadState::Ready
        } else {
            LoadState::Loading
        }
    }

    /// The face for `id`, without waiting. The shipped faces come first;
    /// then a face with the same PostScript name (for a named style, the
    /// style's own); then one with the same family and style.
    pub fn try_find(&self, id: &FontId) -> Lookup {
        self.lookup(id, true)
    }

    /// Like [`try_find`](Self::try_find), but a face that is not loaded
    /// yet is loaded for this call only and never kept, so the faces the
    /// texts use stay loaded. For going through many faces once, as the
    /// single-line scan does.
    pub fn find_uncached(&self, id: &FontId) -> Lookup {
        self.lookup(id, false)
    }

    fn lookup(&self, id: &FontId, keep: bool) -> Lookup {
        let rest = lock(&self.0.state).rest.clone();
        let shipped = shipped_tier();
        let (tier, entry) = if let Some(e) = shipped.find(id) {
            (shipped, e)
        } else {
            match &rest {
                None => return Lookup::Loading,
                Some(rest) => match rest.find(id) {
                    Some(e) => (rest.as_ref(), e),
                    None => return Lookup::Missing,
                },
            }
        };
        let face = if keep {
            self.load(tier, entry)
        } else {
            self.load_once(tier, entry)
        };
        match face {
            Some(face) => Lookup::Found(face),
            None => Lookup::Missing,
        }
    }

    /// Whether a face for `id` is there, without waiting and without
    /// loading it: `None` while the fonts of this computer are still
    /// loading and `id` is not shipped. Finds as [`try_find`](Self::try_find) does.
    pub fn has(&self, id: &FontId) -> Option<bool> {
        if shipped_tier().find(id).is_some() {
            return Some(true);
        }
        let rest = lock(&self.0.state).rest.clone()?;
        Some(rest.find(id).is_some())
    }

    /// The families loaded so far, without waiting: sorted by name, case
    /// ignored, without the hidden families whose name starts with ".".
    /// Shared, so a call costs no copy of the list.
    pub fn families_now(&self) -> Arc<Vec<Family>> {
        lock(&self.0.state).families.clone()
    }

    /// Every family, once the fonts of this computer are loaded. Waits for
    /// them (and starts loading them), so only the font scan calls it.
    pub fn families(&self) -> Arc<Vec<Family>> {
        self.start_loading();
        let mut state = lock(&self.0.state);
        while state.rest.is_none() {
            state = self.0.ready.wait(state).unwrap_or_else(|e| e.into_inner());
        }
        state.families.clone()
    }

    /// The font a new text starts with: IBM Plex Sans SemiBold, shipped.
    pub fn default_font() -> FontId {
        FontId {
            postscript_name: "IBMPlexSans-SmBld".into(),
            family: "IBM Plex Sans".into(),
            style: "SemiBold".into(),
            weight: 600,
            italic: false,
            stretch: 5,
            coords: Vec::new(),
        }
    }

    /// The face of `entry`, from the cache or loaded now and kept.
    fn load(&self, tier: &Tier, entry: &Entry) -> Option<Face> {
        {
            let mut faces = lock(&self.0.faces);
            if let Some(at) = faces.iter().position(|f| f.key == entry.key) {
                let face = faces.remove(at);
                faces.push(face.clone());
                return Some(face);
            }
        }
        let face = read_face(tier, entry, &self.0.files)?;
        let mut faces = lock(&self.0.faces);
        if !faces.iter().any(|f| f.key == face.key) {
            if faces.len() == FACE_CACHE {
                faces.remove(0);
            }
            faces.push(face.clone());
        }
        Some(face)
    }

    /// The face of `entry`, from the cache (without moving it) or loaded
    /// now and not kept.
    fn load_once(&self, tier: &Tier, entry: &Entry) -> Option<Face> {
        let cached = lock(&self.0.faces)
            .iter()
            .find(|f| f.key == entry.key)
            .cloned();
        cached.or_else(|| read_face(tier, entry, &self.0.files))
    }
}

/// Reads the face of `entry` from its database, at its coordinates. A
/// face from a file shares the file's bytes in `files`.
fn read_face(tier: &Tier, entry: &Entry, files: &Mutex<Files>) -> Option<Face> {
    let font = load_font(&tier.db, entry.face, files)?;
    let coords = &entry.style.id.coords;
    let font = if coords.is_empty() {
        font
    } else {
        font.instance_builder()
            .variations(coords.iter().map(|c| (c.axis.as_str(), c.value)))
            .build()
    };
    Some(Face {
        id: entry.style.id.clone(),
        key: entry.key,
        font,
    })
}

/// Runs `load` on a thread named `flatcraft-fonts`, then makes the library
/// ready with what it loaded. A load that panics leaves only the shipped
/// faces, so the library never stays loading.
fn spawn_loader(weak: Weak<Inner>, load: Loader) {
    let worker = weak.clone();
    let result = std::thread::Builder::new()
        .name("flatcraft-fonts".into())
        .spawn(move || {
            let rest = std::panic::catch_unwind(std::panic::AssertUnwindSafe(load))
                .unwrap_or_else(|_| no_rest());
            finish(&worker, rest);
        });
    spawned(&weak, result);
}

/// After the loader thread was asked for: when the computer gave no
/// thread, the library is ready with only the shipped faces, as after a
/// load that panics, so it never stays loading.
fn spawned(weak: &Weak<Inner>, result: std::io::Result<std::thread::JoinHandle<()>>) {
    if result.is_err() {
        finish(weak, no_rest());
    }
}

/// No faces beyond the shipped ones.
fn no_rest() -> Tier {
    Tier {
        db: Arc::new(Database::new()),
        entries: Vec::new(),
    }
}

/// Makes the library ready with `rest`.
fn finish(weak: &Weak<Inner>, rest: Tier) {
    let Some(inner) = weak.upgrade() else {
        return;
    };
    let families = Arc::new(families_of(&[shipped_tier(), &rest]));
    let mut state = lock(&inner.state);
    state.rest = Some(Arc::new(rest));
    state.families = families;
    drop(state);
    inner.ready.notify_all();
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Loads a face as usvg does: shares the data when it is in memory. A
/// face from a file shares the bytes of that file with the other faces
/// read from it (`files`), so the file is read once.
fn load_font(db: &Database, id: ID, files: &Mutex<Files>) -> Option<skrifa::Font> {
    match db.face_source(id)? {
        (Source::Binary(data), index) => skrifa::Font::new(data, index),
        (Source::SharedFile(_, data), index) => skrifa::Font::new(data, index),
        (Source::File(path), index) => {
            let found = lock(files).get(&path);
            let data = match found {
                Some(data) => data,
                None => {
                    // Read without holding the lock: a big file takes a
                    // while.
                    let data = Arc::new(db.with_face_data(id, |data, _| data.to_vec())?);
                    let mut files = lock(files);
                    match files.get(&path) {
                        Some(read) => read,
                        None => {
                            files.keep(&path, data.clone());
                            data
                        }
                    }
                }
            };
            let shared: Arc<dyn AsRef<[u8]> + Send + Sync> = data;
            skrifa::Font::new(shared, index)
        }
    }
}

impl Tier {
    fn find(&self, id: &FontId) -> Option<&Entry> {
        let by_name = || {
            (!id.postscript_name.is_empty())
                .then(|| {
                    self.entries.iter().find(|e| {
                        e.style.id.postscript_name == id.postscript_name
                            || (e.face_postscript == id.postscript_name
                                && e.style.id.coords == id.coords)
                    })
                })
                .flatten()
        };
        by_name().or_else(|| {
            self.entries.iter().find(|e| {
                e.style.id.family.eq_ignore_ascii_case(&id.family) && e.style.id.style == id.style
            })
        })
    }
}

/// Where the faces of a tier come from, for their keys.
#[derive(Clone, Copy)]
enum Origin {
    Shipped,
    Database,
}

/// The three IBM Plex Sans faces FlatCraft ships.
fn shipped_tier() -> &'static Tier {
    static SHIPPED: OnceLock<Tier> = OnceLock::new();
    SHIPPED.get_or_init(|| {
        let mut db = Database::new();
        for bytes in crate::fonts::PLEX_SANS_FACES {
            db.load_font_source(Source::Binary(Arc::new(bytes)));
        }
        tier(Arc::new(db), Origin::Shipped)
    })
}

fn shipped_families() -> Arc<Vec<Family>> {
    static FAMILIES: OnceLock<Arc<Vec<Family>>> = OnceLock::new();
    FAMILIES
        .get_or_init(|| Arc::new(families_of(&[shipped_tier()])))
        .clone()
}

fn empty_tier() -> Arc<Tier> {
    Arc::new(no_rest())
}

fn bytes_tier(extra: Vec<Vec<u8>>) -> Tier {
    let mut db = Database::new();
    for bytes in extra {
        db.load_font_data(bytes);
    }
    tier(Arc::new(db), Origin::Database)
}

/// Lists the styles of every face of `db`.
fn tier(db: Arc<Database>, origin: Origin) -> Tier {
    let mut entries = Vec::new();
    for (n, info) in db.faces().enumerate() {
        let source = source_hash(&info.source, origin, n);
        db.with_face_data(info.id, |data, index| {
            face_entries(info, data, index, source, &mut entries);
        });
    }
    Tier { db, entries }
}

/// Identifies where a face's data comes from, the same for the same file
/// or the same bytes, so caches keyed by [`FaceKey`] stay right across
/// libraries.
fn source_hash(source: &Source, origin: Origin, n: usize) -> u64 {
    let mut h = DefaultHasher::new();
    match (origin, source) {
        (Origin::Shipped, _) => ("shipped", n).hash(&mut h),
        (_, Source::Binary(data)) => ("bytes", (**data).as_ref()).hash(&mut h),
        (_, Source::File(path) | Source::SharedFile(path, _)) => ("file", path).hash(&mut h),
    }
    h.finish()
}

fn face_key(source: u64, index: u32, coords: &[Coord]) -> FaceKey {
    let mut h = DefaultHasher::new();
    (source, index).hash(&mut h);
    for c in coords {
        (c.axis.as_str(), c.value.to_bits()).hash(&mut h);
    }
    FaceKey(h.finish())
}

/// The styles of one face: one per named instance of a variable font, else
/// one.
fn face_entries(
    info: &usvg::fontdb::FaceInfo,
    data: &[u8],
    index: u32,
    source: u64,
    out: &mut Vec<Entry>,
) {
    let Some((family, _)) = info.families.first() else {
        return;
    };
    let Ok(font) = skrifa::raw::FontRef::from_index(data, index) else {
        return;
    };
    let names = skrifa::font::name::Names::from_sfnt(&font);
    let name = |id: NameId| {
        names
            .get(id)
            .and_then(|n| n.english_or_first())
            .map(|s| s.name().to_string())
    };
    let file = match &info.source {
        Source::File(path) | Source::SharedFile(path, _) => Some((path.clone(), index)),
        Source::Binary(_) => None,
    };
    let base = FontId {
        postscript_name: info.post_script_name.clone(),
        family: family.clone(),
        style: name(NameId::TYPOGRAPHIC_SUBFAMILY_NAME)
            .or_else(|| name(NameId::SUBFAMILY_NAME))
            .unwrap_or_default(),
        weight: info.weight.0,
        italic: info.style != usvg::fontdb::Style::Normal,
        stretch: info.stretch.to_number(),
        coords: Vec::new(),
    };
    let mut push = |id: FontId| {
        out.push(Entry {
            key: face_key(source, index, &id.coords),
            face_postscript: info.post_script_name.clone(),
            face: info.id,
            style: StyleEntry {
                id,
                file: file.clone(),
            },
        });
    };
    let instances = font.fvar().ok().and_then(|fvar| {
        let axes = fvar.axes().ok()?;
        let instances = fvar.instances().ok()?;
        Some((axes, instances))
    });
    let Some((axes, instances)) = instances.filter(|(_, i)| !i.is_empty()) else {
        push(base);
        return;
    };
    for instance in instances.iter().flatten() {
        let coords: Vec<Coord> = axes
            .iter()
            .zip(instance.coordinates.iter())
            .map(|(axis, value)| Coord {
                axis: axis.axis_tag().to_string(),
                value: value.get().to_f32(),
            })
            .collect();
        let at = |tag: &str| coords.iter().find(|c| c.axis == tag).map(|c| c.value);
        let mut id = base.clone();
        id.style = name(instance.subfamily_name_id).unwrap_or_default();
        id.postscript_name = instance
            .post_script_name_id
            .and_then(name)
            .unwrap_or_default();
        if let Some(w) = at("wght") {
            id.weight = w.round().clamp(1.0, 1000.0) as u16;
        }
        if let Some(w) = at("wdth") {
            id.stretch = width_class(w);
        }
        if let Some(i) = at("ital") {
            id.italic = i >= 0.5;
        } else if let Some(s) = at("slnt") {
            id.italic = s != 0.0;
        }
        id.coords = coords;
        push(id);
    }
}

/// The OS/2 width class (1 to 9) nearest to a width in percent.
fn width_class(percent: f32) -> u16 {
    const CLASSES: [f32; 9] = [50.0, 62.5, 75.0, 87.5, 100.0, 112.5, 125.0, 150.0, 200.0];
    let mut best = 0;
    for (i, c) in CLASSES.iter().enumerate() {
        if (c - percent).abs() < (CLASSES[best] - percent).abs() {
            best = i;
        }
    }
    best as u16 + 1
}

/// The families of the tiers, earlier tiers first: a style already listed
/// in a family (same style name and coordinates) is not listed again.
fn families_of(tiers: &[&Tier]) -> Vec<Family> {
    let mut families: Vec<Family> = Vec::new();
    for entry in tiers.iter().flat_map(|t| t.entries.iter()) {
        let id = &entry.style.id;
        if id.family.starts_with('.') {
            continue;
        }
        let family = match families.iter_mut().position(|f| f.name == id.family) {
            Some(at) => &mut families[at],
            None => {
                families.push(Family {
                    name: id.family.clone(),
                    styles: Vec::new(),
                });
                families.last_mut().expect("just pushed")
            }
        };
        if !family
            .styles
            .iter()
            .any(|s| s.id.style == id.style && s.id.coords == id.coords)
        {
            family.styles.push(entry.style.clone());
        }
    }
    families.sort_by_cached_key(|f| f.name.to_lowercase());
    for family in &mut families {
        family
            .styles
            .sort_by_key(|s| (s.id.weight, s.id.italic, s.id.stretch));
    }
    families
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::testing::fixture_font;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    fn wait_ready(lib: &FontLibrary) {
        let start = Instant::now();
        while lib.state() == LoadState::Loading {
            assert!(start.elapsed() < Duration::from_secs(10), "never ready");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn found(lookup: Lookup) -> Face {
        match lookup {
            Lookup::Found(face) => face,
            other => panic!("not found: {other:?}"),
        }
    }

    fn first_face(bytes: Vec<u8>) -> FontId {
        FontLibrary::fixed(vec![bytes])
            .families_now()
            .iter()
            .flat_map(|f| f.styles.iter())
            .find(|s| s.id.family != "IBM Plex Sans")
            .map(|s| s.id.clone())
            .expect("a face")
    }

    /// The area of the outline of `c`, in font units squared.
    fn ink_area(face: &Face, c: char) -> f64 {
        use skrifa::font::glyph::outline::{DrawOptions, PathSink};
        struct Sink(kurbo::BezPath);
        impl PathSink for Sink {
            fn move_to(&mut self, x: f32, y: f32) {
                self.0.move_to((x as f64, y as f64));
            }
            fn line_to(&mut self, x: f32, y: f32) {
                self.0.line_to((x as f64, y as f64));
            }
            fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
                self.0.quad_to((cx as f64, cy as f64), (x as f64, y as f64));
            }
            fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
                self.0.curve_to(
                    (a as f64, b as f64),
                    (c as f64, d as f64),
                    (x as f64, y as f64),
                );
            }
            fn close(&mut self) {
                self.0.close_path();
            }
        }
        let gid = face.font.charmap().map_unicode(c).expect("mapped");
        let mut sink = Sink(kurbo::BezPath::new());
        face.font
            .outline_glyphs()
            .get(gid)
            .expect("an outline")
            .draw(
                &DrawOptions::default(),
                skrifa::DrawMemory::Scratch,
                &mut sink,
            )
            .expect("drawn");
        kurbo::Shape::area(&sink.0).abs()
    }

    #[test]
    fn the_shipped_faces_are_one_family() {
        let families = FontLibrary::shipped().families_now();
        assert_eq!(families.len(), 1, "{families:?}");
        assert_eq!(families[0].name, "IBM Plex Sans");
        let styles: Vec<_> = families[0]
            .styles
            .iter()
            .map(|s| {
                (
                    s.id.style.as_str(),
                    s.id.weight,
                    s.id.postscript_name.as_str(),
                )
            })
            .collect();
        assert_eq!(
            styles,
            [
                ("Regular", 400, "IBMPlexSans"),
                ("Medium", 500, "IBMPlexSans-Medm"),
                ("SemiBold", 600, "IBMPlexSans-SmBld"),
            ]
        );
        assert!(families[0].styles.iter().all(|s| s.file.is_none()));
        let default = families[0].styles[2].id.clone();
        assert_eq!(default, FontLibrary::default_font());
    }

    #[test]
    fn the_default_font_never_waits() {
        let (_tx, rx) = mpsc::channel();
        let lib = FontLibrary::loading_until(vec![], rx);
        assert_eq!(lib.state(), LoadState::Loading);
        let face = found(lib.try_find(&FontLibrary::default_font()));
        assert_eq!(face.id, FontLibrary::default_font());
        assert_eq!(lib.state(), LoadState::Loading);
    }

    #[test]
    fn a_font_not_shipped_is_loading_then_found() {
        let hebrew = first_face(fixture_font("IBMPlexSansHebrew-Regular.ttf"));
        let (tx, rx) = mpsc::channel();
        let lib =
            FontLibrary::loading_until(vec![fixture_font("IBMPlexSansHebrew-Regular.ttf")], rx);
        assert!(matches!(lib.try_find(&hebrew), Lookup::Loading));
        assert_eq!(lib.families_now().len(), 1, "only the shipped family yet");
        tx.send(()).unwrap();
        wait_ready(&lib);
        assert_eq!(found(lib.try_find(&hebrew)).id, hebrew);
        assert_eq!(lib.families().len(), 2);
    }

    #[test]
    fn named_styles_of_a_variable_font_are_styles() {
        let lib = FontLibrary::fixed(vec![fixture_font("IBMPlexMonoVar-Roman.ttf")]);
        let families = lib.families_now();
        let mono = families
            .iter()
            .find(|f| f.name == "IBM Plex Mono Var")
            .unwrap_or_else(|| panic!("{families:?}"));
        let names: Vec<_> = mono.styles.iter().map(|s| s.id.style.as_str()).collect();
        assert_eq!(names.len(), 8, "{names:?}");
        assert_eq!(names[0], "Thin");
        assert_eq!(names[7], "Bold");
        let bold = &mono.styles[7].id;
        assert_eq!(bold.postscript_name, "IBMPlexMonoVar-Bold");
        assert_eq!(bold.weight, 700);
        assert_eq!(
            bold.coords,
            [Coord {
                axis: "wght".into(),
                value: 700.0
            }]
        );
        let thin = &mono.styles[0].id;
        let bold_face = found(lib.try_find(bold));
        let thin_face = found(lib.try_find(thin));
        assert_ne!(bold_face.key, thin_face.key);
        let (b, t) = (ink_area(&bold_face, 'H'), ink_area(&thin_face, 'H'));
        assert!(b > 2.0 * t, "bold {b}, thin {t}");
    }

    #[test]
    fn a_font_is_found_by_postscript_name_then_family_and_style() {
        let lib = FontLibrary::fixed(vec![fixture_font("IBMPlexSansHebrew-Regular.ttf")]);
        let hebrew = first_face(fixture_font("IBMPlexSansHebrew-Regular.ttf"));
        let mut id = hebrew.clone();
        id.family = "Not A Family".into();
        assert_eq!(found(lib.try_find(&id)).id, hebrew);
        let mut id = hebrew.clone();
        id.postscript_name = "NotAFont-Regular".into();
        assert_eq!(found(lib.try_find(&id)).id, hebrew);
        let mut id = hebrew.clone();
        id.postscript_name = String::new();
        assert_eq!(found(lib.try_find(&id)).id, hebrew);
        let mut id = hebrew.clone();
        id.postscript_name = "NotAFont-Regular".into();
        id.family = "Not A Family".into();
        assert!(matches!(lib.try_find(&id), Lookup::Missing));
    }

    #[test]
    fn a_shipped_face_wins_over_a_copy_with_the_same_name() {
        let semibold = crate::fonts::PLEX_SANS_FACES[2].to_vec();
        let lib = FontLibrary::fixed(vec![semibold]);
        let shipped = found(FontLibrary::shipped().try_find(&FontLibrary::default_font()));
        let face = found(lib.try_find(&FontLibrary::default_font()));
        assert_eq!(face.key, shipped.key);
        // The copy is a face of its own: it would have another key.
        let copy = lib.0.state.lock().unwrap().rest.clone().unwrap();
        assert_ne!(copy.entries[0].key, shipped.key);
        assert_eq!(copy.entries[0].style.id, FontLibrary::default_font());
    }

    #[test]
    fn a_face_is_loaded_once() {
        let lib = FontLibrary::fixed(vec![fixture_font("IBMPlexMonoVar-Roman.ttf")]);
        let a = found(lib.try_find(&FontLibrary::default_font()));
        let b = found(lib.try_find(&FontLibrary::default_font()));
        assert_eq!(a.key, b.key);
        assert_eq!(lib.0.faces.lock().unwrap().len(), 1);
        let mut styles = 0;
        for f in lib.families_now().iter() {
            for s in &f.styles {
                found(lib.try_find(&s.id));
                found(lib.try_find(&s.id));
                styles += 1;
            }
        }
        assert!(styles > 3, "the variable font adds styles");
        assert_eq!(lib.0.faces.lock().unwrap().len(), styles);
    }

    #[test]
    fn the_face_cache_keeps_the_32_last_faces() {
        // Five copies of a font with 8 named styles: 40 faces, each with
        // its own key, since each comes from its own file.
        let dir = tempfile::tempdir().unwrap();
        let bytes = fixture_font("IBMPlexMonoVar-Roman.ttf");
        for n in 0..5 {
            std::fs::write(dir.path().join(format!("mono{n}.ttf")), &bytes).unwrap();
        }
        let lib = FontLibrary::fixed_dirs(vec![dir.path().to_path_buf()]);
        let rest = lib.0.state.lock().unwrap().rest.clone().unwrap();
        assert_eq!(rest.entries.len(), 40);
        let keys = |lib: &FontLibrary| -> Vec<FaceKey> {
            lib.0.faces.lock().unwrap().iter().map(|f| f.key).collect()
        };
        for e in &rest.entries {
            lib.load(&rest, e).expect("loaded");
        }
        let kept = keys(&lib);
        assert_eq!(kept.len(), FACE_CACHE);
        let expected: Vec<FaceKey> = rest.entries[8..].iter().map(|e| e.key).collect();
        assert_eq!(kept, expected, "the oldest 8 are gone");
        // A face used again moves to the end and is not dropped next.
        lib.load(&rest, &rest.entries[8]).unwrap();
        lib.load(&rest, &rest.entries[0]).unwrap();
        let kept = keys(&lib);
        assert_eq!(kept.len(), FACE_CACHE);
        assert!(kept.contains(&rest.entries[8].key));
        assert!(!kept.contains(&rest.entries[9].key));
        assert_eq!(kept.last(), Some(&rest.entries[0].key));
    }

    #[test]
    fn an_uncached_find_keeps_the_faces_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = fixture_font("IBMPlexMonoVar-Roman.ttf");
        for n in 0..5 {
            std::fs::write(dir.path().join(format!("mono{n}.ttf")), &bytes).unwrap();
        }
        let lib = FontLibrary::fixed_dirs(vec![dir.path().to_path_buf()]);
        let keys = |lib: &FontLibrary| -> Vec<FaceKey> {
            lib.0.faces.lock().unwrap().iter().map(|f| f.key).collect()
        };
        let used = found(lib.try_find(&FontLibrary::default_font()));
        let rest = lib.0.state.lock().unwrap().rest.clone().unwrap();
        assert!(rest.entries.len() > FACE_CACHE);
        for e in &rest.entries {
            let face = lib.load_once(&rest, e).expect("loaded");
            assert_eq!(face.key, e.key);
        }
        for family in lib.families_now().iter() {
            for style in &family.styles {
                assert_eq!(found(lib.find_uncached(&style.id)).id, style.id);
            }
        }
        assert_eq!(keys(&lib), [used.key], "nothing new is kept");
        // A face already kept is found there and stays.
        assert_eq!(
            found(lib.find_uncached(&FontLibrary::default_font())).key,
            used.key
        );
        assert_eq!(keys(&lib), [used.key]);
    }

    #[test]
    fn a_load_that_panics_leaves_the_shipped_faces() {
        let lib = FontLibrary::loading_with(|| panic!("a broken font"));
        assert_eq!(lib.state(), LoadState::Loading);
        let families = lib.families();
        assert_eq!(lib.state(), LoadState::Ready);
        assert_eq!(families.len(), 1);
        assert_eq!(families[0].name, "IBM Plex Sans");
        let hebrew = first_face(fixture_font("IBMPlexSansHebrew-Regular.ttf"));
        assert!(matches!(lib.try_find(&hebrew), Lookup::Missing));
        assert!(matches!(
            lib.try_find(&FontLibrary::default_font()),
            Lookup::Found(_)
        ));
    }

    #[test]
    fn the_styles_of_one_font_file_share_its_bytes() {
        let path = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/fonts/IBMPlexMonoVar-Roman.ttf"
        ));
        let hebrew = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/fonts/IBMPlexSansHebrew-Regular.ttf"
        ));
        let mut db = Database::new();
        db.load_font_file(&path).unwrap();
        db.load_font_file(&hebrew).unwrap();
        let lib = FontLibrary::with(Some(Arc::new(tier(Arc::new(db), Origin::Database))), None);
        let styles: Vec<FontId> = lib
            .families_now()
            .iter()
            .filter(|f| f.name != "IBM Plex Sans" && f.name != "IBM Plex Sans Hebrew")
            .flat_map(|f| f.styles.iter().map(|s| s.id.clone()))
            .collect();
        assert!(styles.len() >= 3, "{styles:?}");
        let bytes = |face: &Face| match face.font.source() {
            skrifa::font::Source::Blob(b) => b.as_ptr(),
            skrifa::font::Source::TableFunction(_) => panic!("not bytes"),
        };
        let a = found(lib.try_find(&styles[0]));
        let b = found(lib.try_find(&styles[1]));
        assert_ne!(a.key, b.key);
        assert_eq!(bytes(&a), bytes(&b));
        // The picker's faces, not kept, share them too.
        let c = found(lib.find_uncached(&styles[2]));
        assert_eq!(bytes(&c), bytes(&a));
        // While a face holds the file, it is not read again, however many
        // other files were read since.
        lock(&lib.0.files).recent.clear();
        let d = found(lib.find_uncached(&styles[2]));
        assert_eq!(bytes(&d), bytes(&a));
        // Only the file read last is kept for nothing: a picker row of
        // another family lets go of the one before.
        let other = lib
            .families_now()
            .iter()
            .find(|f| f.name == "IBM Plex Sans Hebrew")
            .map(|f| f.styles[0].id.clone())
            .expect("Hebrew");
        drop(found(lib.find_uncached(&other)));
        let recent: Vec<PathBuf> = lock(&lib.0.files)
            .recent
            .iter()
            .map(|(p, _)| p.clone())
            .collect();
        assert_eq!(recent, std::slice::from_ref(&hebrew));
        assert!(lock(&lib.0.files).get(&hebrew).is_some());
        // Once nothing holds it, the file is let go.
        drop((a, b, c, d));
        lib.0.faces.lock().unwrap().clear();
        lock(&lib.0.files).recent.clear();
        assert!(lock(&lib.0.files).get(&path).is_none());
    }

    #[test]
    fn a_thread_that_cannot_start_leaves_the_shipped_faces() {
        let lib = FontLibrary::with(None, None);
        assert_eq!(lib.state(), LoadState::Loading);
        spawned(
            &Arc::downgrade(&lib.0),
            Err(std::io::Error::other("no thread")),
        );
        assert_eq!(lib.state(), LoadState::Ready);
        let families = lib.families_now();
        assert_eq!(families.len(), 1);
        assert_eq!(families[0].name, "IBM Plex Sans");
    }

    #[test]
    fn a_load_waits_for_start_loading() {
        let lib = FontLibrary::loading_with(|| vec![fixture_font("IBMPlexSansHebrew-Regular.ttf")]);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(lib.state(), LoadState::Loading);
        lib.start_loading();
        wait_ready(&lib);
        assert_eq!(lib.families_now().len(), 2);
    }
}

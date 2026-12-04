//! The single-line scan: which faces of the library are single-line pen
//! fonts, for the font picker's filter and `fonts.list`. It runs on a
//! thread named `flatcraft-font-scan` and loads one face at a time. The
//! answers for font files are kept in `font-scan.json` in the config dir
//! (the path, face index, size, modification time and the answer, never
//! font data), so a later start knows them at once. Faces without a file
//! (the shipped ones) are scanned in memory and never written.
//!
//! A text never asks the scan: it asks its own face when it is built.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use flatcraft_core::text::FontId;
use flatcraft_import::text::library::{FontLibrary, Lookup, StyleEntry};
use flatcraft_import::text::single_line::is_single_line;
use serde::{Deserialize, Serialize};

/// The file of the scan's answers in the config dir.
pub fn cache_path(config_dir: &Path) -> PathBuf {
    config_dir.join("font-scan.json")
}

/// A scan over every face of a library. Shared by the session and the
/// window as `Arc`.
pub struct Scan {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    done: usize,
    of: usize,
    finished: bool,
    answers: HashMap<StyleKey, bool>,
    /// Every style to scan, once the fonts are loaded.
    styles: Vec<StyleKey>,
}

impl std::fmt::Debug for Scan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (done, of) = self.progress();
        f.debug_struct("Scan")
            .field("done", &done)
            .field("of", &of)
            .finish_non_exhaustive()
    }
}

/// A style, as fonts.list and the picker name it.
#[derive(Clone, PartialEq, Eq, Hash)]
struct StyleKey {
    postscript_name: String,
    family: String,
    style: String,
    coords: Vec<(String, u32)>,
}

impl StyleKey {
    fn of(id: &FontId) -> Self {
        Self {
            postscript_name: id.postscript_name.clone(),
            family: id.family.clone(),
            style: id.style.clone(),
            coords: id
                .coords
                .iter()
                .map(|c| (c.axis.clone(), c.value.to_bits()))
                .collect(),
        }
    }
}

/// One answer in `font-scan.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    path: String,
    index: u32,
    size: u64,
    modified_s: f64,
    single_line: bool,
}

impl Scan {
    /// Starts scanning `lib` on a thread. It waits there for the fonts of
    /// this computer, never here. Answers for font files come from
    /// `font-scan.json` in `config_dir` while the file's size and time are
    /// the same, and the file is written again at the end.
    pub fn start(lib: &FontLibrary, config_dir: &Path) -> Arc<Scan> {
        let scan = Arc::new(Scan {
            state: Mutex::new(State::default()),
        });
        let (worker, lib, path) = (scan.clone(), lib.clone(), cache_path(config_dir));
        let spawned = std::thread::Builder::new()
            .name("flatcraft-font-scan".into())
            .spawn(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    worker.run(&lib, &path);
                }));
                worker.finish();
            });
        if spawned.is_err() {
            scan.finish();
        }
        scan
    }

    /// How many faces are scanned, of how many. `(0, 0)` while the fonts
    /// of this computer are still loading.
    pub fn progress(&self) -> (usize, usize) {
        let s = lock(&self.state);
        (s.done, s.of)
    }

    /// True once every face is scanned.
    pub fn is_done(&self) -> bool {
        lock(&self.state).finished
    }

    /// Whether the face `id` is a single-line pen font; `None` until it is
    /// scanned.
    pub fn single_line(&self, id: &FontId) -> Option<bool> {
        lock(&self.state).answers.get(&StyleKey::of(id)).copied()
    }

    fn run(&self, lib: &FontLibrary, path: &Path) {
        let cached = read_cache(path);
        let families = lib.families();
        let styles: Vec<&StyleEntry> = families.iter().flat_map(|f| f.styles.iter()).collect();
        {
            let mut s = lock(&self.state);
            s.of = styles.len();
            s.styles = styles.iter().map(|st| StyleKey::of(&st.id)).collect();
        }
        // The answers of this scan for each font file and face index; the
        // named styles of a variable font share their file's answer.
        let mut files: HashMap<(String, u32), Entry> = HashMap::new();
        for style in styles {
            #[cfg(test)]
            tests::break_here(path);
            let answer = match &style.file {
                Some((file, index)) => {
                    let name = file.to_string_lossy().into_owned();
                    match files.get(&(name.clone(), *index)) {
                        Some(e) => e.single_line,
                        None => {
                            let stamp = stamp(file);
                            let hit = stamp.and_then(|(size, modified_s)| {
                                cached.iter().find(|e| {
                                    e.path == name
                                        && e.index == *index
                                        && e.size == size
                                        && e.modified_s == modified_s
                                })
                            });
                            let single_line = match hit {
                                Some(e) => e.single_line,
                                None => scan_face(lib, &style.id),
                            };
                            if let Some((size, modified_s)) = stamp {
                                files.insert(
                                    (name.clone(), *index),
                                    Entry {
                                        path: name,
                                        index: *index,
                                        size,
                                        modified_s,
                                        single_line,
                                    },
                                );
                            }
                            single_line
                        }
                    }
                }
                None => scan_face(lib, &style.id),
            };
            let mut s = lock(&self.state);
            s.answers.insert(StyleKey::of(&style.id), answer);
            s.done += 1;
        }
        let mut entries: Vec<Entry> = files.into_values().collect();
        entries.sort_by(|a, b| (&a.path, a.index).cmp(&(&b.path, b.index)));
        if entries != cached
            && let Ok(json) = serde_json::to_vec_pretty(&entries)
        {
            // Only a cache: a folder that cannot be written costs a scan
            // at the next start, nothing more.
            let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
            let _ = flatcraft_core::fsio::write_atomic(path, &json);
        }
    }

    /// Marks the scan done, also after a face that broke it: a style it
    /// did not reach is not single-line.
    fn finish(&self) {
        let mut s = lock(&self.state);
        let State {
            answers, styles, ..
        } = &mut *s;
        for key in styles.iter() {
            answers.entry(key.clone()).or_insert(false);
        }
        s.done = s.of;
        s.finished = true;
    }
}

/// Whether the face `id` is single-line. A face that cannot be loaded, or
/// that breaks the test, is not. The face is loaded for this test only, so
/// the faces the texts use stay loaded.
fn scan_face(lib: &FontLibrary, id: &FontId) -> bool {
    match lib.find_uncached(id) {
        Lookup::Found(face) => {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| is_single_line(&face)))
                .unwrap_or(false)
        }
        Lookup::Missing | Lookup::Loading => false,
    }
}

/// The size and modification time (seconds since 1970) of `file`.
fn stamp(file: &Path) -> Option<(u64, f64)> {
    let meta = std::fs::metadata(file).ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((meta.len(), modified.as_secs_f64()))
}

/// The answers in `path`; none when it is missing or broken.
fn read_cache(path: &Path) -> Vec<Entry> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_import::text::testing::fixture_font;
    use std::time::{Duration, Instant, SystemTime};

    /// The cache path of the scan that breaks before its first face.
    static BREAK: Mutex<Option<PathBuf>> = Mutex::new(None);

    /// Panics in the scan whose cache is at the path [`BREAK`] names.
    pub(super) fn break_here(path: &Path) {
        if lock(&BREAK).as_deref() == Some(path) {
            panic!("a scan that breaks");
        }
    }

    #[test]
    fn a_broken_scan_still_answers_every_face() {
        let config = tempfile::tempdir().unwrap();
        let lib = flatcraft_import::text::testing::fixed_library();
        *lock(&BREAK) = Some(cache_path(config.path()));
        let scan = Scan::start(&lib, config.path());
        wait(&scan);
        let (done, of) = scan.progress();
        assert_eq!(done, of);
        assert!(of >= 14);
        for family in lib.families_now().iter() {
            for style in &family.styles {
                assert_eq!(scan.single_line(&style.id), Some(false), "{:?}", style.id);
            }
        }
    }

    fn wait(scan: &Scan) {
        let start = Instant::now();
        while !scan.is_done() {
            assert!(start.elapsed() < Duration::from_secs(30), "never done");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn entries(config: &Path) -> Vec<Entry> {
        serde_json::from_slice(&std::fs::read(cache_path(config)).unwrap()).unwrap()
    }

    fn write(config: &Path, entries: &[Entry]) {
        std::fs::write(cache_path(config), serde_json::to_vec(entries).unwrap()).unwrap();
    }

    #[test]
    fn the_scan_answers_and_is_cached() {
        let fonts = tempfile::tempdir().unwrap();
        let config = tempfile::tempdir().unwrap();
        let font = fonts.path().join("Relief.ttf");
        std::fs::write(&font, fixture_font("ReliefSingleLineCAD-Regular.ttf")).unwrap();
        let lib = FontLibrary::fixed_dirs(vec![fonts.path().to_path_buf()]);
        let families = lib.families_now();
        let relief = families
            .iter()
            .find(|f| f.name == "Relief SingleLine CAD")
            .map(|f| f.styles[0].clone())
            .expect("Relief");
        let (file, index) = relief.file.clone().expect("a file");

        let scan = Scan::start(&lib, config.path());
        wait(&scan);
        assert_eq!(scan.progress(), (4, 4));
        assert_eq!(scan.single_line(&relief.id), Some(true));
        assert_eq!(scan.single_line(&FontLibrary::default_font()), Some(false));
        assert_eq!(
            cache_path(config.path()),
            config.path().join("font-scan.json")
        );
        // Only the font file is written, not the shipped faces.
        let cached = entries(config.path());
        assert_eq!(cached.len(), 1, "{cached:?}");
        assert_eq!(cached[0].path, file.to_string_lossy());
        assert_eq!(cached[0].index, index);
        assert!(cached[0].single_line);

        // A second scan takes the answer from the file: a false answer
        // there shows it did not look at the face.
        let mut wrong = cached.clone();
        wrong[0].single_line = false;
        write(config.path(), &wrong);
        let again = Scan::start(&lib, config.path());
        wait(&again);
        assert_eq!(again.single_line(&relief.id), Some(false));

        // A new time scans again.
        let later = SystemTime::now() + Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&font)
            .unwrap()
            .set_modified(later)
            .unwrap();
        let fresh = Scan::start(&lib, config.path());
        wait(&fresh);
        assert_eq!(fresh.single_line(&relief.id), Some(true));
        assert!(entries(config.path())[0].single_line);

        // So does a new size at the same time.
        let mut wrong = entries(config.path());
        wrong[0].single_line = false;
        write(config.path(), &wrong);
        let mut bytes = std::fs::read(&font).unwrap();
        bytes.extend_from_slice(&[0; 4]);
        std::fs::write(&font, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&font)
            .unwrap()
            .set_modified(later)
            .unwrap();
        let sized = Scan::start(&lib, config.path());
        wait(&sized);
        assert_eq!(sized.single_line(&relief.id), Some(true));

        // A broken file is ignored and written again.
        std::fs::write(cache_path(config.path()), b"not json").unwrap();
        let mended = Scan::start(&lib, config.path());
        wait(&mended);
        assert_eq!(mended.single_line(&relief.id), Some(true));
        assert_eq!(entries(config.path()).len(), 1);
    }
}

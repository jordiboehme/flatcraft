//! Imports to run by hand, never in the normal suite:
//!
//! - damaged copies of PDF, Illustrator and DXF files, always the same ones
//! - real files, all the way to the simulated job
//!
//! `FLATCRAFT_SAMPLES` names the folders with your own files, with `:`
//! between them. Without it the first one damages a few made-up files. The
//! files are only read. Run them with
//! `cargo nextest run --workspace --locked --run-ignored only --no-capture -E 'test(/import_by_hand::/)'`.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flatcraft_core::document::Object;
use flatcraft_engine::commands::sources::{FileKind, file_kind};
use flatcraft_engine::import_look::{Entry, Look, look, reading};
use flatcraft_engine::session::{Origin, Session};
use flatcraft_import::pdf::testing::pages_pdf;
use serde_json::{Value, json};

use crate::common::{dirs, run, session};

/// How long the damaged files take together.
const ALL: Duration = Duration::from_secs(60);
/// No damaged file may take longer: people wait for it. Alone the slowest
/// takes about 4 seconds, but other builds may run beside this.
const EACH: Duration = Duration::from_secs(30);

/// A plotter whose blade the simulator follows.
const HOST: &str = "id = \"host\"\nname = \"Host\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.3\n";

/// The PDF, Illustrator and DXF files of the folders in `FLATCRAFT_SAMPLES`,
/// sorted.
fn samples() -> Vec<PathBuf> {
    let Some(folders) = std::env::var_os("FLATCRAFT_SAMPLES") else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for folder in std::env::split_paths(&folders) {
        let entries = std::fs::read_dir(&folder).unwrap();
        files.extend(entries.map(|e| e.unwrap().path()));
    }
    files.retain(|f| matches!(file_kind(f), Ok(FileKind::Pdf | FileKind::Dxf)));
    files.sort();
    files
}

fn made_up() -> Vec<(String, Vec<u8>)> {
    let page = "/MediaBox [0 0 200 200]";
    let art: &[u8] = b"q 0.5 0 0 0.5 10 10 cm 1 0 0 rg 20 20 m 90 20 120 80 60 90 c h f Q \
        0 0 1 RG 3 w [4 2] 0 d 10 10 50 60 re S 0 g 100 100 30 30 re W n 90 90 60 60 re f";
    let pdf = pages_pdf(&[(page, art), (page, b""), (page, art)], &[]);
    let entity = |kind: &str, rest: &str| format!("0\n{kind}\n8\nL\n{}\n", rest.replace(' ', "\n"));
    let shapes = [
        entity("LINE", "10 0 20 0 11 50 21 30"),
        entity("CIRCLE", "10 20 20 20 40 8"),
        entity("ARC", "10 5 20 5 40 4 50 10 51 200"),
        entity("LWPOLYLINE", "90 3 70 1 10 0 20 0 42 0.5 10 40 20 0 10 40 20 30"),
        entity("ELLIPSE", "10 9 20 9 11 6 21 1 40 0.4 41 0 42 5"),
        entity(
            "SPLINE",
            "71 3 72 8 73 4 40 0 40 0 40 0 40 0 40 1 40 1 40 1 40 1 10 0 20 0 10 5 20 9 10 9 20 9 10 20 20 0",
        ),
    ]
    .concat();
    let dxf = format!(
        "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n\
         0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nL\n62\n3\n70\n0\n0\nENDTAB\n0\nENDSEC\n\
         0\nSECTION\n2\nBLOCKS\n0\nBLOCK\n2\nB\n10\n0\n20\n0\n{shapes}0\nENDBLK\n0\nENDSEC\n\
         0\nSECTION\n2\nENTITIES\n{shapes}\
         0\nINSERT\n2\nB\n10\n60\n20\n0\n41\n2\n42\n-1\n50\n30\n70\n2\n71\n2\n44\n50\n45\n50\n\
         0\nENDSEC\n0\nEOF\n"
    );
    vec![
        ("made-up.pdf".into(), pdf),
        ("made-up.dxf".into(), dxf.into_bytes()),
    ]
}

/// Numbers that look random and are the same in every run.
struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// The places in `bytes` where a number begins.
fn numbers(bytes: &[u8]) -> Vec<usize> {
    let digit = |i: usize| bytes[i].is_ascii_digit();
    (0..bytes.len())
        .filter(|i| digit(*i) && (*i == 0 || !digit(i - 1)))
        .collect()
}

/// `bytes` with something broken.
fn damaged(bytes: &[u8], numbers: &[usize], random: &mut Random) -> Vec<u8> {
    let mut out = bytes.to_vec();
    match random.below(6) {
        // Cut off.
        0 => out.truncate(random.below(bytes.len())),
        // Single bytes.
        1 => {
            for _ in 0..=random.below(8) {
                let at = random.below(out.len());
                out[at] = random.below(256) as u8;
            }
        }
        // A piece is gone, or there twice.
        kind @ (2 | 3) => {
            let from = random.below(bytes.len());
            let to = (from + 1 + random.below(400)).min(bytes.len());
            match kind {
                2 => drop(out.drain(from..to)),
                _ => drop(out.splice(from..from, bytes[from..to].iter().copied())),
            }
        }
        // Other numbers: the most of what goes wrong hangs on these.
        _ => {
            const OTHER: [&str; 10] = [
                "0",
                "-1",
                "1",
                "7",
                "99999",
                "2147483647",
                "4294967296",
                "1e308",
                "0.0000001",
                "-99999999999999999999",
            ];
            let mut places: Vec<usize> = (0..=random.below(3))
                .filter_map(|_| numbers.get(random.below(numbers.len())).copied())
                .collect();
            places.sort_unstable();
            places.dedup();
            for from in places.into_iter().rev() {
                let digits = out[from..].iter().take_while(|b| b.is_ascii_digit());
                let to = from + digits.count();
                out.splice(from..to, OTHER[random.below(OTHER.len())].bytes());
            }
        }
    }
    out
}

/// Looks into the file, draws it and imports it, as the window does.
fn try_it(s: &mut Session, path: &Path) -> bool {
    let stop = AtomicBool::new(false);
    let looked = look(path, None, &stop).unwrap().look;
    let unit = matches!(looked, Look::Size(_));
    let entries: Vec<Entry> = match &looked {
        Look::Pages(pages) => pages.iter().take(3).map(|p| Entry::Page(p.page)).collect(),
        Look::Size(size) => vec![Entry::Drawing(size.picked)],
        _ => Vec::new(),
    };
    reading(|reader| {
        for entry in &entries {
            reader.picture(path, *entry, 160, &stop).unwrap();
        }
    });
    let pages: Vec<u32> = entries
        .iter()
        .filter_map(|e| match e {
            Entry::Page(page) => Some(*page),
            Entry::Drawing(_) => None,
        })
        .collect();
    let params = match (unit, pages.is_empty()) {
        (true, _) => json!({ "path": path, "unit": "mm" }),
        (false, false) => json!({ "path": path, "pages": pages }),
        (false, true) => json!({ "path": path }),
    };
    let said = s.execute("object.import", params, Origin::User);
    let came = !s.doc().document.objects.is_empty();
    if let (Ok(r), false) = (&said, came) {
        let why = ["failed", "left_out", "warnings"];
        let told = (why.iter()).any(|k| r[*k].as_array().is_some_and(|v| !v.is_empty()));
        assert!(told, "nothing came in and nobody says why: {r}");
    }
    for o in &s.doc().document.objects {
        let b = o.local_bounds;
        let known = [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite());
        assert!(known, "bounds without an end: {b:?}");
    }
    if came {
        run(s, "edit.undo", json!({}));
    }
    came
}

/// Nothing breaks off, whatever a file holds, and nothing takes long. When
/// the whole test ends at once, `last-...` in the folder it names is the file.
#[test]
#[ignore = "a minute of damaged files; run with --run-ignored only"]
fn damaged_files_never_break_off() {
    let files: Vec<(String, Vec<u8>)> = match samples() {
        none if none.is_empty() => made_up(),
        some => (some.iter().enumerate())
            .map(|(i, f)| {
                let kind = f.extension().unwrap().to_string_lossy();
                (format!("{i}.{kind}"), std::fs::read(f).unwrap())
            })
            .chain(made_up())
            .collect(),
    };
    let kept = std::env::temp_dir().join("flatcraft-damaged");
    std::fs::create_dir_all(&kept).unwrap();
    println!("findings are kept in {}", kept.display());
    // A panic is caught by the look and the import, so it is counted here.
    let broke: Arc<Mutex<Vec<String>>> = Arc::default();
    let note = Arc::clone(&broke);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        note.lock().unwrap().push(info.to_string());
    }));
    let d = dirs();
    let mut s = session(&d);
    let places: Vec<Vec<usize>> = files.iter().map(|(_, b)| numbers(b)).collect();
    let mut found = Vec::new();
    let mut slowest = (Duration::ZERO, String::new());
    let (mut tried, mut came) = (0, 0);
    let begun = Instant::now();
    // Every file gets the same share of the time, or a large one takes all.
    let share = ALL / files.len() as u32;
    let mut spent = vec![Duration::ZERO; files.len()];
    // The seed counts up, so a file is made again from its name.
    for seed in 0u64.. {
        if begun.elapsed() > ALL {
            break;
        }
        let i = seed as usize % files.len();
        if spent[i] > share {
            continue;
        }
        let (name, bytes) = &files[i];
        let broken = damaged(bytes, &places[i], &mut Random(seed));
        let path = kept.join(format!("last-{name}"));
        std::fs::write(&path, &broken).unwrap();
        let at = Instant::now();
        let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| try_it(&mut s, &path)));
        let took = at.elapsed();
        spent[i] += took;
        tried += 1;
        came += usize::from(*ok.as_ref().unwrap_or(&false));
        if ok.is_err() {
            s = session(&d);
        }
        let mut why = std::mem::take(&mut *broke.lock().unwrap());
        if took > EACH {
            why.push(format!("took {took:?}"));
        }
        if took > slowest.0 {
            slowest = (took, format!("{seed}-{name}"));
        }
        if !why.is_empty() {
            std::fs::write(kept.join(format!("{seed}-{name}")), &broken).unwrap();
            found.push(format!("{seed}-{name}: {why:?}"));
        }
    }
    std::panic::set_hook(before);
    // Only what was found stays.
    for (name, _) in &files {
        let _ = std::fs::remove_file(kept.join(format!("last-{name}")));
    }
    let _ = std::fs::remove_dir(&kept);
    println!("{tried} files, {came} still came in, the slowest: {slowest:?}");
    assert!(found.is_empty(), "{found:#?}");
}

fn shape(o: &Object) -> (String, usize, [i64; 4]) {
    let b = o.local_bounds;
    let edges = [b.x0, b.y0, b.x1, b.y1].map(|v| (v * 100.0).round() as i64);
    (o.name.clone(), o.geometry.len(), edges)
}

fn shapes(s: &Session) -> Vec<(String, usize, [i64; 4])> {
    s.doc().document.objects.iter().map(shape).collect()
}

/// Every file of `FLATCRAFT_SAMPLES`: all pages come in, are saved, opened
/// and reloaded, and every object is a job of its own in the simulator. It
/// prints what came of it. Without files it fails and says so.
#[test]
#[ignore = "real files; run with --run-ignored only"]
fn samples_get_to_the_simulator() {
    let samples = samples();
    assert!(
        !samples.is_empty(),
        "no files to try: name the folders with your PDF, Illustrator and DXF files in FLATCRAFT_SAMPLES"
    );
    let mut wrong = Vec::new();
    for (number, path) in samples.iter().enumerate() {
        let kind = path.extension().unwrap().to_string_lossy().into_owned();
        let d = dirs();
        let plotters = d.config.path().join("plotters");
        std::fs::create_dir_all(&plotters).unwrap();
        std::fs::write(plotters.join("host.toml"), HOST).unwrap();
        let mut s = session(&d);
        let at = Instant::now();
        let looked = look(path, None, &AtomicBool::new(false)).unwrap().look;
        let looking = at.elapsed();
        let (params, pages) = match &looked {
            Look::Pages(p) => (json!({ "path": path, "pages": "all" }), p.len()),
            Look::Size(size) => (json!({ "path": path, "unit": size.picked }), 1),
            Look::Plain => (json!({ "path": path }), 1),
            Look::Failed(why) => {
                wrong.push(format!("{number}.{kind}: {why}"));
                continue;
            }
        };
        let at = Instant::now();
        let r = match s.execute("object.import", params, Origin::User) {
            Ok(r) => r,
            Err(e) => {
                wrong.push(format!("{number}.{kind}: {e}"));
                continue;
            }
        };
        let importing = at.elapsed();
        let objects = shapes(&s);
        let texts = |v: &Value| v.as_array().map_or(0, Vec::len);
        println!(
            "{number}.{kind}: {pages} pages, {} objects, {} paths, looked {looking:?}, imported {importing:?}, failed {}, left out {}, warnings {}",
            objects.len(),
            objects.iter().map(|o| o.1).sum::<usize>(),
            r["failed"],
            r["left_out"],
            r["warnings"],
        );
        if texts(&r["failed"]) > 0 {
            wrong.push(format!("{number}.{kind}: {}", r["failed"]));
        }

        let project = d.out.path().join("p.flatcraft");
        let at = Instant::now();
        run(&mut s, "project.save", json!({ "path": project }));
        let saving = at.elapsed();
        let mut s = session(&d);
        let at = Instant::now();
        run(&mut s, "project.open", json!({ "path": project }));
        let opening = at.elapsed();
        if shapes(&s) != objects {
            wrong.push(format!("{number}.{kind}: other shapes after opening"));
        }
        let ids: Vec<u64> = s.doc().document.objects.iter().map(|o| o.id.0).collect();
        let at = Instant::now();
        let reloaded = s.execute("object.reload", json!({ "ids": ids }), Origin::User);
        println!(
            "  saved {saving:?}, opened {opening:?}, reloaded {:?}",
            at.elapsed()
        );
        match reloaded {
            Err(e) => wrong.push(format!("{number}.{kind}: reload: {e}")),
            Ok(_) if shapes(&s) != objects => {
                wrong.push(format!("{number}.{kind}: other shapes after a reload"));
            }
            Ok(_) => {}
        }

        run(&mut s, "job.set_plotter", json!({ "id": "host" }));
        run(&mut s, "job.set_media", json!({ "id": "mat-12x24" }));
        for id in &ids {
            let undo = s.doc().undo.undo_len();
            let others: Vec<u64> = ids.iter().copied().filter(|o| o != id).collect();
            if !others.is_empty() {
                run(&mut s, "object.delete", json!({ "ids": others }));
            }
            let b = s.doc().document.objects[0].local_bounds;
            let most = (290.0 / b.width().max(1.0)).min(290.0 / b.height().max(1.0));
            let mut small = "";
            if most < 1.0 {
                small = ", made smaller to fit";
                run(
                    &mut s,
                    "object.scale",
                    json!({ "ids": [id], "factor": most }),
                );
            }
            run(&mut s, "arrange.auto", json!({}));
            let at = Instant::now();
            match s.execute("job.simulate", json!({}), Origin::User) {
                Ok(r) => println!(
                    "  object {id}: job in {:?}, {} s to cut, {} lifts, grade {}{small}, warnings {}",
                    at.elapsed(),
                    r["estimate_s"],
                    r["metrics"]["lifts"],
                    r["grade"],
                    r["warnings"],
                ),
                Err(e) => wrong.push(format!("{number}.{kind}, object {id}: job: {e}")),
            }
            while s.doc().undo.undo_len() > undo {
                run(&mut s, "edit.undo", json!({}));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

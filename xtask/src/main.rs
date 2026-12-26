//! Developer tasks. `cargo xtask capture <file.pcapng>` turns a Wireshark recording into fixtures;
//! `cargo xtask bench-quality [--write]` runs the quality benchmarks;
//! `cargo xtask readme-shots` renders the README screenshots into `docs/images/`
//! and the website's into `site/assets/shots/` (the animated ones with ffmpeg).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use flatcraft_device::capture::{self, CaptureRecord};
use flatcraft_device::gpgl::decode;
use flatcraft_engine::bench;

const ETX: u8 = 0x03;
const NO_COMMANDS: &str =
    "warning: no commands found: check SUBMIT/COMPLETE and the device (try --device).";
const TSHARK_MISSING: &str =
    "tshark not found. Install Wireshark (brew install --cask wireshark-app).";
const FFMPEG_MISSING: &str =
    "ffmpeg not found. Install it (brew install ffmpeg) to make the animated website shots.";

#[derive(Parser)]
#[command(name = "xtask", about = "FlatCraft developer tasks")]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Turn a Wireshark .pcapng into <name>.jsonl and <name>.gpgl.txt fixtures.
    Capture {
        /// The recording.
        file: PathBuf,
        /// Folder for the fixtures. Default: tests/fixtures/captures in the workspace root.
        #[arg(long)]
        out: Option<PathBuf>,
        /// USB device address of the plotter. Default: the address with the most bulk OUT bytes.
        #[arg(long)]
        device: Option<u8>,
        /// Fixture name. Default: the file name without extension.
        #[arg(long)]
        name: Option<String>,
    },
    /// Run the quality benchmarks and compare them with tests/fixtures/bench/baseline.json.
    BenchQuality {
        /// Write the baseline, docs/quality/benchmarks.md and the dense-trace fixture again.
        #[arg(long)]
        write: bool,
    },
    /// Render the README screenshots into docs/images and the website's into site/assets/shots
    /// (macOS with Metal, or a GPU adapter; ffmpeg for the animated ones).
    ReadmeShots,
    /// Render the window with a sample project open (light, 1440 x 900 points) to
    /// target/sample-pictures/<name>.png.
    SamplePictures {
        /// File names in assets/samples, without ".flatcraft". Default: all of them.
        names: Vec<String>,
    },
    /// Write docs/images/handwriting-card.flatcraft again with the handwriting model that
    /// FLATCRAFT_HANDWRITING_MODEL names. Only for new words or another take.
    HandwritingCard,
    /// Tasks for the material database in `materials/`.
    Materials {
        #[command(subcommand)]
        action: MaterialsTask,
    },
}

#[derive(Subcommand)]
enum MaterialsTask {
    /// Check every file of `materials/` and that the machine files agree with the plotter profiles.
    Check,
}

fn main() -> Result<()> {
    match Cli::parse().task {
        Task::Capture {
            file,
            out,
            name,
            device,
        } => run_capture(&file, out.as_deref(), name, device),
        Task::BenchQuality { write } => run_bench(write),
        Task::ReadmeShots => run_readme_shots(),
        Task::SamplePictures { names } => run_sample_pictures(&names),
        Task::HandwritingCard => run_handwriting_card(),
        Task::Materials {
            action: MaterialsTask::Check,
        } => run_materials_check(&workspace_root()),
    }
}

/// The workspace root: the folder above this crate, so the default does not depend on the cwd.
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Runs the data check on `<root>/materials`: prints every warning, then fails
/// with every error. A file that does not parse or validate stops the load of
/// the tree at the first one (`Database::from_dir`), so such a problem is the
/// only error reported until it is fixed.
fn run_materials_check(root: &Path) -> Result<()> {
    let own = flatcraft_device::presets::own_material_machines();
    let problems = flatcraft_materials::check::check_tree(&root.join("materials"), &own);
    let mut errors = Vec::new();
    for p in &problems {
        if p.warning {
            println!("warning: {}: {}", p.path, p.message);
        } else {
            errors.push(format!("{}: {}", p.path, p.message));
        }
    }
    if !errors.is_empty() {
        bail!(
            "the material data has {} problem(s):\n{}",
            errors.len(),
            errors.join("\n")
        );
    }
    println!("materials: ok");
    Ok(())
}

/// Where the screenshot test lives while it runs. It is not built with the
/// workspace: rendering needs the `wgpu` feature of egui_kittest, which is
/// switched on from the command line for this run only.
const SHOTS_TEST: &str = "crates/flatcraft/tests/zz_readme_shots.rs";

/// Removes the copied screenshot test when the run ends, also on failure.
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Where the screenshot test writes the frames of the animated website
/// shots, one folder per `<slot>-<theme>` (git-ignored).
const FRAMES: &str = "site/assets/shots/.frames";

/// Frames per second of the animated shots.
const FPS: u32 = 20;

/// How long the first and the last frame stay, in seconds, so the loop
/// reads: a start, the move, an end.
const HOLD_FIRST: f32 = 1.0;
const HOLD_LAST: f32 = 1.5;

/// Copies `docs/images/readme_shots.rs` into the flatcraft tests as
/// [`SHOTS_TEST`]; the copy goes when the returned value is dropped.
fn copy_shots_test(root: &Path) -> Result<RemoveOnDrop> {
    let test = root.join(SHOTS_TEST);
    // A killed run leaves its copy behind, and then the workspace tests do
    // not build (the copy needs the wgpu feature). Remove it first.
    if test.exists() {
        std::fs::remove_file(&test)
            .with_context(|| format!("remove the copy a killed run left: {}", test.display()))?;
        println!("removed the copy a killed run left: {}", test.display());
    }
    std::fs::copy(root.join("docs/images/readme_shots.rs"), &test)
        .with_context(|| format!("copy the screenshot test to {}", test.display()))?;
    // The copy keeps the source's modification time on macOS, so cargo could
    // reuse a test binary built from an older copy. Mark it as new.
    std::fs::File::options()
        .write(true)
        .open(&test)
        .and_then(|f| f.set_modified(std::time::SystemTime::now()))
        .with_context(|| format!("mark the copy as new: {}", test.display()))?;
    Ok(RemoveOnDrop(test))
}

/// Runs the one test `name` of the screenshots file; `FLATCRAFT_SAMPLES`
/// holds `samples`.
fn run_one_shots_test(name: &str, samples: &[String]) -> Result<()> {
    let root = workspace_root();
    let _remove = copy_shots_test(&root)?;
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .current_dir(&root)
        .env("FLATCRAFT_SAMPLES", samples.join(" "))
        // The whole workspace, so the crates built for the tests are used.
        .args([
            "test",
            "--workspace",
            "--locked",
            "--features",
            "egui_kittest/wgpu",
            "--test",
            "zz_readme_shots",
            "--",
            "--ignored",
            "--exact",
            name,
        ])
        .status()
        .context("run cargo test")?;
    if !status.success() {
        bail!("the test {name} failed");
    }
    Ok(())
}

/// Opens the samples `names`, or all of them, and says where the pictures
/// are.
fn run_sample_pictures(names: &[String]) -> Result<()> {
    run_one_shots_test("sample_pictures", names)?;
    println!(
        "wrote the pictures to {}",
        workspace_root().join("target/sample-pictures").display()
    );
    Ok(())
}

/// Writes the card the picture of the handwriting opens.
fn run_handwriting_card() -> Result<()> {
    if std::env::var_os("FLATCRAFT_HANDWRITING_MODEL").is_none() {
        bail!("FLATCRAFT_HANDWRITING_MODEL names no model file, see docs/images/README.md.");
    }
    run_one_shots_test("handwriting_card", &[])?;
    println!("wrote docs/images/handwriting-card.flatcraft");
    Ok(())
}

/// Runs the screenshot test with egui_kittest's `wgpu` feature. Then
/// turns the frames of each animated shot into its WebP and its still.
fn run_readme_shots() -> Result<()> {
    let root = workspace_root();
    // Before the long run, not after it.
    ffmpeg_version()?;
    let frames = root.join(FRAMES);
    if frames.exists() {
        std::fs::remove_dir_all(&frames)
            .with_context(|| format!("remove old frames: {}", frames.display()))?;
    }
    let _remove = copy_shots_test(&root)?;
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = Command::new(cargo)
        .current_dir(&root)
        .args([
            "test",
            "-p",
            "flatcraft",
            "--features",
            "egui_kittest/wgpu",
            "--test",
            "zz_readme_shots",
            "--",
            "--ignored",
            // One window at a time: the shots render on one GPU.
            "--test-threads=1",
            "--skip",
            "sample_pictures",
            "--skip",
            "handwriting_card",
        ])
        .status()
        .context("run cargo test")?;
    if !status.success() {
        bail!("the screenshot test failed");
    }
    encode_animations(&frames)?;
    std::fs::remove_dir_all(&frames)
        .with_context(|| format!("remove the frames: {}", frames.display()))?;
    println!(
        "wrote the screenshots to {} and the website's next to its page",
        root.join("docs/images").display()
    );
    Ok(())
}

/// Fails with [`FFMPEG_MISSING`] when ffmpeg cannot be run.
fn ffmpeg_version() -> Result<()> {
    let output = Command::new("ffmpeg")
        .arg("-version")
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                anyhow::anyhow!(FFMPEG_MISSING)
            } else {
                anyhow::Error::new(e).context("run ffmpeg")
            }
        })?;
    if !output.status.success() {
        bail!(FFMPEG_MISSING);
    }
    Ok(())
}

/// Each folder `<slot>-<theme>` of numbered frames (`0000.png` and on)
/// becomes `<slot>-<theme>.webp` next to the folder of frames, looping,
/// with the first and the last frame held; its last frame becomes the
/// still `<slot>-<theme>.png` for reduced motion, and its first frame
/// `<slot>-<theme>-start.png`, which the page shows until the film plays.
fn encode_animations(frames: &Path) -> Result<()> {
    let Ok(entries) = std::fs::read_dir(frames) else {
        return Ok(());
    };
    let shots = frames.parent().context("the folder of the website shots")?;
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    for dir in dirs {
        let name = dir
            .file_name()
            .and_then(|n| n.to_str())
            .context("a frames folder name")?;
        let count = std::fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
            .count();
        if count == 0 {
            bail!("no frames in {}", dir.display());
        }
        let last = dir.join(format!("{:04}.png", count - 1));
        if !last.exists() {
            bail!("the frames in {} are not numbered 0000 on", dir.display());
        }
        let webp = shots.join(format!("{name}.webp"));
        let status = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-framerate", &FPS.to_string(), "-i"])
            .arg(dir.join("%04d.png"))
            .args([
                "-vf",
                &format!(
                    "tpad=start_mode=clone:start_duration={HOLD_FIRST}:stop_mode=clone:stop_duration={HOLD_LAST}"
                ),
                "-c:v",
                "libwebp_anim",
                "-loop",
                "0",
                // Lossless: the app's flat colours pack smaller than
                // lossy, and lossy leaves trails behind moving lines.
                "-lossless",
                "1",
                "-compression_level",
                "6",
            ])
            .arg(&webp)
            .status()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    anyhow::anyhow!(FFMPEG_MISSING)
                } else {
                    anyhow::Error::new(e).context("run ffmpeg")
                }
            })?;
        if !status.success() {
            bail!("ffmpeg could not encode {}", webp.display());
        }
        std::fs::copy(&last, shots.join(format!("{name}.png")))
            .with_context(|| format!("copy the still of {name}"))?;
        std::fs::copy(
            dir.join("0000.png"),
            shots.join(format!("{name}-start.png")),
        )
        .with_context(|| format!("copy the first frame of {name}"))?;
        let size = std::fs::metadata(&webp)?.len();
        println!(
            "{}: {count} frames, {} kB",
            webp.display(),
            size.div_ceil(1024)
        );
    }
    Ok(())
}

/// Runs every benchmark, prints the tables, then writes the baseline (`write`) or
/// compares with it. A strategy row past the device limit is never written.
fn run_bench(write: bool) -> Result<()> {
    let root = workspace_root();
    let scratch = std::env::temp_dir().join(format!("flatcraft-bench-{}", std::process::id()));
    let rows = bench::run_all(&scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let crossings = bench::crossing_sweep();
    println!("{}", bench::tables(&rows, true));
    println!("### crossing sweep\n\n{}", bench::sweep_table(&crossings));
    let misses = bench::device_limit_misses(&rows);
    if !misses.is_empty() {
        bail!(
            "device limit missed, nothing written:\n{}",
            misses.join("\n")
        );
    }
    let baseline_path = root.join("tests/fixtures/bench/baseline.json");
    if write {
        // The page is made from the baseline as the test reads it back: a
        // float can come back one bit off, and that can move a printed digit.
        let json = bench::Baseline { rows, crossings }.to_json();
        let base = bench::Baseline::from_json(&json).context("read the new baseline back")?;
        let page = root.join("docs/quality/benchmarks.md");
        let png = root.join("tests/fixtures/bench/dense-trace.png");
        for (path, bytes) in [
            (&baseline_path, json.into_bytes()),
            (&page, bench::markdown(&base).into_bytes()),
            (&png, bench::dense_trace_png()),
        ] {
            std::fs::write(path, bytes).with_context(|| format!("write {}", path.display()))?;
            println!("wrote {}", path.display());
        }
        return Ok(());
    }
    let text = std::fs::read_to_string(&baseline_path)
        .with_context(|| format!("read {}", baseline_path.display()))?;
    let base = bench::Baseline::from_json(&text).context("parse the baseline")?;
    let regressions = bench::regressions(&base, &rows, &crossings);
    if !regressions.is_empty() {
        bail!(
            "regressions against the baseline:\n{}",
            regressions.join("\n")
        );
    }
    println!("no regressions against {}", baseline_path.display());
    Ok(())
}

fn run_capture(
    file: &Path,
    out_dir: Option<&Path>,
    name: Option<String>,
    device: Option<u8>,
) -> Result<()> {
    let out_dir = out_dir.map_or_else(
        || workspace_root().join("tests/fixtures/captures"),
        Path::to_path_buf,
    );
    let out_dir = out_dir.as_path();
    let name = match name {
        Some(n) => n,
        None => file
            .file_stem()
            .and_then(|s| s.to_str())
            .context("cannot derive a name from the file, pass --name")?
            .to_string(),
    };
    let text = run_tshark(file)?;
    let parsed = capture::parse_tshark(&text);
    if parsed.bad > 0 {
        eprintln!(
            "warning: {} line(s) with data could not be read. First one:\n{}",
            parsed.bad,
            parsed.first_bad.as_deref().unwrap_or("")
        );
    }
    let records = select_device(parsed.records, device)?;
    if records.is_empty() {
        bail!(
            "no USB data found in {}. Check in Wireshark that you see URB_BULK out packets to the Cameo before you capture again, and keep the pcapng.",
            file.display()
        );
    }
    if !has_commands(&records) {
        eprintln!("{NO_COMMANDS}");
    }
    std::fs::create_dir_all(out_dir).with_context(|| format!("create {}", out_dir.display()))?;
    let jsonl = out_dir.join(format!("{name}.jsonl"));
    let listing = out_dir.join(format!("{name}.gpgl.txt"));
    std::fs::write(&jsonl, capture::to_jsonl(&records))
        .with_context(|| format!("write {}", jsonl.display()))?;
    std::fs::write(&listing, listing_text(&records))
        .with_context(|| format!("write {}", listing.display()))?;
    println!(
        "{} transfers -> {} and {}",
        records.len(),
        jsonl.display(),
        listing.display()
    );
    Ok(())
}

/// True when there are OUT bytes (commands) to decode.
fn has_commands(records: &[CaptureRecord]) -> bool {
    !capture::split_out_in(records).0.is_empty()
}

/// Keeps the records of one device. Prints the per-device bulk OUT bytes and the address used.
fn select_device(records: Vec<CaptureRecord>, device: Option<u8>) -> Result<Vec<CaptureRecord>> {
    let counts = capture::bulk_out_bytes_by_device(&records);
    if let Some(d) = device
        && !counts.is_empty()
        && !counts.iter().any(|(a, _)| *a == d)
    {
        let valid: Vec<String> = counts.iter().map(|(a, _)| a.to_string()).collect();
        bail!(
            "no bulk OUT data from device {d}. Valid addresses: {}",
            valid.join(", ")
        );
    }
    if counts.is_empty() {
        if device.is_some() {
            bail!("--device given, but the capture has no device addresses with bulk OUT data");
        }
        return Ok(records);
    }
    let list: Vec<String> = counts
        .iter()
        .map(|(d, n)| format!("device {d}: {n} bytes"))
        .collect();
    println!("bulk OUT bytes per device: {}", list.join(", "));
    let used = device.unwrap_or(counts[0].0);
    println!(
        "using device address {used}{}",
        if device.is_some() {
            ""
        } else {
            " (the busiest)"
        }
    );
    Ok(capture::retain_device(records, used))
}

/// Thin wrapper: runs tshark and returns its field output.
fn run_tshark(file: &Path) -> Result<String> {
    let output = Command::new("tshark")
        .arg("-r")
        .arg(file)
        .args(["-T", "fields", "-E", "separator=/t"])
        .args(capture::TSHARK_FIELDS.iter().flat_map(|f| ["-e", *f]))
        .args(["-Y", "usb.capdata"])
        .output()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                anyhow::anyhow!(TSHARK_MISSING)
            } else {
                anyhow::Error::new(e).context("run tshark")
            }
        })?;
    if !output.status.success() {
        bail!(
            "tshark failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The decoded OUT bytes, one command per line, then the ETX-split replies under `# replies`.
fn listing_text(records: &[CaptureRecord]) -> String {
    let (out_bytes, in_bytes) = capture::split_out_in(records);
    let mut s = String::new();
    for c in decode(&out_bytes) {
        let _ = writeln!(s, "{}\t{}", c.raw, c.meaning);
    }
    s.push_str("\n# replies\n");
    for reply in split_replies(&in_bytes) {
        let _ = writeln!(s, "{reply}");
    }
    s
}

/// Replies end with ETX. A tail without ETX is kept and marked.
fn split_replies(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        match rest.iter().position(|b| *b == ETX) {
            Some(p) => {
                out.push(format!("{:?}", String::from_utf8_lossy(&rest[..p])));
                rest = &rest[p + 1..];
            }
            None => {
                out.push(format!("{:?} (no ETX)", String::from_utf8_lossy(rest)));
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Columns: time, ep, darwin ep, dev, darwin dev, darwin request type, data.
    const SAMPLE: &str = "0.000\t\t0x01\t\t7\t0\t1b:04\n0.010\t\t0x01\t\t7\t0\t\n0.020\t\t0x01\t\t7\t0\t46:47:03\n\
                          0.021\t\t0x01\t\t7\t1\t46:47:03\n\
                          0.030\t\t0x82\t\t7\t1\t43:41:4d:45:4f:20:56:31:2e:31:30:03\n0.040\t\t0x01\t\t7\t0\t48:03\n";

    #[test]
    fn listing_has_commands_and_replies_and_no_doubled_commands() {
        let parsed = capture::parse_tshark(SAMPLE);
        assert_eq!(parsed.bad, 0);
        let listing = listing_text(&parsed.records);
        let (cmds, replies) = listing.split_once("\n# replies\n").unwrap();
        assert_eq!(cmds.lines().next().unwrap(), "<ESC>\\x04\tinit");
        assert_eq!(cmds.lines().filter(|l| l.starts_with("FG\t")).count(), 1);
        assert!(cmds.contains("H\t"));
        assert_eq!(replies, "\"CAMEO V1.10\"\n");
    }

    #[test]
    fn default_device_is_the_busiest_and_others_are_dropped() {
        let text = "0\t\t0x01\t\t3\t0\t48\n1\t\t0x01\t\t7\t0\t48:48:48\n";
        let kept = select_device(capture::parse_tshark(text).records, None).unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].device, Some(7));
        let kept = select_device(capture::parse_tshark(text).records, Some(3)).unwrap();
        assert_eq!(kept[0].device, Some(3));
    }

    #[test]
    fn unknown_device_is_refused_with_the_valid_addresses() {
        let text = "0\t\t0x01\t\t3\t0\t48\n1\t\t0x01\t\t7\t0\t48:48\n";
        let err = select_device(capture::parse_tshark(text).records, Some(9)).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("device 9") && msg.contains("7, 3"), "{msg}");
    }

    #[test]
    fn a_device_with_only_in_data_leaves_no_commands() {
        let text = "0\t\t0x82\t\t7\t1\t30:03\n";
        let kept = select_device(capture::parse_tshark(text).records, None).unwrap();
        assert!(!has_commands(&kept));
    }

    #[test]
    fn split_replies_marks_a_tail_without_etx() {
        assert_eq!(
            split_replies(b"0\x031"),
            vec!["\"0\"".to_string(), "\"1\" (no ETX)".to_string()]
        );
    }

    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let target = to.join(e.file_name());
            if e.file_type().unwrap().is_dir() {
                copy_dir(&e.path(), &target);
            } else {
                std::fs::copy(e.path(), target).unwrap();
            }
        }
    }

    #[test]
    fn materials_check_passes_on_the_repository_tree() {
        run_materials_check(&workspace_root()).unwrap();
    }

    #[test]
    fn materials_check_names_the_file_of_a_problem() {
        let dir = tempfile::tempdir().unwrap();
        copy_dir(
            &workspace_root().join("materials"),
            &dir.path().join("materials"),
        );
        let file = dir.path().join("materials/types/cardstock-heavy.toml");
        std::fs::write(&file, "this is = not a valid type [").unwrap();
        let err = run_materials_check(dir.path()).unwrap_err().to_string();
        assert!(err.contains("types/cardstock-heavy.toml"), "{err}");
    }
}

//! The examples of FlatCraft 0.4.0 that are no longer on the Start page.
//! People have copies of them, so the files of 0.4.0 lie in
//! `tests/fixtures/samples-0.4.0`, and each still opens as it was.

use super::*;
use flatcraft_core::document::{CutStrategy, KeepMode, Mirror};

/// The file of 0.4.0 with this name.
pub fn old_file(name: &str) -> Vec<u8> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/samples-0.4.0");
    std::fs::read(dir.join(format!("{name}.flatcraft"))).unwrap()
}

struct Old {
    name: &'static str,
    /// The name of its objects, and how many there are.
    objects: (&'static str, usize),
    /// How many lines the blade cuts.
    lines: usize,
    material: &'static str,
    strategy: CutStrategy,
    keep: KeepMode,
    mirror: Option<Mirror>,
}

const OLD: [Old; 5] = [
    Old {
        name: "pantry-labels",
        objects: ("Pantry label", 12),
        lines: 36,
        material: "adhesive-vinyl-permanent",
        strategy: CutStrategy::OutlinesLast,
        keep: KeepMode::Pieces,
        mirror: None,
    },
    Old {
        name: "iron-on-shirt",
        objects: ("Shirt motif", 1),
        lines: 20,
        material: "heat-transfer-vinyl",
        strategy: CutStrategy::Quality,
        keep: KeepMode::Pieces,
        mirror: Some(Mirror::Layout),
    },
    Old {
        name: "window-star",
        objects: ("Window star", 1),
        lines: 26,
        material: "copy-paper",
        strategy: CutStrategy::Quality,
        keep: KeepMode::Pieces,
        mirror: None,
    },
    Old {
        name: "stencil",
        objects: ("Stencil", 1),
        lines: 3,
        material: "copy-paper",
        strategy: CutStrategy::Quality,
        keep: KeepMode::Stencil,
        mirror: None,
    },
    Old {
        name: "gift-tags",
        objects: ("Gift tag", 6),
        lines: 12,
        material: "copy-paper",
        strategy: CutStrategy::Quality,
        keep: KeepMode::Pieces,
        mirror: None,
    },
];

/// Each opens without a warning, with every setting it was saved with,
/// plans, and comes back the same after a save by this FlatCraft.
#[test]
fn a_copy_of_each_example_of_0_4_0_still_opens() {
    for old in &OLD {
        let name = old.name;
        assert!(!file_of(name).exists(), "{name} is still bundled");
        let mut bytes = old_file(name);
        for round in ["as saved by 0.4.0", "saved again"] {
            let (_dir, s) = open_file(&bytes, "My copy");
            let st = s.lock().unwrap();
            let doc = &st.doc().document;
            let what = format!("{name}, {round}");
            assert_eq!(doc.objects.len(), old.objects.1, "{what}");
            for o in &doc.objects {
                assert_eq!(o.name, old.objects.0, "{what}");
                assert_eq!(o.keep, old.keep, "{what}");
            }
            assert_eq!(doc.job.steps.len(), 1, "{what}");
            assert_eq!(doc.job.primary().material_id, old.material, "{what}");
            assert_eq!(doc.job.primary().strategy, old.strategy, "{what}");
            assert_eq!(doc.job.mirror, old.mirror, "{what}");
            let job = flatcraft_engine::job::build(&st).unwrap();
            assert_eq!(job.plan.toolpaths.len(), old.lines, "{what}");
            assert!(job.warnings.is_empty(), "{what}: {:?}", job.warnings);
            bytes = flatcraft_core::project::to_archive(doc, None)
                .unwrap()
                .to_bytes()
                .unwrap();
        }
    }
}

//! The object clipboard: one per session, shared by every open document,
//! never saved and not part of undo. `object.copy` and `object.cut` fill
//! it (see `commands::clipboard`).

use flatcraft_core::document::{Document, ObjectId};
use kurbo::Rect;

use crate::commands::common_box;
use crate::cutgeom::Knife;

/// A frozen copy of the copied units (objects and whole groups), with
/// their original ids, the document they came from and their box.
#[derive(Debug, Clone)]
pub struct Clipboard {
    /// Only the copied objects and the group nodes inside the copied
    /// units, in document order. Each unit's own `parent` is `None`.
    pub(crate) content: Document,
    /// The copied units (objects and groups) in document order.
    #[allow(dead_code, reason = "object.paste reads it")]
    pub(crate) units: Vec<ObjectId>,
    /// The id of the document they were copied or cut from (it may be
    /// closed by now).
    pub from_doc_id: u64,
    /// The box of the units together, as `commands::common_box` measures
    /// it (an Auto-arrange group by its frame). `Rect::ZERO` when nothing
    /// could be measured.
    pub bounds: Rect,
}

/// What the window and `document.state` show of the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardInfo {
    /// How many objects it holds.
    pub count: usize,
    /// The document they were copied or cut from.
    pub from_doc_id: u64,
}

impl Clipboard {
    /// Copies the units `units` of `doc` (document `doc_id`): every object
    /// of every unit and every group node that lies in one.
    pub(crate) fn take(doc: &Document, doc_id: u64, units: &[ObjectId], knife: Knife) -> Clipboard {
        let tree = doc.tree();
        let leaves: std::collections::BTreeSet<ObjectId> =
            units.iter().flat_map(|u| tree.leaves_of(*u)).collect();
        let mut content = Document::new(doc.job.clone());
        content.objects = doc
            .objects
            .iter()
            .filter(|o| leaves.contains(&o.id))
            .cloned()
            .collect();
        content.groups = doc
            .groups
            .iter()
            .filter(|g| units.iter().any(|u| tree.within(g.id, *u)))
            .cloned()
            .collect();
        for unit in units {
            if let Some(o) = content.objects.iter_mut().find(|o| o.id == *unit) {
                o.parent = None;
            }
            if let Some(g) = content.group_node_mut(*unit) {
                g.parent = None;
            }
        }
        // Units in document order: by where their first object is.
        let at = |u: &ObjectId| {
            let first = tree.leaves_of(*u).first().copied().unwrap_or(*u);
            doc.objects
                .iter()
                .position(|o| o.id == first)
                .unwrap_or(usize::MAX)
        };
        let mut ordered = units.to_vec();
        ordered.sort_by_key(at);
        Clipboard {
            content,
            units: ordered,
            from_doc_id: doc_id,
            bounds: common_box(doc, units, knife).unwrap_or(Rect::ZERO),
        }
    }

    /// How many objects the clipboard holds.
    pub fn count(&self) -> usize {
        self.content.objects.len()
    }

    /// The [`ClipboardInfo`] of this clipboard.
    pub fn info(&self) -> ClipboardInfo {
        ClipboardInfo {
            count: self.count(),
            from_doc_id: self.from_doc_id,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::session::{Origin, Session};

    fn session(dir: &std::path::Path) -> Session {
        let profiles = flatcraft_device::ProfileStore::load(dir).unwrap();
        crate::machines::Machines::seeded(Some(dir.join("output")))
            .save(dir)
            .unwrap();
        Session::new(
            profiles,
            crate::prefs::Preferences::default(),
            false,
            dir.to_path_buf(),
        )
    }

    fn rect(s: &mut Session, x: f64) -> u64 {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#;
        let id = s
            .execute(
                "object.import_svg",
                json!({ "svg": svg, "name": "r" }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute(
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": 10.0 }),
            Origin::User,
        )
        .unwrap();
        id
    }

    fn group(s: &mut Session, ids: &[u64]) -> u64 {
        s.execute("object.group", json!({ "ids": ids }), Origin::User)
            .unwrap()["group_id"]
            .as_u64()
            .unwrap()
    }

    #[test]
    fn a_copied_inner_group_keeps_its_nodes_and_loses_its_own_parent() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let a = rect(&mut s, 10.0);
        let b = rect(&mut s, 30.0);
        let c = rect(&mut s, 50.0);
        let d = rect(&mut s, 70.0);
        let inner = group(&mut s, &[a, b]);
        let outer = group(&mut s, &[inner, c]);
        // `d` and `inner` given out of document order.
        s.execute("object.copy", json!({ "ids": [d, inner] }), Origin::User)
            .unwrap();
        let clip = s.clipboard.as_ref().unwrap();
        let ids = |v: Vec<u64>| v.into_iter().map(ObjectId).collect::<Vec<_>>();
        assert_eq!(clip.units, ids(vec![inner, d]));
        assert_eq!(
            clip.content
                .objects
                .iter()
                .map(|o| o.id)
                .collect::<Vec<_>>(),
            ids(vec![a, b, d])
        );
        assert_eq!(
            clip.content.groups.iter().map(|g| g.id).collect::<Vec<_>>(),
            ids(vec![inner])
        );
        assert_eq!(clip.content.groups[0].parent, None);
        assert_eq!(clip.content.objects[0].parent, Some(ObjectId(inner)));
        assert_eq!(clip.count(), 3);
        assert!(s.doc().document.group_node(ObjectId(outer)).is_some());
        assert_eq!(clip.from_doc_id, s.doc().id());
    }

    #[test]
    fn a_lone_member_is_copied_without_its_group() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let a = rect(&mut s, 10.0);
        let b = rect(&mut s, 30.0);
        group(&mut s, &[a, b]);
        s.execute("object.copy", json!({ "ids": [b] }), Origin::User)
            .unwrap();
        let clip = s.clipboard.as_ref().unwrap();
        assert!(clip.content.groups.is_empty());
        assert_eq!(clip.content.objects.len(), 1);
        assert_eq!(clip.content.objects[0].parent, None);
        assert_eq!(clip.units, vec![ObjectId(b)]);
    }
}

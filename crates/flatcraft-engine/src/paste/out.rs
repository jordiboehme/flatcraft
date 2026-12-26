//! What FlatCraft's Copy gives other apps: the cut lines of the copied
//! objects as SVG and PDF, cropped to their box ([`crate::export::selection`]),
//! and the words of the copied text objects as plain text.
//!
//! The work is split in two. [`snapshot`] runs under the session lock and
//! is cheap: it takes the job input without building its cut geometry.
//! [`CopySnapshot::outgoing`] builds the geometry (when the document's
//! cache does not have it) and writes the bytes, off the lock, on the
//! window's clipboard worker.

use flatcraft_core::document::ObjectId;

use crate::commands::{resolve_units, unit_leaves};
use crate::export;
use crate::job::JobInput;
use crate::session::{CommandError, Session};

/// The attribute on the root of the SVG FlatCraft's Copy gives other apps:
/// `"x y"`, where the page's 0,0 stood on the mat, in mm. A paste of that
/// SVG into FlatCraft (another window too) puts the page's 0,0 there
/// again, so every shape lands exactly where it was, with no box between.
pub const ORIGIN_ATTR: &str = "data-flatcraft-origin-mm";

/// The point [`ORIGIN_ATTR`] on the root `<svg>` of `svg` names, when it is
/// there and holds two finite numbers.
pub fn origin_of(svg: &[u8]) -> Option<kurbo::Point> {
    // The root comes first; a long prolog or comment is no FlatCraft copy.
    let head = String::from_utf8_lossy(&svg[..svg.len().min(4096)]);
    let start = head.match_indices("<svg").map(|(i, _)| i).find(|i| {
        head[i + 4..]
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace() || c == '>' || c == '/')
    })?;
    let tag = &head[start..start + head[start..].find('>')?];
    let key = format!("{ORIGIN_ATTR}=\"");
    let value = &tag[tag.find(&key)? + key.len()..];
    let value = &value[..value.find('"')?];
    let mut nums = value.split_whitespace().map(str::parse::<f64>);
    match (nums.next(), nums.next(), nums.next()) {
        (Some(Ok(x)), Some(Ok(y)), None) if x.is_finite() && y.is_finite() => {
            Some(kurbo::Point::new(x, y))
        }
        _ => None,
    }
}

/// What a copy hands to the clipboard worker: taken under the lock,
/// turned into bytes off it.
pub struct CopySnapshot {
    /// The job input without its cut geometry; `None` when the document
    /// has no plotter or material FlatCraft knows (then no shapes go out).
    input: Option<JobInput>,
    /// The copied objects, in document order.
    ids: Vec<ObjectId>,
    /// The words of the copied text objects that are shown and not set to
    /// Skip, in document order.
    words: Vec<String>,
}

/// The bytes other apps get from a copy. `None` for what the copy has
/// none of.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outgoing {
    pub svg: Option<String>,
    pub pdf: Option<Vec<u8>>,
    pub text: Option<String>,
}

/// The snapshot of a copy of `ids` in the active document. Ids resolve as
/// in `object.copy`: a group id is the whole group, an empty list is the
/// selection. Cheap: the cut geometry is not built here.
pub fn snapshot(s: &Session, ids: &[u64]) -> Result<CopySnapshot, CommandError> {
    let (_, units) = resolve_units(s, ids)?;
    let doc = &s.doc().document;
    let leaves: std::collections::BTreeSet<ObjectId> =
        units.iter().flat_map(|u| unit_leaves(doc, *u)).collect();
    let copied = || doc.objects.iter().filter(|o| leaves.contains(&o.id));
    // The words follow what the person sees and chose, not the cut: a
    // text a linked outline greys still gives them; hidden and skipped
    // texts do not, as export leaves them out.
    let words = copied()
        .filter(|o| o.visible && !crate::offset::links::skipped_by_person(o))
        .filter_map(|o| match (&o.text, &o.handwriting) {
            (Some(t), _) => Some(t.string.clone()),
            (None, h) => h.as_ref().map(|h| h.words()),
        })
        .collect();
    Ok(CopySnapshot {
        input: JobInput::of_the_design(s).ok(),
        ids: copied().map(|o| o.id).collect(),
        words,
    })
}

impl CopySnapshot {
    /// The bytes for other apps. Slow: it may build the cut geometry, so
    /// the window runs it on its clipboard worker. The text is the words of
    /// each text object, one block each, blocks apart by a blank line.
    pub fn outgoing(self) -> Outgoing {
        let doc = self
            .input
            .as_ref()
            .and_then(|input| export::selection(input, &self.ids));
        Outgoing {
            svg: doc
                .as_ref()
                .map(|(doc, origin)| export::svg::write_at(doc, *origin)),
            pdf: doc.as_ref().map(|(doc, _)| export::pdf::write(doc)),
            text: (!self.words.is_empty()).then(|| self.words.join("\n\n")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_origin_is_read_from_the_root_only() {
        let at = |s: &str| origin_of(s.as_bytes());
        assert_eq!(
            at("<?xml?>\n<svg data-flatcraft-origin-mm=\"100 20.5\" width=\"1mm\">"),
            Some(kurbo::Point::new(100.0, 20.5))
        );
        assert_eq!(
            at("<svg data-flatcraft-origin-mm=\"-3 4\"/>"),
            Some(kurbo::Point::new(-3.0, 4.0))
        );
        assert_eq!(
            at("<svg width=\"1mm\"><g data-flatcraft-origin-mm=\"1 2\"/>"),
            None
        );
        assert_eq!(at("<svg data-flatcraft-origin-mm=\"1\">"), None);
        assert_eq!(at("<svg data-flatcraft-origin-mm=\"1 2 3\">"), None);
        assert_eq!(at("<svg data-flatcraft-origin-mm=\"NaN 2\">"), None);
        assert_eq!(at("<svgfont data-flatcraft-origin-mm=\"1 2\">"), None);
        assert_eq!(at("no svg"), None);
    }
}

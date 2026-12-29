//! What an import of several files or pages says: how much came in, what
//! failed and what was left out.

use std::collections::BTreeSet;
use std::path::Path;

use flatcraft_engine::commands::import::pages_text;
use serde_json::Value;

use crate::ui::toasts::Came;
use crate::ui::{Toast, display_name, unreadable};

/// "5 pages", "1 file", "5 pages and 2 files".
pub fn amount(pages: usize, files: usize) -> String {
    let count = |n: usize, one: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {one}s"),
    };
    match (pages, files) {
        (0, files) => count(files, "file"),
        (pages, 0) => count(pages, "page"),
        (pages, files) => format!("{} and {}", count(pages, "page"), count(files, "file")),
    }
}

/// How many pages and how many whole files came in with the reply `v` of an
/// import of several.
fn counts(v: &Value) -> (usize, usize) {
    let all = v["imported"].as_array().map_or(0, Vec::len);
    let pages = v["pages"].as_u64().unwrap_or(0) as usize;
    (pages, all - pages.min(all))
}

/// [`counts`] in words.
pub fn came(v: &Value) -> String {
    let (pages, files) = counts(v);
    amount(pages, files)
}

/// What [`counts`] counts.
pub fn kinds(v: &Value) -> Came {
    match counts(v) {
        (0, _) => Came::Files,
        (_, 0) => Came::Pages,
        _ => Came::Both,
    }
}

/// A file that did not come in, or some of its pages.
struct Failed<'a> {
    path: &'a Path,
    /// Empty for the whole file.
    pages: BTreeSet<u32>,
    /// The first reason, as the engine says it.
    reason: &'a str,
}

impl Failed<'_> {
    /// "space-stickers.ai (pages 3 and 5)".
    fn name(&self) -> String {
        let name = display_name(self.path);
        if self.pages.is_empty() {
            return name;
        }
        let pages: Vec<u32> = self.pages.iter().copied().collect();
        format!("{name} ({})", pages_text(&pages))
    }
}

/// The files the reply `v` of an import names in `failed`, each once with
/// its pages.
fn failed(v: &Value) -> Vec<Failed<'_>> {
    let mut out: Vec<Failed<'_>> = Vec::new();
    for f in v["failed"].as_array().into_iter().flatten() {
        let Some(path) = f["path"].as_str().map(Path::new) else {
            continue;
        };
        let many = f["pages"].as_array().into_iter().flatten();
        let pages = many
            .chain(f.get("page"))
            .filter_map(|p| u32::try_from(p.as_u64()?).ok());
        match out.iter_mut().find(|o| o.path == path) {
            Some(known) => known.pages.extend(pages),
            None => out.push(Failed {
                path,
                pages: pages.collect(),
                reason: f["reason"].as_str().unwrap_or_default(),
            }),
        }
    }
    out
}

/// The names of [`failed`].
pub fn failed_names(v: &Value) -> Vec<String> {
    failed(v).iter().map(Failed::name).collect()
}

/// How much of [`failed`] there is: "2 pages and 1 file".
pub fn failed_amount(v: &Value) -> String {
    let failed = failed(v);
    let pages = failed.iter().map(|f| f.pages.len()).sum();
    amount(pages, failed.iter().filter(|f| f.pages.is_empty()).count())
}

/// The notice of what did not come in; `None` when all did.
pub fn failed_notice(v: &Value) -> Option<Toast> {
    let failed = failed(v);
    let first = failed.first()?;
    let whole = unreadable(first.path, first.reason);
    if failed.len() == 1 && first.pages.is_empty() {
        return Some(whole.with_reveal(first.path.to_path_buf()));
    }
    // ", page 3: This page draws ...": the title names the pages.
    let shown = first.path.display().to_string();
    let why = match first.reason.split_once(&shown) {
        Some((_, rest)) if !first.pages.is_empty() => {
            rest.split_once(": ").map(|(_, why)| why.to_string())
        }
        _ => whole.detail.clone(),
    };
    let names: Vec<String> = failed.iter().map(Failed::name).collect();
    let several = failed.len() > 1 || first.pages.len() > 1;
    let toast = Toast::error(format!("Could not import {}.", names.join(", ")));
    let toast = match why {
        Some(why) if several => toast.with_detail(format!("The first one says: {why}")),
        Some(why) => toast.with_detail(why),
        None => toast,
    };
    Some(match failed.len() {
        1 => toast.with_reveal(first.path.to_path_buf()),
        _ => toast,
    })
}

/// Whether the reply `v` says that its objects were not checked. That
/// warning is taken out: it gets a notice of its own, no report has it.
pub fn take_not_checked(v: &mut Value) -> bool {
    let Some(warnings) = v["warnings"].as_array_mut() else {
        return false;
    };
    let before = warnings.len();
    warnings.retain(|w| w.as_str() != Some(flatcraft_engine::unlocked::NOT_CHECKED));
    warnings.len() != before
}

/// "Pages 2 and 4 of art.pdf are empty, so I left them out.", a line for each
/// file and reason; `None` when nothing was left out.
pub fn left_out(v: &Value) -> Option<String> {
    let mut lines = Vec::new();
    for l in v["left_out"].as_array().into_iter().flatten() {
        let number = |p: &Value| u32::try_from(p.as_u64()?).ok();
        let pages: Vec<u32> = (l["pages"].as_array().into_iter().flatten())
            .filter_map(number)
            .collect();
        let file = display_name(Path::new(l["path"].as_str().unwrap_or_default()));
        let what = pages_text(&pages).replacen('p', "P", 1);
        let only_pictures = l["only_pictures"].as_bool() == Some(true);
        lines.push(match (pages.len(), only_pictures) {
            (0, _) => continue,
            (1, false) => format!("{what} of {file} is empty, so I left it out."),
            (_, false) => format!("{what} of {file} are empty, so I left them out."),
            (1, true) => {
                format!("{what} of {file} has only pictures and no lines, so I left it out.")
            }
            (_, true) => {
                format!("{what} of {file} have only pictures and no lines, so I left them out.")
            }
        });
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_file_is_named_once_with_its_pages() {
        let v = json!({ "failed": [
            { "path": "/a/art.ai", "page": 5, "reason": "/a/art.ai, page 5: It broke: badly." },
            { "path": "/a/art.ai", "pages": [7, 8, 9], "reason": "/a/art.ai, pages 7 to 9: Too much." },
        ]});
        assert_eq!(failed_names(&v), ["art.ai (pages 5 and 7 to 9)"]);
        let toast = failed_notice(&v).unwrap();
        assert_eq!(toast.text, "Could not import art.ai (pages 5 and 7 to 9).");
        assert_eq!(
            toast.detail.as_deref(),
            Some("The first one says: It broke: badly.")
        );
        let one = json!({ "failed": [v["failed"][0]] });
        let toast = failed_notice(&one).unwrap();
        assert_eq!(toast.text, "Could not import art.ai (page 5).");
        assert_eq!(toast.detail.as_deref(), Some("It broke: badly."));
        assert!(failed_notice(&json!({ "failed": [] })).is_none());
    }

    #[test]
    fn what_was_left_out_is_named() {
        let v = json!({ "left_out": [
            { "path": "/a/art.pdf", "pages": [2, 4, 5, 6], "only_pictures": false },
            { "path": "/a/art.pdf", "pages": [3], "only_pictures": true },
        ]});
        assert_eq!(
            left_out(&v).unwrap(),
            "Pages 2 and 4 to 6 of art.pdf are empty, so I left them out.\n\
             Page 3 of art.pdf has only pictures and no lines, so I left it out."
        );
        assert_eq!(left_out(&json!({})), None);
    }

    #[test]
    fn pages_and_files_are_counted_apart() {
        assert_eq!(amount(1, 0), "1 page");
        assert_eq!(amount(5, 2), "5 pages and 2 files");
        let v = json!({ "imported": [1, 2, 3], "pages": 2 });
        assert_eq!(came(&v), "2 pages and 1 file");
        assert_eq!(came(&json!({ "imported": [1, 2] })), "2 files");
    }
}

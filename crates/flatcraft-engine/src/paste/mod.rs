//! Paste from other apps: what the system clipboard holds and which kind
//! to paste, the font facts of copied rich text, and the words and size of
//! a pasted text.

pub mod offer;
pub mod out;
pub mod rich;
pub mod words;

/// The `data` of an `object.paste_data` of bytes: standard base64 with
/// padding.
pub fn data_param(bytes: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Whether an SVG, or a PDF (`pdf`), gives no cut lines when it is
/// pasted: it reads, and the import of its shapes (with the fonts of this
/// computer, as `object.paste_data` takes them) finds none. Data that
/// cannot be read is not "nothing": its paste says why.
pub fn cuts_nothing(pdf: bool, bytes: &[u8]) -> bool {
    let page;
    let svg = if pdf {
        match flatcraft_import::pdf::first_page_svg(bytes) {
            Ok(p) => {
                page = p;
                page.svg.as_bytes()
            }
            Err(_) => return false,
        }
    } else {
        bytes
    };
    flatcraft_import::svg::import_svg(svg, flatcraft_import::fonts::system_fonts())
        .is_ok_and(|i| i.paths.is_empty())
}

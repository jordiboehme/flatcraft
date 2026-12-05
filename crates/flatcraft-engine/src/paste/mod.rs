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

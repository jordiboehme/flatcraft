//! The entries of a file `jobs::stored` wrote, for tests that change them
//! as somebody could by hand.

use std::io::{Cursor, Read, Write};

use serde_json::{Value, json};
use sha2::Digest;

pub type Entries = Vec<(String, Vec<u8>)>;

pub fn unpack(bytes: &[u8]) -> Entries {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut data = Vec::new();
            f.read_to_end(&mut data).unwrap();
            (f.name().unwrap().into_owned(), data)
        })
        .collect()
}

pub fn pack(entries: &Entries) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        z.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

pub fn entry<'a>(entries: &'a mut Entries, name: &str) -> &'a mut Vec<u8> {
    &mut entries
        .iter_mut()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .1
}

/// Changes the JSON entry `name`.
pub fn edit_json(entries: &mut Entries, name: &str, change: impl FnOnce(&mut Value)) {
    let data = entry(entries, name);
    let mut v: Value = serde_json::from_slice(data).unwrap();
    change(&mut v);
    *data = serde_json::to_vec(&v).unwrap();
}

/// Writes the right lengths and hashes into `job.json`, as somebody who
/// changes a file on purpose would.
pub fn rehash(entries: &mut Entries) {
    let sums: serde_json::Map<String, Value> = entries
        .iter()
        .filter(|(n, _)| n != "head.json" && n != "job.json")
        .map(|(n, data)| {
            let hex: String = sha2::Sha256::digest(data)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            (n.clone(), json!({ "len": data.len(), "sha256": hex }))
        })
        .collect();
    edit_json(entries, "job.json", |v| v["entries"] = sums.into());
}

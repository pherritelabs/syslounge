//! Rules for collecting the files of a page from a folder.
//!
//! Shared between the runtime loader (`src/server/page.rs`) and `build.rs`,
//! so the built-in page and `--page` follow the exact same rules.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

/// The most files and the most bytes together.
const MAX_FILES: usize = 200;
const MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Subfolders at most this deep below the folder itself.
const MAX_DEPTH: usize = 4;

/// One entry in a packed page blob.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub url_path: String,
    pub content_type: &'static str,
    pub offset: usize,
    pub len: usize,
}

/// All files of a page packed in sorted order into one byte slice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packed {
    pub entries: Vec<Entry>,
    pub blob: Vec<u8>,
}

/// Reads the folder into a sorted map of URL path to `(content_type, bytes)`.
/// Fails when there is no `index.html` or when the page is too large.
pub fn collect(folder: &Path) -> io::Result<BTreeMap<String, (&'static str, Vec<u8>)>> {
    let index = folder.join("index.html");
    match fs::symlink_metadata(&index) {
        Ok(meta) if meta.is_file() => {}
        // No index at all, or one that is a link: there is no page.
        _ => return Err(missing()),
    }
    let mut files = BTreeMap::new();
    let mut size = 0;
    walk(folder, "", 0, &mut files, &mut size)?;
    Ok(files)
}

/// Packs the folder into one byte slice with sorted entries. `/` shares the
/// bytes of `/index.html` so it is not stored twice.
#[allow(dead_code)] // Used by `build.rs` and unit tests.
pub fn pack(folder: &Path) -> io::Result<Packed> {
    let files = collect(folder)?;
    let mut entries = Vec::with_capacity(files.len() + 1);
    let mut blob = Vec::new();
    let mut index_slice = None;
    for (url_path, (content_type, bytes)) in files {
        let offset = blob.len();
        let len = bytes.len();
        blob.extend_from_slice(&bytes);
        if url_path == "/index.html" {
            index_slice = Some((content_type, offset, len));
        }
        entries.push(Entry {
            url_path,
            content_type,
            offset,
            len,
        });
    }
    if let Some((content_type, offset, len)) = index_slice {
        entries.push(Entry {
            url_path: "/".to_string(),
            content_type,
            offset,
            len,
        });
    }
    entries.sort_by(|a, b| a.url_path.cmp(&b.url_path));
    Ok(Packed { entries, blob })
}

/// The answer when the folder holds no page. Never the path.
fn missing() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, "There is no page in that folder.")
}

/// The answer when the page is over its limits.
fn too_large() -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, "The page is too large.")
}

/// Adds every file of `dir` to `files`, under the URL `prefix`, in sorted
/// name order so limits behave the same on every filesystem.
fn walk(
    dir: &Path,
    prefix: &str,
    depth: usize,
    files: &mut BTreeMap<String, (&'static str, Vec<u8>)>,
    size: &mut u64,
) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        // A folder that cannot be read is left out, like a link.
        Err(_) => return Ok(()),
    };
    let mut names = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with('.') {
            continue;
        }
        names.push(name.to_owned());
    }
    names.sort();
    for name in names {
        let path = dir.join(&name);
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(_) => continue,
        };
        // Links are not followed, neither files nor folders.
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if depth < MAX_DEPTH {
                walk(&path, &format!("{prefix}/{name}"), depth + 1, files, size)?;
            }
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        let Some(kind) = Kind::of(&name) else {
            continue;
        };
        if files.len() >= MAX_FILES {
            return Err(too_large());
        }
        if *size + meta.len() > MAX_BYTES {
            return Err(too_large());
        }
        let bytes = fs::read(&path)?;
        *size += bytes.len() as u64;
        files.insert(format!("{prefix}/{name}"), (kind.content_type(), bytes));
    }
    Ok(())
}

/// What a file is by its ending, and the type it is sent with.
enum Kind {
    Html,
    Js,
    Css,
    Svg,
    Png,
    Woff2,
    Glb,
    Txt,
}

impl Kind {
    /// None for an ending that is left out.
    fn of(name: &str) -> Option<Kind> {
        let ending = name.rsplit_once('.').map(|(_, ending)| ending)?;
        Some(match ending {
            "html" => Kind::Html,
            "js" => Kind::Js,
            "css" => Kind::Css,
            "svg" => Kind::Svg,
            "png" => Kind::Png,
            "woff2" => Kind::Woff2,
            "glb" => Kind::Glb,
            "txt" => Kind::Txt,
            _ => return None,
        })
    }

    fn content_type(self) -> &'static str {
        match self {
            Kind::Html => "text/html; charset=utf-8",
            Kind::Js => "text/javascript; charset=utf-8",
            Kind::Css => "text/css; charset=utf-8",
            Kind::Svg => "image/svg+xml",
            Kind::Png => "image/png",
            Kind::Woff2 => "font/woff2",
            Kind::Glb => "model/gltf-binary",
            Kind::Txt => "text/plain; charset=utf-8",
        }
    }
}

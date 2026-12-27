//! Packs `web/dist` (live) and `web/dist-demo` (demo) into the binary when
//! present, using the same rules as `src/server/page.rs`.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "src/server/page_rules.rs"]
mod page_rules;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/server/page_rules.rs");
    println!("cargo:rerun-if-changed=web/dist");
    println!("cargo:rerun-if-changed=web/dist-demo");

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"));
    let mut code = String::new();

    emit_page(
        Path::new("web/dist"),
        "LIVE",
        "live.bin",
        &out_dir,
        &mut code,
    );
    emit_page(
        Path::new("web/dist-demo"),
        "DEMO",
        "demo.bin",
        &out_dir,
        &mut code,
    );

    fs::write(out_dir.join("embedded_pages.rs"), code).expect("write embedded_pages.rs");
}

/// Packs `dir` into `out_dir/bin_name` and appends its table to `code`.
/// If `dir/index.html` is absent, writes an empty blob and sets `HAS_<PREFIX> = false`.
fn emit_page(dir: &Path, prefix: &str, bin_name: &str, out_dir: &Path, code: &mut String) {
    let has_index = fs::symlink_metadata(dir.join("index.html"))
        .map(|meta| meta.is_file())
        .unwrap_or(false);

    if !has_index {
        fs::write(out_dir.join(bin_name), b"").expect("write empty page blob");
        let _ = writeln!(code, "pub const HAS_{prefix}: bool = false;");
        let _ = writeln!(
            code,
            "pub const {prefix}_BLOB: &[u8] = include_bytes!({bin_name:?});"
        );
        let _ = writeln!(
            code,
            "pub const {prefix}_ENTRIES: &[(&str, &str, usize, usize)] = &[];"
        );
        return;
    }

    watch_tree(dir, 0);
    let packed = page_rules::pack(dir).expect("pack built-in page");
    fs::write(out_dir.join(bin_name), &packed.blob).expect("write page blob");

    let _ = writeln!(code, "pub const HAS_{prefix}: bool = true;");
    let _ = writeln!(
        code,
        "pub const {prefix}_BLOB: &[u8] = include_bytes!({bin_name:?});"
    );
    let _ = writeln!(
        code,
        "pub const {prefix}_ENTRIES: &[(&str, &str, usize, usize)] = &["
    );
    for entry in &packed.entries {
        let _ = writeln!(
            code,
            "    ({:?}, {:?}, {}, {}),",
            entry.url_path, entry.content_type, entry.offset, entry.len
        );
    }
    let _ = writeln!(code, "];");
}

/// Tells Cargo to rerun when any non-hidden file or subfolder inside `dir` changes.
fn watch_tree(dir: &Path, depth: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with('.') {
            continue;
        }
        paths.push(entry.path());
    }
    paths.sort();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if let Some(text) = path.to_str() {
            println!("cargo:rerun-if-changed={text}");
        }
        if meta.is_dir() && depth < 4 {
            watch_tree(&path, depth + 1);
        }
    }
}

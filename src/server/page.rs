//! The files of the page, read into memory once at the start or packed into
//! the program at build time.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

#[path = "page_rules.rs"]
mod rules;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded_pages.rs"));
}

/// A file of the page, ready to send.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    content_type: &'static str,
    bytes: Cow<'static, [u8]>,
}

impl File {
    pub fn content_type(&self) -> &'static str {
        self.content_type
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// The whole page in memory: URL path to file.
#[derive(Clone, Debug, Default)]
pub struct Page(BTreeMap<String, File>);

impl Page {
    /// The file for a URL path, or None.
    pub fn get(&self, path: &str) -> Option<&File> {
        self.0.get(path)
    }
}

/// Reads the folder into memory. Fails when there is no `index.html` or when
/// the page is too large.
pub fn load(folder: &Path) -> io::Result<Page> {
    let files = rules::collect(folder)?;
    let mut page = Page::default();
    for (path, (content_type, bytes)) in files {
        page.0.insert(
            path,
            File {
                content_type,
                bytes: Cow::Owned(bytes),
            },
        );
    }
    // `/` is the index, so that a request never needs to know its name.
    if let Some(index) = page.0.get("/index.html") {
        page.0.insert("/".to_string(), index.clone());
    }
    Ok(page)
}

/// The built-in live page packed at build time, if `web/dist` was present.
pub fn built_in_live() -> Option<Page> {
    from_embedded(
        embedded::HAS_LIVE,
        embedded::LIVE_BLOB,
        embedded::LIVE_ENTRIES,
    )
}

/// The built-in demo page packed at build time, if `web/dist-demo` was present.
pub fn built_in_demo() -> Option<Page> {
    from_embedded(
        embedded::HAS_DEMO,
        embedded::DEMO_BLOB,
        embedded::DEMO_ENTRIES,
    )
}

fn from_embedded(
    present: bool,
    blob: &'static [u8],
    entries: &'static [(&'static str, &'static str, usize, usize)],
) -> Option<Page> {
    if !present {
        return None;
    }
    let mut page = Page::default();
    for &(url_path, content_type, offset, len) in entries {
        let bytes = blob.get(offset..offset.checked_add(len)?)?;
        page.0.insert(
            url_path.to_string(),
            File {
                content_type,
                bytes: Cow::Borrowed(bytes),
            },
        );
    }
    Some(page)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn make(folder: &Path, path: &str, bytes: &[u8]) {
        let path = folder.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn page(folder: &Path) -> io::Result<Page> {
        load(folder)
    }

    #[test]
    fn a_folder_without_an_index_is_no_page() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "app.js", b"x");
        let error = page(dir.path()).unwrap_err();
        assert_eq!(error.to_string(), "There is no page in that folder.");
    }

    #[test]
    fn the_index_is_the_root_and_endings_choose_types() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "index.html", b"<h1>hi</h1>");
        make(dir.path(), "app.js", b"1");
        make(dir.path(), "style.css", b"2");
        make(dir.path(), "mark.svg", b"3");
        make(dir.path(), "pic.png", b"4");
        make(dir.path(), "font.woff2", b"5");
        make(dir.path(), "robot.glb", b"6");
        make(dir.path(), "note.txt", b"7");
        let page = page(dir.path()).unwrap();
        let want = [
            ("/index.html", "text/html; charset=utf-8"),
            ("/app.js", "text/javascript; charset=utf-8"),
            ("/style.css", "text/css; charset=utf-8"),
            ("/mark.svg", "image/svg+xml"),
            ("/pic.png", "image/png"),
            ("/font.woff2", "font/woff2"),
            ("/robot.glb", "model/gltf-binary"),
            ("/note.txt", "text/plain; charset=utf-8"),
        ];
        for (path, kind) in want {
            let file = page
                .get(path)
                .unwrap_or_else(|| panic!("{path} is not in the page"));
            assert_eq!(file.content_type(), kind, "{path}");
        }
        assert_eq!(
            page.get("/").unwrap().bytes(),
            b"<h1>hi</h1>",
            "`/` is the index"
        );
    }

    #[test]
    fn other_endings_and_dot_names_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "index.html", b"");
        make(dir.path(), "code.rs", b"fn main() {}");
        make(dir.path(), ".hidden.html", b"secret");
        make(dir.path(), "sub/.also.html", b"secret");
        make(dir.path(), "noending", b"x");
        let page = page(dir.path()).unwrap();
        assert_eq!(page.get("/code.rs"), None);
        assert_eq!(page.get("/.hidden.html"), None);
        assert_eq!(page.get("/sub/.also.html"), None);
        assert_eq!(page.get("/noending"), None);
    }

    #[test]
    fn subfolders_go_four_deep_and_no_further() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "index.html", b"");
        for depth in 1..=5 {
            let mut path = String::new();
            for i in 0..depth {
                path.push_str(&format!("d{i}/"));
            }
            make(dir.path(), &format!("{path}f.html"), b"x");
        }
        let page = page(dir.path()).unwrap();
        assert!(page.get("/d0/f.html").is_some());
        assert!(page.get("/d0/d1/d2/d3/f.html").is_some());
        assert_eq!(page.get("/d0/d1/d2/d3/d4/f.html"), None);
    }

    #[test]
    fn links_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "index.html", b"");
        make(dir.path(), "real.html", b"x");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("real.html"), dir.path().join("link.html"))
                .unwrap();
            std::os::unix::fs::symlink(dir.path().join("sub"), dir.path().join("linkdir")).unwrap();
            fs::create_dir(dir.path().join("sub")).unwrap();
            make(dir.path(), "sub/inside.html", b"y");
            let page = page(dir.path()).unwrap();
            assert_eq!(page.get("/link.html"), None);
            assert_eq!(page.get("/linkdir/inside.html"), None);
            assert!(page.get("/sub/inside.html").is_some());
        }
    }

    #[test]
    fn at_most_200_files() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "index.html", b"");
        for i in 0..199 {
            make(dir.path(), &format!("f{i}.txt"), b"x");
        }
        assert!(page(dir.path()).is_ok(), "200 files together");
        make(dir.path(), "f199.txt", b"x");
        let error = page(dir.path()).unwrap_err();
        assert_eq!(error.to_string(), "The page is too large.");
    }

    #[test]
    fn at_most_64_mb_together() {
        let dir = tempfile::tempdir().unwrap();
        make(dir.path(), "index.html", b"");
        let chunk = vec![b'x'; 1024 * 1024];
        for i in 0..64 {
            make(dir.path(), &format!("f{i}.txt"), &chunk);
        }
        assert!(page(dir.path()).is_ok(), "64 MB together is still allowed");
        make(dir.path(), "f64.txt", b"x");
        let error = page(dir.path()).unwrap_err();
        assert_eq!(error.to_string(), "The page is too large.");
    }

    #[test]
    fn the_path_is_never_in_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let error = page(dir.path()).unwrap_err();
        assert!(!error.to_string().contains(dir.path().to_str().unwrap()));
    }

    #[test]
    fn packed_page_is_sorted_repeatable_and_path_free() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        for dir in [&first, &second] {
            make(dir.path(), "index.html", b"<h1>hi</h1>");
            make(dir.path(), "z.js", b"var z = 1;");
            make(dir.path(), "a/b.css", b"body{}");
            make(dir.path(), ".secret.html", b"nope");
            make(dir.path(), "notes.md", b"nope");
        }
        let one = rules::pack(first.path()).unwrap();
        let two = rules::pack(second.path()).unwrap();
        assert_eq!(one, two, "packing must not depend on folder path or times");
        let paths: Vec<&str> = one.entries.iter().map(|e| e.url_path.as_str()).collect();
        assert_eq!(paths, vec!["/", "/a/b.css", "/index.html", "/z.js"]);
        let root_str = first.path().to_str().unwrap();
        assert!(
            !one.blob
                .windows(root_str.len())
                .any(|w| w == root_str.as_bytes())
        );
    }

    #[test]
    fn built_in_pages_match_whether_dist_folders_exist() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let has_live = root.join("web/dist/index.html").is_file();
        let has_demo = root.join("web/dist-demo/index.html").is_file();
        assert_eq!(built_in_live().is_some(), has_live);
        assert_eq!(built_in_demo().is_some(), has_demo);
        if let Some(live) = built_in_live() {
            assert!(live.get("/").is_some());
            assert!(live.get("/index.html").is_some());
        }
        if let Some(demo) = built_in_demo() {
            assert!(demo.get("/").is_some());
            assert!(demo.get("/index.html").is_some());
        }
    }
}

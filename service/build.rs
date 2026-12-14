//! Embeds the interface files (app/ui) into the service: the web page
//! of a Docker or NAS server is the same interface as the application.
//! Without the folder (partial sources), the web page stays empty.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Interface folders and files not to embed.
const SKIP: &[&str] = &["vendor", "tests", "dist"];

/// The app's icons served by the web page: (file in app/src-tauri/icons, name).
const ICONS: &[(&str, &str)] = &[
    ("icon.ico", "favicon.ico"),
    ("32x32.png", "icons/32x32.png"),
    ("apple-touch-icon.png", "icons/apple-touch-icon.png"),
];

fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let rel = path.strip_prefix(root).unwrap_or(&path);
        if rel
            .components()
            .next()
            .is_some_and(|c| SKIP.contains(&c.as_os_str().to_string_lossy().as_ref()))
        {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, out);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("html" | "js" | "mjs" | "css" | "svg" | "png" | "woff2" | "ico" | "json")
        ) {
            out.push(path);
        }
    }
}

fn main() {
    let ui = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/ui");
    println!("cargo:rerun-if-changed=../app/ui");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    // A single file (all the content one after another) and a name → location table:
    // no path of this machine enters the build, so that the
    // service stays reproducible from one folder to another.
    let mut blob = Vec::new();
    let mut code = String::from("pub static FILES: &[(&str, usize, usize)] = &[\n");
    if let Ok(root) = ui.canonicalize() {
        let mut files = Vec::new();
        walk(&root, &root, &mut files);
        for f in &files {
            let rel = f
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let data = std::fs::read(f).unwrap();
            let _ = writeln!(code, "    ({rel:?}, {}, {}),", blob.len(), data.len());
            blob.extend_from_slice(&data);
        }
    }
    // The app's icon, for the browser tab and a phone's home screen.
    let icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("../app/src-tauri/icons");
    println!("cargo:rerun-if-changed=../app/src-tauri/icons");
    for (file, name) in ICONS {
        if let Ok(data) = std::fs::read(icons.join(file)) {
            let _ = writeln!(code, "    ({name:?}, {}, {}),", blob.len(), data.len());
            blob.extend_from_slice(&data);
        }
    }
    code.push_str("];\npub static BLOB: &[u8] = include_bytes!(concat!(env!(\"OUT_DIR\"), \"/interface.bin\"));\n");
    std::fs::write(out.join("interface.bin"), &blob).unwrap();
    std::fs::write(out.join("interface.rs"), code).unwrap();
}

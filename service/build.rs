//! Range dans le service les fichiers de l'interface (app/ui) : la page web
//! d'un serveur Docker ou NAS est la même interface que l'application.
//! Sans le dossier (sources partielles), la page web reste vide.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Dossiers et fichiers de l'interface à ne pas embarquer.
const SKIP: &[&str] = &["vendor", "tests", "dist"];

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
    println!("cargo:rerun-if-changed={}", ui.display());
    let mut files = Vec::new();
    if let Ok(root) = ui.canonicalize() {
        walk(&root, &root, &mut files);
        let mut code = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
        for f in &files {
            let rel = f
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let _ = writeln!(
                code,
                "    ({rel:?}, include_bytes!({:?})),",
                f.display().to_string()
            );
            println!("cargo:rerun-if-changed={}", f.display());
        }
        code.push_str("];\n");
        write(&code);
    } else {
        write("pub static FILES: &[(&str, &[u8])] = &[];\n");
    }
}

fn write(code: &str) {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("interface.rs");
    std::fs::write(out, code).unwrap();
}

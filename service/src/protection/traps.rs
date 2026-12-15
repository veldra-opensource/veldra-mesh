//! Trap hints (issue #212, layer 4), read from the list of files of a
//! torrent, before or after the download:
//!
//! - a program behind a harmless-looking extension (`Movie.mp4.exe`);
//! - a shortcut that launches a command (`.lnk`, `.pif`, `.scf`);
//! - a program in a movie, a series, an album or a book (issue #25);
//! - a tiny program in a torrent announced as huge: the listing promises
//!   40 GB, the torrent holds a 2 MB `.exe`;
//! - an archive whose password is given in a text file: the antivirus
//!   cannot look inside, which is exactly why it is done.
//!
//! None of these is a proof; each one is shown with its reason.

use serde::{Deserialize, Serialize};

use crate::torrent::executables::{expected_in, is_executable};

/// File of a torrent: path inside the torrent, size, BEP 47 "executable" bit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub path: String,
    pub size: u64,
    pub executable: bool,
}

impl Item {
    pub fn is_program(&self) -> bool {
        self.executable || is_executable(&self.path)
    }
}

/// A hint, with the file it is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trap {
    /// "double_extension", "raccourci", "programme_inattendu",
    /// "programme_minuscule", "archive_mot_de_passe" or "archive_chiffree".
    pub code: String,
    pub file: String,
    /// Second file or size involved (text file with the password...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Trap {
    fn new(code: &str, file: &str, detail: Option<String>) -> Self {
        Self {
            code: code.into(),
            file: file.into(),
            detail,
        }
    }
}

/// Extensions a user trusts at a glance: a program hidden behind one of
/// them is a disguise.
const DECOYS: &[&str] = &[
    "mp4", "mkv", "avi", "mov", "wmv", "m4v", "mpg", "mpeg", "webm", "ts", "mp3", "flac", "wav",
    "ogg", "m4a", "aac", "pdf", "epub", "mobi", "cbz", "cbr", "doc", "docx", "xls", "xlsx", "txt",
    "rtf", "nfo", "srt", "jpg", "jpeg", "png", "gif", "bmp", "zip", "rar", "7z", "iso",
];
/// Shortcuts that launch a command when opened.
const SHORTCUTS: &[&str] = &["lnk", "pif", "scf"];
/// Archives the antivirus cannot open when they have a password.
pub const ARCHIVES: &[&str] = &["zip", "rar", "7z"];
/// Words that announce a password, in the name or the text of a file.
const PASSWORD_WORDS: &[&str] = &[
    "password",
    "passwd",
    "mot de passe",
    "mot-de-passe",
    "motdepasse",
    "mdp",
    "pwd",
    "passwort",
    "contraseña",
    "contrasena",
    "senha",
    "pass.txt",
    "pass:",
];
/// Announced size from which a tiny torrent is suspicious.
const BIG: u64 = 1024 * 1024 * 1024;

fn name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Extensions of a name, from the last one, lowercased and trimmed
/// (`Film.mp4 .exe` gives `exe`, `mp4`).
fn extensions(path: &str) -> Vec<String> {
    let name = name_of(path).trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    let mut parts: Vec<String> = name
        .split('.')
        .skip(1)
        .map(|p| p.trim().to_ascii_lowercase())
        .collect();
    parts.reverse();
    parts
}

pub fn extension(path: &str) -> String {
    extensions(path).into_iter().next().unwrap_or_default()
}

pub fn is_archive(path: &str) -> bool {
    ARCHIVES.contains(&extension(path).as_str())
}

fn is_text(path: &str) -> bool {
    matches!(extension(path).as_str(), "txt" | "nfo" | "md" | "url")
}

/// True if this text speaks of a password.
pub fn mentions_password(text: &str) -> bool {
    let text = text.to_lowercase();
    PASSWORD_WORDS.iter().any(|w| text.contains(w))
}

fn double_extension(item: &Item) -> bool {
    let exts = extensions(&item.path);
    exts.len() >= 2 && is_executable(&item.path) && DECOYS.contains(&exts[1].as_str())
}

fn size_text(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes as f64 >= 1024.0 * MIB {
        format!("{:.1} Gio", bytes as f64 / (1024.0 * MIB))
    } else {
        format!("{:.1} Mio", bytes as f64 / MIB)
    }
}

/// Hints of a torrent. `category`: category of its listing, if known;
/// `announced`: size given by the listing, in bytes.
pub fn spot(items: &[Item], category: Option<&str>, announced: Option<u64>) -> Vec<Trap> {
    let mut traps = Vec::new();
    for item in items {
        if double_extension(item) {
            traps.push(Trap::new("double_extension", &item.path, None));
        } else if SHORTCUTS.contains(&extension(&item.path).as_str()) {
            traps.push(Trap::new("raccourci", &item.path, None));
        }
    }
    let programs: Vec<&Item> = items.iter().filter(|i| i.is_program()).collect();
    if let (Some(category), Some(first)) = (category, programs.first()) {
        if !expected_in(category) {
            traps.push(Trap::new("programme_inattendu", &first.path, None));
        }
    }
    let total: u64 = items.iter().map(|i| i.size).sum();
    if let (Some(announced), Some(biggest)) = (announced, programs.iter().max_by_key(|i| i.size)) {
        if announced >= BIG && total.saturating_mul(10) < announced {
            traps.push(Trap::new(
                "programme_minuscule",
                &biggest.path,
                Some(format!(
                    "{} / {}",
                    size_text(biggest.size),
                    size_text(announced)
                )),
            ));
        }
    }
    let archive = items.iter().find(|i| is_archive(&i.path));
    let note = items
        .iter()
        .find(|i| is_text(&i.path) && mentions_password(name_of(&i.path)));
    if let (Some(archive), Some(note)) = (archive, note) {
        traps.push(Trap::new(
            "archive_mot_de_passe",
            &archive.path,
            Some(note.path.clone()),
        ));
    }
    traps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, size: u64) -> Item {
        Item {
            path: path.into(),
            size,
            executable: false,
        }
    }

    fn codes(traps: &[Trap]) -> Vec<&str> {
        traps.iter().map(|t| t.code.as_str()).collect()
    }

    #[test]
    fn double_extension_and_shortcut() {
        let items = [
            item("Film/Film.2024.mp4.exe", 2_000_000),
            item("Film/Film.2024.mp4 .scr", 2_000_000),
            item("Film/Lire le film.lnk", 1_000),
            item("Film/Film.2024.mkv", 3_000_000_000),
            // An ordinary version number is not a disguise.
            item("Blender/blender-4.3.exe", 300_000_000),
        ];
        let traps = spot(&items, Some("logiciel"), None);
        assert_eq!(
            codes(&traps),
            ["double_extension", "double_extension", "raccourci"]
        );
        assert_eq!(traps[2].file, "Film/Lire le film.lnk");
    }

    #[test]
    fn program_in_a_movie() {
        let items = [item("F/Film.mkv", 1), item("F/Codec-Setup.exe", 1)];
        assert_eq!(
            codes(&spot(&items, Some("film"), None)),
            ["programme_inattendu"]
        );
        assert!(spot(&items, Some("jeu"), None).is_empty());
        // Unknown listing: no category, no verdict on it.
        assert!(spot(&items, None, None).is_empty());
    }

    #[test]
    fn tiny_program_in_a_huge_torrent() {
        let items = [
            item("Jeu/setup.exe", 2 * 1024 * 1024),
            item("Jeu/LISEZ-MOI.txt", 900),
        ];
        let traps = spot(&items, Some("jeu"), Some(40 * BIG));
        assert_eq!(codes(&traps), ["programme_minuscule"]);
        assert_eq!(traps[0].detail.as_deref(), Some("2.0 Mio / 40.0 Gio"));
        // A real installer with its data files is not tiny.
        let items = [
            item("Jeu/setup.exe", 2 * 1024 * 1024),
            item("Jeu/data.bin", 39 * BIG),
        ];
        assert!(spot(&items, Some("jeu"), Some(40 * BIG)).is_empty());
    }

    #[test]
    fn archive_with_password_in_a_text_file() {
        let items = [item("S/Suite.Pro.7z", 3 * BIG), item("S/PASSWORD.txt", 30)];
        let traps = spot(&items, Some("logiciel"), None);
        assert_eq!(codes(&traps), ["archive_mot_de_passe"]);
        assert_eq!(traps[0].detail.as_deref(), Some("S/PASSWORD.txt"));
        let items = [item("S/Suite.Pro.7z", 3 * BIG), item("S/Lisez-moi.txt", 30)];
        assert!(spot(&items, Some("logiciel"), None).is_empty());
        assert!(mentions_password("Mot de passe : veldra2026"));
        assert!(!mentions_password("Bon film !"));
    }

    #[test]
    fn executable_bit_counts_as_program() {
        let items = [Item {
            path: "F/lancer".into(),
            size: 1,
            executable: true,
        }];
        assert_eq!(
            codes(&spot(&items, Some("film"), None)),
            ["programme_inattendu"]
        );
    }
}

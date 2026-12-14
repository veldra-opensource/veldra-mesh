//! Listings whose title is only the software's name ("Veldra",
//! "Veldra Mesh", "VELDRA 1080p"…): they say nothing about their content
//! and only borrow the project's name. Received from a peer, they are
//! refused, so they are neither shown nor passed on; those already kept
//! are removed once by `tidy_once`.

use super::suggest;

/// Words that may go with the name without making a real title of it.
const FILLER: &[&str] = &[
    "mesh",
    "app",
    "appli",
    "application",
    "logiciel",
    "software",
    "client",
    "official",
    "officiel",
    "officielle",
    "setup",
    "installer",
    "install",
    "torrent",
    "download",
    "telecharger",
    "telechargement",
    "gratuit",
    "free",
    "full",
    "version",
    "latest",
    "new",
    "nouveau",
    "nouvelle",
    "windows",
    "win",
    "linux",
    "mac",
    "macos",
    "android",
    "fr",
    "en",
    "multi",
    "vf",
    "vff",
    "vostfr",
    "cc",
    "the",
    "le",
    "la",
    "by",
    "par",
    "hd",
    "uhd",
];

/// The name, written in one or two words.
const NAMES: &[&str] = &["veldra", "veldramesh"];

/// True when `title` is only the software's name, possibly with filler
/// words, numbers, a version or a resolution.
pub(crate) fn is_name_only(title: &str) -> bool {
    let mut named = false;
    for raw in title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
    {
        let lower = raw.to_lowercase();
        if is_number_like(&lower) {
            continue;
        }
        // `plain` folds accents and look-alike digits ("V3ldra").
        let word = suggest::plain(&lower).replace(' ', "");
        if NAMES.contains(&word.as_str()) {
            named = true;
        } else if !FILLER.contains(&word.as_str()) {
            return false;
        }
    }
    named
}

/// "2026", "v2", "1080p", "4k": a year, a version or a resolution.
fn is_number_like(token: &str) -> bool {
    let digits = token
        .strip_prefix('v')
        .or_else(|| token.strip_suffix('p'))
        .or_else(|| token.strip_suffix('k'))
        .unwrap_or(token);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::is_name_only;

    #[test]
    fn name_alone_is_caught() {
        for title in [
            "Veldra",
            "veldra",
            "VELDRA",
            "Veldra Mesh",
            "Veldra-Mesh",
            "VeldraMesh",
            "Veldra Mesh 0.3.16",
            "Veldra 2026 1080p",
            "Vèldra",
            "V3ldra",
            "Veldra Mesh (officiel) - Windows",
            "  Veldra  ",
            "veldra.cc",
        ] {
            assert!(is_name_only(title), "{title}");
        }
    }

    #[test]
    fn real_titles_are_kept() {
        for title in [
            "",
            "Mesh",
            "1080p",
            "Veldra Mesh : le tutoriel",
            "Les chroniques de Veldra",
            "Veldraxis",
            "Inception",
            "Velvet",
        ] {
            assert!(!is_name_only(title), "{title}");
        }
    }
}

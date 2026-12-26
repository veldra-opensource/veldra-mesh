//! Sharing keys of the applications linked to this server.
//!
//! A Docker or NAS server has its own sharing key: the listings published by
//! its owner's PC reach it from a peer, like anyone's. "Show › Others" then
//! showed the owner their own listings. The application therefore gives its
//! public sharing key along with the web page account (see
//! `server::account`), and the catalogue counts it as "mine".

use veldra_core::{fsutil, paths};

const FILE: &str = "cles-partage-appli.json";
/// Applications remembered: the latest ones.
const MAX: usize = 20;

fn valid(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `known` with `key` added at the end; `None` if there is nothing to change.
fn with(mut known: Vec<String>, key: &str) -> Option<Vec<String>> {
    let key = key.to_ascii_lowercase();
    if !valid(&key) || known.contains(&key) {
        return None;
    }
    known.push(key);
    let extra = known.len().saturating_sub(MAX);
    known.drain(..extra);
    Some(known)
}

/// The keys received (none on a PC).
pub fn load() -> Vec<String> {
    let raw = std::fs::read(paths::data_dir().join(FILE)).unwrap_or_default();
    let mut keys: Vec<String> = serde_json::from_slice(&raw).unwrap_or_default();
    keys.retain(|k| valid(k));
    keys.truncate(MAX);
    keys
}

/// Remembers the key given by a linked application.
pub fn add(key: &str) {
    let Some(keys) = with(load(), key) else {
        return;
    };
    let saved = serde_json::to_vec(&keys)
        .map_err(std::io::Error::other)
        .and_then(|raw| fsutil::write_private(&paths::data_dir().join(FILE), &raw));
    if let Err(e) = saved {
        eprintln!("sharing key of the application not kept: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_valid_keys_once_and_the_latest_ones() {
        let key = |n: usize| format!("{n:064x}");
        let one = with(Vec::new(), &key(10).to_uppercase()).unwrap();
        assert_eq!(one, [key(10)]);
        assert!(with(one.clone(), &key(10)).is_none());
        assert!(with(one.clone(), "abc").is_none());
        assert!(with(one, &"g".repeat(64)).is_none());
        let full = (0..MAX + 3).fold(Vec::new(), |k, n| with(k, &key(n)).unwrap());
        assert_eq!(full.len(), MAX);
        assert_eq!(full.last(), Some(&key(MAX + 2)));
        assert_eq!(full.first(), Some(&key(3)));
    }
}

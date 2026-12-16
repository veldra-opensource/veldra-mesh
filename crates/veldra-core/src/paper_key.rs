//! Paper key (#236): the 32-byte private key written as 24 words, to
//! recover an identity without any file. Same encoding as BIP-39 (English
//! list, MIT licence, `paper_key_words.txt`): 256 bits plus an 8-bit
//! SHA-256 checksum, cut into 24 groups of 11 bits. Only the key comes
//! back: lists and settings need a backup file.

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub const WORDS: usize = 24;

const LIST: &str = include_str!("paper_key_words.txt");

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum PaperKeyError {
    #[error("Il faut exactement 24 mots.")]
    Count,
    #[error("Mot inconnu : « {0} ». Vérifiez son orthographe.")]
    Unknown(String),
    #[error("Ces 24 mots ne forment pas une clé : un mot est faux ou dans le désordre.")]
    Checksum,
}

fn list() -> impl Iterator<Item = &'static str> {
    LIST.lines().map(str::trim).filter(|w| !w.is_empty())
}

/// Position of a word in the list. The first four letters are enough, as
/// they are unique in the list.
fn index_of(word: &str) -> Option<usize> {
    let word = word.to_lowercase();
    list().position(|w| w == word).or_else(|| {
        let prefix: String = word.chars().take(4).collect();
        (prefix.chars().count() == 4 && word.chars().count() == 4)
            .then(|| list().position(|w| w.starts_with(&prefix)))
            .flatten()
    })
}

/// The 24 words of a private key.
pub fn to_words(secret: &[u8; 32]) -> Vec<&'static str> {
    let words: Vec<&'static str> = list().collect();
    let check = Sha256::digest(secret)[0];
    let mut bits = Zeroizing::new(Vec::with_capacity(264));
    for byte in secret.iter().chain(std::iter::once(&check)) {
        for i in (0..8).rev() {
            bits.push((byte >> i) & 1);
        }
    }
    bits.chunks(11)
        .map(|c| words[c.iter().fold(0usize, |n, b| (n << 1) | usize::from(*b))])
        .collect()
}

/// The private key written by `to_words`. Accepts spaces, line breaks,
/// numbers ("1. abandon") and capitals.
pub fn from_words(text: &str) -> Result<Zeroizing<[u8; 32]>, PaperKeyError> {
    let typed: Vec<&str> = text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    if typed.len() != WORDS {
        return Err(PaperKeyError::Count);
    }
    let mut bits = Zeroizing::new(Vec::with_capacity(264));
    for word in typed {
        let n = index_of(word).ok_or_else(|| PaperKeyError::Unknown(word.to_owned()))?;
        for i in (0..11).rev() {
            bits.push(((n >> i) & 1) as u8);
        }
    }
    let mut secret = Zeroizing::new([0u8; 32]);
    for (i, byte) in secret.iter_mut().enumerate() {
        *byte = bits[i * 8..i * 8 + 8].iter().fold(0, |n, b| (n << 1) | b);
    }
    let check = bits[256..].iter().fold(0u8, |n, b| (n << 1) | b);
    if Sha256::digest(secret.as_ref())[0] != check {
        return Err(PaperKeyError::Checksum);
    }
    Ok(secret)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_is_the_bip39_one() {
        assert_eq!(list().count(), 2048);
        assert_eq!(list().next(), Some("abandon"));
        assert_eq!(list().last(), Some("zoo"));
    }

    #[test]
    fn known_vector() {
        // BIP-39 test vector: 32 zero bytes.
        let words = to_words(&[0; 32]);
        assert_eq!(words.len(), 24);
        assert!(words[..23].iter().all(|w| *w == "abandon"));
        assert_eq!(words[23], "art");
        // 32 bytes of 0x7f.
        assert_eq!(
            to_words(&[0x7f; 32]).join(" "),
            "legal winner thank year wave sausage worth useful legal winner thank year \
             wave sausage worth useful legal winner thank year wave sausage worth title"
        );
    }

    #[test]
    fn round_trip_with_messy_typing() {
        let secret = crate::Identity::generate().secret_bytes();
        let words = to_words(&secret);
        let typed: String = words
            .iter()
            .enumerate()
            .map(|(i, w)| format!("{}. {}\n", i + 1, w.to_uppercase()))
            .collect();
        assert_eq!(*from_words(&typed).unwrap(), secret);
        // Four letters are enough.
        let short: Vec<String> = words.iter().map(|w| w.chars().take(4).collect()).collect();
        assert_eq!(*from_words(&short.join(" ")).unwrap(), secret);
    }

    #[test]
    fn mistakes_are_caught() {
        let mut words = to_words(&[7; 32]);
        assert_eq!(
            from_words(&words[..23].join(" ")),
            Err(PaperKeyError::Count)
        );
        words.swap(0, 1);
        assert_eq!(from_words(&words.join(" ")), Err(PaperKeyError::Checksum));
        let mut bad = to_words(&[7; 32]);
        bad[3] = "veldra";
        assert_eq!(
            from_words(&bad.join(" ")),
            Err(PaperKeyError::Unknown("veldra".into()))
        );
    }
}

//! Text checks of the automatic anti-spam: posts that mean nothing
//! (strings of letters, a character repeated, links alone) and copy-paste
//! (same text again and again).

/// Normalized form of a text, to spot the same post sent many times:
/// lowercase letters and digits only, 200 at most.
pub fn key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .take(200)
        .collect()
}

fn is_link(word: &str) -> bool {
    let w = word.to_ascii_lowercase();
    w.starts_with("http://")
        || w.starts_with("https://")
        || w.starts_with("www.")
        || w.contains(".com/")
}

/// A word that is not one: no vowel in a long word, a long run of
/// consonants, or a character repeated many times.
fn is_noise(word: &str) -> bool {
    let letters: Vec<char> = word
        .chars()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect();
    if letters.len() < 4 {
        return false;
    }
    // Scripts without Latin vowels (Cyrillic, Greek, CJK…) are not judged.
    if letters
        .iter()
        .any(|c| !c.is_ascii() && !"àâäéèêëîïôöùûüÿçœæáíóúñ".contains(*c))
    {
        return false;
    }
    let vowel = |c: &char| "aeiouyàâäéèêëîïôöùûüÿœæáíóú".contains(*c);
    if letters.len() >= 5 && !letters.iter().any(vowel) {
        return true;
    }
    let mut run = 0;
    let mut same = 1;
    for (i, c) in letters.iter().enumerate() {
        run = if vowel(c) { 0 } else { run + 1 };
        if run >= 6 {
            return true;
        }
        if i > 0 && letters[i - 1] == *c {
            same += 1;
            if same >= 5 {
                return true;
            }
        } else {
            same = 1;
        }
    }
    false
}

/// A post that means nothing: mostly noise words, or links with almost no
/// text around them.
pub fn is_junk(text: &str) -> bool {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return false;
    }
    let links = words.iter().filter(|w| is_link(w)).count();
    let plain: Vec<&&str> = words.iter().filter(|w| !is_link(w)).collect();
    let letters: usize = plain
        .iter()
        .map(|w| w.chars().filter(|c| c.is_alphabetic()).count())
        .sum();
    if links > 0 && letters < 8 {
        return true;
    }
    let judged: Vec<&&&str> = plain
        .iter()
        .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 4)
        .collect();
    if judged.is_empty() {
        // Only short words: junk if it is one long unbroken string.
        return text.chars().filter(|c| !c.is_whitespace()).count() >= 25 && words.len() == 1;
    }
    let noise = judged.iter().filter(|w| is_noise(w)).count();
    noise * 10 >= judged.len() * 6
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_posts_are_not_junk() {
        for ok in [
            "Mon port reste fermé derrière une Freebox, une idée ?",
            "La Freebox bloque souvent l'UPnP en mode routeur.",
            "Merci !",
            "ok",
            "Strengths and rhythms: a strict approach",
            "Voir https://archive.org/details/film pour la VO sous-titrée, c'est mieux.",
            "Привет, как дела у всех ?",
            "1080p x265 10bit",
        ] {
            assert!(!is_junk(ok), "{ok}");
        }
    }

    #[test]
    fn noise_and_bare_links_are_junk() {
        for bad in [
            "qsdfghjklm wxcvbn azerty",
            "aaaaaaaa bbbbbbbbb",
            "https://promo.example.com/x",
            "gagne https://promo.example.com/x",
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        ] {
            assert!(is_junk(bad), "{bad}");
        }
    }

    #[test]
    fn copies_have_the_same_key() {
        assert_eq!(key("Gagnez 100 € !!!"), key("gagnez 100€"));
        assert_ne!(key("Bonjour"), key("Bonsoir"));
    }
}

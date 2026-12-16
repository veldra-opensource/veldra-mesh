//! Weight of a key in what it sends to the others (reviews, complements,
//! requests), against throwaway keys: a key costs nothing, so a limit per
//! key alone is bypassed with a hundred of them.
//!
//! Same scale as the reputation and the removal votes:
//! - a sharer rated reliable here, or a key both stamped (proof of work)
//!   and old (seen for a month with 5 reviews): 1;
//! - stamped or old: 0.5;
//! - brand new: 0.25;
//! - a sharer rated doubtful or with traps: 0.
//!
//! When a place is full, the lightest entry gives way to a heavier one,
//! and among the light ones a newcomer only gets a small share of the
//! places: a flood of new keys fills that share and nothing more.

use rusqlite::OptionalExtension;

use super::Catalogue;

pub const TRUSTED: f64 = 1.0;
pub const KNOWN: f64 = 0.5;
pub const NEW: f64 = 0.25;
pub const BAD: f64 = 0.0;

/// A key is "old" after a month and five reviews.
const AGED_AFTER: i64 = 30 * 24 * 3600;
const AGED_ENTRIES: i64 = 5;

impl Catalogue {
    /// Weight of `key` (see the module comment).
    pub fn key_weight(&self, key: &str, now: u64) -> rusqlite::Result<f64> {
        let key = key.to_ascii_lowercase();
        let rep: Option<(f64, f64)> = self
            .db
            .query_row(
                "SELECT score, weight FROM publisher_reputation WHERE publisher = ?1",
                [&key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((score, weight)) = rep {
            match super::reputation::rank(score, weight) {
                "pieges" | "douteux" => return Ok(BAD),
                "fiable" | "tres_fiable" => return Ok(TRUSTED),
                _ => {}
            }
        }
        let bits = self.key_work(&key)?.map_or(0, |(_, b)| b);
        let stamped = crate::quotas::stamped(bits);
        let (first, count): (Option<i64>, i64) = self.db.query_row(
            "SELECT MIN(received_at), COUNT(*) FROM reviews WHERE author = ?1",
            [&key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let aged = first.is_some_and(|f| f <= now as i64 - AGED_AFTER) && count >= AGED_ENTRIES;
        Ok(match (stamped, aged) {
            (true, true) => TRUSTED,
            (true, false) | (false, true) => KNOWN,
            (false, false) => NEW,
        })
    }
}

/// Text that looks like an advertisement: a link, a web address, a phone
/// number or a messaging handle. Used on what strangers write about
/// someone else's listing (complement summaries, reviews) and on requests.
pub fn looks_like_ad(text: &str) -> bool {
    let lower = text.to_lowercase();
    let link = [
        "http://",
        "https://",
        "www.",
        "t.me/",
        "wa.me/",
        "discord.gg/",
        "bit.ly/",
    ]
    .iter()
    .any(|m| lower.contains(m));
    let handle = [
        "telegram",
        "whatsapp",
        "signal:",
        "promo code",
        "code promo",
    ]
    .iter()
    .any(|m| lower.contains(m));
    let domain = lower
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | ',' | '"' | '\''))
        .any(|w| {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric());
            let mut parts = w.rsplitn(2, '.');
            let (Some(tld), Some(name)) = (parts.next(), parts.next()) else {
                return false;
            };
            name.len() >= 3
                && name.chars().any(|c| c.is_ascii_alphabetic())
                && [
                    "com", "net", "org", "io", "co", "xyz", "site", "shop", "top", "tv", "me",
                    "fr", "cc", "ru", "info", "biz", "live", "store", "online", "example",
                ]
                .contains(&tld)
        });
    let digits_run = {
        // 9 digits or more in a row, spaces and dots allowed: a phone number.
        let mut best = 0;
        let mut run = 0;
        for c in lower.chars() {
            if c.is_ascii_digit() {
                run += 1;
                best = best.max(run);
            } else if !matches!(c, ' ' | '.' | '-' | '+') {
                run = 0;
            }
        }
        best >= 9
    };
    link || handle || domain || digits_run
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ads_and_plain_text() {
        for ad in [
            "Watch it on https://cheap-iptv.example",
            "IPTV 2€ cheap-iptv.example",
            "Contact ☎ +33 6 00 00 00 00",
            "écris-moi sur Telegram",
            "go www.site",
        ] {
            assert!(looks_like_ad(ad), "{ad}");
        }
        for ok in [
            "Un pirate découvre la vérité.",
            "Version 2.0.1, très bonne qualité, merci !",
            "1080p x265, 5.1, sorti en 1999",
            "Dr. Strangelove",
            "S01E02 de 45 min",
        ] {
            assert!(!looks_like_ad(ok), "{ok}");
        }
    }
}

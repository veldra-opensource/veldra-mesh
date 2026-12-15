//! SQL conditions of the catalogue shared by the service and by the fallback
//! read of the window (when the service restarts): both
//! thus show the same listings and the same counts. They apply to
//! a listing `f` of the `fiches` table.

/// Dead torrents, hidden until they are seen again (view `hidden_fiches`).
pub const HIDE_DEAD: &str = "f.id NOT IN (SELECT id FROM hidden_fiches)";

/// Sources seen for listing `x` (0 if never recorded).
macro_rules! peers_of {
    ($x:literal) => {
        concat!(
            "coalesce((SELECT max(t.peers) FROM fiche_hashes h JOIN torrent_health t ON t.hash = h.hash WHERE h.id = ",
            $x,
            ".id), 0)"
        )
    };
}

/// Listings `g` that are a copy of `f` (same torrent name, same size),
/// still displayed. To be completed with a condition on `g`.
pub const SAME_AS_F: &str = "SELECT 1 FROM fiches g JOIN fiche_search gs ON gs.id = g.id
     WHERE f.size_bytes > 0 AND g.size_bytes = f.size_bytes AND g.id != f.id
       AND gs.name != '' AND gs.name = (SELECT name FROM fiche_search WHERE id = f.id)
       AND g.id NOT IN (SELECT id FROM hidden_fiches)";

/// `f` is not a worse copy than another (fewer sources, then
/// more recent). Takes one parameter: the threshold of doubtful sharers
/// (`DOUBTFUL`), whose copies do not count.
///
/// The `CASE` repeats the name test of `SAME_AS_F` on purpose: it makes
/// SQLite compare the sources only for real copies. Without it, the four
/// source subqueries ran for every listing of the same size, before the
/// name test: 2.3 s instead of 0.2 s for a year range sorted by title on
/// 100,000 listings (#200).
pub fn hide_lesser() -> String {
    format!(
        "NOT EXISTS ({SAME_AS_F}
           AND CASE WHEN gs.name = (SELECT name FROM fiche_search WHERE id = f.id) THEN (
             g.id NOT IN (SELECT id FROM fiches_reputation WHERE score <= ?)
             AND ({pg} > {pf} OR ({pg} = {pf} AND (g.added_at < f.added_at
                  OR (g.added_at = f.added_at AND g.id < f.id))))
           ) ELSE 0 END)",
        pg = peers_of!("g"),
        pf = peers_of!("f"),
    )
}

/// Reputation thresholds of a sharer (score from −2 to +2).
pub const DOUBTFUL: f64 = -0.4;
pub const BAD: f64 = -1.0;

/// `f` comes from a sharer whose score is at most the parameter.
pub const BELOW_SQL: &str = "f.id IN (SELECT id FROM fiches_reputation WHERE score <= ?)";

/// Threshold below which listings are hidden, according to the setting
/// `hide_publishers`: "jamais", "pieges" or "douteux".
pub fn hide_threshold(setting: &str) -> Option<f64> {
    match setting {
        "douteux" => Some(DOUBTFUL),
        "pieges" => Some(BAD),
        _ => None,
    }
}

/// Listings masked by the community (see `service::catalogue::removals`),
/// except the one whose exact torrent name or fingerprint was typed. Takes
/// two parameters, both `exact_query(query)`.
pub const HIDE_REMOVED: &str =
    "f.id NOT IN (SELECT id FROM fiches_removed WHERE name_key != ? AND hash != ?)";

/// Comparable form of a name: lowercase, words separated by one space,
/// punctuation dropped ("Film.Complet_VF-2026" → "film complet vf 2026").
pub fn exact_key(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A torrent fingerprint (40 hexadecimal characters) typed alone or inside
/// a magnet link, in lowercase.
pub fn query_hash(query: &str) -> Option<String> {
    query
        .split(|c: char| !c.is_ascii_hexdigit())
        .find(|w| w.len() == 40)
        .map(str::to_ascii_lowercase)
}

/// Value to bind to `HIDE_REMOVED`: the typed fingerprint, otherwise the
/// exact name.
pub fn exact_query(query: &str) -> String {
    query_hash(query).unwrap_or_else(|| exact_key(query))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_names_and_hashes() {
        assert_eq!(
            exact_key(" Film.COMPLET_vf-2026 [1080p] "),
            "film complet vf 2026 1080p"
        );
        assert_eq!(exact_key("..."), "");
        let h = "AB".repeat(20);
        assert_eq!(
            query_hash(&format!("magnet:?xt=urn:btih:{h}&dn=x")),
            Some("ab".repeat(20))
        );
        assert_eq!(query_hash("dune 2021"), None);
        assert_eq!(exact_query("Dune 2021"), "dune 2021");
    }
}

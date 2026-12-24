//! SQL conditions of the catalogue shared by the service and by the fallback
//! read of the window (when the service restarts): both
//! thus show the same listings and the same counts. They apply to
//! a listing `f` of the `fiches` table.

/// Dead torrents, hidden until they are seen again (view `hidden_fiches`).
pub const HIDE_DEAD: &str = "f.id NOT IN (SELECT id FROM hidden_fiches)";

/// The conditions of this file with the dead torrents looked up listing by
/// listing. For a query that only tests a few listings: the view gathers every
/// hidden listing first, and reads each of them (`origin` is stored after the
/// image) as long as the list indexes are missing.
pub fn hide_dead_by_row(sql: &str) -> String {
    ["f", "g"].iter().fold(sql.to_owned(), |sql, x| {
        sql.replace(
            &format!("{x}.id NOT IN (SELECT id FROM hidden_fiches)"),
            &format!(
                "NOT EXISTS (SELECT 1 FROM fiche_hashes dh JOIN torrent_health dt ON dt.hash = dh.hash
                 WHERE dh.id = {x}.id AND dt.hidden = 1 AND {x}.origin NOT IN ('archive', 'moi'))"
            ),
        )
    })
}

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
///
/// `CROSS JOIN` keeps this order on purpose: the listings of the same name
/// first (index `fiche_search_name`), then their size. By size first, SQLite
/// compared the name of every listing of the same size: the time grew with the
/// square of the catalogue, and the first page took more than 20 s on 300,000
/// listings.
pub const SAME_AS_F: &str = "SELECT 1 FROM fiche_search gs CROSS JOIN fiches g
     WHERE gs.name = (SELECT name FROM fiche_search WHERE id = f.id)
       AND gs.name != '' AND gs.id != f.id AND g.id = gs.id
       AND f.size_bytes > 0 AND g.size_bytes = f.size_bytes
       AND g.id NOT IN (SELECT id FROM hidden_fiches)";

/// `f` is not a worse copy than another (fewer sources, then
/// more recent). Takes one parameter: the threshold of doubtful sharers
/// (`DOUBTFUL`), whose copies do not count.
pub fn hide_lesser() -> String {
    format!(
        "NOT EXISTS ({SAME_AS_F}
           AND g.id NOT IN (SELECT id FROM fiches_reputation WHERE score <= ?)
           AND ({pg} > {pf} OR ({pg} = {pf} AND (g.added_at < f.added_at
                OR (g.added_at = f.added_at AND g.id < f.id)))))",
        pg = peers_of!("g"),
        pf = peers_of!("f"),
    )
}

/// Same rule as `hide_lesser`, for a query that goes through most of the
/// catalogue (counters, far pages): the names found several times are listed
/// once, and only their listings are compared. Counting 300,000 listings takes
/// 0.1 s instead of 1.4 s; the first page alone is faster with `hide_lesser`.
pub fn hide_lesser_bulk() -> String {
    format!(
        "(f.id NOT IN (SELECT id FROM fiche_search WHERE name IN (
             SELECT name FROM fiche_search WHERE name != ''
             GROUP BY name HAVING COUNT(*) > 1))
          OR {})",
        hide_lesser()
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

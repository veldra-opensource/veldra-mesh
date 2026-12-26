//! The catalogue list while its indexes are being built.
//!
//! After an update from an old version, a big catalogue spends a long time
//! building the list indexes (see `view_indexes`: 16 minutes measured on
//! 6 GB). Until then the usual queries re-read every listing, image
//! included, and were cut after 20 s: the list answered "very busy" for as long
//! as the build lasted (#260).
//!
//! Here the page is read first, from the listings themselves: they are walked in
//! the requested order on the old narrow indexes, and the full filters are only
//! tested on the few that are looked at. The counts leave out what those
//! indexes tell (owner, words, dead torrents) and nothing else; the interface
//! asks again every 30 s and gets the exact ones once the indexes are there.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rusqlite::types::Value;
use rusqlite::params_from_iter;
use veldra_core::listing::Category;

use super::{copies, view_indexes, where_clause, Catalogue, SearchQuery, SearchResult, PAGE_MAX};

/// Smaller catalogues are read whole fast enough, with exact counts.
const BIG: i64 = 500 * 1024 * 1024;

/// A page that is still short after this long is shown as it is.
const PATIENCE: Duration = Duration::from_secs(5);

/// Listings whose filters are tested at once.
const STEP: usize = 120;

/// Up to this rank the listings already shown are counted exactly, so that no
/// listing comes twice; beyond, the rank is that of the unfiltered list.
const EXACT_OFFSET: u32 = 600;

/// Leaves out the dead torrents (view `hidden_fiches`), read on the indexes of
/// `torrent_health`, `fiche_hashes` and `fiches` alone.
const DEAD_ROWS: &str = "+f.rowid NOT IN (
    SELECT rowid FROM fiches WHERE id IN
        (SELECT h.id FROM torrent_health t JOIN fiche_hashes h ON h.hash = t.hash WHERE t.hidden = 1)
    EXCEPT
    SELECT rowid FROM fiches INDEXED BY fiches_origin WHERE origin IN ('archive', 'moi'))";

/// The listings of this PC (published here, or signed by one of its `own` keys)
/// or those of the others, on narrow indexes alone. One argument per key.
fn owner_sql(mine: bool, own: &[String]) -> String {
    format!(
        "+f.rowid {}IN (SELECT rowid FROM fiches INDEXED BY fiches_origin WHERE origin = 'moi'
             UNION ALL
             SELECT rowid FROM fiches INDEXED BY fiches_publisher WHERE publisher IN ({}))",
        if mine { "" } else { "NOT " },
        vec!["?"; own.len()].join(", ")
    )
}

impl Catalogue {
    /// Whether the list must do without its indexes.
    pub(super) fn is_unindexed(&self) -> rusqlite::Result<bool> {
        if self.indexed.get() {
            return Ok(false);
        }
        if view_indexes::ready(&self.db)? {
            self.indexed.set(true);
            return Ok(false);
        }
        self.db.query_row(
            "SELECT p.page_count * s.page_size > ?1
             FROM pragma_page_count() p, pragma_page_size() s",
            [BIG],
            |r| r.get(0),
        )
    }

    /// Same answer as `search`, with approximate counts. `filters` holds every
    /// filter except the owner, the category and the genre.
    pub(super) fn search_unindexed(
        &self,
        q: &SearchQuery,
        words: Option<&str>,
        mut filters: Vec<String>,
        mut args: Vec<Value>,
        own: &[String],
    ) -> rusqlite::Result<SearchResult> {
        let end = Instant::now() + PATIENCE;
        let category = q.category.as_deref().and_then(Category::parse);

        // Sets of rows read on narrow indexes alone: neither the image nor the
        // listing itself is read to rule a listing out. The `+` keeps SQLite
        // on the index that gives the order.
        let mut cheap: Vec<String> = Vec::new();
        let mut cheap_args: Vec<Value> = Vec::new();
        if let Some(words) = words {
            cheap.push(
                "+f.rowid IN (SELECT rowid FROM fiches WHERE id IN
                     (SELECT id FROM fiches_fts WHERE fiches_fts MATCH ?))"
                    .into(),
            );
            cheap_args.push(words.to_owned().into());
        }
        let mine = match q.advanced.owner.as_deref() {
            Some("moi") => Some(true),
            Some("autres") => Some(false),
            _ => None,
        };
        // The counts, for every category.
        let mut counted = cheap.clone();
        let mut count_args = cheap_args.clone();
        if let Some(mine) = mine {
            counted.push(owner_sql(mine, own));
            count_args.extend(own.iter().map(|k| Value::from(k.clone())));
        }
        counted.push(DEAD_ROWS.into());
        let count_where = where_clause(&counted);
        // An owner's listings: the same set for every page and everybody,
        // without the dead torrents, which can be most of the others' listings.
        let kept = mine.map(|mine| self.owner_rows(mine, own)).transpose()?;
        if let Some(cat) = category {
            cheap.push(
                if matches!(q.sort.as_str(), "titre" | "titre_desc" | "annee" | "annee_asc" | "taille" | "taille_asc") {
                    "+f.rowid IN (SELECT rowid FROM fiches INDEXED BY fiches_category WHERE category = ?)"
                } else {
                    "f.category = ?"
                }
                .into(),
            );
            cheap_args.push(cat.as_str().to_owned().into());
        }
        // Words found in the title first, as in the usual search.
        let in_title = words
            .and_then(super::title_query)
            .filter(|_| matches!(q.sort.as_str(), "" | "recent"))
            .map(|title| {
                format!(
                    "f.rowid IN (SELECT rowid FROM fiches WHERE id IN
                         (SELECT id FROM fiches_fts WHERE fiches_fts MATCH '{title}')) DESC, "
                )
            })
            .unwrap_or_default();
        let (index, order) = match (q.sort.as_str(), category) {
            ("titre", _) => ("fiches_title", "f.title COLLATE NOCASE ASC, f.rowid"),
            ("titre_desc", _) => ("fiches_title", "f.title COLLATE NOCASE DESC, f.rowid DESC"),
            ("annee", _) => ("fiches_year", "f.year DESC, f.rowid DESC"),
            ("annee_asc", _) => {
                cheap.push("f.year IS NOT NULL".into());
                ("fiches_year", "f.year ASC, f.rowid")
            }
            ("taille", _) => ("fiches_size", "f.size_bytes DESC, f.rowid DESC"),
            ("taille_asc", _) => ("fiches_size", "f.size_bytes ASC, f.rowid"),
            // The order of arrival, close to the exact date (`added_at` is
            // stored after the image); in a category, the date of publication.
            // Any narrow index gives the rows: they are sorted.
            ("ancien", None) => ("fiches_year", "f.rowid ASC"),
            ("ancien", Some(_)) => ("fiches_category", "f.published_at ASC, f.rowid"),
            (_, None) => ("fiches_year", "f.rowid DESC"),
            (_, Some(_)) => ("fiches_category", "f.published_at DESC, f.rowid DESC"),
        };
        let order = &format!("{in_title}{order}");
        // The very first listings: the listings themselves are already in order.
        let by_rows = category.is_none()
            && words.is_none()
            && kept.is_none()
            && q.offset <= EXACT_OFFSET
            && order.starts_with("f.rowid");
        let index = if by_rows {
            "NOT INDEXED".to_owned()
        } else {
            format!("INDEXED BY {index}")
        };

        if let Some(genre) = q
            .genre
            .as_deref()
            .filter(|g| category.is_some_and(|c| super::is_known(c, g)))
        {
            filters.push("f.id IN (SELECT id FROM fiche_genres WHERE genre = ?)".into());
            args.push(genre.to_owned().into());
        }
        let limit = q.limit.clamp(1, PAGE_MAX) as usize;
        let (skip, start) = if q.offset <= EXACT_OFFSET {
            (q.offset as usize, 0)
        } else {
            (0, q.offset as usize)
        };
        let (rows, whole) = self.walk(
            &format!(
                "SELECT f.rowid FROM fiches f {index} {} ORDER BY {order}",
                where_clause(&cheap)
            ),
            &cheap_args,
            kept.as_deref(),
            start,
            &veldra_core::catalogue_sql::hide_dead_by_row(&where_clause(&filters).replace(
                &copies::hide_lesser_bulk_sql(),
                &copies::hide_lesser_sql(),
            )),
            &args,
            skip,
            limit,
            end,
        )?;
        let page: Vec<i64> = rows.into_iter().skip(skip).collect();
        let mut items = Vec::with_capacity(page.len());
        if !page.is_empty() {
            items = self.page(
                &format!("WHERE f.rowid IN ({})", list(&page)),
                &[],
                order,
                limit as u32,
                0,
            )?;
        }

        let counts = self.cached_counts(
            &format!(
                "SELECT f.category, COUNT(*) FROM fiches f INDEXED BY fiches_category
                 {count_where} GROUP BY f.category"
            ),
            &count_args,
        )?;
        let shown = q.offset.saturating_add(items.len() as u32);
        let total = if whole && items.len() < limit && (!items.is_empty() || q.offset == 0) {
            // Last page: the exact total.
            shown
        } else {
            let total: u32 = counts
                .iter()
                .filter(|(c, _)| category.is_none_or(|cat| cat.as_str() == c))
                .map(|(_, n)| *n)
                .sum();
            if items.is_empty() {
                // Asked beyond the end.
                total.min(q.offset)
            } else {
                // There is at least one more page to ask for.
                total.max(shown + 1)
            }
        };
        let suggestion = if total == 0 && words.is_some() {
            self.suggest(&q.query, q.hide_adult)?
        } else {
            None
        };
        Ok(SearchResult {
            total,
            counts,
            genres: Vec::new(),
            items,
            suggestion,
        })
    }

    /// Rows of the listings of this PC (`mine`) or of the others, without the
    /// dead torrents. Shared by the read connections, like the counts.
    fn owner_rows(&self, mine: bool, own: &[String]) -> rusqlite::Result<Arc<HashSet<i64>>> {
        let read = || {
            self.db
                .prepare(&format!(
                    "SELECT f.rowid FROM fiches f INDEXED BY fiches_year WHERE {} AND {DEAD_ROWS}",
                    owner_sql(mine, own)
                ))?
                .query_map(params_from_iter(own.iter()), |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()
                .map(Arc::new)
        };
        match &self.shared {
            Some(shared) => shared.rows.get(&format!("{mine} {own:?}"), read),
            None => read(),
        }
    }

    /// The first `skip + limit` listings of `candidates` (rows, in order, those of
    /// `kept` only, from rank `start`) that pass `full_where`, and whether
    /// `candidates` was read to its end. Stops at `end` with a short page, but
    /// never with an empty one: "nothing" must not be said of a list that was
    /// not read whole.
    #[allow(clippy::too_many_arguments)]
    fn walk(
        &self,
        candidates: &str,
        candidate_args: &[Value],
        kept: Option<&HashSet<i64>>,
        start: usize,
        full_where: &str,
        args: &[Value],
        skip: usize,
        limit: usize,
        end: Instant,
    ) -> rusqlite::Result<(Vec<i64>, bool)> {
        let wanted = skip + limit;
        let mut stmt = self.db.prepare(candidates)?;
        let mut rows = stmt
            .query_map(params_from_iter(candidate_args.iter()), |r| r.get::<_, i64>(0))?
            .filter(|r| match (r, kept) {
                (Ok(row), Some(kept)) => kept.contains(row),
                _ => true,
            })
            .skip(start);
        let mut found = Vec::new();
        let mut done = false;
        while !done && found.len() < wanted && (found.len() <= skip || Instant::now() < end) {
            let mut step: Vec<i64> = Vec::with_capacity(STEP);
            while step.len() < STEP {
                match rows.next().transpose()? {
                    Some(row) => step.push(row),
                    None => {
                        done = true;
                        break;
                    }
                }
            }
            let passed: HashSet<i64> = self
                .db
                // By their rows only: the narrow indexes would be tempting.
                .prepare(&format!(
                    "SELECT f.rowid FROM fiches f NOT INDEXED {full_where} AND f.rowid IN ({})",
                    list(&step)
                ))?
                .query_map(params_from_iter(args.iter()), |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            found.extend(step.into_iter().filter(|r| passed.contains(r)));
        }
        found.truncate(wanted);
        Ok((found, done))
    }
}

fn list(rows: &[i64]) -> String {
    rows.iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdata;

    fn search(c: &Catalogue, q: &SearchQuery) -> (SearchResult, SearchResult) {
        let own: Vec<String> = Vec::new();
        let filters = vec![
            "f.adult = 0".to_owned(),
            copies::hide_lesser_bulk_sql(),
            veldra_core::catalogue_sql::HIDE_DEAD.into(),
        ];
        let quick = c
            .search_unindexed(q, None, filters, vec![copies::doubtful_arg()], &own)
            .unwrap();
        (quick, c.search(q).unwrap())
    }

    #[test]
    fn shows_the_same_listings_as_the_usual_search() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        for sort in ["titre", "titre_desc", "taille", "recent"] {
            for category in [None, Some("film".to_owned())] {
                let q = SearchQuery {
                    sort: sort.into(),
                    category: category.clone(),
                    hide_adult: true,
                    limit: 96,
                    ..Default::default()
                };
                let (quick, usual) = search(&c, &q);
                let ids = |r: &SearchResult| {
                    let mut ids: Vec<String> = r.items.iter().map(|i| i.id.clone()).collect();
                    ids.sort();
                    ids
                };
                assert!(!quick.items.is_empty(), "{sort} {category:?}");
                assert_eq!(ids(&quick), ids(&usual), "{sort} {category:?}");
                assert_eq!(quick.total as usize, quick.items.len());
            }
        }
    }

    #[test]
    fn pages_follow_each_other() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        let page = |offset: u32, limit: u32| {
            let q = SearchQuery {
                offset,
                limit,
                hide_adult: true,
                ..Default::default()
            };
            search(&c, &q).0
        };
        let all: Vec<String> = page(0, 96).items.into_iter().map(|i| i.id).collect();
        let mut seen = Vec::new();
        loop {
            let next = page(seen.len() as u32, 3);
            let (n, total) = (next.items.len(), next.total as usize);
            seen.extend(next.items.into_iter().map(|i| i.id));
            // The interface stops asking at the total.
            assert!(n < 3 || total > seen.len());
            if n < 3 {
                break;
            }
        }
        assert_eq!(seen, all);
    }

    #[test]
    fn words_find_the_same_listings() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        let title = c
            .search(&SearchQuery {
                limit: 1,
                ..Default::default()
            })
            .unwrap()
            .items[0]
            .title
            .clone();
        let q = SearchQuery {
            query: title,
            limit: 96,
            ..Default::default()
        };
        let words = crate::catalogue::fts_query(&q.query).unwrap();
        let quick = c
            .search_unindexed(&q, Some(&words), vec!["1".into()], Vec::new(), &[])
            .unwrap();
        let usual = c.search(&q).unwrap();
        assert!(!quick.items.is_empty());
        assert_eq!(quick.items[0].id, usual.items[0].id);
        assert_eq!(quick.items.len(), usual.items.len());
    }

    #[test]
    fn no_share_and_beyond_the_end() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        let mut q = SearchQuery {
            limit: 10,
            ..Default::default()
        };
        q.advanced.owner = Some("moi".into());
        let mine = search(&c, &q).0;
        assert_eq!((mine.items.len(), mine.total), (0, 0));
        q.advanced.owner = None;
        q.offset = 10_000;
        let beyond = search(&c, &q).0;
        assert!(beyond.items.is_empty() && beyond.total > 0 && beyond.total < 10_000);
    }

    /// Dead torrents stay hidden, and the view that gathers them all is not used.
    #[test]
    fn dead_torrents_are_looked_up_by_row() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        c.db.execute_batch(
            "UPDATE fiches SET origin = 'pair';
             INSERT OR REPLACE INTO torrent_health (hash, alive_at, checked_at, peers, misses, hidden)
             SELECT id, 0, 1, 0, 9, 1 FROM fiches ORDER BY id LIMIT 2;
             INSERT INTO fiche_hashes (hash, id) SELECT hash, hash FROM torrent_health;",
        )
        .unwrap();
        let hidden: i64 =
            c.db.query_row("SELECT COUNT(*) FROM hidden_fiches", [], |r| r.get(0))
                .unwrap();
        assert!(hidden > 0);
        let q = SearchQuery {
            limit: 96,
            hide_adult: true,
            ..Default::default()
        };
        let (quick, usual) = search(&c, &q);
        assert_eq!(quick.items.len(), usual.items.len());
        let sql = veldra_core::catalogue_sql::hide_dead_by_row(&format!(
            "{} AND {}",
            veldra_core::catalogue_sql::HIDE_DEAD,
            copies::hide_lesser_sql()
        ));
        assert!(!sql.contains("hidden_fiches"));
    }

    /// "Others" are found even when they are few and older than all of mine.
    #[test]
    fn the_others_are_found_behind_mine() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        c.db.execute_batch(
            "UPDATE fiches SET origin = 'moi';
             UPDATE fiches SET origin = 'pair', publisher = 'someone'
                 WHERE rowid IN (SELECT rowid FROM fiches ORDER BY rowid LIMIT 2);
             UPDATE fiches SET origin = 'pair'
                 WHERE rowid = (SELECT MAX(rowid) FROM fiches);",
        )
        .unwrap();
        let own = c.own_keys().unwrap();
        let ask = |owner: &str| {
            let mut q = SearchQuery {
                limit: 96,
                ..Default::default()
            };
            q.advanced.owner = Some(owner.into());
            let quick = c
                .search_unindexed(&q, None, vec!["1".into()], Vec::new(), &own)
                .unwrap();
            (quick, c.search(&q).unwrap())
        };
        let all: u32 = c.db.query_row("SELECT COUNT(*) FROM fiches", [], |r| r.get(0)).unwrap();
        let (others, usual) = ask("autres");
        assert_eq!((others.items.len(), others.total), (2, 2));
        assert_eq!(usual.items.len(), 2);
        assert_eq!(others.counts.iter().map(|(_, n)| *n).sum::<u32>(), 2);
        assert_eq!(ask("moi").0.total, all - 2);
    }

    /// Out of time, a page with nothing yet goes on instead of saying "none".
    #[test]
    fn out_of_time_is_not_an_empty_list() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        let walk = |full_where: &str, skip| {
            c.walk("SELECT rowid FROM fiches", &[], None, 0, full_where, &[], skip, 1, Instant::now())
                .unwrap()
        };
        assert_eq!(walk("WHERE 1", 1).0.len(), 2);
        assert_eq!(walk("WHERE 0", 0), (Vec::new(), true));
    }

    #[test]
    fn a_small_catalogue_keeps_exact_counts() {
        let c = Catalogue::in_memory().unwrap();
        assert!(!c.is_unindexed().unwrap());
    }
}

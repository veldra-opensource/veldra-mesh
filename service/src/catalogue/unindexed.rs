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
//! tested on the few that are looked at. The counts are those of the whole
//! catalogue, without the filters; the interface asks again every 30 s and gets
//! the exact ones once the indexes are there.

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
    /// filter except the category and the genre.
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

        // Only what is stored before the image, read without going through it.
        let mut cheap: Vec<String> = Vec::new();
        let mut cheap_args: Vec<Value> = Vec::new();
        if let Some(cat) = category {
            cheap.push("f.category = ?".into());
            cheap_args.push(cat.as_str().to_owned().into());
        }
        if let Some(words) = words {
            cheap.push("f.id IN (SELECT id FROM fiches_fts WHERE fiches_fts MATCH ?)".into());
            cheap_args.push(words.to_owned().into());
        }
        let keys = vec!["?"; own.len()].join(", ");
        let mine = match q.advanced.owner.as_deref() {
            Some("moi") if !own.is_empty() => Some(true),
            Some("autres") if !own.is_empty() => Some(false),
            _ => None,
        };
        if let Some(mine) = mine {
            let not = if mine { "" } else { "NOT " };
            cheap.push(format!("f.publisher {not}IN ({keys})"));
            cheap_args.extend(own.iter().map(|k| Value::from(k.clone())));
        }
        // Words found in the title first, as in the usual search.
        let in_title = words
            .and_then(super::title_query)
            .filter(|_| matches!(q.sort.as_str(), "" | "recent"))
            .map(|title| {
                format!("f.id IN (SELECT id FROM fiches_fts WHERE fiches_fts MATCH '{title}') DESC, ")
            })
            .unwrap_or_default();
        if own.is_empty() && q.advanced.owner.as_deref() == Some("moi") {
            // No key of this PC: none of its listings either (see `own_keys`).
            cheap.push("0".into());
        }
        let order = match (q.sort.as_str(), category) {
            ("titre", _) => "f.title COLLATE NOCASE ASC, f.rowid",
            ("titre_desc", _) => "f.title COLLATE NOCASE DESC, f.rowid DESC",
            ("annee", _) => "f.year DESC, f.rowid DESC",
            ("annee_asc", _) => {
                cheap.push("f.year IS NOT NULL".into());
                "f.year ASC, f.rowid"
            }
            ("taille", _) => "f.size_bytes DESC, f.rowid DESC",
            ("taille_asc", _) => "f.size_bytes ASC, f.rowid",
            ("ancien", None) => "f.rowid ASC",
            // The order of arrival, close to the exact date (`added_at` is
            // stored after the image); in a category, the date of publication.
            ("ancien", Some(_)) => "f.published_at ASC, f.rowid",
            (_, None) => "f.rowid DESC",
            (_, Some(_)) => "f.published_at DESC, f.rowid DESC",
        };
        let order = &format!("{in_title}{order}");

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
            (0, q.offset)
        };
        let rows = self.walk(
            &format!(
                "SELECT f.rowid FROM fiches f {} ORDER BY {order} LIMIT -1 OFFSET {start}",
                where_clause(&cheap)
            ),
            &cheap_args,
            &veldra_core::catalogue_sql::hide_dead_by_row(&where_clause(&filters).replace(
                &copies::hide_lesser_bulk_sql(),
                &copies::hide_lesser_sql(),
            )),
            &args,
            skip + limit,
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

        let counts = match words {
            Some(words) => self.cached_counts(
                "SELECT f.category, COUNT(*) FROM fiches f
                 WHERE f.id IN (SELECT id FROM fiches_fts WHERE fiches_fts MATCH ?)
                 GROUP BY f.category",
                &[words.to_owned().into()],
            )?,
            None => self.cached_counts(
                "SELECT category, COUNT(*) FROM fiches INDEXED BY fiches_category GROUP BY category",
                &[],
            )?,
        };
        let shown = q.offset.saturating_add(items.len() as u32);
        let total = if items.len() < limit && (!items.is_empty() || q.offset == 0) {
            // Last page: the exact total.
            shown
        } else {
            let mut total: u32 = counts
                .iter()
                .filter(|(c, _)| category.is_none_or(|cat| cat.as_str() == c))
                .map(|(_, n)| *n)
                .sum();
            if let Some(mine) = mine {
                let all: u32 = counts.iter().map(|(_, n)| *n).sum();
                let own_args: Vec<Value> = own.iter().map(|k| k.clone().into()).collect();
                let own_total = self
                    .cached_counts(
                        &format!("SELECT '', COUNT(*) FROM fiches WHERE publisher IN ({keys})"),
                        &own_args,
                    )?
                    .first()
                    .map_or(0, |(_, n)| *n);
                total = total.min(if mine {
                    own_total
                } else {
                    all.saturating_sub(own_total)
                });
            }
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

    /// The first `wanted` listings of `candidates` (rows, in order) that pass
    /// `full_where`, or those found before `end`.
    fn walk(
        &self,
        candidates: &str,
        candidate_args: &[Value],
        full_where: &str,
        args: &[Value],
        wanted: usize,
        end: Instant,
    ) -> rusqlite::Result<Vec<i64>> {
        let mut stmt = self.db.prepare(candidates)?;
        let mut rows = stmt.query(params_from_iter(candidate_args.iter()))?;
        let mut found = Vec::new();
        let mut done = false;
        while !done && found.len() < wanted {
            let mut step: Vec<i64> = Vec::with_capacity(STEP);
            while step.len() < STEP {
                match rows.next()? {
                    Some(r) => step.push(r.get(0)?),
                    None => {
                        done = true;
                        break;
                    }
                }
            }
            let kept: std::collections::HashSet<i64> = self
                .db
                // By their rows only: the narrow indexes would be tempting.
                .prepare(&format!(
                    "SELECT f.rowid FROM fiches f NOT INDEXED {full_where} AND f.rowid IN ({})",
                    list(&step)
                ))?
                .query_map(params_from_iter(args.iter()), |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            found.extend(step.into_iter().filter(|r| kept.contains(r)));
            done |= Instant::now() >= end;
        }
        found.truncate(wanted);
        Ok(found)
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

    #[test]
    fn a_small_catalogue_keeps_exact_counts() {
        let c = Catalogue::in_memory().unwrap();
        assert!(!c.is_unindexed().unwrap());
    }
}

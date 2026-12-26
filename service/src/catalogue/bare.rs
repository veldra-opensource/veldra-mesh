//! Bare listings (#29): no description, no picture, no year, no tags, no
//! external identifier and no details beyond the torrent name, even after
//! the complements received from peers. They come after the complete
//! listings in the catalogue.
//!
//! A sharer who is not "fiable" and whose listings here are mostly bare gets
//! a warning. Everyone can answer "is this listing bare or useless?" on a
//! bare listing: the answer is signed with the review of the listing (see
//! `veldra_core::review`), so it is about the listing, never the person. A
//! "yes" counts in the sharer's trust like a low rating (see `reputation`),
//! and more "no" than "yes" removes the warning.
//!
//! Both tables are recomputed after each peer sync. Finding the bare listings
//! reads much of the catalogue (minutes on a big one): it is done on a read
//! connection, and only what changed is written (see `refresh_bare`).

use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::Catalogue;

/// The listing `f` is bare. Cheap columns first: the JSON is only read for
/// the listings without a picture or a year.
pub const BARE_SQL: &str = "f.has_image = 0 AND f.year IS NULL
    AND coalesce(json_extract(f.json, '$.description'), '') = ''
    AND coalesce(json_array_length(f.json, '$.tags'), 0) = 0
    AND NOT EXISTS (SELECT 1 FROM json_each(f.json, '$.external_ids'))
    AND NOT EXISTS (SELECT 1 FROM json_each(f.json, '$.details')
                    WHERE key NOT IN ('torrent', 'fichiers'))
    AND NOT EXISTS (SELECT 1 FROM complements c WHERE c.fiche_id = f.id
        AND (coalesce(json_extract(c.json, '$.description'), '') != ''
             OR json_extract(c.json, '$.image_hex') IS NOT NULL))";

/// `f` is bare (see `refresh_bare`): read through the primary key only.
pub const IS_BARE_SQL: &str = "f.id IN (SELECT id FROM fiches_bare)";

/// Listings a sharer must have here before a warning.
const WARN_LISTINGS: i64 = 5;
/// Share of bare listings, in percent, from which they get a warning.
const WARN_PERCENT: i64 = 60;

/// Bare listings of a sharer, for the warning.
#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub struct PublisherBare {
    /// Their listings on this PC.
    pub listings: u32,
    /// Bare ones among them.
    pub bare: u32,
    /// People who answered "yes, bare" / "no" on their listings.
    pub yes: u32,
    pub no: u32,
    /// The warning is shown.
    pub warn: bool,
}

/// Whether to warn: enough listings, mostly bare, a sharer who did not earn
/// trust, and the people who answered did not deny it.
fn warns(listings: i64, bare: i64, rank: &str, yes: u32, no: u32) -> bool {
    listings >= WARN_LISTINGS
        && bare * 100 >= listings * WARN_PERCENT
        && !matches!(rank, "fiable" | "tres_fiable")
        && no <= yes
}

/// What `bare_plan` found and `apply_bare` writes.
pub struct BarePlan {
    added: Vec<String>,
    removed: Vec<String>,
    /// People who answered "bare" / "not bare", per sharer.
    votes: HashMap<String, (u32, u32)>,
}

impl Catalogue {
    pub(super) fn init_bare(&self) -> rusqlite::Result<()> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS fiches_bare (id TEXT PRIMARY KEY) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS publisher_bare (
                 publisher TEXT PRIMARY KEY,
                 listings INTEGER NOT NULL,
                 bare INTEGER NOT NULL,
                 yes INTEGER NOT NULL,
                 no INTEGER NOT NULL,
                 warn INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE TRIGGER IF NOT EXISTS fiches_bare_delete AFTER DELETE ON fiches
             BEGIN DELETE FROM fiches_bare WHERE id = old.id; END;",
        )
    }

    /// Long read: the bare listings that `fiches_bare` misses or no longer
    /// has a reason to hold. To run on a read connection. My own shares are
    /// left out: they are never put at the bottom nor warned about.
    pub fn bare_plan(&self) -> rusqlite::Result<BarePlan> {
        let ids = |sql: &str, args: &[&dyn rusqlite::ToSql]| {
            let mut stmt = self.db.prepare(sql)?;
            let rows = stmt.query_map(args, |r| r.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<HashSet<String>>>()
        };
        let known = ids("SELECT id FROM fiches_bare", &[])?;
        let bare = ids(
            &format!("SELECT f.id FROM fiches f WHERE f.origin != ?1 AND {BARE_SQL}"),
            &[&crate::shares::ORIGIN],
        )?;
        Ok(BarePlan {
            added: bare.difference(&known).cloned().collect(),
            removed: known.difference(&bare).cloned().collect(),
            votes: self.bare_votes_by_publisher()?,
        })
    }

    /// Writes the differences found by `bare_plan`, then the warnings.
    pub fn apply_bare(&self, plan: &BarePlan) -> rusqlite::Result<()> {
        let votes = &plan.votes;
        let tx = self.db.unchecked_transaction()?;
        {
            let mut out = tx.prepare("DELETE FROM fiches_bare WHERE id = ?1")?;
            for id in &plan.removed {
                out.execute([id])?;
            }
            // A listing may have left the catalogue since the read.
            let mut put = tx.prepare(
                "INSERT OR IGNORE INTO fiches_bare (id) SELECT id FROM fiches WHERE id = ?1",
            )?;
            for id in &plan.added {
                put.execute([id])?;
            }
        }
        tx.execute("DELETE FROM publisher_bare", [])?;
        let counts: Vec<(String, i64, i64, Option<String>)> = {
            let mut stmt = tx.prepare(
                "SELECT f.publisher, COUNT(*), COUNT(b.id),
                        (SELECT printf('%.4f|%.4f', score, weight) FROM publisher_reputation p
                         WHERE p.publisher = f.publisher)
                 FROM fiches f LEFT JOIN fiches_bare b ON b.id = f.id
                 WHERE f.origin != ?1
                 GROUP BY f.publisher HAVING COUNT(b.id) > 0",
            )?;
            let rows = stmt.query_map([crate::shares::ORIGIN], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for (publisher, listings, bare, reputation) in counts {
            let (yes, no) = votes.get(&publisher).copied().unwrap_or((0, 0));
            let rank = super::reputation::rank_of_row(reputation.as_deref());
            tx.execute(
                "INSERT INTO publisher_bare (publisher, listings, bare, yes, no, warn)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    publisher,
                    listings,
                    bare,
                    yes,
                    no,
                    warns(listings, bare, rank, yes, no)
                ],
            )?;
        }
        tx.commit()
    }

    /// Per sharer: people who answered "bare" / "not bare" on their listings
    /// (one answer per person: the one they gave the most).
    fn bare_votes_by_publisher(&self) -> rusqlite::Result<HashMap<String, (u32, u32)>> {
        let mut stmt = self.db.prepare(
            "SELECT f.publisher, v.author, v.bare FROM reviews v
                 JOIN fiches f ON f.id = v.target WHERE v.bare IS NOT NULL
             UNION ALL
             SELECT f.publisher, v.author, v.bare FROM reviews v
                 JOIN fiche_hashes h ON h.hash = v.target
                 JOIN fiches f ON f.id = h.id
             WHERE v.bare IS NOT NULL",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, bool>(2)?,
            ))
        })?;
        let mut per_author: HashMap<(String, String), i32> = HashMap::new();
        for row in rows {
            let (publisher, author, bare) = row?;
            if publisher.eq_ignore_ascii_case(&author) {
                continue;
            }
            *per_author.entry((publisher, author)).or_default() += if bare { 1 } else { -1 };
        }
        let mut out: HashMap<String, (u32, u32)> = HashMap::new();
        for ((publisher, _), balance) in per_author {
            let e = out.entry(publisher).or_default();
            match balance.signum() {
                1 => e.0 += 1,
                -1 => e.1 += 1,
                _ => {}
            }
        }
        Ok(out)
    }

    /// Listing `id` is bare.
    pub fn is_bare(&self, id: &str) -> rusqlite::Result<bool> {
        self.db
            .query_row("SELECT 1 FROM fiches_bare WHERE id = ?1", [id], |_| Ok(()))
            .optional()
            .map(|r| r.is_some())
    }

    /// Bare listings of a sharer, if they have any.
    pub fn publisher_bare(&self, publisher: &str) -> rusqlite::Result<Option<PublisherBare>> {
        self.db
            .query_row(
                "SELECT listings, bare, yes, no, warn FROM publisher_bare WHERE publisher = ?1",
                [publisher.to_ascii_lowercase()],
                |r| {
                    Ok(PublisherBare {
                        listings: r.get(0)?,
                        bare: r.get(1)?,
                        yes: r.get(2)?,
                        no: r.get(3)?,
                        warn: r.get(4)?,
                    })
                },
            )
            .optional()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use veldra_core::listing::{Category, Listing, ListingBody, FORMAT_VERSION};
    use veldra_core::review::{Review, ReviewBody, REVIEW_VERSION};
    use veldra_core::Identity;

    use super::*;
    use crate::catalogue::SearchQuery;

    const NOW: u64 = 10_000_000;

    fn listing(id: &Identity, title: &str, full: bool) -> Listing {
        ListingBody {
            version: FORMAT_VERSION,
            category: Category::Software,
            title: title.into(),
            year: full.then_some(2020),
            description: if full {
                "Un vrai logiciel.".into()
            } else {
                String::new()
            },
            tags: Vec::new(),
            details: BTreeMap::from([("torrent".to_owned(), format!("{title}.zip"))]),
            external_ids: BTreeMap::new(),
            size_bytes: 1,
            magnet: None,
            image_hex: None,
            licence: String::new(),
            publisher: id.public_key_hex(),
            publisher_name: "kouphrou".into(),
            published_at: 1,
        }
        .sign(id)
        .unwrap()
    }

    fn vote(target: &str, key: &Identity, rating: u8, bare: Option<bool>) -> Review {
        ReviewBody {
            version: REVIEW_VERSION,
            target: target.into(),
            rating,
            text: String::new(),
            author: key.public_key_hex(),
            author_name: "x".into(),
            written_at: 1,
            bare,
        }
        .sign(key)
        .unwrap()
    }

    /// A sharer with 9 bare listings out of 12, and one honest sharer.
    fn setup() -> (Catalogue, Identity, Vec<Listing>) {
        let c = Catalogue::in_memory().unwrap();
        let spam = Identity::generate();
        let honest = Identity::generate();
        let mut theirs = Vec::new();
        for i in 0..12 {
            let l = listing(&spam, &format!("files_{i}"), i >= 9);
            c.insert(&l, "pair").unwrap();
            theirs.push(l);
        }
        c.insert(&listing(&honest, "Blender", true), "pair")
            .unwrap();
        c.refresh_derived(NOW).unwrap();
        (c, spam, theirs)
    }

    #[test]
    fn bare_listings_come_last_and_their_sharer_is_warned() {
        let (c, spam, theirs) = setup();
        assert!(c.is_bare(&theirs[0].id()).unwrap());
        assert!(!c.is_bare(&theirs[10].id()).unwrap());
        let p = c.publisher_bare(&spam.public_key_hex()).unwrap().unwrap();
        assert_eq!((p.listings, p.bare, p.warn), (12, 9, true));
        let items = c
            .search(&SearchQuery {
                limit: 50,
                ..Default::default()
            })
            .unwrap()
            .items;
        // The four complete listings first, the nine bare ones after.
        let bare_from = items
            .iter()
            .position(|f| c.is_bare(&f.id).unwrap())
            .unwrap();
        assert_eq!(bare_from, 4);
        assert!(items[bare_from..].iter().all(|f| c.is_bare(&f.id).unwrap()));
        assert!(items
            .iter()
            .filter(|f| f.title != "Blender")
            .all(|f| f.publisher_bare_warn));
        // Its detail carries the warning.
        let d = c.get(&theirs[0].id()).unwrap().unwrap();
        assert!(d.bare && d.publisher_bare.unwrap().warn);
    }

    #[test]
    fn a_complement_with_a_description_makes_it_complete_again() {
        let (c, _, theirs) = setup();
        let id = theirs[0].id();
        c.db.execute(
            "INSERT INTO complements (fiche_id, publisher, published_at, json) VALUES (?1, 'x', 1, ?2)",
            params![id, r#"{"description":"Un jeu de cartes."}"#],
        )
        .unwrap();
        c.refresh_derived(NOW).unwrap();
        assert!(!c.is_bare(&id).unwrap());
    }

    #[test]
    fn yes_lowers_the_trust_and_no_removes_the_warning() {
        let (c, spam, theirs) = setup();
        let key = spam.public_key_hex();
        let me = Identity::generate();
        // My "yes, bare" counts like a two-star rating.
        c.insert_review(&vote(&theirs[0].id(), &me, 0, Some(true)), NOW, true)
            .unwrap();
        c.refresh_derived(NOW).unwrap();
        let rep = c.reputation_of(&key).unwrap();
        assert!(rep.score < 0.0, "{rep:?}");
        let votes = c.bare_votes(&theirs[0].id(), &me.public_key_hex()).unwrap();
        assert_eq!((votes.yes, votes.no, votes.mine), (1, 0, Some(true)));
        // Two people say it is not true: no more warning.
        for _ in 0..2 {
            let other = Identity::generate();
            c.insert_review(&vote(&theirs[1].id(), &other, 0, Some(false)), NOW, false)
                .unwrap();
        }
        c.refresh_derived(NOW).unwrap();
        let p = c.publisher_bare(&key).unwrap().unwrap();
        assert_eq!((p.yes, p.no, p.warn), (1, 2, false));
        // A vote alone never shows as a review on the listing.
        assert!(c.reviews_of(&theirs[1].id(), "").unwrap().items.is_empty());
    }

    #[test]
    fn profile_lists_every_listing_and_the_reviews_received() {
        let (c, spam, theirs) = setup();
        let key = spam.public_key_hex();
        let fan = Identity::generate();
        c.insert_review(&vote(&theirs[10].id(), &fan, 4, None), NOW, false)
            .unwrap();
        let p = c.publisher_profile(&key, None, NOW).unwrap();
        assert_eq!(p.recent.len(), 12);
        assert_eq!(p.recent.iter().filter(|l| l.bare).count(), 9);
        assert_eq!(p.received.len(), 1);
        assert_eq!(p.received[0].listing, theirs[10].id());
        assert!(p.bare.unwrap().warn);
        // Pages: the next ones through `publisher_listings`.
        assert_eq!(c.publisher_listings(&key, 10, 20).unwrap().len(), 2);
    }

    #[test]
    fn warning_needs_many_mostly_bare_listings_and_no_denial() {
        assert!(warns(12, 9, "nouveau", 0, 0));
        assert!(warns(5, 3, "neutre", 2, 1));
        // Too few listings, or not mostly bare.
        assert!(!warns(4, 4, "nouveau", 0, 0));
        assert!(!warns(10, 5, "nouveau", 0, 0));
        // A sharer who earned trust.
        assert!(!warns(12, 12, "fiable", 0, 0));
        assert!(!warns(12, 12, "tres_fiable", 0, 0));
        // More people say it is not true.
        assert!(!warns(12, 9, "nouveau", 1, 2));
    }
}

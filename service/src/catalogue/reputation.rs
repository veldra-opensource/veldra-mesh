//! Reputation of sharers (#29), computed on this PC, without a server.
//!
//! It comes from the signed ratings (see `reviews`) left on the listings of
//! each sharer, weighted according to who wrote them:
//! - their own ratings count the most;
//! - then the authors we trust: those whose listing we have
//!   rated well ourselves;
//! - keys that paid their proof-of-work stamp (see
//!   `crate::quotas`): a stamp is bought with computation, it is not worth
//!   trust;
//! - a key that has been rating for more than two weeks counts a little;
//! - a brand-new key counts little.
//!
//! Against fake accounts: each author has only one vote per sharer
//! (the average of their ratings on their listings), and each kind of author has
//! a bounded total weight per sharer: all the new keys together
//! weigh at most as much as one trusted author, the old ones as two,
//! the stamped keys as three.
//!
//! A review often targets a torrent, which several sharers can
//! republish: it only counts if a single sharer has this torrent on this
//! PC. When several have it, nothing says which one the author rated: the review
//! counts for nobody. Republishing someone else's torrent therefore
//! steals neither their ratings nor their trust. A sharer without reviews starts
//! from zero ("nouveau"); the number of their listings stays bounded by the
//! per-key quotas (#24).
//!
//! Masked sharers (#23) are not concerned: their listings and
//! their reviews have already left this PC. The masks stay private: only the
//! ratings circulate.
//!
//! The computation is redone after each peer sync and after each review
//! written here. The listings of badly rated sharers are stored in
//! `fiches_reputation`, by identifier: the catalogue list drops them
//! or puts them at the bottom without re-reading the listings (see `view_indexes`).

use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::Catalogue;

/// Neutral rating: below it, the review pulls the reputation down.
const NEUTRAL: f64 = 3.0;
/// Fictitious weight of neutral reviews added to each sharer: a few reviews are
/// not enough to make a reputation.
const PRIOR: f64 = 2.0;
/// Weight of each kind of author.
const W_ME: f64 = 3.0;
const W_TRUSTED: f64 = 1.0;
const W_STAMPED: f64 = 1.0;
const W_AGED: f64 = 0.5;
const W_NEW: f64 = 0.25;
/// Total weight at most, per sharer, of new keys and old keys
/// without a stamp.
const CAP_NEW: f64 = 1.0;
const CAP_AGED: f64 = 2.0;
const CAP_STAMPED: f64 = 3.0;
const CAP_TRUSTED: f64 = 6.0;
/// A key is "old" after two weeks and three reviews received.
const AGED_AFTER: i64 = 14 * 24 * 3600;
const AGED_REVIEWS: i64 = 3;
/// Rating from me that makes a sharer someone trusted.
const TRUST_RATING: f64 = 4.0;
/// Weight of a "yes, this listing is bare" without stars: a two-star rating.
const BARE_RATING: i64 = 2;

/// Score thresholds (from −2 to +2).
pub use veldra_core::catalogue_sql::{BAD, DOUBTFUL};
const RELIABLE: f64 = 0.5;
/// "Very reliable": a high score carried by a real weight of reviews, more
/// than my own rating alone (me and a trusted author, or four trusted ones).
const VERY_RELIABLE: f64 = 1.2;
const VERY_RELIABLE_WEIGHT: f64 = 4.0;
/// Below this review weight, the sharer stays "new".
const KNOWN_WEIGHT: f64 = 0.5;

/// Reputation of a sharer, for the listing.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Reputation {
    /// "tres_fiable", "fiable", "neutre", "nouveau", "douteux" or "pieges".
    pub rank: &'static str,
    /// Score from −2 (very badly rated) to +2.
    pub score: f64,
    /// Different authors who rated their listings.
    pub reviewers: u32,
}

pub use veldra_core::catalogue_sql::hide_threshold;

pub fn rank(score: f64, weight: f64) -> &'static str {
    if score <= BAD {
        "pieges"
    } else if score <= DOUBTFUL {
        "douteux"
    } else if weight < KNOWN_WEIGHT {
        "nouveau"
    } else if score >= VERY_RELIABLE && weight >= VERY_RELIABLE_WEIGHT {
        "tres_fiable"
    } else if score >= RELIABLE {
        "fiable"
    } else {
        "neutre"
    }
}

/// Level from a "score|weight" read in SQL; "nouveau" without reviews.
pub fn rank_of_row(row: Option<&str>) -> &'static str {
    let parsed = row
        .and_then(|r| r.split_once('|'))
        .and_then(|(s, w)| Some((s.parse::<f64>().ok()?, w.parse::<f64>().ok()?)));
    match parsed {
        Some((score, weight)) => rank(score, weight),
        None => "nouveau",
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Me,
    Trusted,
    Stamped,
    Aged,
    New,
}

#[derive(Default)]
struct Tally {
    /// Per kind of author: (sum of weights, sum of weights × deviation).
    sums: HashMap<Kind, (f64, f64)>,
    /// Per kind of author: (voices, sum of their average ratings).
    voices: HashMap<Kind, (u32, f64)>,
    reviewers: u32,
}

/// Kinds of authors, from the one that counts the most.
const KINDS: [Kind; 5] = [
    Kind::Me,
    Kind::Trusted,
    Kind::Stamped,
    Kind::Aged,
    Kind::New,
];

fn cap(kind: Kind) -> f64 {
    match kind {
        Kind::New => CAP_NEW,
        Kind::Aged => CAP_AGED,
        Kind::Stamped => CAP_STAMPED,
        Kind::Trusted => CAP_TRUSTED,
        Kind::Me => f64::INFINITY,
    }
}

impl Tally {
    fn add(&mut self, kind: Kind, average: f64) {
        let w = match kind {
            Kind::Me => W_ME,
            Kind::Trusted => W_TRUSTED,
            Kind::Stamped => W_STAMPED,
            Kind::Aged => W_AGED,
            Kind::New => W_NEW,
        };
        let e = self.sums.entry(kind).or_default();
        e.0 += w;
        e.1 += w * (average - NEUTRAL);
        let v = self.voices.entry(kind).or_default();
        v.0 += 1;
        v.1 += average;
        self.reviewers += 1;
    }

    /// (score, total weight).
    fn score(&self) -> (f64, f64) {
        let (mut weight, mut sum) = (0.0, 0.0);
        for (kind, (w, s)) in &self.sums {
            let scale = scale(*w, cap(*kind));
            weight += w * scale;
            sum += s * scale;
        }
        (sum / (weight + PRIOR), weight)
    }

    /// Where the level comes from: for each kind of author, the voices,
    /// their average rating and their share of the total weight.
    fn breakdown(&self) -> Vec<KindShare> {
        let capped = |kind: Kind| {
            self.sums
                .get(&kind)
                .map_or(0.0, |(w, _)| w * scale(*w, cap(kind)))
        };
        let total: f64 = KINDS.iter().map(|k| capped(*k)).sum();
        KINDS
            .iter()
            .filter_map(|kind| {
                let (voices, sum) = *self.voices.get(kind)?;
                Some(KindShare {
                    kind: *kind,
                    voices,
                    average: round2(sum / f64::from(voices)),
                    share: if total > 0.0 {
                        round2(capped(*kind) / total)
                    } else {
                        0.0
                    },
                    capped: self.sums.get(kind).is_some_and(|(w, _)| *w > cap(*kind)),
                })
            })
            .collect()
    }
}

/// Factor that brings the weight `w` of a kind of author back under its cap.
fn scale(w: f64, cap: f64) -> f64 {
    if w > cap {
        cap / w
    } else {
        1.0
    }
}

fn round2(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// One kind of author in the explanation of a level.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct KindShare {
    /// "me", "trusted", "stamped", "aged" or "new".
    kind: Kind,
    /// Different authors of this kind.
    pub voices: u32,
    /// Average of their ratings (1 to 5).
    pub average: f64,
    /// Share of the total weight, from 0 to 1.
    pub share: f64,
    /// Their weight reached the cap of this kind (against fake accounts).
    pub capped: bool,
}

/// A listing of the sharer with its ratings, for their profile.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RatedListing {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    pub average: f32,
    pub count: u32,
}

/// Profile of a sharer: their level and where it comes from. Nobody rates
/// a person: everything is read from the reviews left on their listings.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PublisherProfile {
    pub publisher: String,
    pub name: String,
    pub fingerprint: String,
    /// First listing of theirs received here (seconds), 0 if none.
    pub since: u64,
    pub listings: u32,
    /// Their listings that received at least one rating.
    pub rated_listings: u32,
    /// Ratings received on their listings.
    pub reviews: u32,
    /// Average of those ratings, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub average: Option<f64>,
    pub reputation: Reputation,
    pub breakdown: Vec<KindShare>,
    /// Best rated listings first.
    pub best: Vec<RatedListing>,
    /// Least well rated listings (below 4 stars), worst first.
    pub worst: Vec<RatedListing>,
    /// This sharer is me: no level for my own listings.
    pub me: bool,
    /// Their bare listings and the warning (see `bare`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bare: Option<super::bare::PublisherBare>,
    /// Their most recent listings (the rest through `publisher_listings`).
    pub recent: Vec<ProfileListing>,
    /// The latest reviews left on their listings.
    pub received: Vec<ReceivedReview>,
}

/// Listings shown at once in a profile, and at most per page.
pub const PROFILE_PAGE: u32 = 20;
const PROFILE_PAGE_MAX: u32 = 100;
/// Reviews received shown in a profile.
const RECEIVED_SHOWN: usize = 30;

/// One of the sharer's listings, in their profile.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProfileListing {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    pub category: String,
    pub published_at: u64,
    /// Average rating and number of ratings (0 if none).
    pub average: f32,
    pub count: u32,
    pub bare: bool,
}

/// A review left on one of the sharer's listings: it opens that listing.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ReceivedReview {
    pub listing: String,
    pub title: String,
    pub author_name: String,
    pub rating: u8,
    pub text: String,
    pub written_at: u64,
}

impl Catalogue {
    pub(super) fn init_reputation(&self) -> rusqlite::Result<()> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS publisher_reputation (
                 publisher TEXT PRIMARY KEY,
                 score REAL NOT NULL,
                 weight REAL NOT NULL,
                 reviewers INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE TABLE IF NOT EXISTS fiches_reputation (
                 id TEXT PRIMARY KEY,
                 score REAL NOT NULL
             ) WITHOUT ROWID;
             CREATE TRIGGER IF NOT EXISTS fiches_reputation_delete AFTER DELETE ON fiches
             BEGIN DELETE FROM fiches_reputation WHERE id = old.id; END;
             -- A new listing from a badly rated sharer takes its rank
             -- right away, without waiting for the next computation.
             CREATE TRIGGER IF NOT EXISTS fiches_reputation_insert AFTER INSERT ON fiches
             BEGIN
                 INSERT OR REPLACE INTO fiches_reputation (id, score)
                 SELECT new.id, score FROM publisher_reputation
                 WHERE publisher = new.publisher AND score <= -0.4;
             END;",
        )
    }

    /// Recomputes the reputation of all rated sharers. Only reads the
    /// reviews and, for each, the key of the targeted listing: fast even on a
    /// large catalogue.
    pub fn refresh_reputation(&self, now: u64) -> rusqlite::Result<usize> {
        let tallies = self.tallies(now)?;
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM publisher_reputation", [])?;
        tx.execute("DELETE FROM fiches_reputation", [])?;
        for (publisher, tally) in &tallies {
            let (score, weight) = tally.score();
            tx.execute(
                "INSERT INTO publisher_reputation (publisher, score, weight, reviewers)
                 VALUES (?1, ?2, ?3, ?4)",
                params![publisher, score, weight, tally.reviewers],
            )?;
            if score <= DOUBTFUL {
                // Through the keys index: only reads the listings of this sharer.
                tx.execute(
                    "INSERT OR REPLACE INTO fiches_reputation (id, score)
                     SELECT id, ?2 FROM fiches WHERE publisher = ?1",
                    params![publisher, score],
                )?;
            }
        }
        tx.commit()?;
        // Bare listings and their warnings depend on the levels just computed.
        self.refresh_bare()?;
        Ok(tallies.len())
    }

    /// The weighted voices received by each rated sharer.
    fn tallies(&self, now: u64) -> rusqlite::Result<HashMap<String, Tally>> {
        // My keys: the authors of the reviews written on this PC.
        let me: HashSet<String> = {
            let mut stmt = self
                .db
                .prepare("SELECT DISTINCT author FROM reviews WHERE mine = 1")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        // (sharer, author, rating) of each review on a known listing. A
        // "yes, it is bare" without stars counts as a low rating (see `bare`).
        let votes: Vec<(String, String, f64)> = {
            let sql = format!(
                "SELECT f.publisher, v.author, {r} FROM reviews v
                     JOIN fiches f ON f.id = v.target WHERE {voted}
                 UNION ALL
                 SELECT MIN(f.publisher), v.author, MIN({r}) FROM reviews v
                     JOIN fiche_hashes h ON h.hash = v.target
                     JOIN fiches f ON f.id = h.id
                 WHERE {voted}
                 GROUP BY v.target, v.author
                 HAVING COUNT(DISTINCT f.publisher) = 1",
                r = "(CASE WHEN v.rating > 0 THEN v.rating ELSE ?1 END)",
                voted = "(v.rating > 0 OR v.bare = 1)",
            );
            let mut stmt = self.db.prepare(&sql)?;
            let rows = stmt.query_map([BARE_RATING], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as f64))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        // One vote per author and per sharer: the average of their ratings.
        let mut voices: HashMap<(String, String), (f64, u32)> = HashMap::new();
        for (publisher, author, rating) in votes {
            if publisher.eq_ignore_ascii_case(&author) {
                continue;
            }
            let e = voices.entry((publisher, author)).or_default();
            e.0 += rating;
            e.1 += 1;
        }
        // Trust: sharers I rated well.
        let trusted: HashSet<&str> = voices
            .iter()
            .filter(|((_, a), (sum, n))| me.contains(a) && sum / f64::from(*n) >= TRUST_RATING)
            .map(|((p, _), _)| p.as_str())
            .collect();
        let mut kinds: HashMap<String, Kind> = HashMap::new();
        let mut tallies: HashMap<String, Tally> = HashMap::new();
        for ((publisher, author), (sum, n)) in &voices {
            let kind = match kinds.get(author) {
                Some(k) => *k,
                None => {
                    let k = self.kind_of(author, &me, &trusted, now)?;
                    kinds.insert(author.clone(), k);
                    k
                }
            };
            tallies
                .entry(publisher.clone())
                .or_default()
                .add(kind, sum / f64::from(*n));
        }
        Ok(tallies)
    }

    fn kind_of(
        &self,
        author: &str,
        me: &HashSet<String>,
        trusted: &HashSet<&str>,
        now: u64,
    ) -> rusqlite::Result<Kind> {
        if me.contains(author) {
            return Ok(Kind::Me);
        }
        if trusted.contains(author) {
            return Ok(Kind::Trusted);
        }
        let bits = self.key_work(author)?.map_or(0, |(_, b)| b);
        if crate::quotas::stamped(bits) {
            return Ok(Kind::Stamped);
        }
        let (first, count): (Option<i64>, i64) = self.db.query_row(
            "SELECT MIN(received_at), COUNT(*) FROM reviews WHERE author = ?1",
            [author],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let aged = first.is_some_and(|f| f <= now as i64 - AGED_AFTER) && count >= AGED_REVIEWS;
        Ok(if aged { Kind::Aged } else { Kind::New })
    }

    /// Reputation of a sharer; "nouveau" if they have no reviews yet.
    pub fn reputation_of(&self, publisher: &str) -> rusqlite::Result<Reputation> {
        let row: Option<(f64, f64, u32)> = self
            .db
            .query_row(
                "SELECT score, weight, reviewers FROM publisher_reputation WHERE publisher = ?1",
                [publisher],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (score, weight, reviewers) = row.unwrap_or((0.0, 0.0, 0));
        Ok(Reputation {
            rank: rank(score, weight),
            score: round2(score),
            reviewers,
        })
    }

    /// Reputation of several sharers at once (chat, lists). Keys that are
    /// not 64 hexadecimal characters are left out.
    pub fn reputations_of(
        &self,
        publishers: &[String],
    ) -> rusqlite::Result<HashMap<String, Reputation>> {
        let mut out = HashMap::new();
        for p in publishers.iter().take(MAX_ASKED) {
            let key = p.to_ascii_lowercase();
            if key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit()) {
                let rep = self.reputation_of(&key)?;
                out.insert(key, rep);
            }
        }
        Ok(out)
    }

    /// Profile of a sharer (see `PublisherProfile`). `me`: my sharing key.
    pub fn publisher_profile(
        &self,
        publisher: &str,
        me: Option<&str>,
        now: u64,
    ) -> rusqlite::Result<PublisherProfile> {
        let publisher = publisher.to_ascii_lowercase();
        let (listings, since, name): (u32, Option<i64>, Option<String>) = self.db.query_row(
            "SELECT COUNT(*), MIN(added_at),
                    (SELECT publisher_name FROM fiches WHERE publisher = ?1
                     ORDER BY added_at DESC LIMIT 1)
             FROM fiches WHERE publisher = ?1",
            [&publisher],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let rated = self.rated_listings(&publisher)?;
        let reviews: u32 = rated.iter().map(|r| r.count).sum();
        let average = (reviews > 0).then(|| {
            let sum: f64 = rated
                .iter()
                .map(|r| f64::from(r.average) * f64::from(r.count))
                .sum();
            round2(sum / f64::from(reviews))
        });
        let mut best: Vec<RatedListing> = rated.iter().take(3).cloned().collect();
        best.retain(|r| r.average >= 4.0);
        let worst: Vec<RatedListing> = rated
            .iter()
            .rev()
            .filter(|r| r.average < 4.0 && !best.contains(r))
            .take(2)
            .cloned()
            .collect();
        let breakdown = self
            .tallies(now)?
            .remove(&publisher)
            .map(|t| t.breakdown())
            .unwrap_or_default();
        Ok(PublisherProfile {
            fingerprint: super::fingerprint_hex(&publisher),
            name: name.unwrap_or_default(),
            since: since.map_or(0, |s| s.max(0) as u64),
            listings,
            rated_listings: rated.len() as u32,
            reviews,
            average,
            reputation: self.reputation_of(&publisher)?,
            breakdown,
            best,
            worst,
            me: me.is_some_and(|m| m.eq_ignore_ascii_case(&publisher)),
            bare: self.publisher_bare(&publisher)?,
            recent: self.publisher_listings(&publisher, 0, PROFILE_PAGE)?,
            received: self.received_reviews(&publisher)?,
            publisher,
        })
    }

    /// The sharer's listings on this PC, most recent arrival first.
    pub fn publisher_listings(
        &self,
        publisher: &str,
        offset: u32,
        limit: u32,
    ) -> rusqlite::Result<Vec<ProfileListing>> {
        let sql = format!(
            "SELECT f.id, f.title, json_extract(f.json, '$.details.torrent'), f.category,
                    f.published_at, {rating}, f.id IN (SELECT id FROM fiches_bare)
             FROM fiches f WHERE f.publisher = ?1
             ORDER BY f.added_at DESC, f.rowid DESC LIMIT ?2 OFFSET ?3",
            rating = super::reviews::RATING_SQL,
        );
        let mut stmt = self.db.prepare(&sql)?;
        let rows = stmt.query_map(
            params![
                publisher.to_ascii_lowercase(),
                limit.clamp(1, PROFILE_PAGE_MAX),
                offset
            ],
            |r| {
                let title: String = r.get(1)?;
                let torrent: Option<String> = r.get(2)?;
                let rating = super::reviews::parse_rating(r.get(5)?);
                Ok(ProfileListing {
                    id: r.get(0)?,
                    variant: super::variant::of(torrent.as_deref().unwrap_or(&title)),
                    title,
                    category: r.get(3)?,
                    published_at: r.get::<_, i64>(4)?.max(0) as u64,
                    average: rating.map_or(0.0, |x| x.average),
                    count: rating.map_or(0, |x| x.count),
                    bare: r.get(6)?,
                })
            },
        )?;
        rows.collect()
    }

    /// The latest star reviews left on the sharer's listings (theirs left out),
    /// one per author and listing.
    fn received_reviews(&self, publisher: &str) -> rusqlite::Result<Vec<ReceivedReview>> {
        let mut stmt = self.db.prepare(
            "SELECT f.id, f.title, v.author, v.json, v.written_at FROM fiches f
                 JOIN reviews v ON v.target = f.id
             WHERE f.publisher = ?1 AND v.rating > 0
             UNION ALL
             SELECT f.id, f.title, v.author, v.json, v.written_at FROM fiches f
                 JOIN fiche_hashes h ON h.id = f.id
                 JOIN reviews v ON v.target = h.hash
             WHERE f.publisher = ?1 AND v.rating > 0
             ORDER BY 5 DESC LIMIT 200",
        )?;
        let publisher = publisher.to_ascii_lowercase();
        let rows = stmt.query_map([&publisher], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for row in rows {
            let (listing, title, author, json) = row?;
            if author.eq_ignore_ascii_case(&publisher) || !seen.insert((listing.clone(), author)) {
                continue;
            }
            let Ok(review) = serde_json::from_str::<veldra_core::review::Review>(&json) else {
                continue;
            };
            out.push(ReceivedReview {
                listing,
                title,
                author_name: review.body.author_name,
                rating: review.body.rating,
                text: review.body.text,
                written_at: review.body.written_at,
            });
            if out.len() >= RECEIVED_SHOWN {
                break;
            }
        }
        Ok(out)
    }

    /// Listings of a sharer that received ratings, best first.
    fn rated_listings(&self, publisher: &str) -> rusqlite::Result<Vec<RatedListing>> {
        let sql = format!(
            "SELECT f.id, f.title, json_extract(f.json, '$.details.torrent'), {rating} AS r
             FROM fiches f WHERE f.publisher = ?1 AND r IS NOT NULL",
            rating = super::reviews::RATING_SQL,
        );
        let mut stmt = self.db.prepare(&sql)?;
        let rows = stmt.query_map([publisher], |r| {
            let title: String = r.get(1)?;
            let torrent: Option<String> = r.get(2)?;
            let variant = super::variant::of(torrent.as_deref().unwrap_or(&title));
            Ok((
                r.get::<_, String>(0)?,
                title,
                variant,
                r.get::<_, Option<String>>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, title, variant, rating) = row?;
            if let Some(rating) = super::reviews::parse_rating(rating) {
                out.push(RatedListing {
                    id,
                    title,
                    variant,
                    average: rating.average,
                    count: rating.count,
                });
            }
        }
        out.sort_by(|a, b| {
            b.average
                .total_cmp(&a.average)
                .then(b.count.cmp(&a.count))
                .then(a.title.cmp(&b.title))
        });
        Ok(out)
    }
}

/// Sharers asked at most at once (`reputations_of`).
const MAX_ASKED: usize = 200;

/// SQL condition: the listing `f` comes from a sharer whose score is at
/// most `?`. Only reads identifiers (covering index).
pub(super) use veldra_core::catalogue_sql::BELOW_SQL;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use veldra_core::listing::{Category, Listing, ListingBody, FORMAT_VERSION};
    use veldra_core::review::{Review, ReviewBody, REVIEW_VERSION};
    use veldra_core::Identity;

    use super::*;
    use crate::catalogue::SearchQuery;

    const NOW: u64 = 10_000_000;

    fn listing(id: &Identity, title: &str) -> Listing {
        ListingBody {
            version: FORMAT_VERSION,
            category: Category::Film,
            title: title.into(),
            year: Some(2020),
            description: String::new(),
            tags: Vec::new(),
            details: BTreeMap::new(),
            external_ids: BTreeMap::from([("essai".to_owned(), title.to_owned())]),
            size_bytes: 1,
            magnet: None,
            image_hex: None,
            licence: String::new(),
            publisher: id.public_key_hex(),
            publisher_name: "Partageur".into(),
            published_at: 1,
        }
        .sign(id)
        .unwrap()
    }

    fn review(target: &str, key: &Identity, rating: u8) -> Review {
        ReviewBody {
            version: REVIEW_VERSION,
            target: target.into(),
            rating,
            text: "avis".into(),
            author: key.public_key_hex(),
            author_name: "x".into(),
            written_at: 1,
            bare: None,
        }
        .sign(key)
        .unwrap()
    }

    fn rank_of(c: &Catalogue, p: &Identity) -> &'static str {
        c.refresh_reputation(NOW).unwrap();
        c.reputation_of(&p.public_key_hex()).unwrap().rank
    }

    fn listed(c: &Catalogue, hide: Option<f64>) -> Vec<String> {
        c.search(&SearchQuery {
            limit: 50,
            hide_publishers: hide,
            ..Default::default()
        })
        .unwrap()
        .items
        .into_iter()
        .map(|f| f.title)
        .collect()
    }

    #[test]
    fn sharer_without_reviews_is_new() {
        let c = Catalogue::in_memory().unwrap();
        let p = Identity::generate();
        c.insert(&listing(&p, "A"), "pair").unwrap();
        assert_eq!(rank_of(&c, &p), "nouveau");
    }

    #[test]
    fn my_ratings_and_trusted_ones_count() {
        let c = Catalogue::in_memory().unwrap();
        let (good, bad, me) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let g = listing(&good, "Bon");
        let b = listing(&bad, "Piège");
        c.insert(&g, "pair").unwrap();
        c.insert(&b, "pair").unwrap();
        c.insert_review(&review(&g.id(), &me, 5), NOW, true)
            .unwrap();
        assert_eq!(rank_of(&c, &good), "fiable");
        // My rating alone at 1 star is enough to classify them as "piégé".
        c.insert_review(&review(&b.id(), &me, 1), NOW, true)
            .unwrap();
        assert_eq!(rank_of(&c, &bad), "pieges");
    }

    #[test]
    fn new_keys_do_not_suffice_to_sink_a_sharer() {
        let c = Catalogue::in_memory().unwrap();
        let victim = Identity::generate();
        let f = listing(&victim, "Honnête");
        c.insert(&f, "pair").unwrap();
        // A hundred brand-new fake keys put one star: the first 50 are kept
        // (the share of new keys on a listing, see `reviews`).
        let kept = (0..100)
            .filter(|_| {
                let sybil = Identity::generate();
                c.insert_review(&review(&f.id(), &sybil, 1), NOW, false) == Ok(true)
            })
            .count();
        assert_eq!(kept, 50);
        // At worst "douteux" (sorted lower), never hidden by default.
        assert_eq!(rank_of(&c, &victim), "douteux");
        let rep = c.reputation_of(&victim.public_key_hex()).unwrap();
        assert!(rep.score > BAD, "{rep:?}");
        assert_eq!(rep.reviewers, 50);
    }

    #[test]
    fn one_vote_per_author_and_per_sharer() {
        let c = Catalogue::in_memory().unwrap();
        let (p, me) = (Identity::generate(), Identity::generate());
        for i in 0..5 {
            let f = listing(&p, &format!("F{i}"));
            c.insert(&f, "pair").unwrap();
            c.insert_review(&review(&f.id(), &me, 1), NOW, true)
                .unwrap();
        }
        c.refresh_reputation(NOW).unwrap();
        assert_eq!(c.reputation_of(&p.public_key_hex()).unwrap().reviewers, 1);
    }

    #[test]
    fn trust_flows_through_my_good_ratings() {
        let c = Catalogue::in_memory().unwrap();
        let (friend, target, me) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let ff = listing(&friend, "Ami");
        let tf = listing(&target, "Cible");
        c.insert(&ff, "pair").unwrap();
        c.insert(&tf, "pair").unwrap();
        // The friend alone, new key: barely doubtful (one star, weight 0.25).
        c.insert_review(&review(&tf.id(), &friend, 1), NOW, false)
            .unwrap();
        assert_eq!(rank_of(&c, &target), "nouveau");
        // I rated the friend well: their voice counts fully.
        c.insert_review(&review(&ff.id(), &me, 5), NOW, true)
            .unwrap();
        assert_eq!(rank_of(&c, &target), "douteux");
    }

    #[test]
    fn badly_rated_listings_sorted_down_or_hidden() {
        let c = Catalogue::in_memory().unwrap();
        let (good, bad, me) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        // The trap comes last: it would be first among the recent additions.
        let g1 = listing(&good, "Bon 1");
        c.insert(&g1, "pair").unwrap();
        c.insert(&listing(&good, "Bon 2"), "pair").unwrap();
        let b = listing(&bad, "Piège");
        c.insert(&b, "pair").unwrap();
        c.db.execute_batch(
            "UPDATE fiches SET added_at = 1 WHERE title = 'Bon 1';
             UPDATE fiches SET added_at = 2 WHERE title = 'Bon 2';
             UPDATE fiches SET added_at = 3 WHERE title = 'Piège';",
        )
        .unwrap();
        assert_eq!(listed(&c, None), ["Piège", "Bon 2", "Bon 1"]);
        c.insert_review(&review(&b.id(), &me, 2), NOW, true)
            .unwrap();
        c.refresh_reputation(NOW).unwrap();
        // Doubtful: sorted at the bottom, not hidden at the "pièges" threshold.
        assert_eq!(listed(&c, Some(BAD)), ["Bon 2", "Bon 1", "Piège"]);
        // Pagination: the second page starts where the first ends.
        let page = |offset| {
            c.search(&SearchQuery {
                limit: 1,
                offset,
                hide_publishers: Some(BAD),
                ..Default::default()
            })
            .unwrap()
            .items
            .into_iter()
            .map(|f| f.title)
            .collect::<Vec<_>>()
        };
        assert_eq!(
            [page(0), page(1), page(2)].concat(),
            ["Bon 2", "Bon 1", "Piège"]
        );
        // Hidden at the "douteux" threshold, and no longer counted.
        let found = c
            .search(&SearchQuery {
                limit: 50,
                hide_publishers: Some(DOUBTFUL),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.total, 2);
        assert_eq!(found.items.len(), 2);
        // The trap listing carries its rank in the grid.
        let all = c
            .search(&SearchQuery {
                limit: 50,
                ..Default::default()
            })
            .unwrap();
        let p = all.items.iter().find(|f| f.title == "Piège").unwrap();
        assert_eq!(p.publisher_rank, Some("douteux"));
        // A new listing from the same sharer takes its rank right away.
        c.insert(&listing(&bad, "Piège 2"), "pair").unwrap();
        assert_eq!(listed(&c, Some(DOUBTFUL)).len(), 2);
    }

    #[test]
    fn very_reliable_needs_more_than_my_rating_alone() {
        let c = Catalogue::in_memory().unwrap();
        let (p, me, friend) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let f = listing(&p, "Excellent");
        let ff = listing(&friend, "Ami");
        c.insert(&f, "pair").unwrap();
        c.insert(&ff, "pair").unwrap();
        c.insert_review(&review(&f.id(), &me, 5), NOW, true)
            .unwrap();
        assert_eq!(rank_of(&c, &p), "fiable");
        // A trusted author agrees: very reliable.
        c.insert_review(&review(&ff.id(), &me, 5), NOW, true)
            .unwrap();
        c.insert_review(&review(&f.id(), &friend, 5), NOW, false)
            .unwrap();
        assert_eq!(rank_of(&c, &p), "tres_fiable");
    }

    #[test]
    fn profile_explains_the_level() {
        let c = Catalogue::in_memory().unwrap();
        let (p, me) = (Identity::generate(), Identity::generate());
        let good = listing(&p, "Bon");
        let poor = listing(&p, "Moyen");
        c.insert(&good, "pair").unwrap();
        c.insert(&poor, "pair").unwrap();
        c.insert(&listing(&p, "Pas noté"), "pair").unwrap();
        c.insert_review(&review(&good.id(), &me, 5), NOW, true)
            .unwrap();
        c.insert_review(&review(&poor.id(), &me, 3), NOW, true)
            .unwrap();
        for _ in 0..10 {
            let sybil = Identity::generate();
            c.insert_review(&review(&good.id(), &sybil, 1), NOW, false)
                .unwrap();
        }
        c.refresh_reputation(NOW).unwrap();
        let key = p.public_key_hex();
        let profile = c.publisher_profile(&key, None, NOW).unwrap();
        assert_eq!(profile.name, "Partageur");
        assert_eq!(
            (profile.listings, profile.rated_listings, profile.reviews),
            (3, 2, 12)
        );
        assert_eq!(profile.reputation, c.reputation_of(&key).unwrap());
        assert!(!profile.me);
        // My voice (average 4) first; the new keys, capped, after.
        let kinds: Vec<_> = profile
            .breakdown
            .iter()
            .map(|k| (k.voices, k.average, k.capped))
            .collect();
        assert_eq!(kinds, [(1, 4.0, false), (10, 1.0, true)]);
        assert_eq!(profile.breakdown[0].share, 0.75);
        // Listings: the raw averages, worst first ("Bon" is sunk by the
        // fake keys, even though they weigh little on the level).
        assert_eq!(
            profile
                .worst
                .iter()
                .map(|r| r.title.as_str())
                .collect::<Vec<_>>(),
            ["Bon", "Moyen"]
        );
        assert!(profile.best.is_empty());
        // My own key: flagged, the app shows no level.
        assert!(
            c.publisher_profile(&key, Some(&key.to_uppercase()), NOW)
                .unwrap()
                .me
        );
    }

    #[test]
    fn grid_carries_every_level_but_mine() {
        let c = Catalogue::in_memory().unwrap();
        let (p, me) = (Identity::generate(), Identity::generate());
        let f = listing(&p, "Noté");
        c.insert(&f, "pair").unwrap();
        c.insert(&listing(&me, "À moi"), crate::shares::ORIGIN)
            .unwrap();
        c.insert(&listing(&Identity::generate(), "Inconnu"), "pair")
            .unwrap();
        c.insert_review(&review(&f.id(), &me, 5), NOW, true)
            .unwrap();
        c.refresh_reputation(NOW).unwrap();
        let all = c
            .search(&SearchQuery {
                limit: 50,
                ..Default::default()
            })
            .unwrap();
        let rank = |t: &str| {
            all.items
                .iter()
                .find(|f| f.title == t)
                .unwrap()
                .publisher_rank
        };
        assert_eq!(rank("Noté"), Some("fiable"));
        assert_eq!(rank("Inconnu"), Some("nouveau"));
        assert_eq!(rank("À moi"), None);
        let many = c
            .reputations_of(&[p.public_key_hex().to_uppercase(), "pas une clé".into()])
            .unwrap();
        assert_eq!(many.len(), 1);
        assert_eq!(many[&p.public_key_hex()].rank, "fiable");
    }

    #[test]
    fn trigger_threshold_follows_doubtful() {
        // The insertion trigger writes -0.4 hard-coded: it must follow DOUBTFUL.
        assert_eq!(DOUBTFUL, -0.4);
    }

    #[test]
    fn republishing_anothers_torrent_steals_neither_ratings_nor_trust() {
        let c = Catalogue::in_memory().unwrap();
        let (honest, thief, me) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let magnet = format!("magnet:?xt=urn:btih:{}", "ab".repeat(20));
        let with_magnet = |id: &Identity, title: &str| {
            let mut body = listing(id, title).body;
            body.magnet = Some(magnet.clone());
            body.sign(id).unwrap()
        };
        let original = with_magnet(&honest, "Original");
        c.insert(&original, "pair").unwrap();
        let copy = with_magnet(&thief, "Copie");
        let target = c.review_target(&original.id()).unwrap().unwrap();
        assert_ne!(target, original.id(), "l'avis vise le torrent");
        c.insert_review(&review(&target, &me, 5), NOW, true)
            .unwrap();
        assert_eq!(rank_of(&c, &honest), "fiable");
        // The thief republishes the torrent: the review no longer counts for
        // anybody, and above all not for them.
        c.insert(&copy, "pair").unwrap();
        assert_eq!(rank_of(&c, &thief), "nouveau");
        assert_eq!(rank_of(&c, &honest), "nouveau");
        // Their copy gone (masked), the original gets its rating back.
        c.mask_publisher(&thief.public_key_hex(), "", NOW).unwrap();
        assert_eq!(rank_of(&c, &honest), "fiable");
    }

    #[test]
    fn stamp_keys_are_bounded() {
        let c = Catalogue::in_memory().unwrap();
        let victim = Identity::generate();
        let f = listing(&victim, "Honnête");
        c.insert(&f, "pair").unwrap();
        for _ in 0..20 {
            let sybil = Identity::generate();
            let key = sybil.public_key_hex();
            // "Paid" stamp (written directly: the computation would be long).
            c.db.execute(
                "INSERT INTO key_work (publisher, nonce, bits) VALUES (?1, 0, 30)",
                [&key],
            )
            .unwrap();
            c.insert_review(&review(&f.id(), &sybil, 1), NOW, false)
                .unwrap();
        }
        c.refresh_reputation(NOW).unwrap();
        let rep = c.reputation_of(&victim.public_key_hex()).unwrap();
        // Weight capped at 3: -6 / (3 + 2) = -1.2. Trap, but no worse than
        // three trusted authors agreeing with each other.
        assert!((rep.score - -1.2).abs() < 0.01, "{rep:?}");
    }
}

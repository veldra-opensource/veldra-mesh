//! Removal votes on listings (see `veldra_core::removal`): stored
//! separately, passed on to peers like the reviews, and counted on this PC.
//!
//! A listing is masked ("removed") once several people asked for it. Nothing
//! is deleted: the listing leaves the catalogue lists, the home page, the
//! alerts and Torznab, and only an exact search (full torrent name or
//! fingerprint) still finds it. The table `fiches_removed` holds the masked
//! listings with those two keys (see `catalogue_sql::HIDE_REMOVED`).
//!
//! Safeguards, with no server to moderate:
//! - each vote is signed; one vote per author and per torrent;
//! - the sharer of the listing does not count, and cannot vote on their
//!   own shares here;
//! - fake accounts weigh little: like the reputation (see `reputation`),
//!   brand-new keys together weigh at most as much as one real voice, old
//!   keys without a stamp as two;
//! - a limited number of new votes per author per day, and of authors per
//!   torrent;
//! - a masked sharer (Settings › Catalogue) is also masked for their votes.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use veldra_core::catalogue_sql::exact_key;
use veldra_core::removal::{RemovalVote, KEEP};

use super::Catalogue;

/// Clock advance tolerated on the date of a vote.
const MAX_CLOCK_SKEW: u64 = 24 * 3600;
/// Votes from other PCs received per author in a day, and kept in total.
const PER_AUTHOR_DAY: i64 = 30;
const PER_AUTHOR: i64 = 2000;
/// Different authors kept per torrent.
const PER_TARGET: i64 = 300;
const DAY: i64 = 24 * 3600;
/// Different people needed, the weight they must reach together, and how
/// many of them must be trusted (me, or a key both stamped and old).
pub const MIN_VOTERS: u32 = 3;
const MIN_WEIGHT: f64 = 3.0;
const MIN_TRUSTED: u32 = 2;
/// Weight of each kind of voter, and the total weight of a kind at most.
/// Without trusted voices the caps keep the total under `MIN_WEIGHT`: a
/// batch of freshly stamped keys alone can never mask a listing.
const W_TRUSTED: f64 = 1.0;
const W_KNOWN: f64 = 0.5;
const W_NEW: f64 = 0.25;
const CAP_KNOWN: f64 = 1.0;
const CAP_NEW: f64 = 0.5;
/// A key is "old" after a month and five reviews or votes received.
const AGED_AFTER: i64 = 30 * 24 * 3600;
const AGED_ENTRIES: i64 = 5;

/// The removal votes of a listing, for its page.
#[derive(Debug, Serialize, PartialEq)]
pub struct RemovalBoard {
    /// What a new vote targets; `None` if the listing is not found.
    pub target: Option<String>,
    /// False for one's own shares.
    pub can_vote: bool,
    /// My reason, if I voted.
    pub mine: Option<String>,
    /// Different people who asked for the removal (the sharer excluded).
    pub voters: u32,
    /// Votes per reason.
    pub reasons: BTreeMap<String, u32>,
    /// People who voted "Keep" (#238): each one cancels a removal voice.
    pub keepers: u32,
    /// People needed to mask the listing.
    pub needed: u32,
    /// The listing is masked on this PC.
    pub removed: bool,
}

/// One side of the votes on a target: people, capped weight, trusted voices.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tally {
    pub voters: u32,
    pub weight: f64,
    pub trusted: u32,
}

impl Tally {
    /// What is left of the removal side once the keep voices cancel theirs.
    /// The keep side cancels people by its capped weight, not by its head
    /// count: a crowd of fresh keys weighs no more than half a voice there,
    /// as on the removal side.
    fn minus(self, keep: Tally) -> Tally {
        let cancelled = (keep.weight.ceil() as u32).min(keep.voters);
        Tally {
            voters: self.voters.saturating_sub(cancelled),
            weight: (self.weight - keep.weight).max(0.0),
            trusted: self.trusted.saturating_sub(keep.trusted),
        }
    }

    fn masks(self) -> bool {
        self.voters >= MIN_VOTERS && self.trusted >= MIN_TRUSTED && self.weight >= MIN_WEIGHT
    }
}

/// A listing masked or restored on this PC, for the moderation log (#238).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LogEntry {
    pub at: u64,
    pub id: String,
    pub title: String,
    /// "masked" or "restored".
    pub event: String,
    pub voters: u32,
    pub keepers: u32,
    pub weight: f64,
    pub trusted: u32,
    /// Main reason of the removal voices.
    pub reason: String,
    pub publisher_name: String,
    pub publisher_rank: &'static str,
    /// Still masked right now.
    pub removed: bool,
}

/// A voice on a listing, for the moderation log.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Voice {
    /// Name the author publishes under, if they share listings.
    pub name: Option<String>,
    /// Start of the author's key, when there is no name.
    pub key: String,
    pub rank: &'static str,
    pub reason: String,
    pub weight: f64,
    pub mine: bool,
}

/// Log lines kept on this PC.
const LOG_KEEP: i64 = 90 * DAY;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    /// Written here, or a key both stamped and old.
    Trusted,
    /// Stamped or old, not both.
    Known,
    New,
}

impl Catalogue {
    pub(super) fn init_removals(&self) -> rusqlite::Result<()> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS removal_votes (
                 target TEXT NOT NULL,
                 author TEXT NOT NULL,
                 written_at INTEGER NOT NULL,
                 reason TEXT NOT NULL,
                 received_at INTEGER NOT NULL,
                 mine INTEGER NOT NULL DEFAULT 0,
                 json TEXT NOT NULL,
                 PRIMARY KEY (target, author)
             );
             CREATE INDEX IF NOT EXISTS removal_votes_author ON removal_votes(author, received_at);
             CREATE TABLE IF NOT EXISTS fiches_removed (
                 id TEXT PRIMARY KEY,
                 name_key TEXT NOT NULL,
                 hash TEXT NOT NULL,
                 voters INTEGER NOT NULL
             ) WITHOUT ROWID;
             CREATE TRIGGER IF NOT EXISTS fiches_removed_delete AFTER DELETE ON fiches
             BEGIN DELETE FROM fiches_removed WHERE id = old.id; END;
             CREATE TABLE IF NOT EXISTS removal_log (
                 at INTEGER NOT NULL,
                 id TEXT NOT NULL,
                 title TEXT NOT NULL,
                 event TEXT NOT NULL,
                 voters INTEGER NOT NULL,
                 keepers INTEGER NOT NULL,
                 weight REAL NOT NULL,
                 trusted INTEGER NOT NULL,
                 reason TEXT NOT NULL,
                 publisher TEXT NOT NULL,
                 publisher_name TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS removal_log_at ON removal_log(at);",
        )
    }

    /// Publishing keys of the listings that `target` designates.
    fn target_publishers(&self, target: &str) -> rusqlite::Result<HashSet<String>> {
        let mut stmt = self.db.prepare_cached(
            "SELECT DISTINCT publisher FROM fiches
             WHERE id = ?1 OR id IN (SELECT id FROM fiche_hashes WHERE hash = ?1)",
        )?;
        let rows = stmt.query_map([target], |r| r.get(0))?;
        rows.collect()
    }

    /// Stores a verified vote. `mine`: written on this PC (kept even if the
    /// listing leaves the catalogue, and outside the per-author limits).
    pub fn insert_removal(&self, vote: &RemovalVote, now: u64, mine: bool) -> Result<bool, String> {
        vote.verify().map_err(|e| e.to_string())?;
        let b = &vote.body;
        let err = |e: rusqlite::Error| e.to_string();
        if b.written_at > now + MAX_CLOCK_SKEW || self.is_masked(&b.author).map_err(err)? {
            return Ok(false);
        }
        let (known, own) = self.target_state(&b.target).map_err(err)?;
        if own && mine {
            return Err("You cannot vote on your own shares.".into());
        }
        if !known && !mine {
            return Ok(false);
        }
        let existing: Option<i64> = self
            .db
            .query_row(
                "SELECT written_at FROM removal_votes WHERE target = ?1 AND author = ?2",
                params![b.target, b.author],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?;
        if existing.is_some_and(|at| at >= b.written_at as i64) {
            return Ok(false);
        }
        if !mine {
            let (today, total): (i64, i64) = self
                .db
                .query_row(
                    "SELECT COUNT(*) FILTER (WHERE received_at > ?2), COUNT(*)
                     FROM removal_votes WHERE author = ?1",
                    params![b.author, now as i64 - DAY],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(err)?;
            if today >= PER_AUTHOR_DAY || (existing.is_none() && total >= PER_AUTHOR) {
                return Ok(false);
            }
            if existing.is_none() {
                // Each side has its own room: a flood of "Keep" voices cannot
                // shut out the removal voices, nor the other way round.
                let others: i64 = self
                    .db
                    .query_row(
                        "SELECT COUNT(*) FROM removal_votes
                         WHERE target = ?1 AND (reason = 'keep') = ?2",
                        params![b.target, b.reason == KEEP],
                        |r| r.get(0),
                    )
                    .map_err(err)?;
                if others >= PER_TARGET {
                    return Ok(false);
                }
            }
        }
        let json = serde_json::to_string(vote).map_err(|e| e.to_string())?;
        // REPLACE gives a new row: the peers' cursor sees it again.
        self.db
            .execute(
                "INSERT OR REPLACE INTO removal_votes
                     (target, author, written_at, reason, received_at, mine, json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    b.target,
                    b.author,
                    b.written_at as i64,
                    b.reason,
                    now as i64,
                    mine,
                    json
                ],
            )
            .map_err(err)?;
        Ok(true)
    }

    /// Date of the latest vote by `author` on `target`.
    pub fn removal_written_at(&self, target: &str, author: &str) -> rusqlite::Result<Option<u64>> {
        self.db
            .query_row(
                "SELECT written_at FROM removal_votes WHERE target = ?1 AND author = ?2",
                params![target, author],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map(|at| at.map(|at| at.max(0) as u64))
    }

    /// Transmissible votes after the cursor `after` (row number),
    /// withdrawals included.
    pub fn removals_since(
        &self,
        after: i64,
        limit: u32,
    ) -> rusqlite::Result<Vec<(i64, RemovalVote)>> {
        let mut stmt = self.db.prepare(
            "SELECT rowid, json FROM removal_votes WHERE rowid > ?1 ORDER BY rowid ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![after, limit], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        Ok(rows
            .filter_map(|r| r.ok())
            .filter_map(|(row, json)| Some((row, serde_json::from_str(&json).ok()?)))
            .collect())
    }

    /// Kind of voter of `author`. A proof-of-work stamp alone is cheap to
    /// mint for a few keys, so it needs a history to make a trusted voice.
    fn voter_kind(&self, author: &str, mine: bool, now: u64) -> rusqlite::Result<Kind> {
        if mine {
            return Ok(Kind::Trusted);
        }
        let bits = self.key_work(author)?.map_or(0, |(_, b)| b);
        let stamped = crate::quotas::stamped(bits);
        let (first, count): (Option<i64>, i64) = self.db.query_row(
            "SELECT MIN(at), COUNT(*) FROM (
                 SELECT received_at AS at FROM reviews WHERE author = ?1
                 UNION ALL SELECT received_at FROM removal_votes WHERE author = ?1)",
            [author],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let aged = first.is_some_and(|f| f <= now as i64 - AGED_AFTER) && count >= AGED_ENTRIES;
        Ok(match (stamped, aged) {
            (true, true) => Kind::Trusted,
            (false, false) => Kind::New,
            _ => Kind::Known,
        })
    }

    /// Votes that count on `target`: (author, reason, written here), the
    /// sharers of the listing excluded.
    fn counted_votes(&self, target: &str) -> rusqlite::Result<Vec<(String, String, bool)>> {
        let publishers = self.target_publishers(target)?;
        let mut stmt = self.db.prepare_cached(
            "SELECT author, reason, mine FROM removal_votes WHERE target = ?1 AND reason != ''",
        )?;
        let rows = stmt.query_map([target], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows
            .collect::<rusqlite::Result<Vec<(String, String, bool)>>>()?
            .into_iter()
            .filter(|(author, _, _)| !publishers.contains(author))
            .collect())
    }

    /// Weight of one voter.
    fn voter_weight(&self, author: &str, mine: bool, now: u64) -> rusqlite::Result<(Kind, f64)> {
        let kind = self.voter_kind(author, mine, now)?;
        Ok((
            kind,
            match kind {
                Kind::Trusted => W_TRUSTED,
                Kind::Known => W_KNOWN,
                Kind::New => W_NEW,
            },
        ))
    }

    /// People, weight (each kind held to its cap) and trusted voices of one
    /// side of the votes.
    fn tally<'v>(
        &self,
        votes: impl Iterator<Item = &'v (String, String, bool)>,
        now: u64,
    ) -> rusqlite::Result<Tally> {
        let mut sums: HashMap<Kind, f64> = HashMap::new();
        let mut out = Tally::default();
        for (author, _, mine) in votes {
            let (kind, w) = self.voter_weight(author, *mine, now)?;
            out.voters += 1;
            if kind == Kind::Trusted {
                out.trusted += 1;
            }
            *sums.entry(kind).or_default() += w;
        }
        out.weight = sums
            .into_iter()
            .map(|(kind, w)| match kind {
                Kind::Trusted => w,
                Kind::Known => w.min(CAP_KNOWN),
                Kind::New => w.min(CAP_NEW),
            })
            .sum();
        Ok(out)
    }

    /// Removal side and keep side of the votes on a target.
    fn sides(
        &self,
        votes: &[(String, String, bool)],
        now: u64,
    ) -> rusqlite::Result<(Tally, Tally)> {
        let remove = self.tally(votes.iter().filter(|v| v.1 != KEEP), now)?;
        let keep = self.tally(votes.iter().filter(|v| v.1 == KEEP), now)?;
        Ok((remove, keep))
    }

    /// Whether the voters mask the listing: once the "Keep" voices have
    /// cancelled as many removal voices (people, weight and trusted ones),
    /// enough people, enough weight and enough trusted voices remain.
    fn masks(&self, votes: &[(String, String, bool)], now: u64) -> rusqlite::Result<bool> {
        if (votes.iter().filter(|v| v.1 != KEEP).count() as u32) < MIN_VOTERS {
            return Ok(false);
        }
        let (remove, keep) = self.sides(votes, now)?;
        Ok(remove.minus(keep).masks())
    }

    /// Recomputes the masked listings. Only reads the targets that received
    /// votes: fast even on a large catalogue. Returns how many are masked.
    pub fn refresh_removed(&self, now: u64) -> rusqlite::Result<usize> {
        let targets: Vec<String> = {
            let mut stmt = self.db.prepare(
                "SELECT target FROM removal_votes WHERE reason NOT IN ('', 'keep')
                 GROUP BY target HAVING COUNT(*) >= ?1",
            )?;
            let rows = stmt.query_map([MIN_VOTERS], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut removed: Vec<(String, u32)> = Vec::new();
        for target in targets {
            let votes = self.counted_votes(&target)?;
            if self.masks(&votes, now)? {
                let voters = votes.iter().filter(|v| v.1 != KEEP).count() as u32;
                removed.push((target, voters));
            }
        }
        let before: HashSet<String> = {
            let mut stmt = self.db.prepare("SELECT id FROM fiches_removed")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM fiches_removed", [])?;
        let mut n = 0;
        for (target, voters) in &removed {
            let rows: Vec<(String, String, Option<String>)> = {
                let mut stmt = tx.prepare_cached(
                    "SELECT f.id, coalesce(s.name, f.title),
                            (SELECT hash FROM fiche_hashes h WHERE h.id = f.id LIMIT 1)
                     FROM fiches f LEFT JOIN fiche_search s ON s.id = f.id
                     WHERE f.id = ?1 OR f.id IN (SELECT id FROM fiche_hashes WHERE hash = ?1)",
                )?;
                let rows = stmt.query_map([target], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            for (id, name, hash) in rows {
                // Never an empty key: an empty search must not find it.
                let name_key = Some(exact_key(&name))
                    .filter(|k| !k.is_empty())
                    .unwrap_or_else(|| format!("#{id}"));
                n += tx.execute(
                    "INSERT OR REPLACE INTO fiches_removed (id, name_key, hash, voters)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![id, name_key, hash.unwrap_or_else(|| "#".into()), voters],
                )?;
            }
        }
        tx.commit()?;
        self.log_changes(&before, now)?;
        Ok(n)
    }

    /// Writes to the moderation log the listings that just got masked or
    /// restored, with the votes as they stand.
    fn log_changes(&self, before: &HashSet<String>, now: u64) -> rusqlite::Result<()> {
        let after: HashSet<String> = {
            let mut stmt = self.db.prepare("SELECT id FROM fiches_removed")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let changes = after
            .difference(before)
            .map(|id| (id, "masked"))
            .chain(before.difference(&after).map(|id| (id, "restored")));
        for (id, event) in changes {
            let Some((title, publisher, publisher_name)) = self
                .db
                .query_row(
                    "SELECT title, publisher, publisher_name FROM fiches WHERE id = ?1",
                    [id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?
            else {
                continue; // the listing left the catalogue: nothing to tell
            };
            let Some(target) = self.review_target(id)? else {
                continue;
            };
            let votes = self.counted_votes(&target)?;
            let (remove, keep) = self.sides(&votes, now)?;
            let mut reasons: HashMap<&str, u32> = HashMap::new();
            for (_, reason, _) in votes.iter().filter(|v| v.1 != KEEP) {
                *reasons.entry(reason.as_str()).or_default() += 1;
            }
            let reason = reasons
                .into_iter()
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(a.0)))
                .map(|(r, _)| r.to_owned())
                .unwrap_or_default();
            self.db.execute(
                "INSERT INTO removal_log (at, id, title, event, voters, keepers, weight, trusted,
                                          reason, publisher, publisher_name)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    now as i64,
                    id,
                    title,
                    event,
                    remove.voters,
                    keep.voters,
                    remove.weight,
                    remove.trusted,
                    reason,
                    publisher,
                    publisher_name
                ],
            )?;
        }
        self.db.execute(
            "DELETE FROM removal_log WHERE at < ?1",
            [now as i64 - LOG_KEEP],
        )?;
        Ok(())
    }

    /// Listings in the catalogue (the log's "out of N listings").
    pub fn listing_count(&self) -> rusqlite::Result<u64> {
        self.db
            .query_row("SELECT COUNT(*) FROM fiches WHERE demo = 0", [], |r| {
                r.get::<_, i64>(0)
            })
            .map(|n| n.max(0) as u64)
    }

    /// The moderation log since `since`, newest first (#238).
    pub fn removal_log(&self, since: u64, limit: u32) -> rusqlite::Result<Vec<LogEntry>> {
        let mut stmt = self.db.prepare(
            "SELECT l.at, l.id, l.title, l.event, l.voters, l.keepers, l.weight, l.trusted,
                    l.reason, l.publisher, l.publisher_name,
                    EXISTS (SELECT 1 FROM fiches_removed r WHERE r.id = l.id)
             FROM removal_log l WHERE l.at >= ?1 ORDER BY l.at DESC, l.rowid DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![since as i64, limit], |r| {
            Ok((
                LogEntry {
                    at: r.get::<_, i64>(0)? as u64,
                    id: r.get(1)?,
                    title: r.get(2)?,
                    event: r.get(3)?,
                    voters: r.get(4)?,
                    keepers: r.get(5)?,
                    weight: r.get(6)?,
                    trusted: r.get(7)?,
                    reason: r.get(8)?,
                    publisher_name: r.get(10)?,
                    publisher_rank: "nouveau",
                    removed: r.get(11)?,
                },
                r.get::<_, String>(9)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (mut entry, publisher) = row?;
            entry.publisher_rank = self.reputation_of(&publisher)?.rank;
            out.push(entry);
        }
        Ok(out)
    }

    /// Every voice on listing `id` (removal and keep), heaviest first, for
    /// the moderation log. `me`: share key of this PC.
    pub fn removal_voices(&self, id: &str, me: &str, now: u64) -> rusqlite::Result<Vec<Voice>> {
        let Some(target) = self.review_target(id)? else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for (author, reason, mine) in self.counted_votes(&target)? {
            let (_, weight) = self.voter_weight(&author, mine, now)?;
            let name: Option<String> = self
                .db
                .query_row(
                    "SELECT publisher_name FROM fiches WHERE publisher = ?1 LIMIT 1",
                    [&author],
                    |r| r.get(0),
                )
                .optional()?;
            out.push(Voice {
                name,
                key: author.chars().take(8).collect(),
                rank: self.reputation_of(&author)?.rank,
                reason,
                weight,
                mine: mine || author == me,
            });
        }
        out.sort_by(|a, b| {
            b.weight
                .total_cmp(&a.weight)
                .then_with(|| a.key.cmp(&b.key))
        });
        Ok(out)
    }

    /// The removal votes of listing `id`, seen by the author `me`.
    pub fn removals_of(&self, id: &str, me: &str) -> rusqlite::Result<RemovalBoard> {
        let target = self.review_target(id)?;
        let removed: bool = self.db.query_row(
            "SELECT EXISTS (SELECT 1 FROM fiches_removed WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        let Some(target) = target else {
            return Ok(RemovalBoard {
                target: None,
                can_vote: false,
                mine: None,
                voters: 0,
                reasons: BTreeMap::new(),
                keepers: 0,
                needed: MIN_VOTERS,
                removed,
            });
        };
        let can_vote = !self.target_state(&target)?.1;
        let mine: Option<String> = self
            .db
            .query_row(
                "SELECT reason FROM removal_votes
                 WHERE target = ?1 AND author = ?2 AND reason != ''",
                params![target, me],
                |r| r.get(0),
            )
            .optional()?;
        let votes = self.counted_votes(&target)?;
        let mut reasons = BTreeMap::new();
        for (_, reason, _) in votes.iter().filter(|v| v.1 != KEEP) {
            *reasons.entry(reason.clone()).or_insert(0) += 1;
        }
        let keepers = votes.iter().filter(|v| v.1 == KEEP).count() as u32;
        Ok(RemovalBoard {
            target: Some(target),
            can_vote,
            mine,
            voters: votes.len() as u32 - keepers,
            reasons,
            keepers,
            needed: MIN_VOTERS,
            removed,
        })
    }

    /// Removes received votes whose torrent and listing have disappeared.
    pub(super) fn drop_orphan_removals(&self) -> rusqlite::Result<usize> {
        self.db.execute(
            "DELETE FROM removal_votes WHERE mine = 0
               AND target NOT IN (SELECT id FROM fiches)
               AND target NOT IN (SELECT hash FROM fiche_hashes)",
            [],
        )
    }

    /// Removes the votes of a masked sharer.
    pub(super) fn drop_removals_of(&self, author: &str) -> rusqlite::Result<usize> {
        self.db
            .execute("DELETE FROM removal_votes WHERE author = ?1", [author])
    }
}

#[cfg(test)]
mod tests {
    use veldra_core::catalogue_sql::{exact_query, HIDE_REMOVED};
    use veldra_core::removal::{RemovalBody, REMOVAL_VERSION};
    use veldra_core::Identity;

    use super::*;
    use crate::testdata;

    fn vote(target: &str, key: &Identity, reason: &str, at: u64) -> RemovalVote {
        RemovalBody {
            version: REMOVAL_VERSION,
            target: target.into(),
            reason: reason.into(),
            author: key.public_key_hex(),
            written_at: at,
        }
        .sign(key)
        .unwrap()
    }

    fn shown(c: &Catalogue, id: &str, query: &str) -> bool {
        let sql =
            format!("SELECT EXISTS (SELECT 1 FROM fiches f WHERE f.id = ?1 AND {HIDE_REMOVED})");
        let q = exact_query(query);
        c.db.query_row(&sql, params![id, q, q], |r| r.get(0))
            .unwrap()
    }

    /// A key that has a month-old history of five reviews.
    fn aged(c: &Catalogue, key: &Identity) {
        for i in 0..5 {
            c.db.execute(
                "INSERT INTO reviews (target, author, written_at, rating, received_at, json)
                 VALUES (?1, ?2, 1, 5, 0, '{}')",
                params![format!("{i:0>32}"), key.public_key_hex()],
            )
            .unwrap();
        }
    }

    /// A key that paid its proof-of-work stamp.
    fn stamped(c: &Catalogue, key: &Identity) {
        c.db.execute(
            "INSERT OR REPLACE INTO key_work (publisher, nonce, bits) VALUES (?1, 0, 24)",
            [key.public_key_hex()],
        )
        .unwrap();
    }

    #[test]
    fn keep_voices_cancel_removal_voices_and_are_logged() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        c.db.execute_batch("UPDATE fiches SET origin = 'archive'")
            .unwrap();
        let id: String =
            c.db.query_row("SELECT id FROM fiches LIMIT 1", [], |r| r.get(0))
                .unwrap();
        let target = c.review_target(&id).unwrap().unwrap();
        let now = 10_000_000;
        // Five trusted voices (stamped and old): masked, and logged.
        let keys: Vec<Identity> = (0..8).map(|_| Identity::generate()).collect();
        for k in &keys {
            stamped(&c, k);
            aged(&c, k);
        }
        for k in &keys[..5] {
            c.insert_removal(&vote(&target, k, "fake", 1), now, false)
                .unwrap();
        }
        c.refresh_removed(now).unwrap();
        assert!(c.removals_of(&id, "").unwrap().removed);
        let log = c.removal_log(0, 10).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(
            (log[0].event.as_str(), log[0].voters, log[0].reason.as_str()),
            ("masked", 5, "fake")
        );
        assert!(log[0].removed);

        // Two trusted "Keep" voices leave three: still masked.
        for k in &keys[5..7] {
            c.insert_removal(&vote(&target, k, KEEP, 2), now, false)
                .unwrap();
        }
        c.refresh_removed(now + 10).unwrap();
        let board = c.removals_of(&id, &keys[5].public_key_hex()).unwrap();
        assert!(board.removed);
        assert_eq!((board.voters, board.keepers), (5, 2));
        assert_eq!(board.mine.as_deref(), Some(KEEP));
        assert!(!board.reasons.contains_key(KEEP));
        // A third one: two removal voices left, the listing comes back.
        c.insert_removal(&vote(&target, &keys[7], KEEP, 3), now, false)
            .unwrap();
        c.refresh_removed(now + 20).unwrap();
        assert!(!c.removals_of(&id, "").unwrap().removed);
        let log = c.removal_log(0, 10).unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!((log[0].event.as_str(), log[0].keepers), ("restored", 3));
        assert!(!log[0].removed);
        // The voices, both sides.
        let voices = c.removal_voices(&id, "", now).unwrap();
        assert_eq!(voices.len(), 8);
        assert_eq!(voices.iter().filter(|v| v.reason == KEEP).count(), 3);
        // Old lines leave the log.
        c.refresh_removed(now + 100 * DAY as u64).unwrap();
        assert!(c.removal_log(0, 10).unwrap().is_empty());
    }

    #[test]
    fn fresh_keys_saying_keep_cannot_cancel_trusted_removals() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        c.db.execute_batch("UPDATE fiches SET origin = 'archive'")
            .unwrap();
        let id: String =
            c.db.query_row("SELECT id FROM fiches LIMIT 1", [], |r| r.get(0))
                .unwrap();
        let target = c.review_target(&id).unwrap().unwrap();
        let now = 10_000_000;
        let trusted: Vec<Identity> = (0..4).map(|_| Identity::generate()).collect();
        for k in &trusted {
            stamped(&c, k);
            aged(&c, k);
            c.insert_removal(&vote(&target, k, "fake", 1), now, false)
                .unwrap();
        }
        c.refresh_removed(now).unwrap();
        assert!(c.removals_of(&id, "").unwrap().removed);
        // Fifty fresh keys vote "Keep": together they weigh half a voice and
        // cancel one removal voice at most. Three trusted ones remain.
        for i in 0..50 {
            let k = Identity::generate();
            c.insert_removal(&vote(&target, &k, KEEP, 2 + i), now, false)
                .unwrap();
        }
        c.refresh_removed(now + 10).unwrap();
        let board = c.removals_of(&id, "").unwrap();
        assert_eq!(board.keepers, 50);
        assert!(board.removed);
    }

    #[test]
    fn keep_and_removal_voices_have_their_own_room_per_target() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        let id: String =
            c.db.query_row("SELECT id FROM fiches LIMIT 1", [], |r| r.get(0))
                .unwrap();
        let target = c.review_target(&id).unwrap().unwrap();
        let now = 10_000_000;
        for i in 0..PER_TARGET {
            let k = Identity::generate();
            assert!(c
                .insert_removal(&vote(&target, &k, KEEP, 1 + i as u64), now, false)
                .unwrap());
        }
        // The keep side is full; a removal voice still gets in.
        let k = Identity::generate();
        assert!(!c
            .insert_removal(&vote(&target, &k, KEEP, 5000), now, false)
            .unwrap());
        assert!(c
            .insert_removal(&vote(&target, &k, "fake", 5001), now, false)
            .unwrap());
    }

    #[test]
    fn several_voices_mask_a_listing() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        c.db.execute_batch("UPDATE fiches SET origin = 'archive'")
            .unwrap();
        // A listing whose name has several words, so that its first word
        // alone is not an exact-name search (the row order of a bare
        // "LIMIT 1" depends on the indexes).
        let id: String =
            c.db.query_row(
                "SELECT id FROM fiche_search WHERE name LIKE '% %' ORDER BY id LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let target = c.review_target(&id).unwrap().unwrap();
        let name: String =
            c.db.query_row("SELECT name FROM fiche_search WHERE id = ?1", [&id], |r| {
                r.get(0)
            })
            .unwrap();
        let now = 10_000_000;
        let keys: Vec<Identity> = (0..8).map(|_| Identity::generate()).collect();

        // Unknown listing or date in the future: ignored.
        let unknown = vote(&"0".repeat(32), &keys[0], "fake", 1);
        assert_eq!(c.insert_removal(&unknown, now, false), Ok(false));
        let future = vote(&target, &keys[0], "fake", now + 10 * DAY as u64);
        assert_eq!(c.insert_removal(&future, now, false), Ok(false));

        // Four brand-new keys: four voices, but they weigh 1 together.
        for k in &keys[..4] {
            assert_eq!(
                c.insert_removal(&vote(&target, k, "fake", 1), now, false),
                Ok(true)
            );
        }
        c.refresh_removed(now).unwrap();
        let board = c.removals_of(&id, "").unwrap();
        assert_eq!(board.voters, 4);
        assert!(!board.removed && board.can_vote);
        assert!(shown(&c, &id, ""));

        // Me and two freshly stamped keys: a stamp is cheap to mint, so
        // they are not trusted voices and the listing stays.
        let me = &keys[4];
        assert_eq!(
            c.insert_removal(&vote(&target, me, "malware", 2), now, true),
            Ok(true)
        );
        stamped(&c, &keys[5]);
        stamped(&c, &keys[6]);
        for k in &keys[5..7] {
            c.insert_removal(&vote(&target, k, "fake", 3), now, false)
                .unwrap();
        }
        c.refresh_removed(now).unwrap();
        assert!(!c.removals_of(&id, "").unwrap().removed);
        // The same keys with a month of history: trusted, masked.
        aged(&c, &keys[5]);
        aged(&c, &keys[6]);
        assert!(c.refresh_removed(now).unwrap() >= 1);
        let board = c.removals_of(&id, &me.public_key_hex()).unwrap();
        assert!(board.removed);
        assert_eq!(board.mine.as_deref(), Some("malware"));
        assert_eq!(board.reasons.get("fake"), Some(&6));
        // Hidden from an ordinary search, found by its exact name or fingerprint.
        assert!(!shown(&c, &id, ""));
        // (A one-word name is its own exact name.)
        if name.trim().contains(' ') {
            assert!(!shown(&c, &id, name.split(' ').next().unwrap()));
        }
        assert!(shown(&c, &id, &name.to_uppercase()));
        if target.len() == 40 {
            assert!(shown(&c, &id, &format!("magnet:?xt=urn:btih:{target}")));
        }

        // Withdrawals bring it back.
        assert_eq!(
            c.insert_removal(&vote(&target, me, "", 9), now, true),
            Ok(true)
        );
        c.insert_removal(&vote(&target, &keys[5], "", 9), now, false)
            .unwrap();
        c.refresh_removed(now).unwrap();
        assert!(!c.removals_of(&id, &me.public_key_hex()).unwrap().removed);
        assert!(shown(&c, &id, ""));
        // Withdrawals stay transmissible.
        assert_eq!(c.removals_since(0, 100).unwrap().len(), 7);

        // Forged: refused.
        let mut bad = vote(&target, &keys[7], "spam", 9);
        bad.body.reason = "fake".into();
        assert!(c.insert_removal(&bad, now, false).is_err());
    }

    #[test]
    fn sharer_does_not_count_and_own_shares_are_refused() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        c.db.execute_batch("UPDATE fiches SET origin = 'archive'")
            .unwrap();
        let (id, publisher): (String, String) =
            c.db.query_row("SELECT id, publisher FROM fiches LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        let target = c.review_target(&id).unwrap().unwrap();
        let now = 10_000_000;
        // A vote stored as if from the sharer: not counted.
        let k = Identity::generate();
        c.insert_removal(&vote(&target, &k, "spam", 1), now, false)
            .unwrap();
        c.db.execute(
            "UPDATE removal_votes SET author = ?1 WHERE author = ?2",
            params![publisher, k.public_key_hex()],
        )
        .unwrap();
        assert_eq!(c.removals_of(&id, "").unwrap().voters, 0);
        // No vote on one's own shares.
        c.db.execute("UPDATE fiches SET origin = 'moi' WHERE id = ?1", [&id])
            .unwrap();
        assert!(!c.removals_of(&id, "").unwrap().can_vote);
        assert!(c
            .insert_removal(&vote(&target, &k, "spam", 5), now, true)
            .is_err());
    }

    #[test]
    fn stamped_or_old_keys_alone_never_mask() {
        let c = Catalogue::in_memory().unwrap();
        testdata::seed(&c).unwrap();
        c.db.execute_batch("UPDATE fiches SET origin = 'archive'")
            .unwrap();
        let id: String =
            c.db.query_row("SELECT id FROM fiches LIMIT 1", [], |r| r.get(0))
                .unwrap();
        let target = c.review_target(&id).unwrap().unwrap();
        let now = 100_000_000;
        let cast = |k: &Identity| {
            c.insert_removal(&vote(&target, k, "spam", 1), now, false)
                .unwrap();
        };
        // Ten stamped keys and ten old keys: many voices, capped at 1 together.
        for i in 0..20 {
            let k = Identity::generate();
            if i % 2 == 0 {
                stamped(&c, &k);
            } else {
                aged(&c, &k);
            }
            cast(&k);
        }
        c.refresh_removed(now).unwrap();
        assert_eq!(c.removals_of(&id, "").unwrap().voters, 20);
        assert!(!c.removals_of(&id, "").unwrap().removed);
        // One trusted voice (stamped and old): 1 + 1 = 2, still shown.
        let trusted = || {
            let k = Identity::generate();
            stamped(&c, &k);
            aged(&c, &k);
            k
        };
        cast(&trusted());
        c.refresh_removed(now).unwrap();
        assert!(!c.removals_of(&id, "").unwrap().removed);
        // A second trusted voice: 1 + 2 = 3 with two trusted, masked.
        cast(&trusted());
        c.refresh_removed(now).unwrap();
        assert!(c.removals_of(&id, "").unwrap().removed);
    }
}

//! Forum storage, in `forum.sqlite3`: posts, signals (useful, reports,
//! blocks), moderation lists, the feed served to peers, and the local
//! settings of this PC (never served).

use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use veldra_core::forum::{ModList, Post, Signal, APPEAL, AUTHOR_FOLD, BLOCK, CLOSED, SLOW, SOLVED};

use super::text;

/// A topic without a new post for this long is forgotten: no longer
/// shown, kept or passed on.
pub const FORGET_AFTER: u64 = 90 * 24 * 3600;
/// Bounds of the whole forum on this PC.
const MAX_POSTS: i64 = 50_000;
const MAX_SIGNALS: i64 = 200_000;
/// Signals one author may have here: a flood from one key stops there.
pub const MAX_SIGNALS_PER_AUTHOR: i64 = 2_000;
const MAX_LISTS: i64 = 5_000;

pub struct Store {
    pub(super) db: Connection,
}

/// Short form of a stored post, for the rules (no JSON to read).
#[derive(Debug, Clone)]
pub struct PostRow {
    pub id: String,
    pub is_topic: bool,
    pub sent_at: u64,
    pub junk: bool,
    pub text_key: String,
}

fn u(v: i64) -> u64 {
    v.max(0) as u64
}

impl Store {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let store = Self {
            db: Connection::open(path)?,
        };
        store.db.execute_batch("PRAGMA journal_mode = WAL;")?;
        store.init()?;
        Ok(store)
    }

    #[cfg(test)]
    pub fn in_memory() -> rusqlite::Result<Self> {
        let store = Self {
            db: Connection::open_in_memory()?,
        };
        store.init()?;
        Ok(store)
    }

    fn init(&self) -> rusqlite::Result<()> {
        self.db.execute_batch(
            "CREATE TABLE IF NOT EXISTS forum_posts (
                id TEXT PRIMARY KEY,
                topic TEXT NOT NULL,
                author TEXT NOT NULL,
                is_topic INTEGER NOT NULL,
                category TEXT NOT NULL,
                sent_at INTEGER NOT NULL,
                received_at INTEGER NOT NULL,
                junk INTEGER NOT NULL,
                text_key TEXT NOT NULL,
                json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS forum_posts_topic ON forum_posts (topic, sent_at);
            CREATE INDEX IF NOT EXISTS forum_posts_author ON forum_posts (author, sent_at);
            CREATE TABLE IF NOT EXISTS forum_signals (
                author TEXT NOT NULL,
                kind TEXT NOT NULL,
                target TEXT NOT NULL,
                reason TEXT NOT NULL,
                active INTEGER NOT NULL,
                at INTEGER NOT NULL,
                received_at INTEGER NOT NULL,
                json TEXT NOT NULL,
                PRIMARY KEY (author, kind, target)
            );
            CREATE INDEX IF NOT EXISTS forum_signals_target ON forum_signals (kind, target);
            CREATE INDEX IF NOT EXISTS forum_signals_author ON forum_signals (author);
            CREATE TABLE IF NOT EXISTS forum_lists (
                author TEXT PRIMARY KEY,
                updated_at INTEGER NOT NULL,
                json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS forum_feed (
                seq INTEGER PRIMARY KEY AUTOINCREMENT,
                key TEXT NOT NULL UNIQUE,
                kind TEXT NOT NULL,
                json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS forum_authors (
                key TEXT PRIMARY KEY,
                first_seen INTEGER NOT NULL,
                pseudo TEXT NOT NULL,
                publisher TEXT
            );
            CREATE TABLE IF NOT EXISTS forum_local (
                key TEXT PRIMARY KEY,
                json TEXT NOT NULL
            );",
        )
    }

    // --- Local settings (never served) ---

    pub fn local_get(&self, key: &str) -> Option<String> {
        self.db
            .query_row("SELECT json FROM forum_local WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn local_set(&self, key: &str, json: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO forum_local (key, json) VALUES (?1, ?2)",
            params![key, json],
        )?;
        Ok(())
    }

    /// When this PC started following the forum: while it is young, the
    /// dates of the history it fetches count for the age of accounts.
    pub fn created(&self, now: u64) -> u64 {
        if let Some(at) = self.local_get("created").and_then(|v| v.parse().ok()) {
            return at;
        }
        let _ = self.local_set("created", &now.to_string());
        now
    }

    // --- Authors ---

    /// Notes an author: first time seen here, last username and sharing key.
    fn note_author(&self, post: &Post, seen: u64) -> rusqlite::Result<()> {
        let publisher = post.publisher.as_ref().map(|p| p.key.clone());
        self.db.execute(
            "INSERT INTO forum_authors (key, first_seen, pseudo, publisher) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET
                first_seen = MIN(first_seen, excluded.first_seen),
                pseudo = excluded.pseudo,
                publisher = COALESCE(excluded.publisher, publisher)",
            params![post.author, seen as i64, post.pseudo, publisher],
        )?;
        Ok(())
    }

    /// First time this author was seen (or `None`).
    pub fn first_seen(&self, author: &str) -> Option<u64> {
        self.db
            .query_row(
                "SELECT first_seen FROM forum_authors WHERE key = ?1",
                [author],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .ok()
            .flatten()
            .map(u)
    }

    /// Username and sharing key of an author.
    pub fn author(&self, key: &str) -> Option<(String, Option<String>)> {
        self.db
            .query_row(
                "SELECT pseudo, publisher FROM forum_authors WHERE key = ?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    // --- Posts ---

    pub fn holds_post(&self, id: &str) -> bool {
        self.db
            .query_row("SELECT 1 FROM forum_posts WHERE id = ?1", [id], |_| Ok(()))
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    /// Stores a checked post. `seen`: when it counts as first seen for its
    /// author (see [`Store::created`]). False if it was already there.
    pub fn add_post(&self, post: &Post, now: u64, seen: u64) -> rusqlite::Result<bool> {
        let json = serde_json::to_string(post).unwrap_or_default();
        let added = self.db.execute(
            "INSERT OR IGNORE INTO forum_posts
                (id, topic, author, is_topic, category, sent_at, received_at, junk, text_key, json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                post.id,
                post.topic_id(),
                post.author,
                post.is_topic(),
                post.category,
                post.sent_at as i64,
                now as i64,
                text::is_junk(&format!("{} {}", post.title, post.text)),
                text::key(&post.text),
                json,
            ],
        )? > 0;
        if added {
            self.feed("post", &format!("p:{}", post.id), &json)?;
            self.note_author(post, seen)?;
        }
        Ok(added)
    }

    pub fn post(&self, id: &str) -> Option<Post> {
        self.db
            .query_row("SELECT json FROM forum_posts WHERE id = ?1", [id], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten()
            .and_then(|j| serde_json::from_str(&j).ok())
    }

    /// Posts of a topic, oldest first (the topic itself included).
    pub fn topic_posts(&self, topic: &str) -> rusqlite::Result<Vec<Post>> {
        let mut stmt = self
            .db
            .prepare("SELECT json FROM forum_posts WHERE topic = ?1 ORDER BY sent_at, rowid")?;
        let rows = stmt.query_map([topic], |r| r.get::<_, String>(0))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|j| serde_json::from_str(&j).ok())
            .collect())
    }

    /// Topics (first posts), with their number of replies and last activity,
    /// most recent activity first.
    pub fn topics(
        &self,
        category: Option<&str>,
        limit: usize,
    ) -> rusqlite::Result<Vec<(Post, u32, u64, String)>> {
        let mut stmt = self.db.prepare(
            "SELECT t.json,
                    (SELECT COUNT(*) FROM forum_posts r WHERE r.topic = t.id AND r.is_topic = 0),
                    (SELECT MAX(sent_at) FROM forum_posts r WHERE r.topic = t.id),
                    (SELECT r.author FROM forum_posts r WHERE r.topic = t.id ORDER BY r.sent_at DESC LIMIT 1)
             FROM forum_posts t
             WHERE t.is_topic = 1 AND (?1 IS NULL OR t.category = ?1)
             ORDER BY 3 DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![category, limit as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|(j, n, last, who)| {
                serde_json::from_str(&j)
                    .ok()
                    .map(|p| (p, n.max(0) as u32, u(last), who))
            })
            .collect())
    }

    /// Short rows of an author's posts since `since`.
    pub fn author_posts(&self, author: &str, since: u64) -> rusqlite::Result<Vec<PostRow>> {
        let mut stmt = self.db.prepare(
            "SELECT id, is_topic, sent_at, junk, text_key FROM forum_posts
             WHERE author = ?1 AND sent_at >= ?2 ORDER BY sent_at",
        )?;
        let rows = stmt.query_map(params![author, since as i64], |r| {
            Ok(PostRow {
                id: r.get(0)?,
                is_topic: r.get(1)?,
                sent_at: u(r.get(2)?),
                junk: r.get(3)?,
                text_key: r.get(4)?,
            })
        })?;
        rows.collect()
    }

    /// Posts of an author in the 24 hours before `at` (included).
    pub fn posts_in_day(&self, author: &str, at: u64) -> u32 {
        self.db
            .query_row(
                "SELECT COUNT(*) FROM forum_posts WHERE author = ?1 AND sent_at > ?2 AND sent_at <= ?3",
                params![author, at.saturating_sub(24 * 3600) as i64, at as i64],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n.max(0) as u32)
            .unwrap_or(0)
    }

    /// Posts of an author received in the 24 hours before `now`: the dates
    /// written in the posts are chosen by their author, this one is not.
    pub fn posts_received_in_day(&self, author: &str, now: u64) -> u32 {
        self.db
            .query_row(
                "SELECT COUNT(*) FROM forum_posts WHERE author = ?1 AND received_at > ?2",
                params![author, now.saturating_sub(24 * 3600) as i64],
                |r| r.get::<_, i64>(0),
            )
            .map(|n| n.max(0) as u32)
            .unwrap_or(0)
    }

    // --- Signals ---

    /// Stores a signal if it is newer than the one of the same author for
    /// the same target. True if it changed something.
    ///
    /// Refused: a withdrawal of nothing (it would only tell the world about a
    /// person), a signal on a post or a person unknown here, and a new target
    /// for an author who already has [`MAX_SIGNALS_PER_AUTHOR`] signals.
    pub fn add_signal(&self, s: &Signal, now: u64) -> rusqlite::Result<bool> {
        let known_target = if s.kind == BLOCK {
            self.first_seen(&s.target).is_some()
        } else {
            self.holds_post(&s.target)
        };
        if !known_target || !self.may_send(s) {
            return Ok(false);
        }
        let older: Option<i64> = self
            .db
            .query_row(
                "SELECT at FROM forum_signals WHERE author = ?1 AND kind = ?2 AND target = ?3",
                params![s.author, s.kind, s.target],
                |r| r.get(0),
            )
            .optional()?;
        match older {
            // One appeal per post, never rewritten.
            Some(_) if s.kind == APPEAL => return Ok(false),
            Some(at) if u(at) >= s.at => return Ok(false),
            None if !s.on => return Ok(false),
            None => {
                let held: i64 = self.db.query_row(
                    "SELECT COUNT(*) FROM forum_signals WHERE author = ?1",
                    [&s.author],
                    |r| r.get(0),
                )?;
                if held >= MAX_SIGNALS_PER_AUTHOR {
                    return Ok(false);
                }
            }
            Some(_) => {}
        }
        let json = serde_json::to_string(s).unwrap_or_default();
        self.db.execute(
            "INSERT OR REPLACE INTO forum_signals
                (author, kind, target, reason, active, at, received_at, json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                s.author,
                s.kind,
                s.target,
                s.reason,
                s.on,
                s.at as i64,
                now as i64,
                json
            ],
        )?;
        self.feed(
            "signal",
            &format!("s:{}:{}:{}", s.author, s.kind, s.target),
            &json,
        )?;
        Ok(true)
    }

    /// The tools of a topic belong to its author, an appeal to the author of
    /// the post: from anyone else, they are not kept nor passed on.
    fn may_send(&self, s: &Signal) -> bool {
        match s.kind.as_str() {
            SLOW | CLOSED => self
                .post(&s.target)
                .is_some_and(|p| p.is_topic() && p.author == s.author),
            SOLVED | AUTHOR_FOLD => self
                .post(&s.target)
                .filter(|p| !p.is_topic() && p.author != s.author)
                .and_then(|p| self.post(p.topic_id()))
                .is_some_and(|t| t.author == s.author),
            APPEAL => self.post(&s.target).is_some_and(|p| p.author == s.author),
            _ => true,
        }
    }

    /// Posts of an author in a topic: (id, sent_at).
    /// Replies of an author in a topic, with the time each one arrived
    /// here (never the date it carries, which its author chooses).
    pub fn posts_in_topic(
        &self,
        topic: &str,
        author: &str,
    ) -> rusqlite::Result<Vec<(String, u64)>> {
        let mut stmt = self.db.prepare(
            "SELECT id, received_at FROM forum_posts WHERE topic = ?1 AND author = ?2 AND is_topic = 0",
        )?;
        let rows = stmt.query_map(params![topic, author], |r| Ok((r.get(0)?, u(r.get(1)?))))?;
        rows.collect()
    }

    /// Posts that received reports, "acceptable" votes or appeals since
    /// `since` (by the time they arrived here), newest first.
    pub fn moderated_since(
        &self,
        since: u64,
        limit: usize,
    ) -> rusqlite::Result<Vec<(String, u64)>> {
        let mut stmt = self.db.prepare(
            "SELECT target, MAX(received_at) FROM forum_signals
             WHERE kind IN ('report', 'ok', 'appeal') AND active = 1 AND received_at >= ?1
             GROUP BY target ORDER BY 2 DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![since as i64, limit as i64], |r| {
            Ok((r.get(0)?, u(r.get(1)?)))
        })?;
        rows.collect()
    }

    /// Authors who posted something that arrived here since `since`.
    pub fn recent_authors(&self, since: u64, limit: usize) -> rusqlite::Result<Vec<String>> {
        let mut stmt = self.db.prepare(
            "SELECT author FROM forum_posts WHERE received_at >= ?1
             GROUP BY author ORDER BY MAX(received_at) DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![since as i64, limit as i64], |r| r.get(0))?;
        rows.collect()
    }

    /// Every signal of an author of these kinds (withdrawn ones too):
    /// (kind, target, active).
    pub fn votes_of(&self, author: &str) -> rusqlite::Result<Vec<(String, String, bool)>> {
        let mut stmt = self.db.prepare(
            "SELECT kind, target, active FROM forum_signals
             WHERE author = ?1 AND kind IN ('report', 'ok')",
        )?;
        let rows = stmt.query_map([author], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect()
    }

    /// Active signals of a kind on a target: (author, reason, time).
    pub fn signals_on(
        &self,
        kind: &str,
        target: &str,
    ) -> rusqlite::Result<Vec<(String, String, u64)>> {
        let mut stmt = self.db.prepare(
            "SELECT author, reason, at FROM forum_signals
             WHERE kind = ?1 AND target = ?2 AND active = 1 ORDER BY at",
        )?;
        let rows = stmt.query_map(params![kind, target], |r| {
            Ok((r.get(0)?, r.get(1)?, u(r.get(2)?)))
        })?;
        rows.collect()
    }

    /// Active signals of an author, of a kind.
    pub fn signals_by(
        &self,
        author: &str,
        kind: &str,
    ) -> rusqlite::Result<Vec<(String, String, u64)>> {
        let mut stmt = self.db.prepare(
            "SELECT target, reason, at FROM forum_signals
             WHERE author = ?1 AND kind = ?2 AND active = 1 ORDER BY at DESC",
        )?;
        let rows = stmt.query_map(params![author, kind], |r| {
            Ok((r.get(0)?, r.get(1)?, u(r.get(2)?)))
        })?;
        rows.collect()
    }

    // --- Moderation lists ---

    pub fn add_list(&self, l: &ModList) -> rusqlite::Result<bool> {
        let older: Option<i64> = self
            .db
            .query_row(
                "SELECT updated_at FROM forum_lists WHERE author = ?1",
                [&l.author],
                |r| r.get(0),
            )
            .optional()?;
        if older.is_some_and(|at| u(at) >= l.updated_at) {
            return Ok(false);
        }
        let json = serde_json::to_string(l).unwrap_or_default();
        self.db.execute(
            "INSERT OR REPLACE INTO forum_lists (author, updated_at, json) VALUES (?1, ?2, ?3)",
            params![l.author, l.updated_at as i64, json],
        )?;
        self.feed("list", &format!("l:{}", l.author), &json)?;
        Ok(true)
    }

    pub fn lists(&self) -> rusqlite::Result<Vec<ModList>> {
        let mut stmt = self
            .db
            .prepare("SELECT json FROM forum_lists ORDER BY updated_at DESC LIMIT 500")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|j| serde_json::from_str(&j).ok())
            .collect())
    }

    pub fn list_of(&self, author: &str) -> Option<ModList> {
        self.db
            .query_row(
                "SELECT json FROM forum_lists WHERE author = ?1",
                [author],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(|j| serde_json::from_str(&j).ok())
    }

    // --- Feed served to peers ---

    fn feed(&self, kind: &str, key: &str, json: &str) -> rusqlite::Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO forum_feed (key, kind, json) VALUES (?1, ?2, ?3)",
            params![key, kind, json],
        )?;
        Ok(())
    }

    /// Feed entries after `after`: (sequence, kind, JSON).
    pub fn feed_since(
        &self,
        after: i64,
        limit: usize,
    ) -> rusqlite::Result<Vec<(i64, String, String)>> {
        let mut stmt = self.db.prepare(
            "SELECT seq, kind, json FROM forum_feed WHERE seq > ?1 ORDER BY seq LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![after, limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        rows.collect()
    }

    // --- Forgetting ---

    /// Forgets the topics without activity for 90 days (with their posts and
    /// the signals on them), then keeps the forum within its bounds.
    pub fn tidy(&self, now: u64) -> rusqlite::Result<()> {
        let limit = now.saturating_sub(FORGET_AFTER) as i64;
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "CREATE TEMP TABLE IF NOT EXISTS forum_gone (id TEXT PRIMARY KEY)",
            [],
        )?;
        tx.execute("DELETE FROM forum_gone", [])?;
        // Old topics, then the oldest beyond the bound.
        tx.execute(
            "INSERT OR IGNORE INTO forum_gone (id)
             SELECT id FROM forum_posts WHERE topic IN
                (SELECT topic FROM forum_posts GROUP BY topic HAVING MAX(sent_at) < ?1)",
            [limit],
        )?;
        let total: i64 = tx.query_row("SELECT COUNT(*) FROM forum_posts", [], |r| r.get(0))?;
        if total > MAX_POSTS {
            tx.execute(
                "INSERT OR IGNORE INTO forum_gone (id)
                 SELECT id FROM forum_posts ORDER BY sent_at LIMIT ?1",
                [total - MAX_POSTS],
            )?;
        }
        tx.execute_batch(
            "DELETE FROM forum_posts WHERE id IN (SELECT id FROM forum_gone);
             DELETE FROM forum_signals WHERE kind != 'block' AND target IN (SELECT id FROM forum_gone);
             DELETE FROM forum_feed WHERE kind = 'post' AND substr(key, 3) IN (SELECT id FROM forum_gone);
             DELETE FROM forum_feed WHERE kind = 'signal' AND key NOT IN
                (SELECT 's:' || author || ':' || kind || ':' || target FROM forum_signals);",
        )?;
        // Signals beyond the bound: first those of people who never wrote
        // here, then the oldest received (never by the date they carry).
        tx.execute(
            "DELETE FROM forum_signals WHERE rowid IN
                (SELECT rowid FROM forum_signals
                 ORDER BY (author IN (SELECT key FROM forum_authors)) DESC, received_at DESC
                 LIMIT -1 OFFSET ?1)",
            [MAX_SIGNALS],
        )?;
        tx.execute(
            "DELETE FROM forum_feed WHERE kind = 'signal' AND key NOT IN
                (SELECT 's:' || author || ':' || kind || ':' || target FROM forum_signals)",
            [],
        )?;
        // Lists: the oldest beyond the bound.
        tx.execute(
            "DELETE FROM forum_lists WHERE author IN
                (SELECT author FROM forum_lists ORDER BY updated_at DESC LIMIT -1 OFFSET ?1)",
            [MAX_LISTS],
        )?;
        tx.execute(
            "DELETE FROM forum_feed WHERE kind = 'list' AND substr(key, 3) NOT IN (SELECT author FROM forum_lists)",
            [],
        )?;
        tx.commit()
    }
}

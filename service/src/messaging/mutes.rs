//! Temporary mutes: a person is muted for 1 hour, 24 hours, 7 days or for
//! good, in the chat rooms, the private messages and/or the forum. Nothing
//! is sent: nobody knows, their level does not change. When the time is up,
//! everything comes back on its own.
//!
//! Rooms: their messages are not shown (but kept). Private messages: kept,
//! without notification, shown again at the end (the application does it).
//! Forum: their posts fold on this PC.

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use veldra_core::messaging::is_hex_key;

use super::store::Store;
use super::{now, Messaging};

/// People muted at most.
const MAX_MUTES: i64 = 500;
/// Longest timed mute (beyond: "for good", `until` = 0).
const MAX_FOR: u64 = 366 * 24 * 3600;

/// A muted person.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Mute {
    pub user: String,
    #[serde(default)]
    pub pseudo: String,
    /// End of the mute (0: until it is lifted).
    #[serde(default)]
    pub until: u64,
    #[serde(default)]
    pub chat: bool,
    #[serde(default)]
    pub direct: bool,
    #[serde(default)]
    pub forum: bool,
    /// When it started.
    #[serde(default)]
    pub at: u64,
}

pub(super) fn init(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS sourdines (
            user TEXT PRIMARY KEY,
            pseudo TEXT NOT NULL,
            until INTEGER NOT NULL,
            chat INTEGER NOT NULL,
            direct INTEGER NOT NULL,
            forum INTEGER NOT NULL,
            at INTEGER NOT NULL
        );",
    )
}

impl Store {
    fn mute(&self, m: &Mute, now: u64) -> rusqlite::Result<()> {
        self.db.execute(
            "DELETE FROM sourdines WHERE until != 0 AND until <= ?1",
            [now as i64],
        )?;
        self.db.execute(
            "INSERT OR REPLACE INTO sourdines (user, pseudo, until, chat, direct, forum, at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                m.user,
                m.pseudo,
                m.until as i64,
                m.chat,
                m.direct,
                m.forum,
                m.at as i64
            ],
        )?;
        self.db.execute(
            "DELETE FROM sourdines WHERE user NOT IN
                (SELECT user FROM sourdines ORDER BY at DESC LIMIT ?1)",
            [MAX_MUTES],
        )?;
        Ok(())
    }

    fn unmute(&self, user: &str) -> rusqlite::Result<()> {
        self.db
            .execute("DELETE FROM sourdines WHERE user = ?1", [user])?;
        Ok(())
    }

    fn mutes(&self, now: u64) -> rusqlite::Result<Vec<Mute>> {
        let mut stmt = self.db.prepare(
            "SELECT user, pseudo, until, chat, direct, forum, at FROM sourdines
             WHERE until = 0 OR until > ?1 ORDER BY at DESC",
        )?;
        let rows = stmt.query_map([now as i64], |r| {
            Ok(Mute {
                user: r.get(0)?,
                pseudo: r.get(1)?,
                until: r.get::<_, i64>(2)?.max(0) as u64,
                chat: r.get(3)?,
                direct: r.get(4)?,
                forum: r.get(5)?,
                at: r.get::<_, i64>(6)?.max(0) as u64,
            })
        })?;
        rows.collect()
    }
}

impl Messaging {
    /// Mutes someone (or changes their mute).
    pub fn mute(&self, mut m: Mute) -> Result<(), &'static str> {
        let now = now();
        if !is_hex_key(&m.user) {
            return Err("Personne inconnue.");
        }
        if !(m.chat || m.direct || m.forum) {
            return Err("Choisissez au moins un endroit.");
        }
        if m.until != 0 && (m.until <= now || m.until > now + MAX_FOR) {
            return Err("Durée invalide.");
        }
        m.pseudo = m
            .pseudo
            .chars()
            .filter(|c| !c.is_control())
            .take(40)
            .collect();
        m.at = now;
        self.store
            .lock()
            .map_err(|_| "Erreur interne.")?
            .mute(&m, now)
            .map_err(|_| "Erreur interne.")
    }

    pub fn unmute(&self, user: &str) -> Result<(), &'static str> {
        self.store
            .lock()
            .map_err(|_| "Erreur interne.")?
            .unmute(user)
            .map_err(|_| "Erreur interne.")
    }

    /// People muted right now.
    pub fn mutes(&self) -> Vec<Mute> {
        self.store
            .lock()
            .ok()
            .and_then(|s| s.mutes(now()).ok())
            .unwrap_or_default()
    }

    /// Keys of the people muted right now in the rooms.
    pub fn muted_in_chat(&self) -> Vec<String> {
        self.mutes()
            .into_iter()
            .filter(|m| m.chat)
            .map(|m| m.user)
            .collect()
    }

    /// Keys of the people muted right now in the forum.
    pub fn muted_in_forum(&self) -> Vec<String> {
        self.mutes()
            .into_iter()
            .filter(|m| m.forum)
            .map(|m| m.user)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mutes_end_on_their_own() {
        let store = Store::in_memory().unwrap();
        let now = 1_800_000_000;
        let m = |user: &str, until: u64| Mute {
            user: user.repeat(64),
            pseudo: "kaeso".into(),
            until,
            chat: true,
            direct: false,
            forum: true,
            at: now,
        };
        store.mute(&m("a", now + 3600), now).unwrap();
        store.mute(&m("b", 0), now).unwrap();
        store.mute(&m("c", now + 60), now).unwrap();
        assert_eq!(store.mutes(now).unwrap().len(), 3);
        let later: Vec<String> = store
            .mutes(now + 120)
            .unwrap()
            .into_iter()
            .map(|m| m.user[..1].to_owned())
            .collect();
        assert_eq!(later, vec!["a", "b"]);
        assert_eq!(store.mutes(now + 7200).unwrap().len(), 1, "for good");
        store.unmute(&"b".repeat(64)).unwrap();
        assert!(store.mutes(now + 7200).unwrap().is_empty());
    }
}

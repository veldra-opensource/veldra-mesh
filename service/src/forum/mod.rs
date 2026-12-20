//! Forum moderated without moderators (#230).
//!
//! - Topics and replies are signed by their author (`veldra_core::forum`),
//!   carry a proof of work and the sharing key of the author's PC (their
//!   Trust), and are kept in `forum.sqlite3`.
//! - Every Veldra serves what it holds (`/v1/forum?apres=N`, see `sync`) and
//!   fetches the others' every few minutes: posts, "useful" marks, reports,
//!   blocks and moderation lists spread from peer to peer. Each one checks
//!   signatures, proofs and the daily quota of the author before keeping and
//!   passing anything on.
//! - What is folded, and why, is computed on each PC (`rules`): reports
//!   weighted by Trust, the user's own filter, the moderation lists they
//!   follow. Nothing is deleted; a topic without a new post for 90 days is
//!   forgotten.
//!
//! See `local` (routes of the application) and `view` (what it shows).

pub mod journal;
pub mod local;
pub mod rules;
pub mod store;
pub mod sync;
pub mod text;
pub mod view;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use veldra_core::forum::{ModList, Post, Signal};

use rules::{daily_quota, Judge, NEW_FOR};
use store::Store;

/// Gives the catalogue Trust of sharing keys (key → rank).
pub type Ranks = Box<dyn Fn(&[String]) -> HashMap<String, String> + Send + Sync>;

/// Proof of work of a post (a second or two on a PC).
pub const WORK_BITS: u32 = if cfg!(test) {
    6
} else {
    veldra_core::forum::WORK_BITS
};

/// A post older than this is refused, even in a living topic.
const MAX_AGE: u64 = 365 * 24 * 3600;

pub fn now() -> u64 {
    crate::import::text::now()
}

/// Settings of the forum on this PC (never sent).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// "follow", "strict" or "all".
    pub community: String,
    /// Posts containing one of these words are folded here.
    pub words: Vec<String>,
    /// Fold the posts of "doubtful" and "traps" accounts.
    pub fold_doubtful: bool,
    /// Fold the posts of accounts younger than 3 days.
    pub fold_young: bool,
    /// Moderation lists followed (authors' keys).
    pub followed: Vec<String>,
    /// Links of accounts younger than 7 days: "normal" (clickable),
    /// "nolink" (plain text) or "fold".
    pub links: String,
    /// Blur posts reported as spoilers / as sensitive.
    pub blur_spoiler: bool,
    pub blur_sensitive: bool,
    /// Community setting by category ("strict" or "all"); absent: the
    /// general one.
    pub by_category: std::collections::BTreeMap<String, String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            community: "follow".into(),
            words: Vec::new(),
            fold_doubtful: true,
            fold_young: false,
            followed: Vec::new(),
            links: "nolink".into(),
            blur_spoiler: true,
            blur_sensitive: true,
            by_category: std::collections::BTreeMap::new(),
        }
    }
}

const MAX_WORDS: usize = 200;
const MAX_FOLLOWED: usize = 50;

impl Prefs {
    fn clean(mut self) -> Self {
        self.community = rules::Community::parse(&self.community).name().to_owned();
        let mut words: Vec<String> = self
            .words
            .iter()
            .map(|w| w.trim().to_lowercase())
            .filter(|w| {
                !w.is_empty() && w.chars().count() <= 60 && !w.chars().any(char::is_control)
            })
            .collect();
        words.sort();
        words.dedup();
        words.truncate(MAX_WORDS);
        self.words = words;
        self.followed
            .retain(|k| veldra_core::messaging::is_hex_key(k));
        self.followed.sort();
        self.followed.dedup();
        self.followed.truncate(MAX_FOLLOWED);
        if !["normal", "nolink", "fold"].contains(&self.links.as_str()) {
            self.links = "nolink".into();
        }
        self.by_category.retain(|c, v| {
            veldra_core::forum::CATEGORIES.contains(&c.as_str()) && (v == "strict" || v == "all")
        });
        self
    }

    /// The community setting for a topic of this category.
    pub fn community_for(&self, category: &str) -> rules::Community {
        rules::Community::parse(
            self.by_category
                .get(category)
                .map_or(self.community.as_str(), String::as_str),
        )
    }
}

/// The forum of this service, for the peers' server (set once at startup).
static SHARED: OnceLock<std::sync::Arc<Forum>> = OnceLock::new();

pub fn set_shared(forum: std::sync::Arc<Forum>) {
    let _ = SHARED.set(forum);
}

pub fn shared() -> Option<&'static std::sync::Arc<Forum>> {
    SHARED.get()
}

pub struct Forum {
    pub(crate) store: Mutex<Store>,
    ranks: OnceLock<Ranks>,
}

/// Why a post written here is refused.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Invalid,
    /// Daily quota reached: (quota, account age in days).
    Quota(u32, u64),
    /// Slow mode of the topic: minutes of the mode, minutes left.
    Slow(u32, u64),
    /// The author closed the topic.
    Closed,
    Internal,
}

impl Refusal {
    pub fn reply(&self) -> (u16, String) {
        match self {
            Refusal::Invalid => (400, "Message invalide.".into()),
            Refusal::Quota(q, days) => (
                429,
                format!(
                    "Limite atteinte : {q} messages par jour pour un compte de {days} jour(s). Réessayez demain."
                ),
            ),
            Refusal::Slow(mode, left) => (
                429,
                format!(
                    "Mode lent : une réponse toutes les {mode} minutes dans ce sujet. Réessayez dans {left} minute(s)."
                ),
            ),
            Refusal::Closed => (409, "Son auteur a fermé ce sujet.".into()),
            Refusal::Internal => (500, "Erreur interne.".into()),
        }
    }
}

impl Forum {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let store = Store::open(path)?;
        store.created(now());
        Ok(Self {
            store: Mutex::new(store),
            ranks: OnceLock::new(),
        })
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        let store = Store::in_memory().expect("in-memory database");
        store.created(now());
        Self {
            store: Mutex::new(store),
            ranks: OnceLock::new(),
        }
    }

    /// Gives the catalogue Trust (once, at startup).
    pub fn set_ranks(&self, ranks: Ranks) {
        let _ = self.ranks.set(ranks);
    }

    /// Catalogue Trust of the authors known here, by sharing key.
    fn ranks_for(&self, store: &Store, authors: &[&str]) -> HashMap<String, String> {
        let Some(ranks) = self.ranks.get() else {
            return HashMap::new();
        };
        let keys: Vec<String> = authors
            .iter()
            .filter_map(|a| store.author(a).and_then(|(_, p)| p))
            .collect();
        if keys.is_empty() {
            return HashMap::new();
        }
        ranks(&keys)
    }

    /// Ranks of every author with a sharing key (for a page with many people).
    fn all_ranks(&self, store: &Store) -> HashMap<String, String> {
        let Some(ranks) = self.ranks.get() else {
            return HashMap::new();
        };
        let keys: Vec<String> = store
            .db
            .prepare("SELECT DISTINCT publisher FROM forum_authors WHERE publisher IS NOT NULL LIMIT 2000")
            .and_then(|mut s| s.query_map([], |r| r.get(0))?.collect())
            .unwrap_or_default();
        if keys.is_empty() {
            return HashMap::new();
        }
        ranks(&keys)
    }

    pub(crate) fn judge<'a>(&self, store: &'a Store) -> Judge<'a> {
        let ranks = self.all_ranks(store);
        Judge::new(store, now(), ranks)
    }

    /// Daily quota that applies to `author`, if one more post would go over
    /// it. `first`: since when the account counts for the quota; `posts`:
    /// its posts of the last 24 hours.
    fn over_quota(
        &self,
        store: &Store,
        author: &str,
        first: u64,
        posts: u32,
    ) -> Option<(u32, u64)> {
        let ranks = self.ranks_for(store, &[author]);
        let judge = Judge::new(store, now(), ranks);
        let age = judge.now().saturating_sub(first);
        let mut level = judge.level(author).0;
        if level == "nouveau" && age >= NEW_FOR {
            level = "neutre";
        }
        let quota = daily_quota(age, level)?;
        (posts >= quota).then_some((quota, age / (24 * 3600) + 1))
    }

    /// A reply the author of its topic does not accept now: the topic is
    /// closed, or in slow mode and the same person replied too recently.
    /// Only local times count: a post carries the date its author chooses,
    /// so a closed topic takes no new reply whatever its date, and slow
    /// mode counts from when the earlier replies arrived here.
    fn reply_refused(store: &Store, post: &Post) -> Option<Refusal> {
        let topic = store.post(post.topic.as_deref()?)?;
        if topic.author == post.author {
            return None;
        }
        let now = now();
        let tools = rules::topic_tools(store, &topic, now);
        if tools.closed.is_some() {
            return Some(Refusal::Closed);
        }
        let mode = tools.slow?;
        let gap = u64::from(mode) * 60;
        let last = store
            .posts_in_topic(&topic.id, &post.author)
            .unwrap_or_default()
            .into_iter()
            .filter(|(id, _)| *id != post.id)
            .map(|(_, at)| at)
            .max()?;
        let left = (last + gap).saturating_sub(now);
        (left > 0).then(|| Refusal::Slow(mode, left.div_ceil(60).max(1)))
    }

    /// Post written on this PC: checked against the daily quota, given the
    /// sharing key of this PC and its proof of work, then kept (and so
    /// served to peers).
    pub fn post_local(
        &self,
        mut post: Post,
        share_key: Option<&veldra_core::Identity>,
    ) -> Result<Post, Refusal> {
        let now = now();
        if !post.is_signed(now) || now.saturating_sub(post.sent_at) > 3600 {
            return Err(Refusal::Invalid);
        }
        {
            let store = self.store.lock().map_err(|_| Refusal::Internal)?;
            if let Some(reply_to) = &post.topic {
                if !store.holds_post(reply_to) {
                    return Err(Refusal::Invalid);
                }
            }
            if let Some(refusal) = Self::reply_refused(&store, &post) {
                return Err(refusal);
            }
            let first = store.first_seen(&post.author).unwrap_or(now);
            let posts = store.posts_received_in_day(&post.author, now);
            if let Some((quota, days)) = self.over_quota(&store, &post.author, first, posts) {
                return Err(Refusal::Quota(quota, days));
            }
        }
        post.publisher =
            share_key.map(|k| veldra_core::messaging::PublisherLink::new(k, &post.author));
        // The proof of work, outside the lock: a second or two.
        post.do_work(WORK_BITS);
        let store = self.store.lock().map_err(|_| Refusal::Internal)?;
        store
            .add_post(&post, now, now)
            .map_err(|_| Refusal::Internal)?;
        Ok(post)
    }

    /// Post from another Veldra. True if it was kept.
    ///
    /// The age of an account, which gives weight to its reports, is always
    /// counted from when this PC first received one of its posts: the date
    /// written in a post is chosen by its author and could be set years back.
    pub fn receive_post(&self, post: &Post) -> bool {
        let now = now();
        if now.saturating_sub(post.sent_at) > MAX_AGE || !post.is_valid(now, WORK_BITS) {
            return false;
        }
        let Ok(store) = self.store.lock() else {
            return false;
        };
        if store.holds_post(&post.id) || Self::reply_refused(&store, post).is_some() {
            return false;
        }
        // The quota only. While this PC is new to the forum, it fetches the
        // history of everyone at once: there, the dates of the posts count
        // (at worst, a few more posts get in during that first week). After
        // that, only what arrives here counts.
        let known = store.first_seen(&post.author).unwrap_or(now);
        let (first, posts) = if now.saturating_sub(store.created(now)) < NEW_FOR {
            (
                known.min(post.sent_at),
                store.posts_in_day(&post.author, post.sent_at),
            )
        } else {
            (known, store.posts_received_in_day(&post.author, now))
        };
        if self
            .over_quota(&store, &post.author, first, posts)
            .is_some()
        {
            return false;
        }
        store.add_post(post, now, now).unwrap_or(false)
    }

    /// Signal written here or received. True if it changed something.
    pub fn receive_signal(&self, signal: &Signal) -> bool {
        signal.is_valid(now())
            && self
                .store
                .lock()
                .is_ok_and(|s| s.add_signal(signal, now()).unwrap_or(false))
    }

    /// Moderation list written here or received.
    pub fn receive_list(&self, list: &ModList) -> bool {
        list.is_valid(now())
            && self
                .store
                .lock()
                .is_ok_and(|s| s.add_list(list).unwrap_or(false))
    }

    pub fn prefs(&self) -> Prefs {
        self.store
            .lock()
            .ok()
            .and_then(|s| s.local_get("prefs"))
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default()
    }

    pub fn set_prefs(&self, prefs: Prefs) -> Prefs {
        let prefs = prefs.clean();
        if let Ok(s) = self.store.lock() {
            let _ = s.local_set("prefs", &serde_json::to_string(&prefs).unwrap_or_default());
        }
        prefs
    }

    pub fn tidy(&self) {
        if let Ok(s) = self.store.lock() {
            if let Err(e) = s.tidy(now()) {
                eprintln!("forum: tidy: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veldra_core::forum::{Draft, BLOCK, REPORT, USEFUL};
    use veldra_core::Identity;

    fn draft_topic(n: u32) -> Draft {
        Draft {
            category: "help".into(),
            title: format!("Question {n}"),
            text: format!("Texte numéro {n}"),
            ..Draft::default()
        }
    }

    #[test]
    fn local_posts_get_their_proof_and_quota() {
        let forum = Forum::in_memory();
        let alice = Identity::generate();
        let share = Identity::generate();
        for n in 0..5 {
            let p = Post::new(&alice, "alice", draft_topic(n), now()).unwrap();
            let kept = forum.post_local(p, Some(&share)).unwrap();
            assert!(kept.is_valid(now(), WORK_BITS));
            assert_eq!(kept.publisher.as_ref().unwrap().key, share.public_key_hex());
        }
        // A new account: 5 a day.
        let p = Post::new(&alice, "alice", draft_topic(9), now()).unwrap();
        assert_eq!(forum.post_local(p, None), Err(Refusal::Quota(5, 1)));
        // A reply to an unknown topic: refused.
        let bob = Identity::generate();
        let r = Post::new(
            &bob,
            "bob",
            Draft {
                topic: Some("ef".repeat(16)),
                text: "?".into(),
                ..Draft::default()
            },
            now(),
        )
        .unwrap();
        assert_eq!(forum.post_local(r, None), Err(Refusal::Invalid));
    }

    #[test]
    fn received_posts_are_checked() {
        let forum = Forum::in_memory();
        let alice = Identity::generate();
        let mut p = Post::new(&alice, "alice", draft_topic(1), now()).unwrap();
        // With the tests' few bits, nonce 0 passes once in 64: make sure it
        // does not.
        while p.has_work(WORK_BITS) {
            p.nonce += 1;
        }
        assert!(!forum.receive_post(&p), "no proof of work");
        p.do_work(WORK_BITS);
        assert!(forum.receive_post(&p));
        assert!(!forum.receive_post(&p), "already there");
        // Spam over the quota of a new account is not kept (nor passed on).
        let mut kept = 1;
        for n in 2..10 {
            let mut q = Post::new(&alice, "alice", draft_topic(n), now()).unwrap();
            q.do_work(WORK_BITS);
            kept += u32::from(forum.receive_post(&q));
        }
        assert_eq!(kept, 5);
        // Signals: the newest wins.
        let bob = Identity::generate();
        let on = Signal::new(&bob, REPORT, &p.id, "spam", true, now() - 10).unwrap();
        let off = Signal::new(&bob, REPORT, &p.id, "spam", false, now()).unwrap();
        assert!(forum.receive_signal(&on));
        assert!(forum.receive_signal(&off));
        assert!(
            !forum.receive_signal(&on),
            "an older signal does not come back"
        );
        let store = forum.store.lock().unwrap();
        assert!(store.signals_on(REPORT, &p.id).unwrap().is_empty());
    }

    #[test]
    fn a_post_dated_back_does_not_age_its_account() {
        let forum = Forum::in_memory();
        // This PC has followed the forum for a while.
        forum
            .store
            .lock()
            .unwrap()
            .local_set("created", &(now() - 30 * 24 * 3600).to_string())
            .unwrap();
        let mallory = Identity::generate();
        let mut p =
            Post::new(&mallory, "mallory", draft_topic(1), now() - 200 * 24 * 3600).unwrap();
        p.do_work(WORK_BITS);
        assert!(forum.receive_post(&p));
        let store = forum.store.lock().unwrap();
        let judge = forum.judge(&store);
        assert!(judge.age(&mallory.public_key_hex()) < 60);
        assert_eq!(judge.level(&mallory.public_key_hex()).0, "nouveau");
    }

    #[test]
    fn posts_dated_on_other_days_still_meet_the_quota() {
        let forum = Forum::in_memory();
        forum
            .store
            .lock()
            .unwrap()
            .local_set("created", &(now() - 30 * 24 * 3600).to_string())
            .unwrap();
        let mallory = Identity::generate();
        let mut kept = 0;
        for n in 0..10u64 {
            let at = now() - n * 2 * 24 * 3600;
            let mut p = Post::new(&mallory, "mallory", draft_topic(n as u32), at).unwrap();
            p.do_work(WORK_BITS);
            kept += u32::from(forum.receive_post(&p));
        }
        assert_eq!(kept, 5);
    }

    #[test]
    fn signals_that_say_nothing_or_flood_are_refused() {
        let forum = Forum::in_memory();
        let alice = Identity::generate();
        let mut p = Post::new(&alice, "alice", draft_topic(1), now()).unwrap();
        p.do_work(WORK_BITS);
        assert!(forum.receive_post(&p));
        let bob = Identity::generate();
        // Withdrawing what was never said: nothing to store or pass on.
        let off = Signal::new(&bob, BLOCK, &alice.public_key_hex(), "", false, now()).unwrap();
        assert!(!forum.receive_signal(&off));
        // On a post or a person unknown here.
        let unknown = "ab".repeat(16);
        assert!(!forum
            .receive_signal(&Signal::new(&bob, REPORT, &unknown, "spam", true, now()).unwrap()));
        let stranger = Identity::generate().public_key_hex();
        assert!(
            !forum.receive_signal(&Signal::new(&bob, BLOCK, &stranger, "", true, now()).unwrap())
        );
        // A known target: kept.
        assert!(forum.receive_signal(
            &Signal::new(&bob, BLOCK, &alice.public_key_hex(), "", true, now()).unwrap()
        ));
        let store = forum.store.lock().unwrap();
        let feed = store.feed_since(0, 100).unwrap();
        assert_eq!(feed.len(), 2, "the post and the one block");
    }

    #[test]
    fn one_author_cannot_hold_more_than_its_share_of_signals() {
        let store = Store::in_memory().unwrap();
        let alice = Identity::generate();
        let flood = Identity::generate();
        let mut ids = Vec::new();
        for n in 0..(store::MAX_SIGNALS_PER_AUTHOR + 1) {
            let mut p = Post::new(&alice, "alice", draft_topic(n as u32), now()).unwrap();
            p.do_work(WORK_BITS);
            store.add_post(&p, now(), now()).unwrap();
            ids.push(p.id);
        }
        let mut kept = 0;
        for id in &ids {
            let s = Signal::new(&flood, USEFUL, id, "", true, now()).unwrap();
            kept += i64::from(store.add_signal(&s, now()).unwrap());
        }
        assert_eq!(kept, store::MAX_SIGNALS_PER_AUTHOR);
    }

    #[test]
    fn slow_mode_and_closed_topics_refuse_replies() {
        use veldra_core::forum::{CLOSED, SLOW};
        let forum = Forum::in_memory();
        let (lucie, kaeso) = (Identity::generate(), Identity::generate());
        let t = forum
            .post_local(
                Post::new(&lucie, "lucie", draft_topic(1), now()).unwrap(),
                None,
            )
            .unwrap();
        let reply_at = |who: &Identity, n: u32, at: u64| {
            let d = Draft {
                topic: Some(t.id.clone()),
                text: format!("Réponse {n}"),
                ..Draft::default()
            };
            forum.post_local(Post::new(who, "kaeso", d, at).unwrap(), None)
        };
        let reply = |who: &Identity, n: u32| reply_at(who, n, now());
        assert!(reply(&kaeso, 1).is_ok());
        assert!(reply(&kaeso, 2).is_ok(), "no slow mode yet");
        let slow = Signal::new(&lucie, SLOW, &t.id, "10", true, now()).unwrap();
        assert!(forum.receive_signal(&slow));
        assert_eq!(reply(&kaeso, 3), Err(Refusal::Slow(10, 10)));
        // The date a post carries is chosen by its author: an older one
        // does not get round slow mode.
        assert_eq!(
            reply_at(&kaeso, 31, now() - 3600),
            Err(Refusal::Slow(10, 10))
        );
        assert!(reply(&lucie, 4).is_ok(), "not for the author of the topic");
        let closed = Signal::new(&lucie, CLOSED, &t.id, "", true, now()).unwrap();
        assert!(forum.receive_signal(&closed));
        assert_eq!(reply(&Identity::generate(), 5), Err(Refusal::Closed));
        assert_eq!(
            reply_at(&Identity::generate(), 51, now() - 3600),
            Err(Refusal::Closed),
            "a reply dated before the closing is refused too"
        );
        // Reopened.
        let open = Signal::new(&lucie, CLOSED, &t.id, "", false, now() + 1).unwrap();
        assert!(forum.receive_signal(&open));
        assert!(reply(&Identity::generate(), 6).is_ok());
    }

    #[test]
    fn prefs_are_cleaned() {
        let forum = Forum::in_memory();
        assert!(forum.prefs().fold_doubtful);
        let p = forum.set_prefs(Prefs {
            community: "nimporte".into(),
            words: vec![" Telegram ".into(), "telegram".into(), "".into()],
            followed: vec!["zz".into()],
            ..Prefs::default()
        });
        assert_eq!(p.community, "follow");
        assert_eq!(p.links, "nolink");
        assert_eq!(p.words, vec!["telegram".to_owned()]);
        let p = forum.set_prefs(Prefs {
            links: "fold".into(),
            by_category: [("talk", "strict"), ("films", "all"), ("help", "follow")]
                .into_iter()
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
                .collect(),
            ..Prefs::default()
        });
        assert_eq!(p.links, "fold");
        assert_eq!(p.by_category.len(), 1);
        assert_eq!(p.community_for("talk"), rules::Community::Strict);
        assert_eq!(p.community_for("help"), rules::Community::Follow);
        assert!(p.followed.is_empty());
        assert_eq!(forum.prefs(), p);
        // Settings saved by the first version still read.
        let old: Prefs = serde_json::from_str(r#"{"community":"strict","words":[]}"#).unwrap();
        assert!(old.blur_spoiler && old.links == "nolink");
    }
}

//! Rules of the forum, computed the same way on every Veldra, without a
//! moderator:
//!
//! - **Level** of an author: their Trust in the catalogue (from the reviews on
//!   their listings, through the sharing key their posts carry) when it says
//!   something; otherwise "new" for seven days, then "fair". The automatic
//!   anti-spam lowers it by notches (see [`Judge::penalty`]).
//! - **Weight** of a report: 0.25 (new), 1 (fair), 1.5 (reliable), 2 (very
//!   reliable), 0 (doubtful, traps).
//! - A post **folds for everyone** once at least 3 people reported it and
//!   their weights reach 3 (2 and 2 for the "stricter" setting). Its author
//!   does not vote. Nothing is deleted: anyone can show it.
//! - **Daily quota** by account age: 5 posts (days 1-2), 10 (days 3-4), 20
//!   (days 5-7), then unlimited; reliable accounts are unlimited, doubtful
//!   ones fall back to 5.
//! - "Useful" counts for nothing here: it is only a thank-you.
//! - **"Acceptable"** votes hold a fold back: the reports must weigh more
//!   than them, and "acceptable" votes weighing 4 unfold a post (after an
//!   appeal of its author, for instance). Reporters who are often overturned
//!   that way lose weight for 30 days (× 0.5, then × 0).
//! - Reports that do not fold: a spoiler or sensitive post is **blurred**,
//!   an off-topic reply goes to the bottom, a duplicate topic is folded
//!   under the original, a topic in the wrong category moves. Same
//!   thresholds.
//! - The author of a topic has tools in it (see [`TopicTools`]): the
//!   solution, slow mode, closing, folding a reply.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use veldra_core::forum::{
    Post, APPEAL, AUTHOR_FOLD, BLOCK, CLOSED, OK, REASONS, REPORT, SLOW, SOLVED, USEFUL,
};

use super::store::Store;

const DAY: u64 = 24 * 3600;
/// Penalties only look at the last 30 days: they fade on their own.
pub const PENALTY_WINDOW: u64 = 30 * DAY;
/// An account is "new" for this long.
pub const NEW_FOR: u64 = 7 * DAY;
/// "Acceptable" votes weighing this much unfold a post.
pub const OVERTURN: f64 = 4.0;

/// Levels, lowest first (wire names of the catalogue's Trust).
const LADDER: [&str; 5] = ["pieges", "douteux", "neutre", "fiable", "tres_fiable"];

pub fn weight(level: &str) -> f64 {
    match level {
        "tres_fiable" => 2.0,
        "fiable" => 1.5,
        "neutre" => 1.0,
        "nouveau" => 0.25,
        _ => 0.0,
    }
}

/// Posts allowed per day for an account of `age` seconds at `level`
/// (`None`: unlimited).
pub fn daily_quota(age: u64, level: &str) -> Option<u32> {
    match level {
        "douteux" | "pieges" => Some(5),
        "fiable" | "tres_fiable" => None,
        _ if age < 2 * DAY => Some(5),
        _ if age < 4 * DAY => Some(10),
        _ if age < 7 * DAY => Some(20),
        _ => None,
    }
}

/// What the community setting of this PC asks before folding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Community {
    Follow,
    Strict,
    ShowAll,
}

impl Community {
    pub fn parse(v: &str) -> Self {
        match v {
            "strict" => Self::Strict,
            "all" => Self::ShowAll,
            _ => Self::Follow,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Follow => "follow",
            Self::Strict => "strict",
            Self::ShowAll => "all",
        }
    }

    pub fn needs(self) -> (usize, f64) {
        match self {
            Self::Strict => (2, 2.0),
            _ => (3, 3.0),
        }
    }
}

/// Reports on a post, once weighed.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Reports {
    /// Reports that fold (spam, abuse, scam, illegal).
    pub people: usize,
    pub weight: f64,
    /// Reason → count (every reason).
    pub reasons: Vec<(String, usize)>,
    pub folded: bool,
    /// "Acceptable" votes (reporters and the author left out).
    pub ok_people: usize,
    pub ok_weight: f64,
    /// The author's appeal, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appeal: Option<String>,
    /// Enough reports to fold, but unfolded by "acceptable" votes.
    pub restored: bool,
    /// "spoiler" or "sensitive": blurred.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<String>,
    /// Off topic: at the bottom of its topic.
    pub offtopic: bool,
    /// Duplicate of this topic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
    /// Belongs in this category.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    /// Every pile: "fold", "spoiler", "duplicate:…"… → (people, weight).
    #[serde(skip)]
    pub piles: Vec<(String, usize, f64)>,
}

impl Reports {
    /// Something the community decided shows on this post.
    pub fn applied(&self) -> bool {
        self.folded
            || self.blur.is_some()
            || self.offtopic
            || self.duplicate_of.is_some()
            || self.category.is_some()
    }

    /// People and weight of a pile.
    pub fn pile(&self, name: &str) -> (usize, f64) {
        self.piles
            .iter()
            .find(|(k, _, _)| k == name)
            .map_or((0, 0.0), |(_, p, w)| (*p, *w))
    }
}

/// Reports of one kind on a post: people and weight.
#[derive(Debug, Clone, Copy, Default)]
struct Pile {
    people: usize,
    weight: f64,
}

impl Pile {
    fn add(&mut self, w: f64) {
        if w > 0.0 {
            self.people += 1;
            self.weight += w;
        }
    }
}

/// Raw tally of the signals on a post (before the setting of this PC).
#[derive(Debug, Clone, Default)]
struct Tally {
    /// "fold", "spoiler", "sensitive", "offtopic", "duplicate:…", "category:…".
    piles: HashMap<String, Pile>,
    reasons: Vec<(String, usize)>,
    ok: Pile,
    appeal: Option<String>,
}

/// What the author of a topic did in it.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct TopicTools {
    /// The reply marked as the solution.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solved: Option<String>,
    /// Slow mode: minutes between two replies of one person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slow: Option<u32>,
    /// Closed since then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed: Option<u64>,
    /// Replies the author folded: id → reason (empty when the author lost
    /// that power).
    #[serde(skip)]
    pub folds: HashMap<String, String>,
    /// The author folded too many replies others found useful: their folds
    /// count for nothing for 30 days.
    pub folds_ignored: bool,
}

/// Active signal of `who` of a kind on a target: (reason, time).
fn signal_of(store: &Store, kind: &str, target: &str, who: &str) -> Option<(String, u64)> {
    store
        .signals_on(kind, target)
        .unwrap_or_default()
        .into_iter()
        .filter(|(by, _, _)| by == who)
        .map(|(_, reason, at)| (reason, at))
        .next_back()
}

/// The tools of the author of `topic`, read from their signals.
pub fn topic_tools(store: &Store, topic: &Post, now: u64) -> TopicTools {
    let author = &topic.author;
    let in_topic = |id: &str| {
        store
            .post(id)
            .filter(|p| p.topic.as_deref() == Some(topic.id.as_str()) && p.author != *author)
    };
    let mut tools = TopicTools {
        solved: store
            .signals_by(author, SOLVED)
            .unwrap_or_default()
            .into_iter()
            .find(|(id, _, _)| in_topic(id).is_some())
            .map(|(id, _, _)| id),
        slow: signal_of(store, SLOW, &topic.id, author).and_then(|(m, _)| m.parse().ok()),
        closed: signal_of(store, CLOSED, &topic.id, author).map(|(_, at)| at),
        ..TopicTools::default()
    };
    let since = now.saturating_sub(PENALTY_WINDOW);
    let folds = store.signals_by(author, AUTHOR_FOLD).unwrap_or_default();
    // Guard: replies that at least 2 others found useful, folded 3 times.
    let good = folds
        .iter()
        .filter(|(_, _, at)| *at >= since)
        .filter(|(id, _, _)| {
            store
                .signals_on(USEFUL, id)
                .unwrap_or_default()
                .iter()
                .filter(|(by, _, _)| by != author)
                .count()
                >= 2
        })
        .count();
    tools.folds_ignored = good >= 3;
    tools.folds = folds
        .into_iter()
        .filter(|(id, _, _)| in_topic(id).is_some())
        .map(|(id, reason, _)| (id, reason))
        .collect();
    tools
}

/// Why an author's level went down.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Penalty {
    pub notches: u32,
    pub junk: bool,
    pub burst: bool,
    pub masked_topics: bool,
    pub blocked: bool,
}

/// Computes levels and folds for one request (results kept meanwhile).
pub struct Judge<'a> {
    store: &'a Store,
    now: u64,
    /// Catalogue Trust of sharing keys (`rank` of `catalogue::reputation`).
    publisher_ranks: HashMap<String, String>,
    base: RefCell<HashMap<String, &'static str>>,
    levels: RefCell<HashMap<String, (&'static str, Penalty)>>,
    folded: RefCell<HashMap<String, bool>>,
    tallies: RefCell<HashMap<String, Tally>>,
    accuracy: RefCell<HashMap<String, f64>>,
}

impl<'a> Judge<'a> {
    pub fn new(store: &'a Store, now: u64, publisher_ranks: HashMap<String, String>) -> Self {
        Self {
            store,
            now,
            publisher_ranks,
            base: RefCell::default(),
            levels: RefCell::default(),
            folded: RefCell::default(),
            tallies: RefCell::default(),
            accuracy: RefCell::default(),
        }
    }

    pub fn now(&self) -> u64 {
        self.now
    }

    pub fn store(&self) -> &'a Store {
        self.store
    }

    /// Age of an account, as seen from this PC.
    pub fn age(&self, author: &str) -> u64 {
        self.store
            .first_seen(author)
            .map(|at| self.now.saturating_sub(at))
            .unwrap_or(0)
    }

    /// Level before the penalty for masked topics (which itself depends on
    /// the reporters' levels).
    fn base_level(&self, author: &str) -> &'static str {
        if let Some(l) = self.base.borrow().get(author) {
            return l;
        }
        let from_catalogue = self
            .store
            .author(author)
            .and_then(|(_, publisher)| publisher)
            .and_then(|p| self.publisher_ranks.get(&p).cloned())
            .and_then(|rank| LADDER.iter().find(|l| **l == rank).copied());
        let start = from_catalogue.unwrap_or(if self.age(author) >= NEW_FOR {
            "neutre"
        } else {
            "nouveau"
        });
        let p = self.penalty_without_masks(author);
        let level = lower(start, p.notches);
        self.base.borrow_mut().insert(author.to_owned(), level);
        level
    }

    /// Penalties that need no fold: noise and copies, bursts of topics,
    /// blocked by many.
    fn penalty_without_masks(&self, author: &str) -> Penalty {
        let since = self.now.saturating_sub(PENALTY_WINDOW);
        let posts = self.store.author_posts(author, since).unwrap_or_default();
        let mut p = Penalty::default();
        // Posts that mean nothing, or the same text again and again.
        let mut copies: HashMap<&str, usize> = HashMap::new();
        for post in posts.iter().filter(|p| p.text_key.len() >= 8) {
            *copies.entry(post.text_key.as_str()).or_default() += 1;
        }
        let junk = posts.iter().filter(|p| p.junk).count()
            + copies.values().map(|n| n.saturating_sub(2)).sum::<usize>();
        if junk >= 3 {
            p.junk = true;
            p.notches += 1;
        }
        // More than 5 topics within an hour.
        let topics: Vec<u64> = posts
            .iter()
            .filter(|p| p.is_topic)
            .map(|p| p.sent_at)
            .collect();
        if topics
            .iter()
            .enumerate()
            .any(|(i, t)| topics[i..].iter().take_while(|u| **u < t + 3600).count() > 5)
        {
            p.burst = true;
            p.notches += 1;
        }
        // Blocked by at least 5 people whose account is not new.
        let blockers = self
            .store
            .signals_on(BLOCK, author)
            .unwrap_or_default()
            .into_iter()
            .filter(|(by, _, at)| *at >= since && self.age(by) >= NEW_FOR)
            .count();
        if blockers >= 5 {
            p.blocked = true;
            p.notches += 1;
        }
        p
    }

    /// Level of an author and why it went down.
    pub fn level(&self, author: &str) -> (&'static str, Penalty) {
        if let Some(l) = self.levels.borrow().get(author) {
            return l.clone();
        }
        let base = self.base_level(author);
        let mut p = self.penalty_without_masks(author);
        // Topics mostly folded by the community: at least 3 and more than half.
        let since = self.now.saturating_sub(PENALTY_WINDOW);
        let topics: Vec<String> = self
            .store
            .author_posts(author, since)
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.is_topic)
            .map(|p| p.id)
            .collect();
        let folded = topics
            .iter()
            .filter(|t| self.reports(t, author, Community::Follow).folded)
            .count()
            + self.lost_appeals(author, since);
        let level = if folded >= 3 && folded * 2 > topics.len() {
            p.masked_topics = true;
            p.notches += 2;
            lower(base, 2)
        } else {
            base
        };
        self.levels
            .borrow_mut()
            .insert(author.to_owned(), (level, p.clone()));
        (level, p)
    }

    /// Appeals of `author` since `since` that the community did not follow:
    /// each counts as one more folded post.
    fn lost_appeals(&self, author: &str, since: u64) -> usize {
        self.store
            .signals_by(author, APPEAL)
            .unwrap_or_default()
            .into_iter()
            .filter(|(target, _, at)| *at >= since && self.folded(target, author))
            .count()
    }

    /// Weight of a person's reports: their level, lowered when the
    /// community often overturned them in the last 30 days.
    pub fn report_weight(&self, by: &str) -> f64 {
        weight(self.base_level(by)) * self.accuracy(by)
    }

    /// × 1, × 0.5 (3 overturned reports and more than half) or × 0 (5 and
    /// more than two thirds).
    pub fn accuracy(&self, by: &str) -> f64 {
        if let Some(a) = self.accuracy.borrow().get(by) {
            return *a;
        }
        let (total, overturned) = self.track_record(by);
        let a = if overturned >= 5 && overturned * 3 > total * 2 {
            0.0
        } else if overturned >= 3 && overturned * 2 > total {
            0.5
        } else {
            1.0
        };
        self.accuracy.borrow_mut().insert(by.to_owned(), a);
        a
    }

    /// Folding reports of a person in the last 30 days, and how many of
    /// them "acceptable" votes overturned.
    fn track_record(&self, by: &str) -> (usize, usize) {
        let since = self.now.saturating_sub(PENALTY_WINDOW);
        let mine: Vec<String> = self
            .store
            .signals_by(by, REPORT)
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, reason, at)| *at >= since && REASONS.contains(&reason.as_str()))
            .map(|(target, _, _)| target)
            .collect();
        let overturned = mine
            .iter()
            .filter(|t| self.ok_pile(t).weight >= OVERTURN - 1e-9)
            .count();
        (mine.len(), overturned)
    }

    /// "Acceptable" votes on a post: neither its author nor its reporters.
    fn ok_pile(&self, post: &str) -> Pile {
        let author = self.store.post(post).map(|p| p.author).unwrap_or_default();
        let reporters: HashSet<String> = self
            .store
            .signals_on(REPORT, post)
            .unwrap_or_default()
            .into_iter()
            .map(|(by, _, _)| by)
            .collect();
        let mut pile = Pile::default();
        for (by, _, _) in self.store.signals_on(OK, post).unwrap_or_default() {
            if by != author && !reporters.contains(&by) {
                pile.add(weight(self.base_level(&by)));
            }
        }
        pile
    }

    fn tally(&self, post: &str, author: &str) -> Tally {
        if let Some(t) = self.tallies.borrow().get(post) {
            return t.clone();
        }
        let mut seen = HashSet::new();
        let mut out = Tally::default();
        let mut reasons: HashMap<String, usize> = HashMap::new();
        for (by, reason, _) in self.store.signals_on(REPORT, post).unwrap_or_default() {
            if by == author || !seen.insert(by.clone()) {
                continue;
            }
            *reasons.entry(reason.clone()).or_default() += 1;
            let pile = if REASONS.contains(&reason.as_str()) {
                "fold".to_owned()
            } else {
                reason
            };
            out.piles
                .entry(pile)
                .or_default()
                .add(self.report_weight(&by));
        }
        let mut reasons: Vec<(String, usize)> = reasons.into_iter().collect();
        reasons.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out.reasons = reasons;
        out.ok = self.ok_pile(post);
        out.appeal = signal_of(self.store, APPEAL, post, author).map(|(text, _)| text);
        self.tallies
            .borrow_mut()
            .insert(post.to_owned(), out.clone());
        out
    }

    /// Reports on a post of `author`, weighed with the reporters' levels.
    pub fn reports(&self, post: &str, author: &str, community: Community) -> Reports {
        let tally = self.tally(post, author);
        let (people, weight) = community.needs();
        let enough = |p: &Pile| p.people >= people && p.weight >= weight - 1e-9;
        let held = tally.ok.weight >= OVERTURN - 1e-9;
        let applies = |p: &Pile| {
            community != Community::ShowAll && enough(p) && p.weight > tally.ok.weight && !held
        };
        let fold = tally.piles.get("fold").copied().unwrap_or_default();
        // The heaviest pile of a family that applies.
        let best = |prefix: &str| {
            tally
                .piles
                .iter()
                .filter(|(k, p)| k.starts_with(prefix) && applies(p))
                .max_by(|a, b| a.1.weight.total_cmp(&b.1.weight).then_with(|| b.0.cmp(a.0)))
                .map(|(k, _)| k[prefix.len()..].to_owned())
        };
        let blur = ["spoiler", "sensitive"]
            .into_iter()
            .filter_map(|k| {
                tally
                    .piles
                    .get(k)
                    .filter(|p| applies(p))
                    .map(|p| (k, p.weight))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(k, _)| k.to_owned());
        Reports {
            people: fold.people,
            weight: fold.weight,
            reasons: tally.reasons.clone(),
            folded: applies(&fold),
            ok_people: tally.ok.people,
            ok_weight: tally.ok.weight,
            appeal: tally.appeal.clone(),
            restored: community != Community::ShowAll && enough(&fold) && held,
            blur,
            offtopic: tally.piles.get("offtopic").is_some_and(applies),
            duplicate_of: best(veldra_core::forum::DUPLICATE).filter(|d| d != post),
            category: best(veldra_core::forum::CATEGORY),
            piles: tally
                .piles
                .iter()
                .map(|(k, p)| (k.clone(), p.people, p.weight))
                .collect(),
        }
    }

    /// Folded for everyone by the community (memoized, "follow" setting).
    pub fn folded(&self, post: &str, author: &str) -> bool {
        if let Some(f) = self.folded.borrow().get(post) {
            return *f;
        }
        let f = self.reports(post, author, Community::Follow).folded;
        self.folded.borrow_mut().insert(post.to_owned(), f);
        f
    }

    /// Posts left today and the daily quota of an author (`None`: unlimited).
    pub fn quota(&self, author: &str) -> (u32, Option<u32>) {
        let (level, _) = self.level(author);
        let quota = daily_quota(self.age(author), level);
        (self.store.posts_in_day(author, self.now), quota)
    }
}

fn lower(level: &'static str, notches: u32) -> &'static str {
    if notches == 0 {
        return level;
    }
    let from = match level {
        // A new account that misbehaves becomes doubtful at once.
        "nouveau" => 2,
        l => LADDER.iter().position(|x| *x == l).unwrap_or(2),
    };
    LADDER[from.saturating_sub(notches as usize)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use veldra_core::forum::{Draft, Post, Signal};
    use veldra_core::Identity;

    const NOW: u64 = 1_800_000_000;

    fn post(store: &Store, id: &Identity, title: Option<&str>, text: &str, at: u64) -> Post {
        let draft = match title {
            Some(t) => Draft {
                category: "help".into(),
                title: t.into(),
                text: text.into(),
                ..Draft::default()
            },
            None => Draft {
                topic: Some("ab".repeat(16)),
                text: text.into(),
                ..Draft::default()
            },
        };
        let mut p = Post::new(id, "someone", draft, at).unwrap();
        p.do_work(crate::forum::WORK_BITS);
        store.add_post(&p, at, at).unwrap();
        p
    }

    fn aged(store: &Store, id: &Identity) {
        post(
            store,
            id,
            None,
            "Bonjour à tous, content d'être là",
            NOW - 20 * DAY,
        );
    }

    fn report(store: &Store, by: &Identity, target: &str) {
        store
            .add_signal(
                &Signal::new(by, REPORT, target, "spam", true, NOW).unwrap(),
                NOW,
            )
            .unwrap();
    }

    #[test]
    fn quotas_by_age() {
        assert_eq!(daily_quota(0, "nouveau"), Some(5));
        assert_eq!(daily_quota(3 * DAY, "nouveau"), Some(10));
        assert_eq!(daily_quota(5 * DAY, "nouveau"), Some(20));
        assert_eq!(daily_quota(8 * DAY, "neutre"), None);
        assert_eq!(daily_quota(0, "fiable"), None);
        assert_eq!(daily_quota(100 * DAY, "douteux"), Some(5));
    }

    #[test]
    fn three_weighted_reports_fold_a_post() {
        let store = Store::in_memory().unwrap();
        let author = Identity::generate();
        let t = post(&store, &author, Some("Promo"), "Achetez ici", NOW);
        let old: Vec<Identity> = (0..3).map(|_| Identity::generate()).collect();
        for o in &old {
            aged(&store, o);
        }
        // Two fair people: not enough.
        report(&store, &old[0], &t.id);
        report(&store, &old[1], &t.id);
        let judge = Judge::new(&store, NOW, HashMap::new());
        assert!(!judge.reports(&t.id, &t.author, Community::Follow).folded);
        assert!(judge.reports(&t.id, &t.author, Community::Strict).folded);
        // Ten new accounts weigh 2.5: still not enough with two fair ones? 2 + 2.5 ≥ 3.
        report(&store, &old[2], &t.id);
        let judge = Judge::new(&store, NOW, HashMap::new());
        let r = judge.reports(&t.id, &t.author, Community::Follow);
        assert!(r.folded);
        assert_eq!(r.people, 3);
        assert!(!judge.reports(&t.id, &t.author, Community::ShowAll).folded);
        // The author's own report does not count.
        let store2 = Store::in_memory().unwrap();
        let t2 = post(&store2, &author, Some("x"), "Achetez", NOW);
        aged(&store2, &author);
        report(&store2, &author, &t2.id);
        assert_eq!(
            Judge::new(&store2, NOW, HashMap::new())
                .reports(&t2.id, &t2.author, Community::Follow)
                .people,
            0
        );
    }

    #[test]
    fn fake_accounts_weigh_little() {
        let store = Store::in_memory().unwrap();
        let author = Identity::generate();
        let t = post(&store, &author, Some("Avis"), "Bon film", NOW);
        for _ in 0..10 {
            let fake = Identity::generate();
            post(&store, &fake, None, "Salut tout le monde", NOW);
            report(&store, &fake, &t.id);
        }
        let judge = Judge::new(&store, NOW, HashMap::new());
        let r = judge.reports(&t.id, &t.author, Community::Follow);
        assert_eq!(r.people, 10);
        assert!((r.weight - 2.5).abs() < 1e-9);
        assert!(!r.folded);
    }

    #[test]
    fn catalogue_trust_and_age() {
        let store = Store::in_memory().unwrap();
        let (young, old) = (Identity::generate(), Identity::generate());
        post(&store, &young, None, "Bonjour à tous", NOW);
        aged(&store, &old);
        let judge = Judge::new(&store, NOW, HashMap::new());
        assert_eq!(judge.level(&young.public_key_hex()).0, "nouveau");
        assert_eq!(judge.level(&old.public_key_hex()).0, "neutre");
        assert_eq!(judge.quota(&young.public_key_hex()), (1, Some(5)));
        assert_eq!(judge.quota(&old.public_key_hex()).1, None);
    }

    #[test]
    fn spam_lowers_the_level() {
        let store = Store::in_memory().unwrap();
        let spammer = Identity::generate();
        aged(&store, &spammer);
        for n in 0..7 {
            post(
                &store,
                &spammer,
                Some(&format!("Promo {n}")),
                "Gagnez de l'argent facilement chez nous",
                NOW - 600 + n,
            );
        }
        let judge = Judge::new(&store, NOW, HashMap::new());
        let (level, p) = judge.level(&spammer.public_key_hex());
        assert!(p.burst && p.junk, "{p:?}");
        assert_eq!(level, "pieges");
        assert_eq!(judge.quota(&spammer.public_key_hex()).1, Some(5));
    }

    #[test]
    fn blocked_by_many() {
        let store = Store::in_memory().unwrap();
        let target = Identity::generate();
        aged(&store, &target);
        for _ in 0..5 {
            let b = Identity::generate();
            aged(&store, &b);
            store
                .add_signal(
                    &Signal::new(&b, BLOCK, &target.public_key_hex(), "", true, NOW).unwrap(),
                    NOW,
                )
                .unwrap();
        }
        let (level, p) = Judge::new(&store, NOW, HashMap::new()).level(&target.public_key_hex());
        assert!(p.blocked);
        assert_eq!(level, "douteux");
    }

    #[test]
    fn masked_topics_lower_the_level() {
        let store = Store::in_memory().unwrap();
        let author = Identity::generate();
        aged(&store, &author);
        let reporters: Vec<Identity> = (0..3).map(|_| Identity::generate()).collect();
        for r in &reporters {
            aged(&store, r);
        }
        for n in 0..3 {
            let t = post(
                &store,
                &author,
                Some(&format!("Sujet numéro {n}")),
                &format!("Texte différent {n}"),
                NOW - 7200 * n,
            );
            for r in &reporters {
                report(&store, r, &t.id);
            }
        }
        let mut ranks = HashMap::new();
        ranks.insert("x".to_owned(), "fiable".to_owned());
        let (level, p) = Judge::new(&store, NOW, ranks).level(&author.public_key_hex());
        assert!(p.masked_topics);
        assert_eq!(level, "pieges");
    }
}

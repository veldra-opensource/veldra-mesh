//! What the application shows: topics and posts with their author's level,
//! their "useful" marks, their reports and, when they are folded here, why.
//! Folded topics and posts go to the bottom, in a group of their own.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use veldra_core::forum::{ModList, Post, OK, REASONS, REPORT, USEFUL};

use super::rules::{topic_tools, Judge, Reports, TopicTools, NEW_FOR};
use super::store::Store;
use super::Prefs;

/// Topics shown at most.
const MAX_TOPICS: usize = 300;
/// "Young" account for the filter of this PC.
const YOUNG: u64 = 3 * 24 * 3600;

/// Why something is folded on this PC.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Fold {
    /// "community", "list", "author" (of the topic) or "filter".
    pub by: &'static str,
    /// Community: main reason of the reports, or "duplicate". List: its
    /// name. Author: "offtopic" or "abuse". Filter: "blocked", "muted",
    /// "word", "doubtful", "young" or "link".
    pub why: String,
    /// Filter by word: the word. Duplicate: title of the original.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Duplicate: id of the original topic.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target: String,
    pub people: usize,
    pub weight: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Author {
    pub key: String,
    pub pseudo: String,
    pub level: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct TopicView {
    pub id: String,
    pub title: String,
    pub category: String,
    pub author: Author,
    pub sent_at: u64,
    pub replies: u32,
    pub last_at: u64,
    pub last_pseudo: String,
    pub mine: bool,
    pub reports: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fold: Option<Fold>,
    /// A reply is marked as the solution.
    pub solved: bool,
    /// Slow mode (minutes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slow: Option<u32>,
    pub closed: bool,
    /// Category chosen by its author, when the community moved the topic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PostView {
    pub id: String,
    pub is_topic: bool,
    /// Post answered (another reply), with its author's username.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_pseudo: Option<String>,
    /// Reply shown under another one (one level only).
    pub nested: bool,
    pub author: Author,
    pub text: String,
    pub sent_at: u64,
    pub useful: usize,
    pub useful_mine: bool,
    pub best: bool,
    pub reports: usize,
    pub reported_mine: bool,
    /// I said "acceptable".
    pub ok_mine: bool,
    pub mine: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fold: Option<Fold>,
    /// The solution chosen by the author of the topic.
    pub solved: bool,
    /// "spoiler" or "sensitive": shown blurred.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<String>,
    /// Off topic: at the bottom.
    pub sunk: bool,
    /// Its links may be clickable.
    pub links: bool,
    /// Mine and folded by the community: my appeal (empty: none yet).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appeal: Option<String>,
}

/// How a post looks on this PC.
#[derive(Debug, Clone, Default)]
pub struct Look {
    pub fold: Option<Fold>,
    pub blur: Option<String>,
    pub sunk: bool,
    pub links: bool,
    pub reports: Reports,
}

/// A web address in a text.
pub fn has_link(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("http://") || lower.contains("https://") || lower.contains("www.")
}

/// What decides folds on this PC.
pub struct Viewer<'a> {
    pub me: &'a str,
    pub prefs: &'a Prefs,
    /// People blocked on this PC (keys).
    pub blocked: HashSet<String>,
    /// People muted in the forum on this PC, for now (keys).
    pub muted: HashSet<String>,
    /// Followed moderation lists.
    pub lists: Vec<ModList>,
}

impl<'a> Viewer<'a> {
    pub fn new(store: &Store, me: &'a str, prefs: &'a Prefs, blocked: HashSet<String>) -> Self {
        let lists = prefs
            .followed
            .iter()
            .filter_map(|a| store.list_of(a))
            .collect();
        Self {
            me,
            prefs,
            blocked,
            muted: HashSet::new(),
            lists,
        }
    }

    pub fn with_muted(mut self, muted: HashSet<String>) -> Self {
        self.muted = muted;
        self
    }

    /// How a post looks here: folded (and why), blurred, at the bottom,
    /// links clickable. `category`: of its topic. `by_author`: why the
    /// author of the topic folded it, if they did (and may).
    #[allow(clippy::too_many_arguments)]
    pub fn look(
        &self,
        judge: &Judge,
        id: &str,
        author: &str,
        text: &str,
        level: &str,
        category: &str,
        by_author: Option<&str>,
    ) -> Look {
        let mine = author == self.me;
        let community = self.prefs.community_for(category);
        let reports = judge.reports(id, author, community);
        // New here, or already marked as doubtful or a trap: a new account
        // that collected penalties must not get its links back.
        let young =
            judge.age(author) < NEW_FOR || matches!(level, "nouveau" | "douteux" | "pieges");
        let mut look = Look {
            links: !young || self.prefs.links == "normal",
            ..Look::default()
        };
        let quiet = |by: &'static str, why: &str, detail: &str| Fold {
            by,
            why: why.to_owned(),
            detail: detail.to_owned(),
            target: String::new(),
            people: 0,
            weight: 0.0,
        };
        let lower = text.to_lowercase();
        let filtered = if mine {
            None
        } else if self.blocked.contains(author) {
            Some(quiet("filter", "blocked", ""))
        } else if self.muted.contains(author) {
            Some(quiet("filter", "muted", ""))
        } else if let Some(w) = self.prefs.words.iter().find(|w| lower.contains(w.as_str())) {
            Some(quiet("filter", "word", w))
        } else if self.prefs.fold_doubtful && matches!(level, "douteux" | "pieges") {
            Some(quiet("filter", "doubtful", ""))
        } else if self.prefs.fold_young && judge.age(author) < YOUNG {
            Some(quiet("filter", "young", ""))
        } else if self.prefs.links == "fold" && young && has_link(text) {
            Some(quiet("filter", "link", ""))
        } else if let Some(l) = self
            .lists
            .iter()
            .find(|l| l.posts.iter().any(|p| p == id) || l.authors.iter().any(|a| a == author))
        {
            Some(quiet("list", &l.name, ""))
        } else {
            by_author.map(|why| quiet("author", why, ""))
        };
        look.fold = filtered.or_else(|| {
            let main = reports
                .reasons
                .iter()
                .find(|(r, _)| REASONS.contains(&r.as_str()))
                .map(|(r, _)| r.clone())
                .unwrap_or_default();
            let community = |why: String| Fold {
                by: "community",
                why,
                detail: String::new(),
                target: String::new(),
                people: reports.people,
                weight: reports.weight,
            };
            if reports.folded {
                return Some(community(main));
            }
            let original = reports.duplicate_of.as_deref()?;
            let original = judge_store_title(judge, original)?;
            Some(Fold {
                detail: original.1,
                target: original.0,
                ..community("duplicate".into())
            })
        });
        if look.fold.is_none() {
            look.blur = reports.blur.clone().filter(|b| match b.as_str() {
                "spoiler" => self.prefs.blur_spoiler,
                _ => self.prefs.blur_sensitive,
            });
            look.sunk = reports.offtopic;
        }
        look.reports = reports;
        look
    }
}

/// Id and title of a topic held here.
fn judge_store_title(judge: &Judge, id: &str) -> Option<(String, String)> {
    judge
        .store()
        .post(id)
        .filter(Post::is_topic)
        .map(|p| (p.id, p.title))
}

fn author_of(store: &Store, judge: &Judge, key: &str, pseudo: &str) -> Author {
    let pseudo = store
        .author(key)
        .map(|(p, _)| p)
        .unwrap_or_else(|| pseudo.to_owned());
    Author {
        key: key.to_owned(),
        pseudo,
        level: judge.level(key).0,
    }
}

/// A topic as listed, from its first post.
fn topic_view(
    store: &Store,
    judge: &Judge,
    viewer: &Viewer,
    post: &Post,
    tools: &TopicTools,
    (replies, last_at, last_author): (u32, u64, &str),
) -> TopicView {
    let author = author_of(store, judge, &post.author, &post.pseudo);
    let text = format!("{}\n{}", post.title, post.text);
    let look = viewer.look(
        judge,
        &post.id,
        &post.author,
        &text,
        author.level,
        &post.category,
        None,
    );
    let last_pseudo = store
        .author(last_author)
        .map(|(p, _)| p)
        .unwrap_or_default();
    let moved = look
        .reports
        .category
        .clone()
        .filter(|c| *c != post.category);
    TopicView {
        mine: post.author == viewer.me,
        reports: store
            .signals_on(REPORT, &post.id)
            .map(|l| l.len())
            .unwrap_or(0),
        id: post.id.clone(),
        title: post.title.clone(),
        category: moved.clone().unwrap_or_else(|| post.category.clone()),
        moved_from: moved.map(|_| post.category.clone()),
        author,
        sent_at: post.sent_at,
        replies,
        last_at,
        last_pseudo,
        fold: look.fold,
        solved: tools.solved.is_some(),
        slow: tools.slow,
        closed: tools.closed.is_some(),
    }
}

/// Topics of a category (or all), unfolded first then folded. A topic the
/// community moved counts in its new category.
pub fn topics(
    store: &Store,
    judge: &Judge,
    viewer: &Viewer,
    category: Option<&str>,
) -> (Vec<TopicView>, Vec<TopicView>) {
    let mut shown = Vec::new();
    let mut folded = Vec::new();
    for (post, replies, last_at, last_author) in store.topics(None, MAX_TOPICS).unwrap_or_default()
    {
        let tools = topic_tools(store, &post, judge.now());
        let view = topic_view(
            store,
            judge,
            viewer,
            &post,
            &tools,
            (replies, last_at, &last_author),
        );
        if category.is_some_and(|c| c != view.category) {
            continue;
        }
        if view.fold.is_some() {
            folded.push(view);
        } else {
            shown.push(view);
        }
    }
    (shown, folded)
}

/// A topic, its posts and what its author did in it.
pub struct TopicPage {
    pub topic: TopicView,
    pub posts: Vec<PostView>,
    pub folded: Vec<PostView>,
    pub tools: TopicTools,
}

/// Order of the replies: "thread" (each reply under the one it answers,
/// one level deep), "useful" or "recent". The solution comes first, off
/// topic replies last.
pub fn topic(
    store: &Store,
    judge: &Judge,
    viewer: &Viewer,
    id: &str,
    sort: &str,
) -> Option<TopicPage> {
    let posts = store.topic_posts(id).ok()?;
    let first = posts.iter().find(|p| p.is_topic() && p.id == id)?.clone();
    let tools = topic_tools(store, &first, judge.now());
    let (mut shown, mut folded) = (Vec::new(), Vec::new());
    let by_id: HashMap<&str, &Post> = posts.iter().map(|p| (p.id.as_str(), p)).collect();
    // Top-level ancestor of each reply (the post under the topic).
    let root = |p: &Post| -> String {
        let mut cur = p;
        for _ in 0..50 {
            match cur.parent.as_deref().and_then(|q| by_id.get(q)) {
                Some(parent) if !parent.is_topic() => cur = parent,
                _ => break,
            }
        }
        cur.id.clone()
    };
    let mut views: Vec<(String, PostView)> = Vec::new();
    for p in &posts {
        let useful = store.signals_on(USEFUL, &p.id).unwrap_or_default();
        let reports = store.signals_on(REPORT, &p.id).unwrap_or_default();
        let oks = store.signals_on(OK, &p.id).unwrap_or_default();
        let author = author_of(store, judge, &p.author, &p.pseudo);
        let text = if p.is_topic() {
            format!("{}\n{}", p.title, p.text)
        } else {
            p.text.clone()
        };
        let by_author = (!tools.folds_ignored)
            .then(|| tools.folds.get(&p.id))
            .flatten()
            .map(String::as_str);
        let look = viewer.look(
            judge,
            &p.id,
            &p.author,
            &text,
            author.level,
            &first.category,
            by_author,
        );
        let parent = p
            .parent
            .as_deref()
            .filter(|q| *q != id)
            .filter(|q| by_id.contains_key(q));
        let r = root(p);
        let mine = p.author == viewer.me;
        let community_fold = look.fold.as_ref().is_some_and(|f| f.by == "community");
        views.push((
            r.clone(),
            PostView {
                id: p.id.clone(),
                is_topic: p.is_topic(),
                parent: parent.map(str::to_owned),
                parent_pseudo: parent.and_then(|q| by_id.get(q)).map(|q| q.pseudo.clone()),
                nested: !p.is_topic() && r != p.id,
                author,
                text: p.text.clone(),
                sent_at: p.sent_at,
                useful: useful.len(),
                useful_mine: useful.iter().any(|(a, _, _)| a == viewer.me),
                best: false,
                reports: reports.len(),
                reported_mine: reports.iter().any(|(a, _, _)| a == viewer.me),
                ok_mine: oks.iter().any(|(a, _, _)| a == viewer.me),
                mine,
                appeal: (mine && (community_fold || look.reports.appeal.is_some()))
                    .then(|| look.reports.appeal.clone().unwrap_or_default()),
                solved: tools.solved.as_deref() == Some(p.id.as_str()),
                blur: look.blur,
                sunk: look.sunk && !p.is_topic(),
                links: look.links,
                fold: look.fold,
            },
        ));
    }
    // "The most useful": the reply with the most marks (at least 2).
    if let Some((_, best)) = views
        .iter_mut()
        .filter(|(_, v)| !v.is_topic && v.fold.is_none() && !v.solved)
        .max_by_key(|(_, v)| (v.useful, std::cmp::Reverse(v.sent_at)))
        .filter(|(_, v)| v.useful >= 2)
    {
        best.best = true;
    }
    let first_view = views
        .iter()
        .find(|(_, v)| v.is_topic)
        .map(|(_, v)| v.clone())?;
    let mut replies: Vec<(String, PostView)> =
        views.into_iter().filter(|(_, v)| !v.is_topic).collect();
    match sort {
        "recent" => {
            replies.sort_by_key(|r| std::cmp::Reverse(r.1.sent_at));
            for (_, v) in &mut replies {
                v.nested = false;
            }
        }
        _ => {
            // Top-level replies, each followed by the replies under it.
            let useful_of: HashMap<String, usize> = replies
                .iter()
                .filter(|(r, v)| *r == v.id)
                .map(|(r, v)| (r.clone(), v.useful))
                .collect();
            let time_of: HashMap<String, u64> = replies
                .iter()
                .filter(|(r, v)| *r == v.id)
                .map(|(r, v)| (r.clone(), v.sent_at))
                .collect();
            let key = |r: &String| {
                (
                    useful_of.get(r).copied().unwrap_or(0),
                    time_of.get(r).copied().unwrap_or(0),
                )
            };
            replies.sort_by(|a, b| {
                let (ka, kb) = (key(&a.0), key(&b.0));
                let group = if sort == "useful" {
                    kb.0.cmp(&ka.0).then(ka.1.cmp(&kb.1))
                } else {
                    ka.1.cmp(&kb.1)
                };
                group
                    .then_with(|| a.0.cmp(&b.0))
                    .then_with(|| a.1.nested.cmp(&b.1.nested))
                    .then_with(|| a.1.sent_at.cmp(&b.1.sent_at))
            });
        }
    }
    // The solution first (alone, out of its thread), off topic last.
    if let Some(i) = replies
        .iter()
        .position(|(_, v)| v.solved && v.fold.is_none())
    {
        let (_, mut v) = replies.remove(i);
        v.nested = false;
        let r = v.id.clone();
        replies.insert(0, (r, v));
    }
    let (sunk, rest): (Vec<_>, Vec<_>) = replies.into_iter().partition(|(_, v)| v.sunk);
    for (_, mut v) in rest.into_iter().chain(sunk.into_iter().map(|(r, mut v)| {
        v.nested = false;
        (r, v)
    })) {
        if v.fold.is_some() {
            v.nested = false;
            folded.push(v);
        } else {
            shown.push(v);
        }
    }
    let (last_at, last_author) = posts
        .iter()
        .max_by_key(|p| p.sent_at)
        .map(|p| (p.sent_at, p.author.clone()))
        .unwrap_or_default();
    let mut topic = topic_view(
        store,
        judge,
        viewer,
        &first,
        &tools,
        (posts.len().saturating_sub(1) as u32, last_at, &last_author),
    );
    topic.fold = first_view.fold.clone();
    let mut all = vec![first_view];
    all.extend(shown);
    Some(TopicPage {
        topic,
        posts: all,
        folded,
        tools,
    })
}

/// The account of this PC's user: age, level, quota.
#[derive(Debug, Serialize)]
pub struct Me {
    pub days: u64,
    pub level: &'static str,
    pub used: u32,
    pub quota: Option<u32>,
    pub penalty: super::rules::Penalty,
}

pub fn me(judge: &Judge, me: &str) -> Me {
    let (level, penalty) = judge.level(me);
    let (used, quota) = judge.quota(me);
    let age = judge.age(me);
    Me {
        days: age / (24 * 3600) + 1,
        level,
        used,
        quota,
        penalty,
    }
}

/// A published moderation list, for "Followed lists".
#[derive(Debug, Serialize)]
pub struct ListView {
    pub author: Author,
    pub name: String,
    pub about: String,
    pub posts: usize,
    pub authors: usize,
    pub updated_at: u64,
    pub followed: bool,
    pub mine: bool,
    /// Folded on this PC because of it.
    pub folding: usize,
}

pub fn lists(store: &Store, judge: &Judge, prefs: &Prefs, me: &str) -> Vec<ListView> {
    store
        .lists()
        .unwrap_or_default()
        .into_iter()
        .map(|l| {
            let folding = l.posts.iter().filter(|p| store.holds_post(p)).count()
                + l.authors
                    .iter()
                    .map(|a| store.author_posts(a, 0).map(|v| v.len()).unwrap_or(0))
                    .sum::<usize>();
            ListView {
                author: author_of(store, judge, &l.author, &l.pseudo),
                followed: prefs.followed.contains(&l.author),
                mine: l.author == me,
                posts: l.posts.len(),
                authors: l.authors.len(),
                name: l.name,
                about: l.about,
                updated_at: l.updated_at,
                folding,
            }
        })
        .collect()
}

/// My reports, newest first: post, excerpt, reason, folded or not.
#[derive(Debug, Serialize)]
pub struct MyReport {
    pub post: String,
    pub topic: String,
    pub excerpt: String,
    pub reason: String,
    pub at: u64,
    pub folded: bool,
}

pub fn my_reports(store: &Store, judge: &Judge, me: &str) -> Vec<MyReport> {
    store
        .signals_by(me, REPORT)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(target, reason, at)| {
            let p = store.post(&target)?;
            let excerpt: String = if p.is_topic() {
                p.title.clone()
            } else {
                p.text.chars().take(120).collect()
            };
            Some(MyReport {
                folded: judge.folded(&p.id, &p.author),
                topic: p.topic_id().to_owned(),
                post: p.id,
                excerpt,
                reason,
                at,
            })
        })
        .collect()
}

/// Who found a post useful (usernames, mine first).
pub fn useful_people(store: &Store, post: &str, me: &str) -> Vec<String> {
    let mut list = store.signals_on(USEFUL, post).unwrap_or_default();
    list.sort_by_key(|(a, _, at)| (a != me, std::cmp::Reverse(*at)));
    list.into_iter()
        .map(|(a, _, _)| {
            store
                .author(&a)
                .map(|(p, _)| p)
                .unwrap_or_else(|| a[..8].to_owned())
        })
        .collect()
}

// ---- Help moderate ------------------------------------------------------

/// A post waiting for opinions in "Help moderate".
#[derive(Debug, Serialize)]
pub struct ReviewItem {
    pub post: String,
    pub topic: String,
    pub topic_title: String,
    pub category: String,
    pub is_topic: bool,
    pub author: Author,
    pub excerpt: String,
    /// "reported", "appealed", "duplicate" or "category".
    pub kind: &'static str,
    /// Main reason (a folding one, "spoiler", "offtopic"…).
    pub reason: String,
    pub people: usize,
    pub weight: f64,
    /// Weight that folds ("follow" setting).
    pub needed: f64,
    pub ok_weight: f64,
    pub overturn: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub appeal: Option<String>,
    /// Duplicate: the original topic (id, title). Category: the proposed one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target_title: String,
}

/// My opinions so far.
#[derive(Debug, Default, Serialize)]
pub struct Score {
    pub given: usize,
    pub agreed: usize,
    /// × 1, × 0.5 or × 0 on my reports.
    pub factor: f64,
}

#[derive(Debug, Serialize)]
pub struct Review {
    /// Accounts "fair" or better only.
    pub eligible: bool,
    pub level: &'static str,
    pub items: Vec<ReviewItem>,
    pub score: Score,
}

/// Days looked back by "Help moderate" and the community log.
const LOOK_BACK: u64 = 30 * 24 * 3600;
const MAX_REVIEW: usize = 50;

fn excerpt(p: &Post) -> String {
    if p.is_topic() {
        format!(
            "{} · {}",
            p.title,
            p.text.chars().take(200).collect::<String>()
        )
    } else {
        p.text.chars().take(280).collect()
    }
}

/// Posts reported but not decided yet, or contested by their author, that
/// `me` has not judged yet. Never their own posts, nor those of people they
/// blocked, nor those they put aside ("I don't know").
pub fn review(
    store: &Store,
    judge: &Judge,
    me: &str,
    blocked: &HashSet<String>,
    skipped: &HashSet<String>,
) -> Review {
    let level = judge.level(me).0;
    let eligible = matches!(level, "neutre" | "fiable" | "tres_fiable");
    let voted: HashSet<String> = store
        .votes_of(me)
        .unwrap_or_default()
        .into_iter()
        .map(|(_, target, _)| target)
        .collect();
    let mut items = Vec::new();
    if eligible {
        let since = judge.now().saturating_sub(LOOK_BACK);
        for (id, _) in store.moderated_since(since, 500).unwrap_or_default() {
            if items.len() >= MAX_REVIEW {
                break;
            }
            if voted.contains(&id) || skipped.contains(&id) {
                continue;
            }
            let Some(p) = store.post(&id) else { continue };
            if p.author == me || blocked.contains(&p.author) {
                continue;
            }
            let r = judge.reports(&p.id, &p.author, super::rules::Community::Follow);
            let Some((top, _)) = r.reasons.first().cloned() else {
                continue;
            };
            let appealed = r.appeal.is_some() && r.folded;
            if r.applied() && !appealed || r.restored {
                continue;
            }
            let (kind, pile, target) = if appealed {
                ("appealed", "fold".to_owned(), String::new())
            } else if let Some(t) = top.strip_prefix(veldra_core::forum::DUPLICATE) {
                ("duplicate", top.clone(), t.to_owned())
            } else if let Some(c) = top.strip_prefix(veldra_core::forum::CATEGORY) {
                ("category", top.clone(), c.to_owned())
            } else if REASONS.contains(&top.as_str()) {
                ("reported", "fold".to_owned(), String::new())
            } else {
                ("reported", top.clone(), String::new())
            };
            let target_title = if kind == "duplicate" {
                match store.post(&target) {
                    Some(t) => t.title,
                    None => continue,
                }
            } else {
                String::new()
            };
            let (people, weight) = r.pile(&pile);
            let topic = store.post(p.topic_id());
            items.push(ReviewItem {
                topic: p.topic_id().to_owned(),
                topic_title: topic.as_ref().map(|t| t.title.clone()).unwrap_or_default(),
                category: topic.map(|t| t.category).unwrap_or_default(),
                is_topic: p.is_topic(),
                author: author_of(store, judge, &p.author, &p.pseudo),
                excerpt: excerpt(&p),
                kind,
                reason: if appealed {
                    r.reasons
                        .iter()
                        .find(|(x, _)| REASONS.contains(&x.as_str()))
                        .map(|(x, _)| x.clone())
                        .unwrap_or(top)
                } else {
                    top
                },
                people,
                weight,
                needed: super::rules::Community::Follow.needs().1,
                ok_weight: r.ok_weight,
                overturn: super::rules::OVERTURN,
                appeal: r.appeal.clone(),
                target,
                target_title,
                post: p.id,
            });
        }
    }
    Review {
        eligible,
        level,
        items,
        score: score(store, judge, me),
    }
}

/// How many of my opinions go the way the community went.
pub fn score(store: &Store, judge: &Judge, me: &str) -> Score {
    let mut out = Score {
        factor: judge.accuracy(me),
        ..Score::default()
    };
    for (kind, target, active) in store.votes_of(me).unwrap_or_default() {
        let Some(p) = store.post(&target) else {
            continue;
        };
        if !active {
            continue;
        }
        out.given += 1;
        let r = judge.reports(&p.id, &p.author, super::rules::Community::Follow);
        let agreed = if kind == OK {
            !r.applied()
        } else {
            r.applied()
        };
        out.agreed += usize::from(agreed);
    }
    out
}

/// Who reported a post and who found it acceptable (signals are signed and
/// public): username, level, reason.
#[derive(Debug, Serialize)]
pub struct Voter {
    pub pseudo: String,
    pub level: &'static str,
    pub reason: String,
    pub at: u64,
}

pub fn voters(store: &Store, judge: &Judge, post: &str) -> (Vec<Voter>, Vec<Voter>) {
    let people = |kind: &str| -> Vec<Voter> {
        store
            .signals_on(kind, post)
            .unwrap_or_default()
            .into_iter()
            .map(|(by, reason, at)| Voter {
                pseudo: store
                    .author(&by)
                    .map(|(p, _)| p)
                    .unwrap_or_else(|| by[..8].to_owned()),
                level: judge.level(&by).0,
                reason,
                at,
            })
            .collect()
    };
    (people(REPORT), people(OK))
}

// ---- Community log -------------------------------------------------------

/// Something the community did (or undid) in the last 30 days.
#[derive(Debug, Serialize)]
pub struct LogEntry {
    /// "folded", "restored", "duplicate", "moved", "blurred", "offtopic" or
    /// "doubtful" (an author whose forum level fell).
    pub kind: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub post: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub topic: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub topic_title: String,
    pub is_topic: bool,
    pub author: Author,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub excerpt: String,
    /// Main reason; "spoiler"/"sensitive" when blurred.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    pub people: usize,
    pub weight: f64,
    pub ok_people: usize,
    pub ok_weight: f64,
    /// Duplicate: title of the original. Moved: "from>to" categories.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Doubtful: why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub penalty: Option<super::rules::Penalty>,
    pub at: u64,
}

const MAX_LOG: usize = 200;

pub fn journal(store: &Store, judge: &Judge) -> Vec<LogEntry> {
    let since = judge.now().saturating_sub(LOOK_BACK);
    let mut out = Vec::new();
    for (id, at) in store.moderated_since(since, 400).unwrap_or_default() {
        let Some(p) = store.post(&id) else { continue };
        let r = judge.reports(&p.id, &p.author, super::rules::Community::Follow);
        let topic = store.post(p.topic_id());
        let entry = |kind: &'static str,
                     reason: String,
                     (people, weight): (usize, f64),
                     detail: String| LogEntry {
            kind,
            post: p.id.clone(),
            topic: p.topic_id().to_owned(),
            topic_title: topic.as_ref().map(|t| t.title.clone()).unwrap_or_default(),
            is_topic: p.is_topic(),
            author: author_of(store, judge, &p.author, &p.pseudo),
            excerpt: excerpt(&p),
            reason,
            people,
            weight,
            ok_people: r.ok_people,
            ok_weight: r.ok_weight,
            detail,
            penalty: None,
            at,
        };
        let main = r
            .reasons
            .iter()
            .find(|(x, _)| REASONS.contains(&x.as_str()))
            .map(|(x, _)| x.clone())
            .unwrap_or_default();
        if r.restored {
            out.push(entry("restored", main, r.pile("fold"), String::new()));
        } else if r.folded {
            out.push(entry("folded", main, r.pile("fold"), String::new()));
        }
        if let Some(original) = &r.duplicate_of {
            let title = store.post(original).map(|t| t.title).unwrap_or_default();
            let pile = r.pile(&format!("{}{original}", veldra_core::forum::DUPLICATE));
            out.push(entry("duplicate", String::new(), pile, title));
        }
        if let Some(c) = r.category.as_ref().filter(|c| **c != p.category) {
            let pile = r.pile(&format!("{}{c}", veldra_core::forum::CATEGORY));
            out.push(entry(
                "moved",
                String::new(),
                pile,
                format!("{}>{c}", p.category),
            ));
        }
        if let Some(b) = &r.blur {
            out.push(entry("blurred", b.clone(), r.pile(b), String::new()));
        }
        if r.offtopic {
            out.push(entry(
                "offtopic",
                String::new(),
                r.pile("offtopic"),
                String::new(),
            ));
        }
    }
    for author in store.recent_authors(since, 500).unwrap_or_default() {
        let (level, penalty) = judge.level(&author);
        if penalty.notches == 0 || !matches!(level, "douteux" | "pieges") {
            continue;
        }
        let at = store
            .author_posts(&author, since)
            .unwrap_or_default()
            .last()
            .map_or(since, |p| p.sent_at.min(judge.now()));
        out.push(LogEntry {
            kind: "doubtful",
            post: String::new(),
            topic: String::new(),
            topic_title: String::new(),
            is_topic: false,
            author: author_of(store, judge, &author, ""),
            excerpt: String::new(),
            reason: String::new(),
            people: 0,
            weight: 0.0,
            ok_people: 0,
            ok_weight: 0.0,
            detail: String::new(),
            penalty: Some(penalty),
            at,
        });
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.at));
    out.truncate(MAX_LOG);
    out
}

/// Posts folded here by the people blocked on this PC (for "My filter").
pub fn blocked_counts(store: &Store, keys: &[String]) -> HashMap<String, usize> {
    keys.iter()
        .map(|k| {
            (
                k.clone(),
                store.author_posts(k, 0).map(|v| v.len()).unwrap_or(0),
            )
        })
        .collect()
}

/// The young-account limit used by "My filter".
pub const YOUNG_DAYS: u64 = YOUNG / (24 * 3600);
pub const NEW_DAYS: u64 = NEW_FOR / (24 * 3600);

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use veldra_core::forum::{Draft, Signal};
    use veldra_core::Identity;

    fn add(store: &Store, who: &Identity, pseudo: &str, d: Draft, at: u64) -> Post {
        let mut p = Post::new(who, pseudo, d, at).unwrap();
        p.do_work(crate::forum::WORK_BITS);
        store.add_post(&p, at, at - 30 * 24 * 3600).unwrap();
        p
    }

    #[test]
    fn threads_one_level_deep_and_folded_at_the_bottom() {
        let store = Store::in_memory().unwrap();
        let now = super::super::now();
        let (marc, nadia, kaeso, spam) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let t = add(
            &store,
            &marc,
            "marc",
            Draft {
                category: "help".into(),
                title: "Port fermé".into(),
                text: "Une idée ?".into(),
                ..Draft::default()
            },
            now - 100,
        );
        let reply = |who: &Identity, pseudo: &str, parent: Option<&str>, text: &str, at: u64| {
            add(
                &store,
                who,
                pseudo,
                Draft {
                    topic: Some(t.id.clone()),
                    parent: parent.map(str::to_owned),
                    text: text.into(),
                    ..Draft::default()
                },
                at,
            )
        };
        let n = reply(&nadia, "nadia", Some(&t.id), "Vérifie l'IP fixe", now - 90);
        let s = reply(
            &spam,
            "promo",
            None,
            "Achetez des VPN pas chers chez nous",
            now - 85,
        );
        let m = reply(&marc, "marc", Some(&n.id), "Bien vu", now - 80);
        let k = reply(
            &kaeso,
            "kaeso",
            Some(&m.id),
            "Réserve l'IP dans la box",
            now - 70,
        );
        for who in [&marc, &nadia, &kaeso] {
            store
                .add_signal(
                    &Signal::new(who, USEFUL, &n.id, "", true, now).unwrap(),
                    now,
                )
                .unwrap();
        }
        let prefs = Prefs {
            words: vec!["vpn".into()],
            ..Prefs::default()
        };
        let me = marc.public_key_hex();
        let judge = Judge::new(&store, now, HashMap::new());
        let viewer = Viewer::new(&store, &me, &prefs, HashSet::new());
        let page = super::topic(&store, &judge, &viewer, &t.id, "thread").unwrap();
        let (topic, shown, folded) = (page.topic, page.posts, page.folded);
        assert_eq!(topic.replies, 4);
        let ids: Vec<&str> = shown.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![t.id.as_str(), n.id.as_str(), m.id.as_str(), k.id.as_str()]
        );
        assert!(shown[2].nested && shown[3].nested && !shown[1].nested);
        assert_eq!(shown[3].parent_pseudo.as_deref(), Some("marc"));
        assert!(shown[1].best && shown[1].useful_mine);
        assert_eq!(folded.len(), 1);
        assert_eq!(folded[0].id, s.id);
        assert_eq!(folded[0].fold.as_ref().unwrap().why, "word");
        // Topic list: the topic is shown, mine.
        let (list, hidden) = super::topics(&store, &judge, &viewer, Some("help"));
        assert_eq!((list.len(), hidden.len()), (1, 0));
        assert!(list[0].mine);
        assert_eq!(list[0].last_pseudo, "kaeso");
        assert!(super::topics(&store, &judge, &viewer, Some("talk"))
            .0
            .is_empty());
        assert_eq!(useful_people(&store, &n.id, &me)[0], "marc");
    }

    #[test]
    fn lists_fold_for_their_followers_only() {
        let store = Store::in_memory().unwrap();
        let now = super::super::now();
        let (alice, troll) = (Identity::generate(), Identity::generate());
        let t = add(
            &store,
            &troll,
            "troll",
            Draft {
                category: "talk".into(),
                title: "Hey".into(),
                text: "Bla".into(),
                ..Draft::default()
            },
            now - 10,
        );
        let list = ModList::new(
            &alice,
            "alice",
            "Liste d'alice",
            "",
            vec![],
            vec![troll.public_key_hex()],
            now,
        )
        .unwrap();
        store.add_list(&list).unwrap();
        let judge = Judge::new(&store, now, HashMap::new());
        let free = Prefs::default();
        let v = Viewer::new(&store, "", &free, HashSet::new());
        assert_eq!(super::topics(&store, &judge, &v, None).1.len(), 0);
        let follow = Prefs {
            followed: vec![alice.public_key_hex()],
            ..Prefs::default()
        };
        let v = Viewer::new(&store, "", &follow, HashSet::new());
        let (_, folded) = super::topics(&store, &judge, &v, None);
        assert_eq!(folded[0].fold.as_ref().unwrap().by, "list");
        assert_eq!(folded[0].id, t.id);
        let l = lists(&store, &judge, &follow, "");
        assert!(l[0].followed && l[0].folding == 1);
        // A blocked person: folded by the filter.
        let v = Viewer::new(&store, "", &free, HashSet::from([troll.public_key_hex()]));
        assert_eq!(
            super::topics(&store, &judge, &v, None).1[0]
                .fold
                .as_ref()
                .unwrap()
                .why,
            "blocked"
        );
    }

    /// A small forum: a topic by `owner`, people known for 30 days.
    struct Bench {
        store: Store,
        now: u64,
        topic: Post,
        owner: Identity,
        people: Vec<Identity>,
    }

    impl Bench {
        fn new(n: usize) -> Self {
            let store = Store::in_memory().unwrap();
            let now = super::super::now();
            let owner = Identity::generate();
            let topic = add(
                &store,
                &owner,
                "lucie",
                Draft {
                    category: "talk".into(),
                    title: "Le son se décale".into(),
                    text: "Sur mes MKV".into(),
                    ..Draft::default()
                },
                now - 1000,
            );
            let people: Vec<Identity> = (0..n).map(|_| Identity::generate()).collect();
            for (i, p) in people.iter().enumerate() {
                // Each one wrote once: known here for 30 days ("fair", weight 1).
                add(
                    &store,
                    p,
                    &format!("membre{i}"),
                    Draft {
                        topic: Some(topic.id.clone()),
                        text: format!("Bonjour numéro {i}"),
                        ..Draft::default()
                    },
                    now - 900 + i as u64,
                );
            }
            Self {
                store,
                now,
                topic,
                owner,
                people,
            }
        }

        fn reply(&self, who: &Identity, text: &str) -> Post {
            add(
                &self.store,
                who,
                "someone",
                Draft {
                    topic: Some(self.topic.id.clone()),
                    text: text.into(),
                    ..Draft::default()
                },
                self.now - 500,
            )
        }

        fn signal(&self, who: &Identity, kind: &str, target: &str, reason: &str) -> bool {
            let s = Signal::new(who, kind, target, reason, true, self.now).unwrap();
            self.store.add_signal(&s, self.now).unwrap()
        }

        fn page(&self, prefs: &Prefs, me: &str) -> TopicPage {
            let judge = Judge::new(&self.store, self.now, HashMap::new());
            let viewer = Viewer::new(&self.store, me, prefs, HashSet::new());
            super::topic(&self.store, &judge, &viewer, &self.topic.id, "thread").unwrap()
        }
    }

    use veldra_core::forum::{APPEAL, AUTHOR_FOLD, CLOSED, OK, SLOW, SOLVED};

    #[test]
    fn acceptable_votes_hold_back_and_undo_a_fold() {
        let b = Bench::new(8);
        let marc = Identity::generate();
        let post = b.reply(&marc, "Relis le wiki avant de poser la question");
        for p in &b.people[..3] {
            b.signal(p, REPORT, &post.id, "abuse");
        }
        let prefs = Prefs::default();
        let folded = |b: &Bench| b.page(&prefs, "").folded.iter().any(|v| v.id == post.id);
        assert!(folded(&b));
        // Its author contests, once.
        assert!(b.signal(&marc, APPEAL, &post.id, "Ce n'est pas une insulte."));
        assert!(!b.signal(&marc, APPEAL, &post.id, "Autre texte"));
        let page = b.page(&prefs, &marc.public_key_hex());
        let mine = page.folded.iter().find(|v| v.id == post.id).unwrap();
        assert_eq!(mine.appeal.as_deref(), Some("Ce n'est pas une insulte."));
        // Others contest for them: not kept.
        assert!(!b.signal(&b.people[5], APPEAL, &post.id, "Pour lui"));
        // "Acceptable" from three: the reports must weigh more. Still 3 = 3.
        for p in &b.people[3..6] {
            b.signal(p, OK, &post.id, "");
        }
        assert!(!folded(&b), "3 against 3: held back");
        // A fourth: weight 4, unfolded for good, and the reporters are
        // overturned once each.
        b.signal(&b.people[6], OK, &post.id, "");
        let judge = Judge::new(&b.store, b.now, HashMap::new());
        let r = judge.reports(
            &post.id,
            &post.author,
            super::super::rules::Community::Follow,
        );
        assert!(r.restored && !r.folded);
        assert_eq!(judge.accuracy(&b.people[0].public_key_hex()), 1.0);
        let log = journal(&b.store, &judge);
        assert!(log
            .iter()
            .any(|e| e.kind == "restored" && e.post == post.id));
    }

    #[test]
    fn reporters_often_overturned_lose_weight() {
        let b = Bench::new(9);
        let judge_weight = |b: &Bench, who: &Identity| {
            Judge::new(&b.store, b.now, HashMap::new()).report_weight(&who.public_key_hex())
        };
        let zealot = &b.people[0];
        assert_eq!(judge_weight(&b, zealot), 1.0);
        let mut posts = Vec::new();
        for n in 0..5 {
            let p = b.reply(&b.people[8], &format!("Réponse correcte numéro {n}"));
            b.signal(zealot, REPORT, &p.id, "spam");
            for v in &b.people[1..5] {
                b.signal(v, OK, &p.id, "");
            }
            posts.push(p);
            if n == 2 {
                assert_eq!(judge_weight(&b, zealot), 0.5, "3 of 3 overturned");
            }
        }
        assert_eq!(judge_weight(&b, zealot), 0.0, "5 of 5 overturned");
    }

    #[test]
    fn links_stay_off_for_penalised_accounts() {
        let b = Bench::new(1);
        let judge = Judge::new(&b.store, b.now, HashMap::new());
        let prefs = Prefs::default();
        let viewer = Viewer::new(&b.store, "", &prefs, HashSet::new());
        let known = b.people[0].public_key_hex();
        let look = |author: &str, level: &str| {
            viewer
                .look(
                    &judge,
                    "x",
                    author,
                    "voir https://exemple.org",
                    level,
                    "talk",
                    None,
                )
                .links
        };
        assert!(look(&known, "neutre"));
        // A new account that collected penalties sinks below "new": its
        // links must not come back.
        assert!(!look(&known, "douteux"));
        assert!(!look(&known, "pieges"));
        // Unknown here (so young), whatever level it is given.
        assert!(!look(&Identity::generate().public_key_hex(), "fiable"));
        let all = Prefs {
            links: "normal".into(),
            ..Prefs::default()
        };
        let open = Viewer::new(&b.store, "", &all, HashSet::new());
        assert!(
            open.look(
                &judge,
                "x",
                &known,
                "https://exemple.org",
                "douteux",
                "talk",
                None
            )
            .links
        );
    }

    #[test]
    fn soft_reports_blur_sink_move_and_link_duplicates() {
        let b = Bench::new(6);
        let kaeso = Identity::generate();
        let spoiler = b.reply(&kaeso, "À la fin, le père était l'inventeur");
        let off = b.reply(&kaeso, "Quelqu'un joue à des jeux vidéo ?");
        for p in &b.people[..3] {
            b.signal(p, REPORT, &spoiler.id, "spoiler");
            b.signal(p, REPORT, &off.id, "offtopic");
            b.signal(p, REPORT, &b.topic.id, "category:help");
        }
        let page = b.page(&Prefs::default(), "");
        let sp = page.posts.iter().find(|v| v.id == spoiler.id).unwrap();
        assert_eq!(sp.blur.as_deref(), Some("spoiler"));
        assert!(page.posts.last().unwrap().id == off.id && page.posts.last().unwrap().sunk);
        assert_eq!(page.topic.category, "help");
        assert_eq!(page.topic.moved_from.as_deref(), Some("talk"));
        // Without blur in my filter: plain.
        let page = b.page(
            &Prefs {
                blur_spoiler: false,
                ..Prefs::default()
            },
            "",
        );
        assert!(page.posts.iter().all(|v| v.blur.is_none()));
        // The moved topic is listed in its new category.
        let judge = Judge::new(&b.store, b.now, HashMap::new());
        let prefs = Prefs::default();
        let viewer = Viewer::new(&b.store, "", &prefs, HashSet::new());
        assert_eq!(
            super::topics(&b.store, &judge, &viewer, Some("help"))
                .0
                .len(),
            1
        );
        assert!(super::topics(&b.store, &judge, &viewer, Some("talk"))
            .0
            .is_empty());
        // A duplicate: folded under the original, with a link.
        let jules = Identity::generate();
        let dup = add(
            &b.store,
            &jules,
            "jules",
            Draft {
                category: "talk".into(),
                title: "Film bloqué".into(),
                text: "à 99 %".into(),
                ..Draft::default()
            },
            b.now - 100,
        );
        let reason = format!("duplicate:{}", b.topic.id);
        for p in &b.people[..3] {
            b.signal(p, REPORT, &dup.id, &reason);
        }
        let (_, folded) = super::topics(&b.store, &judge_after(&b), &viewer, None);
        let f = folded[0].fold.as_ref().unwrap();
        assert_eq!(
            (f.why.as_str(), f.target.as_str()),
            ("duplicate", b.topic.id.as_str())
        );
        assert_eq!(f.detail, "Le son se décale");
    }

    fn judge_after(b: &Bench) -> Judge<'_> {
        Judge::new(&b.store, b.now, HashMap::new())
    }

    #[test]
    fn the_author_of_a_topic_has_tools_in_it() {
        let b = Bench::new(4);
        let nadia = &b.people[0];
        let troll = &b.people[1];
        let answer = b.reply(nadia, "Réglages, Lecture, décalage audio");
        let rude = b.reply(troll, "Question idiote");
        // Only the author of the topic: from anyone else, not kept.
        assert!(!b.signal(nadia, SOLVED, &answer.id, ""));
        assert!(!b.signal(troll, CLOSED, &b.topic.id, ""));
        assert!(b.signal(&b.owner, SOLVED, &answer.id, ""));
        assert!(b.signal(&b.owner, AUTHOR_FOLD, &rude.id, "abuse"));
        assert!(b.signal(&b.owner, SLOW, &b.topic.id, "10"));
        let page = b.page(&Prefs::default(), &b.owner.public_key_hex());
        assert_eq!(page.posts[1].id, answer.id, "the solution first");
        assert!(page.posts[1].solved && page.topic.solved);
        assert_eq!(page.topic.slow, Some(10));
        let f = page.folded.iter().find(|v| v.id == rude.id).unwrap();
        assert_eq!(f.fold.as_ref().unwrap().by, "author");
        assert!(!page.tools.folds_ignored);
    }

    #[test]
    fn help_moderate_lists_what_is_undecided() {
        let b = Bench::new(5);
        let promo = Identity::generate();
        let ad = b.reply(&promo, "Le meilleur VPN, code promo");
        b.signal(&b.people[0], REPORT, &ad.id, "spam");
        let judge = judge_after(&b);
        let me = b.people[3].public_key_hex();
        let none = HashSet::new();
        let r = review(&b.store, &judge, &me, &none, &none);
        assert!(r.eligible);
        assert_eq!(r.items.len(), 1);
        assert_eq!(
            (r.items[0].kind, r.items[0].reason.as_str()),
            ("reported", "spam")
        );
        // Not to the reporter, nor once I voted, nor after "I don't know".
        let reporter = b.people[0].public_key_hex();
        assert!(review(&b.store, &judge, &reporter, &none, &none)
            .items
            .is_empty());
        let skipped = HashSet::from([ad.id.clone()]);
        assert!(review(&b.store, &judge, &me, &none, &skipped)
            .items
            .is_empty());
        b.signal(&b.people[3], OK, &ad.id, "");
        let judge = judge_after(&b);
        let r = review(&b.store, &judge, &me, &none, &none);
        assert!(r.items.is_empty());
        assert_eq!((r.score.given, r.score.agreed), (1, 1));
        // A new account gets no queue.
        let fresh = Identity::generate().public_key_hex();
        assert!(!review(&b.store, &judge, &fresh, &none, &none).eligible);
    }
}

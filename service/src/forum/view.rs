//! What the application shows: topics and posts with their author's level,
//! their "useful" marks, their reports and, when they are folded here, why.
//! Folded topics and posts go to the bottom, in a group of their own.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use veldra_core::forum::{ModList, Post, REPORT, USEFUL};

use super::rules::{Community, Judge, NEW_FOR};
use super::store::Store;
use super::Prefs;

/// Topics shown at most.
const MAX_TOPICS: usize = 300;
/// "Young" account for the filter of this PC.
const YOUNG: u64 = 3 * 24 * 3600;

/// Why something is folded on this PC.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Fold {
    /// "community", "list" or "filter".
    pub by: &'static str,
    /// Community: main reason of the reports. List: its name. Filter:
    /// "blocked", "word", "doubtful" or "young".
    pub why: String,
    /// Filter by word: the word.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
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
    pub mine: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fold: Option<Fold>,
}

/// What decides folds on this PC.
pub struct Viewer<'a> {
    pub me: &'a str,
    pub prefs: &'a Prefs,
    /// People blocked on this PC (keys).
    pub blocked: HashSet<String>,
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
            lists,
        }
    }

    /// Why this post is folded here, if it is.
    pub fn fold(
        &self,
        judge: &Judge,
        id: &str,
        author: &str,
        text: &str,
        level: &str,
    ) -> Option<Fold> {
        let mine = author == self.me;
        let quiet = |by: &'static str, why: &str, detail: &str| Fold {
            by,
            why: why.to_owned(),
            detail: detail.to_owned(),
            people: 0,
            weight: 0.0,
        };
        if !mine {
            if self.blocked.contains(author) {
                return Some(quiet("filter", "blocked", ""));
            }
            let lower = text.to_lowercase();
            if let Some(w) = self.prefs.words.iter().find(|w| lower.contains(w.as_str())) {
                return Some(quiet("filter", "word", w));
            }
            if self.prefs.fold_doubtful && matches!(level, "douteux" | "pieges") {
                return Some(quiet("filter", "doubtful", ""));
            }
            if self.prefs.fold_young && judge.age(author) < YOUNG {
                return Some(quiet("filter", "young", ""));
            }
            if let Some(l) = self
                .lists
                .iter()
                .find(|l| l.posts.iter().any(|p| p == id) || l.authors.iter().any(|a| a == author))
            {
                return Some(quiet("list", &l.name, ""));
            }
        }
        let community = Community::parse(&self.prefs.community);
        let r = judge.reports(id, author, community);
        r.folded.then(|| Fold {
            by: "community",
            why: r
                .reasons
                .first()
                .map(|(w, _)| w.clone())
                .unwrap_or_default(),
            detail: String::new(),
            people: r.people,
            weight: r.weight,
        })
    }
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

/// Topics of a category (or all), unfolded first then folded.
pub fn topics(
    store: &Store,
    judge: &Judge,
    viewer: &Viewer,
    category: Option<&str>,
) -> (Vec<TopicView>, Vec<TopicView>) {
    let mut shown = Vec::new();
    let mut folded = Vec::new();
    for (post, replies, last_at, last_author) in
        store.topics(category, MAX_TOPICS).unwrap_or_default()
    {
        let author = author_of(store, judge, &post.author, &post.pseudo);
        let text = format!("{}\n{}", post.title, post.text);
        let fold = viewer.fold(judge, &post.id, &post.author, &text, author.level);
        let last_pseudo = store
            .author(&last_author)
            .map(|(p, _)| p)
            .unwrap_or_default();
        let view = TopicView {
            mine: post.author == viewer.me,
            reports: store
                .signals_on(REPORT, &post.id)
                .map(|l| l.len())
                .unwrap_or(0),
            id: post.id,
            title: post.title,
            category: post.category,
            author,
            sent_at: post.sent_at,
            replies,
            last_at,
            last_pseudo,
            fold,
        };
        if view.fold.is_some() {
            folded.push(view);
        } else {
            shown.push(view);
        }
    }
    (shown, folded)
}

/// Order of the replies: "thread" (each reply under the one it answers,
/// one level deep), "useful" or "recent".
pub fn topic(
    store: &Store,
    judge: &Judge,
    viewer: &Viewer,
    id: &str,
    sort: &str,
) -> Option<(TopicView, Vec<PostView>, Vec<PostView>)> {
    let posts = store.topic_posts(id).ok()?;
    let first = posts.iter().find(|p| p.is_topic() && p.id == id)?.clone();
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
        let author = author_of(store, judge, &p.author, &p.pseudo);
        let text = if p.is_topic() {
            format!("{}\n{}", p.title, p.text)
        } else {
            p.text.clone()
        };
        let fold = viewer.fold(judge, &p.id, &p.author, &text, author.level);
        let parent = p
            .parent
            .as_deref()
            .filter(|q| *q != id)
            .filter(|q| by_id.contains_key(q));
        let r = root(p);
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
                mine: p.author == viewer.me,
                fold,
            },
        ));
    }
    // "The most useful": the reply with the most marks (at least 2).
    if let Some((_, best)) = views
        .iter_mut()
        .filter(|(_, v)| !v.is_topic && v.fold.is_none())
        .max_by_key(|(_, v)| (v.useful, std::cmp::Reverse(v.sent_at)))
        .filter(|(_, v)| v.useful >= 2)
    {
        best.best = true;
    }
    let topic_view = views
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
    for (_, v) in replies {
        if v.fold.is_some() {
            folded.push(v);
        } else {
            shown.push(v);
        }
    }
    let (last_at, last_pseudo) = posts
        .iter()
        .max_by_key(|p| p.sent_at)
        .map(|p| (p.sent_at, p.pseudo.clone()))
        .unwrap_or_default();
    let topic = TopicView {
        id: first.id.clone(),
        title: first.title.clone(),
        category: first.category.clone(),
        author: topic_view.author.clone(),
        sent_at: first.sent_at,
        replies: posts.len().saturating_sub(1) as u32,
        last_at,
        last_pseudo,
        mine: topic_view.mine,
        reports: topic_view.reports,
        fold: topic_view.fold.clone(),
    };
    let mut all = vec![topic_view];
    all.extend(shown);
    Some((topic, all, folded))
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
        let (topic, shown, folded) =
            super::topic(&store, &judge, &viewer, &t.id, "thread").unwrap();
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
}

//! Local API routes of the forum, for the application (`/v1/forum/...`).
//! The application signs posts, signals and lists with the session
//! identity; the service checks them, adds the proof of work and the
//! sharing key of this PC, and keeps them. `me` (query) is the identity of
//! the person looking: it decides "mine" and their own quota.

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::json;
use tiny_http::{Method, Request};
use veldra_core::forum::{ModList, Post, Signal, CATEGORIES};
use veldra_core::messaging::is_hex_key;

use super::view::{self, Viewer};
use super::{Forum, Prefs};
use crate::api::{body, body_up_to, Reply};

#[derive(Deserialize)]
struct NewPost {
    post: Post,
}

#[derive(Deserialize)]
struct NewSignal {
    signal: Signal,
}

#[derive(Deserialize)]
struct NewList {
    list: ModList,
}

#[derive(Deserialize)]
struct Skip {
    post: String,
}

/// Posts put aside in "Help moderate" ("I don't know"), at most.
const MAX_SKIPPED: usize = 1000;

#[derive(Deserialize)]
struct Follow {
    author: String,
    on: bool,
}

fn param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v)
}

fn internal() -> (u16, String) {
    (500, "Erreur interne.".into())
}

fn skipped(forum: &Forum) -> Vec<String> {
    forum
        .store
        .lock()
        .ok()
        .and_then(|s| s.local_get("review_skip"))
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default()
}

/// `path` without "/v1/forum/", `query` without "?". `blocked`: people
/// blocked on this PC (key, username); `muted`: people muted in the forum
/// for now (keys).
#[allow(clippy::too_many_arguments)]
pub fn route(
    forum: &Forum,
    share_key: &veldra_core::Identity,
    blocked: &[(String, String)],
    muted: &[String],
    request: &mut Request,
    path: &[&str],
    query: &str,
) -> Reply {
    let me = param(query, "me")
        .filter(|k| is_hex_key(k))
        .unwrap_or_default()
        .to_owned();
    let blocked_keys: HashSet<String> = blocked.iter().map(|(k, _)| k.clone()).collect();
    let muted_keys: HashSet<String> = muted.iter().cloned().collect();
    match (request.method().clone(), path) {
        (Method::Get, ["topics"]) => {
            let category = param(query, "category").filter(|c| CATEGORIES.contains(c));
            let prefs = forum.prefs();
            let store = forum.store.lock().map_err(|_| internal())?;
            let judge = forum.judge(&store);
            let viewer = Viewer::new(&store, &me, &prefs, blocked_keys).with_muted(muted_keys);
            let (topics, folded) = view::topics(&store, &judge, &viewer, category);
            let followed: Vec<_> = viewer
                .lists
                .iter()
                .map(|l| json!({ "author": l.author, "name": l.name, "size": l.posts.len() + l.authors.len() }))
                .collect();
            Ok(json!({
                "topics": topics,
                "folded": folded,
                "me": (!me.is_empty()).then(|| view::me(&judge, &me)),
                "followed": followed,
            }))
        }
        (Method::Get, ["topic", id]) => {
            let sort = param(query, "sort").unwrap_or("thread");
            let prefs = forum.prefs();
            let store = forum.store.lock().map_err(|_| internal())?;
            let judge = forum.judge(&store);
            let viewer = Viewer::new(&store, &me, &prefs, blocked_keys).with_muted(muted_keys);
            let Some(page) = view::topic(&store, &judge, &viewer, id, sort) else {
                return Err((404, "Sujet introuvable.".into()));
            };
            // Slow mode: seconds before my next reply.
            let wait = page
                .tools
                .slow
                .filter(|_| !me.is_empty() && !page.topic.mine)
                .and_then(|minutes| {
                    let last = store
                        .posts_in_topic(id, &me)
                        .ok()?
                        .into_iter()
                        .map(|(_, at)| at)
                        .max()?;
                    Some((last + u64::from(minutes) * 60).saturating_sub(judge.now()))
                })
                .unwrap_or(0);
            Ok(json!({
                "topic": page.topic,
                "posts": page.posts,
                "folded": page.folded,
                "tools": page.topic.mine.then_some(&page.tools),
                "wait": wait,
                "me": (!me.is_empty()).then(|| view::me(&judge, &me)),
            }))
        }
        (Method::Get, ["useful", id]) => {
            let store = forum.store.lock().map_err(|_| internal())?;
            Ok(json!(view::useful_people(&store, id, &me)))
        }
        (Method::Get, ["me"]) if !me.is_empty() => {
            let store = forum.store.lock().map_err(|_| internal())?;
            let judge = forum.judge(&store);
            Ok(json!(view::me(&judge, &me)))
        }
        (Method::Post, ["post"]) => {
            let new: NewPost = body_up_to(request, 64 * 1024)?;
            let post = forum
                .post_local(new.post, Some(share_key))
                .map_err(|e| e.reply())?;
            Ok(json!(post))
        }
        (Method::Post, ["signal"]) => {
            let new: NewSignal = body(request)?;
            if !new.signal.is_valid(super::now()) {
                return Err((400, "Signalement invalide.".into()));
            }
            forum.receive_signal(&new.signal);
            Ok(json!({}))
        }
        (Method::Get, ["moderation"]) => {
            let store = forum.store.lock().map_err(|_| internal())?;
            let keys: Vec<String> = blocked.iter().map(|(k, _)| k.clone()).collect();
            let counts = view::blocked_counts(&store, &keys);
            // Blocks I chose to make public on the forum.
            let public: HashSet<String> = if me.is_empty() {
                HashSet::new()
            } else {
                store
                    .signals_by(&me, veldra_core::forum::BLOCK)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(target, _, _)| target)
                    .collect()
            };
            let people: Vec<_> = blocked
                .iter()
                .map(|(k, p)| {
                    json!({
                        "key": k,
                        "pseudo": p,
                        "posts": counts.get(k).copied().unwrap_or(0),
                        "public": public.contains(k),
                    })
                })
                .collect();
            drop(store);
            Ok(json!({
                "prefs": forum.prefs(),
                "blocked": people,
                "young_days": view::YOUNG_DAYS,
                "new_days": view::NEW_DAYS,
            }))
        }
        (Method::Post, ["moderation"]) => {
            let prefs: Prefs = body(request)?;
            // The followed lists change through "follow".
            let followed = forum.prefs().followed;
            Ok(json!(forum.set_prefs(Prefs { followed, ..prefs })))
        }
        (Method::Get, ["lists"]) => {
            let prefs = forum.prefs();
            let store = forum.store.lock().map_err(|_| internal())?;
            let judge = forum.judge(&store);
            let mine = (!me.is_empty()).then(|| store.list_of(&me)).flatten();
            Ok(json!({
                "lists": view::lists(&store, &judge, &prefs, &me),
                "mine": mine,
            }))
        }
        (Method::Post, ["list"]) => {
            let new: NewList = body_up_to(request, 256 * 1024)?;
            if !forum.receive_list(&new.list) {
                return Err((400, "Liste invalide.".into()));
            }
            Ok(json!({}))
        }
        (Method::Post, ["follow"]) => {
            let f: Follow = body(request)?;
            if !is_hex_key(&f.author) {
                return Err((400, "Liste inconnue.".into()));
            }
            let mut prefs = forum.prefs();
            prefs.followed.retain(|a| *a != f.author);
            if f.on {
                prefs.followed.push(f.author);
            }
            Ok(json!(forum.set_prefs(prefs)))
        }
        (Method::Get, ["review"]) if !me.is_empty() => {
            let skipped: HashSet<String> = skipped(forum).into_iter().collect();
            let store = forum.store.lock().map_err(|_| internal())?;
            let judge = forum.judge(&store);
            Ok(json!(view::review(
                &store,
                &judge,
                &me,
                &blocked_keys,
                &skipped
            )))
        }
        (Method::Post, ["review", "skip"]) => {
            let skip: Skip = body(request)?;
            if !veldra_core::messaging::is_id(&skip.post) {
                return Err((400, "Message introuvable.".into()));
            }
            let mut list = skipped(forum);
            list.retain(|p| *p != skip.post);
            list.push(skip.post);
            let excess = list.len().saturating_sub(MAX_SKIPPED);
            list.drain(..excess);
            let store = forum.store.lock().map_err(|_| internal())?;
            store
                .local_set(
                    "review_skip",
                    &serde_json::to_string(&list).unwrap_or_default(),
                )
                .map_err(|_| internal())?;
            Ok(json!({}))
        }
        (Method::Get, ["journal"]) => {
            let store = forum.store.lock().map_err(|_| internal())?;
            let judge = forum.judge(&store);
            Ok(json!(view::journal(&store, &judge)))
        }
        (Method::Get, ["voters", id]) if veldra_core::messaging::is_id(id) => {
            let store = forum.store.lock().map_err(|_| internal())?;
            let judge = forum.judge(&store);
            let (reports, ok) = view::voters(&store, &judge, id);
            Ok(json!({ "reports": reports, "ok": ok }))
        }
        (Method::Get, ["reports"]) => {
            let store = forum.store.lock().map_err(|_| internal())?;
            let judge = forum.judge(&store);
            Ok(json!(view::my_reports(&store, &judge, &me)))
        }
        _ => Err((404, "Route inconnue.".into())),
    }
}

//! The forum between Veldras: each one serves everything it keeps
//! (`/v1/forum?apres=N`, by pages) and fetches the others' every few
//! minutes, through the same paths as the listings (Iroh first).

use std::collections::HashMap;
use std::net::SocketAddrV4;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tiny_http::{Header, Request, Response};
use veldra_core::forum::{ModList, Post, Signal};
use veldra_core::settings::Settings;

use super::Forum;
use crate::peers::PeerList;

const EVERY: Duration = Duration::from_secs(5 * 60);
const FIRST_AFTER: Duration = Duration::from_secs(90);
/// Entries served at most per page.
const PAGE: usize = 500;
/// Pages fetched from one peer per round.
const PAGES: usize = 20;
const MAX_PEERS: usize = 50;
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// An entry of the feed.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Entry {
    Post(Box<Post>),
    Signal(Signal),
    List(Box<ModList>),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub next: i64,
    pub more: bool,
}

impl Forum {
    /// A page of the feed, after `after`.
    pub fn page(&self, after: i64) -> Page {
        let rows = self
            .store
            .lock()
            .ok()
            .and_then(|s| s.feed_since(after, PAGE + 1).ok())
            .unwrap_or_default();
        let more = rows.len() > PAGE;
        let rows: Vec<_> = rows.into_iter().take(PAGE).collect();
        let next = rows.last().map(|(seq, _, _)| *seq).unwrap_or(after);
        let entries = rows
            .into_iter()
            .filter_map(|(_, kind, json)| match kind.as_str() {
                "post" => serde_json::from_str(&json)
                    .ok()
                    .map(|p| Entry::Post(Box::new(p))),
                "signal" => serde_json::from_str(&json).ok().map(Entry::Signal),
                "list" => serde_json::from_str(&json)
                    .ok()
                    .map(|l| Entry::List(Box::new(l))),
                _ => None,
            })
            .collect();
        Page {
            entries,
            next,
            more,
        }
    }

    /// Takes in a page from a peer: posts first (signals often point to
    /// them). Returns how many entries were new.
    pub fn take(&self, page: Page) -> usize {
        let mut posts: Vec<Post> = Vec::new();
        let mut rest = Vec::new();
        for e in page.entries {
            match e {
                Entry::Post(p) => posts.push(*p),
                other => rest.push(other),
            }
        }
        // Topics before their replies, then by date: the quotas count in order.
        posts.sort_by_key(|p| (p.sent_at, !p.is_topic()));
        let mut new = posts.iter().filter(|p| self.receive_post(p)).count();
        for e in rest {
            new += usize::from(match e {
                Entry::Signal(s) => self.receive_signal(&s),
                Entry::List(l) => self.receive_list(&l),
                Entry::Post(_) => false,
            });
        }
        new
    }
}

/// Serves the feed (`/v1/forum?apres=<sequence>`); returns the request if it
/// is not for the forum.
pub fn handle(forum: &Forum, request: Request, enabled: bool) -> Option<Request> {
    let Some(after) = request.url().strip_prefix("/v1/forum?apres=") else {
        return Some(request);
    };
    let json = Header::from_bytes("Content-Type", "application/json").expect("valid header");
    let response = match after.parse::<i64>().ok().filter(|_| enabled) {
        Some(after) => {
            Response::from_string(serde_json::to_string(&forum.page(after)).unwrap_or_default())
        }
        None => Response::from_string("{}").with_status_code(404),
    };
    let _ = request.respond(response.with_header(json));
    None
}

/// Same, with the forum of this service.
pub fn handle_shared(request: Request, enabled: bool) -> Option<Request> {
    match super::shared() {
        Some(forum) => handle(forum, request, enabled),
        None => Some(request),
    }
}

pub fn start(
    rt: &tokio::runtime::Handle,
    forum: Arc<Forum>,
    settings: Arc<RwLock<Settings>>,
    peers: PeerList,
) {
    rt.spawn(run(forum, settings, peers));
}

async fn run(forum: Arc<Forum>, settings: Arc<RwLock<Settings>>, peers: PeerList) {
    let Ok(client) = crate::safe_http::peer_client(Duration::from_secs(30), Duration::from_secs(5))
    else {
        return;
    };
    let mut cursors: HashMap<SocketAddrV4, i64> = HashMap::new();
    crate::disk_sleep::pause(FIRST_AFTER).await;
    loop {
        if settings.read().map(|s| s.sources.peers).unwrap_or(false) {
            pull_all(&client, &forum, &peers, &mut cursors).await;
        }
        let f = forum.clone();
        let _ = tokio::task::spawn_blocking(move || f.tidy()).await;
        crate::disk_sleep::pause(EVERY).await;
    }
}

async fn pull_all(
    client: &reqwest::Client,
    forum: &Arc<Forum>,
    peers: &PeerList,
    cursors: &mut HashMap<SocketAddrV4, i64>,
) {
    let mut tasks = tokio::task::JoinSet::new();
    for peer in crate::peers::usable(peers).into_iter().take(MAX_PEERS) {
        let after = cursors.get(&peer).copied().unwrap_or(0);
        let (client, forum) = (client.clone(), forum.clone());
        tasks.spawn(async move {
            let mut cursor = after;
            for _ in 0..PAGES {
                let url = format!("http://{peer}/v1/forum?apres={cursor}");
                let Ok(page) = fetch(&client, &url).await else {
                    break;
                };
                let (next, more) = (page.next, page.more);
                let f = forum.clone();
                let _ = tokio::task::spawn_blocking(move || f.take(page)).await;
                if next <= cursor {
                    break;
                }
                cursor = next;
                if !more {
                    break;
                }
            }
            (peer, cursor)
        });
    }
    while let Some(Ok((peer, cursor))) = tasks.join_next().await {
        cursors.insert(peer, cursor);
    }
}

async fn fetch(client: &reqwest::Client, url: &str) -> anyhow::Result<Page> {
    let mut resp = client.get(url).send().await?.error_for_status()?;
    let mut raw = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        raw.extend_from_slice(&chunk);
        anyhow::ensure!(raw.len() <= MAX_BYTES, "réponse trop lourde");
    }
    let mut page: Page = serde_json::from_slice(&raw)?;
    page.entries.truncate(PAGE);
    Ok(page)
}

#[cfg(test)]
mod tests {
    use super::*;
    use veldra_core::forum::{Draft, USEFUL};
    use veldra_core::Identity;

    #[test]
    fn a_page_passes_from_one_forum_to_another() {
        let (a, b) = (Forum::in_memory(), Forum::in_memory());
        let alice = Identity::generate();
        let t = a
            .post_local(
                Post::new(
                    &alice,
                    "alice",
                    Draft {
                        category: "talk".into(),
                        title: "Salut".into(),
                        text: "Premier".into(),
                        ..Draft::default()
                    },
                    super::super::now(),
                )
                .unwrap(),
                None,
            )
            .unwrap();
        let bob = Identity::generate();
        assert!(a.receive_signal(
            &Signal::new(&bob, USEFUL, &t.id, "", true, super::super::now()).unwrap()
        ));
        let page = a.page(0);
        assert_eq!(page.entries.len(), 2);
        assert!(!page.more);
        // Through JSON, as on the network.
        let page: Page = serde_json::from_str(&serde_json::to_string(&page).unwrap()).unwrap();
        assert_eq!(b.take(page), 2);
        assert_eq!(b.page(0).entries.len(), 2);
        assert!(a.page(a.page(0).next).entries.is_empty());
    }
}

//! Forum without moderators (#230), application side: posts, "useful"
//! marks, reports, blocks and moderation lists are signed here with the
//! session identity, then handed to the service (`/v1/forum/...`), which
//! checks them, does the proof of work and passes them on to the others.

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;
use veldra_core::forum::{
    Draft, ModList, Post, Signal, APPEAL, AUTHOR_FOLD, BLOCK, CLOSED, OK, REASONS, REPORT, SLOW,
    SOLVED, USEFUL,
};
use veldra_core::messaging::{is_hex_key, is_id};

use crate::commands::{CommandResult, LOCKED};
use crate::proxy::service;
use crate::state::AppState;

const NOT_SIGNED_IN: &str = "Vous n'êtes pas connecté.";

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn with_session<T>(
    state: &State<'_, AppState>,
    f: impl FnOnce(&veldra_core::Session) -> CommandResult<T>,
) -> CommandResult<T> {
    let session = state.session.lock().map_err(|_| LOCKED)?;
    f(session.as_ref().ok_or(NOT_SIGNED_IN)?)
}

/// Public key of the open session ("" when signed out).
fn me(state: &State<'_, AppState>) -> String {
    with_session(state, |s| Ok(s.identity.public_key_hex())).unwrap_or_default()
}

/// Signs and sends a signal (useful mark, report or block).
async fn signal(
    state: &State<'_, AppState>,
    kind: &str,
    target: &str,
    reason: &str,
    on: bool,
) -> CommandResult<Value> {
    let signal = with_session(state, |s| {
        Signal::new(&s.identity, kind, target, reason, on, now()).map_err(|e| e.to_string())
    })?;
    service(
        "POST",
        "/v1/forum/signal".into(),
        Some(json!({ "signal": signal })),
    )
    .await
}

/// Topics of a category ("" for all), unfolded then folded.
#[tauri::command]
pub async fn forum_topics(category: String, state: State<'_, AppState>) -> CommandResult<Value> {
    let category: String = category.chars().filter(char::is_ascii_lowercase).collect();
    service(
        "GET",
        format!("/v1/forum/topics?category={category}&me={}", me(&state)),
        None,
    )
    .await
}

/// A topic and its replies ("thread", "useful" or "recent").
#[tauri::command]
pub async fn forum_topic(
    id: String,
    sort: String,
    state: State<'_, AppState>,
) -> CommandResult<Value> {
    if !is_id(&id) {
        return Err("Sujet introuvable.".into());
    }
    let sort: String = sort.chars().filter(char::is_ascii_lowercase).collect();
    service(
        "GET",
        format!("/v1/forum/topic/{id}?sort={sort}&me={}", me(&state)),
        None,
    )
    .await
}

#[derive(Deserialize)]
pub struct NewPost {
    #[serde(default)]
    topic: Option<String>,
    #[serde(default)]
    parent: Option<String>,
    #[serde(default)]
    category: String,
    #[serde(default)]
    title: String,
    text: String,
}

/// Writes a topic (no `topic`) or a reply. The service adds the proof of
/// work (a second or two) before keeping it.
#[tauri::command]
pub async fn forum_post(post: NewPost, state: State<'_, AppState>) -> CommandResult<Value> {
    let signed = with_session(&state, |s| {
        let draft = Draft {
            topic: post.topic,
            parent: post.parent,
            category: post.category,
            title: post.title,
            text: post.text,
        };
        Post::new(&s.identity, &s.pseudo, draft, now()).map_err(|e| e.to_string())
    })?;
    service(
        "POST",
        "/v1/forum/post".into(),
        Some(json!({ "post": signed })),
    )
    .await
}

/// "Useful" on a post (or taken back).
#[tauri::command]
pub async fn forum_useful(
    post: String,
    on: bool,
    state: State<'_, AppState>,
) -> CommandResult<Value> {
    signal(&state, USEFUL, &post, "", on).await
}

/// Who found a post useful.
#[tauri::command]
pub async fn forum_useful_people(post: String, state: State<'_, AppState>) -> CommandResult<Value> {
    if !is_id(&post) {
        return Err("Message introuvable.".into());
    }
    service(
        "GET",
        format!("/v1/forum/useful/{post}?me={}", me(&state)),
        None,
    )
    .await
}

/// Reports a post (or withdraws the report).
#[tauri::command]
pub async fn forum_report(
    post: String,
    reason: String,
    on: bool,
    state: State<'_, AppState>,
) -> CommandResult<Value> {
    // A withdrawal needs a valid reason too (older versions check it); which
    // one does not matter.
    let reason = if !on && reason.is_empty() {
        REASONS[0].to_owned()
    } else {
        reason
    };
    signal(&state, REPORT, &post, &reason, on).await
}

/// "Acceptable": a vote against the reports on a post (or taken back).
#[tauri::command]
pub async fn forum_ok(post: String, on: bool, state: State<'_, AppState>) -> CommandResult<Value> {
    signal(&state, OK, &post, "", on).await
}

/// Contests the fold of one of my posts, once, in one sentence.
#[tauri::command]
pub async fn forum_appeal(
    post: String,
    text: String,
    state: State<'_, AppState>,
) -> CommandResult<Value> {
    let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() || text.chars().count() > veldra_core::forum::MAX_APPEAL {
        return Err(format!(
            "Expliquez en une phrase (au plus {} caractères).",
            veldra_core::forum::MAX_APPEAL
        ));
    }
    signal(&state, APPEAL, &post, &text, true).await
}

/// Tools of the author of a topic: "solved" (a reply), "slow" (the topic,
/// reason = minutes), "closed" (the topic), "author_fold" (a reply, reason =
/// why). The service keeps them only from the author of the topic.
#[tauri::command]
pub async fn forum_tool(
    kind: String,
    target: String,
    reason: String,
    on: bool,
    state: State<'_, AppState>,
) -> CommandResult<Value> {
    let kind = [SOLVED, SLOW, CLOSED, AUTHOR_FOLD]
        .into_iter()
        .find(|k| *k == kind)
        .ok_or("Action inconnue.")?;
    // A withdrawal still carries a valid reason.
    let reason = match (kind, on, reason.is_empty()) {
        (SLOW, false, true) => "10".to_owned(),
        (AUTHOR_FOLD, false, true) => "offtopic".to_owned(),
        _ => reason,
    };
    signal(&state, kind, &target, &reason, on).await
}

/// "Help moderate": posts waiting for opinions, and mine so far.
#[tauri::command]
pub async fn forum_review(state: State<'_, AppState>) -> CommandResult<Value> {
    service("GET", format!("/v1/forum/review?me={}", me(&state)), None).await
}

/// "I don't know": the post leaves my queue.
#[tauri::command]
pub async fn forum_review_skip(post: String) -> CommandResult<Value> {
    if !is_id(&post) {
        return Err("Message introuvable.".into());
    }
    service(
        "POST",
        "/v1/forum/review/skip".into(),
        Some(json!({ "post": post })),
    )
    .await
}

/// What the community folded, restored, moved… in the last 30 days.
#[tauri::command]
pub async fn forum_journal() -> CommandResult<Value> {
    service("GET", "/v1/forum/journal".into(), None).await
}

/// Who reported a post, who found it acceptable.
#[tauri::command]
pub async fn forum_voters(post: String) -> CommandResult<Value> {
    if !is_id(&post) {
        return Err("Message introuvable.".into());
    }
    service("GET", format!("/v1/forum/voters/{post}"), None).await
}

/// A web address written in the forum, once the user confirmed it: https
/// only, nothing that could pass for an option.
pub fn is_forum_link(url: &str) -> bool {
    url.starts_with("https://")
        && url.len() > "https://".len()
        && url.len() <= 2000
        && url.bytes().all(|b| b.is_ascii_graphic())
}

#[tauri::command]
pub fn forum_open_link(url: String) -> CommandResult<()> {
    if !is_forum_link(&url) {
        return Err("Adresse refusée : seules les adresses https:// s'ouvrent.".into());
    }
    crate::system::open_in_browser(&url)
}

/// Blocks someone (their posts fold on this PC, in the chat too) and sends
/// the signed "blocked" signal; or unblocks. Only called when the user ticks
/// the box that says the block is public: blocking from the chat stays on
/// this PC. Unblocking withdraws the signal, if one was ever sent (the
/// service ignores the withdrawal of a signal it never had).
#[tauri::command]
pub async fn forum_block(
    user: String,
    pseudo: String,
    on: bool,
    state: State<'_, AppState>,
) -> CommandResult<Value> {
    if !is_hex_key(&user) {
        return Err("Personne inconnue.".into());
    }
    if on {
        service(
            "POST",
            "/v1/messagerie/masques".into(),
            Some(json!({ "user": user, "pseudo": pseudo })),
        )
        .await?;
    } else {
        service("DELETE", format!("/v1/messagerie/masques/{user}"), None).await?;
    }
    block_signal(&state, &user, on).await;
    Ok(json!({}))
}

/// The signed "blocked" signal. Best effort: the block itself is done.
async fn block_signal(state: &State<'_, AppState>, user: &str, on: bool) {
    if me(state) != user {
        let _ = signal(state, BLOCK, user, "", on).await;
    }
}

/// "My moderation": settings, people blocked (and whether I made the
/// block public on the forum).
#[tauri::command]
pub async fn forum_moderation(state: State<'_, AppState>) -> CommandResult<Value> {
    service(
        "GET",
        format!("/v1/forum/moderation?me={}", me(&state)),
        None,
    )
    .await
}

#[tauri::command]
pub async fn forum_moderation_save(prefs: Value) -> CommandResult<Value> {
    service("POST", "/v1/forum/moderation".into(), Some(prefs)).await
}

/// Published moderation lists, and mine.
#[tauri::command]
pub async fn forum_lists(state: State<'_, AppState>) -> CommandResult<Value> {
    service("GET", format!("/v1/forum/lists?me={}", me(&state)), None).await
}

#[tauri::command]
pub async fn forum_follow(author: String, on: bool) -> CommandResult<Value> {
    service(
        "POST",
        "/v1/forum/follow".into(),
        Some(json!({ "author": author, "on": on })),
    )
    .await
}

/// Publishes (or updates) my moderation list.
#[tauri::command]
pub async fn forum_list_publish(
    name: String,
    about: String,
    posts: Vec<String>,
    authors: Vec<String>,
    state: State<'_, AppState>,
) -> CommandResult<Value> {
    let list = with_session(&state, |s| {
        ModList::new(&s.identity, &s.pseudo, &name, &about, posts, authors, now())
            .map_err(|e| e.to_string())
    })?;
    service(
        "POST",
        "/v1/forum/list".into(),
        Some(json!({ "list": list })),
    )
    .await
}

/// My reports.
#[tauri::command]
pub async fn forum_reports(state: State<'_, AppState>) -> CommandResult<Value> {
    service("GET", format!("/v1/forum/reports?me={}", me(&state)), None).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_https_links_open() {
        assert!(is_forum_link("https://example.org/page?a=1&b=2"));
        assert!(!is_forum_link("http://example.org"));
        assert!(!is_forum_link("https://"));
        assert!(!is_forum_link("https://exa mple.org"));
        assert!(!is_forum_link("file:///etc/passwd"));
        assert!(!is_forum_link("https://x.org/\u{0}"));
    }
}

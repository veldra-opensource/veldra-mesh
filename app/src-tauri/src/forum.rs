//! Forum without moderators (#230), application side: posts, "useful"
//! marks, reports, blocks and moderation lists are signed here with the
//! session identity, then handed to the service (`/v1/forum/...`), which
//! checks them, does the proof of work and passes them on to the others.

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::State;
use veldra_core::forum::{Draft, ModList, Post, Signal, BLOCK, REPORT, USEFUL};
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
    signal(&state, REPORT, &post, &reason, on).await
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

/// "My moderation": settings, people blocked.
#[tauri::command]
pub async fn forum_moderation() -> CommandResult<Value> {
    service("GET", "/v1/forum/moderation".into(), None).await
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

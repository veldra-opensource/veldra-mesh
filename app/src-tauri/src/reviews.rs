//! Relay to the rating and review routes of a listing (see
//! `veldrad::reviews`). The service redoes all validations; here we
//! only check the identifier put in the address.

use serde_json::{json, Value};

use crate::commands::CommandResult;
use crate::proxy::service;

fn path(id: &str) -> CommandResult<String> {
    if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("/v1/catalogue/fiche/{id}/avis"))
    } else {
        Err("Fiche introuvable.".into())
    }
}

#[tauri::command]
pub async fn listing_reviews(id: String) -> CommandResult<Value> {
    service("GET", path(&id)?, None).await
}

#[tauri::command]
pub async fn listing_review_write(
    id: String,
    rating: u8,
    text: String,
    pseudo: String,
) -> CommandResult<Value> {
    let body = json!({ "rating": rating, "text": text, "pseudo": pseudo });
    service("POST", path(&id)?, Some(body)).await
}

#[tauri::command]
pub async fn listing_review_withdraw(id: String) -> CommandResult<Value> {
    service("DELETE", path(&id)?, None).await
}

/// Answers to "is this listing bare?" (#29).
#[tauri::command]
pub async fn listing_bare_votes(id: String) -> CommandResult<Value> {
    service("GET", bare_path(&id)?, None).await
}

/// My answer: `true` bare, `false` not bare, `null` withdrawn.
#[tauri::command]
pub async fn listing_bare_vote(
    id: String,
    value: Option<bool>,
    pseudo: String,
) -> CommandResult<Value> {
    let body = json!({ "value": value, "pseudo": pseudo });
    service("POST", bare_path(&id)?, Some(body)).await
}

fn bare_path(id: &str) -> CommandResult<String> {
    path(id).map(|p| p.replace("/avis", "/vide"))
}

//! Relay to the removal vote routes of a listing (see
//! `veldrad::removals`). The service redoes all validations; here we
//! only check the identifier put in the address.

use serde_json::{json, Value};

use crate::commands::CommandResult;
use crate::proxy::service;

fn path(id: &str) -> CommandResult<String> {
    if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("/v1/catalogue/fiche/{id}/suppression"))
    } else {
        Err("Fiche introuvable.".into())
    }
}

#[tauri::command]
pub async fn listing_removal(id: String) -> CommandResult<Value> {
    service("GET", path(&id)?, None).await
}

#[tauri::command]
pub async fn listing_removal_vote(id: String, reason: String) -> CommandResult<Value> {
    service("POST", path(&id)?, Some(json!({ "reason": reason }))).await
}

#[tauri::command]
pub async fn listing_removal_withdraw(id: String) -> CommandResult<Value> {
    service("DELETE", path(&id)?, None).await
}

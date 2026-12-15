//! Local API routes for the removal votes of a listing
//! (`/v1/catalogue/fiche/{id}/suppression`). The vote is signed here, with
//! the sharing key of this PC, then passed to peers along with the rest of
//! the catalogue (see `catalogue::removals` and `peers`).

use serde::Deserialize;
use serde_json::json;
use tiny_http::{Method, Request};
use veldra_core::removal::{RemovalBody, REASONS, REMOVAL_VERSION};

use crate::api::{body, internal, Reply, Services};

#[derive(Deserialize)]
struct Write {
    reason: String,
}

/// Response if the address is one of ours, otherwise `None`.
pub fn route(s: &Services, request: &mut Request, parts: &[&str]) -> Option<Reply> {
    let ["v1", "catalogue", "fiche", id, "suppression"] = parts else {
        return None;
    };
    let method = request.method().clone();
    let me = s.review_key.public_key_hex();
    let reply = (|| {
        let id = s.readers.get().current_id(id).map_err(internal)?;
        crate::api::hidden_adult(s, &id)?;
        match method {
            Method::Get => {
                let cat = s.catalogue.lock().map_err(internal)?;
                Ok(json!(cat.removals_of(&id, &me).map_err(internal)?))
            }
            Method::Post => {
                let w: Write = body(request)?;
                if !REASONS.contains(&w.reason.as_str()) {
                    return Err((400, "unknown reason".into()));
                }
                write(s, &id, w.reason)
            }
            Method::Delete => write(s, &id, String::new()),
            _ => Err((405, "method not allowed".into())),
        }
    })();
    Some(reply)
}

/// Signs and stores the vote (or its withdrawal), recounts the masked
/// listings, then returns the listing's votes.
fn write(s: &Services, id: &str, reason: String) -> Reply {
    let cat = s.catalogue.lock().map_err(internal)?;
    let Some(target) = cat.review_target(id).map_err(internal)? else {
        return Err((404, "listing not found".into()));
    };
    let me = s.review_key.public_key_hex();
    // Two votes in the same second: the second must still replace the first.
    let now = crate::import::text::now();
    let written_at = match cat.removal_written_at(&target, &me).map_err(internal)? {
        Some(last) => now.max(last + 1),
        None => now,
    };
    let vote = RemovalBody {
        version: REMOVAL_VERSION,
        target,
        reason,
        author: me.clone(),
        written_at,
    }
    .sign(&s.review_key)
    .map_err(|e| (400, e.to_string()))?;
    cat.insert_removal(&vote, now, true).map_err(|e| (400, e))?;
    cat.refresh_removed(now).map_err(internal)?;
    Ok(json!(cat.removals_of(id, &me).map_err(internal)?))
}

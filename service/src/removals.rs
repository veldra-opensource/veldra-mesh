//! Local API routes for the removal votes of a listing
//! (`/v1/catalogue/fiche/{id}/suppression`). The vote is signed here, with
//! the sharing key of this PC, then passed to peers along with the rest of
//! the catalogue (see `catalogue::removals` and `peers`).

use serde::Deserialize;
use serde_json::json;
use tiny_http::{Method, Request};
use veldra_core::removal::{RemovalBody, KEEP, REASONS, REMOVAL_VERSION};

use crate::api::{body, internal, Reply, Services};

#[derive(Deserialize)]
struct Write {
    reason: String,
}

/// Response if the address is one of ours, otherwise `None`.
pub fn route(s: &Services, request: &mut Request, parts: &[&str]) -> Option<Reply> {
    // The log takes a query string (`?jours=N`): match on the path alone.
    let path = without_query(parts);
    if let ["v1", "moderation", rest @ ..] = path.as_slice() {
        return Some(journal(s, request, rest));
    }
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
                if w.reason != KEEP && !REASONS.contains(&w.reason.as_str()) {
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

/// `parts` with the query string cut off the last segment.
fn without_query<'a>(parts: &[&'a str]) -> Vec<&'a str> {
    let mut path = parts.to_vec();
    if let Some(last) = path.last_mut() {
        *last = last.split('?').next().unwrap_or("");
    }
    path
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

/// Days the moderation log looks back by default.
const LOG_DAYS: u64 = 30;
const LOG_LINES: u32 = 300;

/// Public moderation log (#238): listings masked or restored by vote, forum
/// posts folded by the community and authors lowered by the anti-spam.
/// `GET /v1/moderation?jours=N`, and `GET /v1/moderation/fiche/{id}` for the
/// voices on one listing.
fn journal(s: &Services, request: &Request, rest: &[&str]) -> Reply {
    if request.method() != &Method::Get {
        return Err((405, "method not allowed".into()));
    }
    let now = crate::import::text::now();
    match rest {
        [] => {
            let days = request
                .url()
                .split_once("jours=")
                .and_then(|(_, v)| v.split('&').next()?.parse::<u64>().ok())
                .unwrap_or(LOG_DAYS)
                .clamp(1, 90);
            let since = now.saturating_sub(days * 24 * 3600);
            let (listings, total) = {
                let reader = s.readers.get();
                let log = reader.removal_log(since, LOG_LINES).map_err(internal)?;
                let total = reader.listing_count().map_err(internal)?;
                (log, total)
            };
            Ok(json!({
                "days": days,
                "listings": listings,
                "forum": s.forum.moderation(since),
                "catalogue_total": total,
            }))
        }
        ["fiche", id] => {
            let me = s.review_key.public_key_hex();
            let reader = s.readers.get();
            let id = reader.current_id(id).map_err(internal)?;
            Ok(json!({ "voices": reader.removal_voices(&id, &me, now).map_err(internal)? }))
        }
        _ => Err((404, "not found".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::without_query;

    #[test]
    fn the_query_string_does_not_hide_the_moderation_route() {
        assert_eq!(
            without_query(&["v1", "moderation?jours=30"]),
            ["v1", "moderation"]
        );
        assert_eq!(
            without_query(&["v1", "moderation", "fiche", "abc"]),
            ["v1", "moderation", "fiche", "abc"]
        );
    }
}

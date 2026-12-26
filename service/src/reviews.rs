//! Local API routes for the ratings and reviews of a listing
//! (`/v1/catalogue/fiche/{id}/avis`). The review is signed here, with the sharing
//! key of this PC, then passed to peers along with the rest of the catalogue
//! (see `catalogue::reviews` and `peers`).

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;
use serde_json::json;
use tiny_http::{Method, Request};
use veldra_core::review::{clean_text, ReviewBody, MAX_NAME, REVIEW_VERSION};

use crate::api::{body, internal, Reply, Services};

#[derive(Deserialize)]
struct Vote {
    /// `true` the listing is bare, `false` it is not, `null` withdraws.
    value: Option<bool>,
    #[serde(default)]
    pseudo: String,
}

#[derive(Deserialize)]
struct Write {
    rating: u8,
    #[serde(default)]
    text: String,
    #[serde(default)]
    pseudo: String,
}

/// Response if the address is one of ours, otherwise `None`.
pub fn route(s: &Services, request: &mut Request, parts: &[&str]) -> Option<Reply> {
    if let ["v1", "catalogue", "fiche", id, "vide"] = parts {
        return Some(vote(s, request, id));
    }
    let ["v1", "catalogue", "fiche", id, "avis"] = parts else {
        return None;
    };
    let method = request.method().clone();
    let me = s.review_key.public_key_hex();
    let reply = (|| {
        let id = s.readers.get().current_id(id).map_err(internal)?;
        crate::api::hidden_adult(s, &id)?;
        match method {
            Method::Get => {
                let board = s.readers.get().reviews_of(&id, &me).map_err(internal)?;
                Ok(json!(board))
            }
            Method::Post => {
                let w: Write = body(request)?;
                if !(1..=5).contains(&w.rating) {
                    return Err((400, "Choisissez une note de 1 à 5 étoiles.".into()));
                }
                let bare = mine(s, &id, &me)?.and_then(|m| m.2);
                write(s, &id, w.rating, clean_text(&w.text), &w.pseudo, bare)?;
                board(s, &id, &me)
            }
            Method::Delete => {
                let name = s
                    .readers
                    .get()
                    .reviews_of(&id, &me)
                    .map_err(internal)?
                    .mine
                    .map(|m| m.author_name)
                    .unwrap_or_default();
                // The bare vote, if any, stays.
                let bare = mine(s, &id, &me)?.and_then(|m| m.2);
                write(s, &id, 0, String::new(), &name, bare)?;
                board(s, &id, &me)
            }
            _ => Err((405, "Méthode non prise en charge.".into())),
        }
    })();
    Some(reply)
}

fn board(s: &Services, id: &str, me: &str) -> Reply {
    let board = s.readers.get().reviews_of(id, me).map_err(internal)?;
    Ok(json!(board))
}

/// My review of a listing: stars, text and bare vote.
type MyReview = (u8, String, Option<bool>);

/// My current review on listing `id`.
fn mine(s: &Services, id: &str, me: &str) -> Result<Option<MyReview>, (u16, String)> {
    let cat = s.readers.get();
    let Some(target) = cat.review_target(id).map_err(internal)? else {
        return Ok(None);
    };
    cat.my_review(&target, me).map_err(internal)
}

/// `/v1/catalogue/fiche/{id}/vide`: GET the answers to "is this listing
/// bare?", POST mine. The answer is signed with my review of the listing
/// (stars and text kept), so it reaches peers the same way.
fn vote(s: &Services, request: &mut Request, id: &str) -> Reply {
    let me = s.review_key.public_key_hex();
    let id = s.readers.get().current_id(id).map_err(internal)?;
    crate::api::hidden_adult(s, &id)?;
    match request.method() {
        Method::Get => {}
        Method::Post => {
            let v: Vote = body(request)?;
            let (rating, text, _) = mine(s, &id, &me)?.unwrap_or_default();
            write(s, &id, rating, text, &v.pseudo, v.value)?;
        }
        _ => return Err((405, "Méthode non prise en charge.".into())),
    }
    let votes = s.readers.get().bare_votes(&id, &me).map_err(internal)?;
    Ok(json!(votes))
}

/// The bare listings depend on the ratings too: recomputed off the request,
/// once for several votes in a row.
fn refresh_bare_soon(s: &Services) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    if WAITING.swap(true, Ordering::AcqRel) {
        return;
    }
    let (readers, catalogue) = (s.readers.clone(), s.catalogue.clone());
    s.rt.spawn_blocking(move || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        WAITING.store(false, Ordering::Release);
        crate::catalogue::refresh_in_background(&readers, &catalogue);
    });
}

/// Signs and stores the review (or its revocation).
fn write(
    s: &Services,
    id: &str,
    rating: u8,
    text: String,
    pseudo: &str,
    bare: Option<bool>,
) -> Result<(), (u16, String)> {
    let cat = s.catalogue.lock().map_err(internal)?;
    let Some(target) = cat.review_target(id).map_err(internal)? else {
        return Err((404, "Fiche introuvable.".into()));
    };
    let me = s.review_key.public_key_hex();
    // Two reviews in the same second: the second must still replace the first.
    let now = crate::import::text::now();
    let written_at = match cat.review_written_at(&target, &me).map_err(internal)? {
        Some(last) => now.max(last + 1),
        None => now,
    };
    let pseudo: String = pseudo.trim().chars().take(MAX_NAME).collect();
    let pseudo = pseudo.trim();
    let review = ReviewBody {
        version: REVIEW_VERSION,
        target,
        rating,
        text,
        author: me.clone(),
        author_name: if pseudo.is_empty() || pseudo.chars().any(char::is_control) {
            "Anonyme".into()
        } else {
            pseudo.to_owned()
        },
        written_at,
        bare,
    }
    .sign(&s.review_key)
    .map_err(|e| (400, e.to_string()))?;
    cat.insert_review(&review, now, true)
        .map_err(|e| (400, e))?;
    // My rating weighs the most on the sharer's reputation.
    let _ = cat.refresh_reputation(now);
    drop(cat);
    refresh_bare_soon(s);
    Ok(())
}

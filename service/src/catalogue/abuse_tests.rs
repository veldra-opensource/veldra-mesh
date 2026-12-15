//! Abuse audit (catalogue): each test plays an attack from a hostile peer
//! and asserts what happens TODAY. A test that starts failing means the
//! hole was closed: turn it into a regression test that asserts the refusal.

use std::collections::BTreeMap;
use std::sync::Mutex;

use veldra_core::complement::{Complement, ComplementBody, COMPLEMENT_VERSION};
use veldra_core::listing::{Category, Listing, ListingBody, FORMAT_VERSION};
use veldra_core::review::{Review, ReviewBody, REVIEW_VERSION};
use veldra_core::Identity;

use super::Catalogue;

fn now() -> u64 {
    crate::import::text::now()
}

fn listing(key: &Identity, title: &str, description: &str, at: u64) -> Listing {
    ListingBody {
        version: FORMAT_VERSION,
        category: Category::Film,
        title: title.into(),
        year: Some(2024),
        description: description.into(),
        tags: vec![],
        details: BTreeMap::new(),
        external_ids: BTreeMap::new(),
        size_bytes: 1_000_000,
        magnet: None,
        image_hex: None,
        licence: String::new(),
        publisher: key.public_key_hex(),
        publisher_name: "spam".into(),
        published_at: at,
    }
    .sign(key)
    .unwrap()
}

fn complement(target: &str, key: &Identity, overview: &str, at: u64) -> Complement {
    ComplementBody {
        version: COMPLEMENT_VERSION,
        listing: target.into(),
        tmdb: 603,
        kind: "movie".into(),
        original_title: "BUY NOW".into(),
        original_language: "en".into(),
        year: Some(1999),
        genres: vec![],
        runtime: None,
        overview: overview.into(),
        // A JPEG header is enough: any picture (an ad banner) goes through.
        image_hex: Some("ffd8ffe000104a464946".into()),
        publisher: key.public_key_hex(),
        published_at: at,
    }
    .sign(key)
    .unwrap()
}

fn review(target: &str, key: &Identity, rating: u8, text: &str, at: u64) -> Review {
    ReviewBody {
        version: REVIEW_VERSION,
        target: target.into(),
        rating,
        text: text.into(),
        author: key.public_key_hex(),
        author_name: "bot".into(),
        written_at: at,
        bare: None,
    }
    .sign(key)
    .unwrap()
}

/// A peer listing from an honest sharer, without poster nor summary.
fn honest_peer_listing(cat: &Mutex<Catalogue>) -> String {
    let honest = Identity::generate();
    let l = listing(&honest, "Night of the Living Dead", "", now() - 3600);
    let daily = crate::quotas::Daily::default();
    let added = crate::peers::admit(cat, &daily, std::slice::from_ref(&l), &BTreeMap::new());
    assert_eq!(added, Ok(1));
    l.id()
}

/// ATTACK 1 — sybil keys: a key costs nothing, so the per-key quota
/// (500/day, 2,000 in all without a stamp) multiplies with the keys.
#[test]
fn abuse_sybil_keys_multiply_the_listing_quota() {
    let cat = Mutex::new(Catalogue::in_memory().unwrap());
    let daily = crate::quotas::Daily::default();
    let t = now();
    let mut accepted = 0;
    // 20 throwaway keys, 10 listings each (the test quota is 3/day per key).
    for k in 0..20 {
        let key = Identity::generate();
        let page: Vec<Listing> = (0..10)
            .map(|i| {
                listing(
                    &key,
                    &format!("FREE IPTV {k}-{i} >>> cheap-iptv.example"),
                    "",
                    t,
                )
            })
            .collect();
        accepted += crate::peers::admit(&cat, &daily, &page, &BTreeMap::new()).unwrap();
    }
    // One key alone gets 3; twenty keys get 60: the limit is per key, not per peer.
    assert_eq!(accepted, 60);
}

/// ATTACK 2 — advertising text: nothing looks at the content (links,
/// phone numbers, the same text 1,000 times).
#[test]
fn abuse_ad_text_and_links_are_accepted() {
    let cat = Mutex::new(Catalogue::in_memory().unwrap());
    let daily = crate::quotas::Daily::default();
    let key = Identity::generate();
    let ad = "🔥 PROMO 🔥 Netflix 4K 2€/mois → https://cheap-iptv.example ☎ +33 6 00 00 00 00 \
              Telegram @spam_bot "
        .repeat(30);
    let l = listing(
        &key,
        "Dune 2 2024 MULTi 2160p — visit cheap-iptv.example",
        &ad,
        now(),
    );
    assert_eq!(
        crate::peers::admit(&cat, &daily, &[l], &BTreeMap::new()),
        Ok(1)
    );
}

/// ATTACK 3 (closed) — complement hijack: anyone can sign a "complement"
/// (summary + poster) for SOMEONE ELSE's listing. The most recent one used
/// to be shown, so a stranger dating theirs later replaced the honest
/// summary. Now the choice goes by agreement, reputation, then arrival.
#[test]
fn closed_complement_cannot_hijack_by_date() {
    let cat = Mutex::new(Catalogue::in_memory().unwrap());
    let target = honest_peer_listing(&cat);
    let c = cat.lock().unwrap();
    let t = now();
    let honest = Identity::generate();
    assert_eq!(
        c.insert_complement(&complement(&target, &honest, "Zombies.", t - 60)),
        Ok(true)
    );
    let spammer = Identity::generate();
    let ad = "Watch it in 4K on https://cheap-iptv.example";
    assert_eq!(
        c.insert_complement(&complement(&target, &spammer, ad, t + 23 * 3600)),
        Ok(true)
    );
    let shown = c.complement_for(&target).unwrap().unwrap();
    assert_eq!(shown.body.overview, "Zombies.", "the honest summary stays");
    // A badly rated publisher never wins, even if first.
    drop(c);
    let target = honest_peer_listing(&cat);
    let c = cat.lock().unwrap();
    assert_eq!(
        c.insert_complement(&complement(&target, &spammer, ad, t)),
        Ok(true)
    );
    assert_eq!(
        c.insert_complement(&complement(&target, &honest, "Zombies.", t)),
        Ok(true)
    );
    c.db.execute(
        "INSERT OR REPLACE INTO publisher_reputation (publisher, score, weight, reviewers)
         VALUES (?1, -2.0, 3.0, 6)",
        [spammer.public_key_hex()],
    )
    .unwrap();
    let shown = c.complement_for(&target).unwrap().unwrap();
    assert_eq!(shown.body.overview, "Zombies.");
}

/// ATTACK 4 — complement squatting: three throwaway keys take the three
/// slots of a listing; an honest complement is then refused for good.
#[test]
fn abuse_three_keys_lock_complements_forever() {
    let cat = Mutex::new(Catalogue::in_memory().unwrap());
    let target = honest_peer_listing(&cat);
    let c = cat.lock().unwrap();
    let t = now();
    for _ in 0..3 {
        let k = Identity::generate();
        assert_eq!(
            c.insert_complement(&complement(&target, &k, "spam", t - 10)),
            Ok(true)
        );
    }
    let honest = Identity::generate();
    assert_eq!(
        c.insert_complement(&complement(&target, &honest, "Real summary.", t)),
        Ok(false),
        "the honest complement no longer gets in"
    );
}

/// ATTACK 5 — review squatting: 300 throwaway keys fill the per-listing
/// review limit; a real user's review is refused afterwards.
#[test]
fn abuse_fake_reviews_lock_a_listing() {
    let cat = Mutex::new(Catalogue::in_memory().unwrap());
    let target = honest_peer_listing(&cat);
    let c = cat.lock().unwrap();
    let t = now();
    for _ in 0..300 {
        let bot = Identity::generate();
        let r = review(
            &target,
            &bot,
            1,
            "FAKE, go to https://cheap-iptv.example instead",
            t,
        );
        assert_eq!(c.insert_review(&r, t, false), Ok(true));
    }
    let real = Identity::generate();
    let r = review(&target, &real, 5, "Works, thanks!", t);
    assert_eq!(
        c.insert_review(&r, t, false),
        Ok(false),
        "the real review is refused"
    );
}

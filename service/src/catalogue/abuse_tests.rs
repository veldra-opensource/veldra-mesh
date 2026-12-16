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
    let added = crate::peers::admit(
        cat,
        &daily,
        std::slice::from_ref(&l),
        &BTreeMap::new(),
        "198.51.100",
    );
    assert_eq!(added, Ok(1));
    l.id()
}

/// Makes `key` an old key here (a month and five reviews): weight 0.5.
fn make_known(c: &Catalogue, key: &Identity) {
    let old = now() as i64 - 40 * 24 * 3600;
    for i in 0..5 {
        c.db.execute(
            "INSERT INTO reviews (target, author, written_at, rating, received_at, json)
             VALUES (?1, ?2, ?3, 4, ?3, '{}')",
            rusqlite::params![format!("old{i}"), key.public_key_hex(), old],
        )
        .unwrap();
    }
}

/// ATTACK 1 (reduced) — sybil keys: a key costs nothing, so the per-key
/// quota multiplied with the keys. Now one origin brings at most a few
/// brand-new unstamped keys a day (5 in tests, 100 for real); a fresh
/// install still takes everything.
#[test]
fn closed_sybil_keys_from_one_origin_are_capped() {
    let cat = Mutex::new(Catalogue::in_memory().unwrap());
    honest_peer_listing(&cat);
    let daily = crate::quotas::Daily::default();
    let t = now();
    let mut accepted = 0;
    // 20 throwaway keys, 10 listings each (the test quota is 3/day per key).
    for k in 0..20 {
        let key = Identity::generate();
        let page: Vec<Listing> = (0..10)
            .map(|i| listing(&key, &format!("FREE IPTV {k}-{i}"), "", t))
            .collect();
        accepted +=
            crate::peers::admit(&cat, &daily, &page, &BTreeMap::new(), "203.0.113").unwrap();
    }
    assert_eq!(accepted, 5 * 3, "5 new keys from this origin today");
    // Fresh install: no limit on new keys.
    let fresh = Mutex::new(Catalogue::in_memory().unwrap());
    let daily = crate::quotas::Daily::default();
    let mut accepted = 0;
    for k in 0..20 {
        let key = Identity::generate();
        let page = vec![listing(&key, &format!("Film {k}"), "", t)];
        accepted +=
            crate::peers::admit(&fresh, &daily, &page, &BTreeMap::new(), "203.0.113").unwrap();
    }
    assert_eq!(accepted, 20);
}

/// ATTACK 2 (still open for listings) — advertising text in a sharer's
/// OWN listing is accepted: descriptions legitimately carry links (sources,
/// Archive.org). Answer: "Propose removal" (reason spam) and masking the
/// sharer. Strangers' text about others' listings is filtered (see below).
#[test]
fn open_ad_text_in_own_listing_is_accepted() {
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
        crate::peers::admit(&cat, &daily, &[l], &BTreeMap::new(), "198.51.100"),
        Ok(1)
    );
}

/// ATTACK 3 (closed) — complement hijack: anyone can sign a "complement"
/// (summary + poster) for SOMEONE ELSE's listing. The most recent one used
/// to be shown, so a stranger dating theirs later replaced the honest
/// summary. Now the choice goes by agreement, key weight, reputation, then
/// arrival; a summary with an ad is refused; a badly rated key is refused.
#[test]
fn closed_complement_cannot_hijack() {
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
        c.insert_complement(&complement(&target, &spammer, ad, t)),
        Ok(false),
        "ad"
    );
    let fake = "A totally different film.";
    assert_eq!(
        c.insert_complement(&complement(&target, &spammer, fake, t + 23 * 3600)),
        Ok(true)
    );
    let shown = c.complement_for(&target).unwrap().unwrap();
    assert_eq!(shown.body.overview, "Zombies.", "the honest summary stays");
    // A badly rated publisher is refused.
    c.db.execute(
        "INSERT OR REPLACE INTO publisher_reputation (publisher, score, weight, reviewers)
         VALUES (?1, -2.0, 3.0, 6)",
        [spammer.public_key_hex()],
    )
    .unwrap();
    drop(c);
    let target = honest_peer_listing(&cat);
    let c = cat.lock().unwrap();
    assert_eq!(
        c.insert_complement(&complement(&target, &spammer, fake, t)),
        Ok(false)
    );
}

/// ATTACK 4 (closed for established keys) — complement squatting: three
/// throwaway keys took the three slots of a listing for good. Now a
/// heavier key (old, stamped or reliable) pushes the lightest one out.
#[test]
fn closed_squatted_complements_give_way() {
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
    let newcomer = Identity::generate();
    assert_eq!(
        c.insert_complement(&complement(&target, &newcomer, "Summary.", t)),
        Ok(false),
        "same weight: first come first served"
    );
    let honest = Identity::generate();
    make_known(&c, &honest);
    assert_eq!(
        c.insert_complement(&complement(&target, &honest, "Real summary.", t)),
        Ok(true)
    );
    let shown = c.complement_for(&target).unwrap().unwrap();
    assert_eq!(
        shown.body.overview, "Real summary.",
        "the heavier key is shown"
    );
}

/// ATTACK 5 (closed) — review squatting: 300 throwaway keys filled the
/// per-listing limit and real reviews were refused. Now new keys share 50
/// of the 300 places, an established reviewer always gets in, and reviews
/// with an ad are refused.
#[test]
fn closed_fake_reviews_no_longer_lock_a_listing() {
    let cat = Mutex::new(Catalogue::in_memory().unwrap());
    let target = honest_peer_listing(&cat);
    let c = cat.lock().unwrap();
    let t = now();
    let ad = review(
        &target,
        &Identity::generate(),
        1,
        "go to https://cheap-iptv.example",
        t,
    );
    assert_eq!(c.insert_review(&ad, t, false), Ok(false), "ad refused");
    let kept = (0..300)
        .filter(|_| {
            let r = review(&target, &Identity::generate(), 1, "FAKE", t);
            c.insert_review(&r, t, false) == Ok(true)
        })
        .count();
    assert_eq!(kept, 50, "new keys share 50 places");
    let real = Identity::generate();
    make_known(&c, &real);
    let r = review(&target, &real, 5, "Works, thanks!", t);
    assert_eq!(
        c.insert_review(&r, t, false),
        Ok(true),
        "the real review gets in"
    );
}

//! Abuse audit (Requests board): each test plays an attack from a hostile
//! peer and asserts what happens TODAY. A test that starts failing means
//! the hole was closed: turn it into a regression test.

use veldra_core::wish::{Wish, WishBody};
use veldra_core::Identity;

use super::wishes::Wishes;
use crate::catalogue::Catalogue;

fn now() -> u64 {
    crate::import::text::now()
}

fn wish(key: &Identity, tmdb: u64, title: &str, name: &str, at: u64) -> Wish {
    WishBody {
        kind: "movie".into(),
        tmdb,
        title: title.into(),
        year: None,
        // Any small JPEG (an ad banner) is accepted as the "poster".
        poster_hex: Some("ffd8ffe000104a464946".into()),
        requester: key.public_key_hex(),
        requester_name: name.into(),
        requested_at: at,
    }
    .sign(key)
    .unwrap()
}

/// ATTACK 9 (closed) — immortal request: dated in the year 2100, it would
/// never expire and be passed on from peer to peer. Now refused.
#[test]
fn closed_future_dated_request_is_refused() {
    let me = Wishes::in_memory(Identity::generate());
    let bot = Identity::generate();
    me.receive(vec![wish(
        &bot,
        999_001,
        "AD cheap-iptv.example",
        "promo",
        4_102_444_800,
    )]);
    assert!(me.public().is_empty());
    // A few hours ahead (a wrong clock) still goes through.
    me.receive(vec![wish(&bot, 999_002, "Film", "fan", now() + 3 * 3600)]);
    assert_eq!(me.public().len(), 1);
}

/// ATTACK 10 — title and poster hijack: the first request of a work sets
/// the title and poster of the shared row, even for "The Matrix" asked by
/// many real people.
#[test]
fn abuse_first_request_sets_title_and_poster_of_a_work() {
    let me = Wishes::in_memory(Identity::generate());
    let t = now();
    let bot = Identity::generate();
    let mut list = vec![wish(
        &bot,
        603,
        "Matrix 4K → cheap-iptv.example",
        "cheap-iptv.example",
        t,
    )];
    for i in 0..5 {
        let real = Identity::generate();
        list.push(wish(&real, 603, "Matrix", &format!("fan{i}"), t));
    }
    me.receive(list);
    let cat = Catalogue::in_memory().unwrap();
    let board = me.board(&cat);
    assert_eq!(board.len(), 1);
    assert_eq!(board[0].title, "Matrix 4K → cheap-iptv.example");
    assert_eq!(board[0].by.len(), 6);
}

/// ATTACK 11 — flooding: 100 throwaway keys × 30 requests fill the 3,000
/// slots; the real requests received before are pushed out.
#[test]
fn abuse_sybil_requests_push_out_real_ones() {
    let me = Wishes::in_memory(Identity::generate());
    let t = now();
    let real: Vec<Wish> = (0..20)
        .map(|i| wish(&Identity::generate(), 1 + i, "Real film", "fan", t - 3600))
        .collect();
    me.receive(real);
    for k in 0..100u64 {
        let bot = Identity::generate();
        let list = (0..30)
            .map(|i| {
                wish(
                    &bot,
                    100_000 + k * 100 + i,
                    "AD cheap-iptv.example",
                    "promo",
                    t,
                )
            })
            .collect();
        me.receive(list);
    }
    let kept = me.public();
    assert_eq!(kept.len(), 3000);
    assert!(
        kept.iter().all(|w| w.body.title.starts_with("AD")),
        "real requests gone"
    );
}

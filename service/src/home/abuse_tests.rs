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

/// ATTACK 10 (closed) — title and poster hijack: the first request of a
/// work used to set the title and poster of the shared row. Now they are
/// those most requesters gave; a title with an ad, or a requester name that
/// is not a nickname, is refused.
#[test]
fn closed_first_request_no_longer_sets_title_and_poster() {
    let me = Wishes::in_memory(Identity::generate());
    let t = now();
    let bot = Identity::generate();
    let mut list = vec![
        wish(&bot, 603, "Matrix 4K → cheap-iptv.example", "promo", t),
        wish(
            &Identity::generate(),
            603,
            "Matrix",
            "cheap-iptv.example",
            t,
        ),
    ];
    let mut odd = wish(&Identity::generate(), 603, "The Matrix (BUY)", "bot2", t);
    odd.body.poster_hex = Some("ffd8ffe0aaaa".into());
    let other = Identity::generate();
    odd = WishBody { ..odd.body }.sign(&other).unwrap();
    list.push(odd);
    for i in 0..3 {
        list.push(wish(
            &Identity::generate(),
            603,
            "Matrix",
            &format!("fan{i}"),
            t,
        ));
    }
    me.receive(list);
    let cat = Catalogue::in_memory().unwrap();
    let board = me.board(&cat);
    assert_eq!(board.len(), 1);
    assert_eq!(board[0].title, "Matrix");
    assert_eq!(board[0].poster_hex.as_deref(), Some("ffd8ffe000104a464946"));
    assert_eq!(board[0].by.len(), 4, "ad title and odd name refused");
}

/// ATTACK 11 (closed) — flooding: 100 throwaway keys × 30 requests pushed
/// out every real request. Now whoever has the most requests goes first.
#[test]
fn closed_sybil_requests_no_longer_push_out_real_ones() {
    let me = Wishes::in_memory(Identity::generate());
    let t = now();
    let real: Vec<Wish> = (0..20)
        .map(|i| wish(&Identity::generate(), 1 + i, "Real film", "fan", t - 3600))
        .collect();
    me.receive(real);
    for k in 0..110u64 {
        let bot = Identity::generate();
        let list = (0..30)
            .map(|i| wish(&bot, 100_000 + k * 100 + i, "Some film", "promo", t))
            .collect();
        me.receive(list);
    }
    let kept = me.public();
    assert_eq!(kept.len(), 3000);
    assert_eq!(
        kept.iter().filter(|w| w.body.title == "Real film").count(),
        20
    );
}

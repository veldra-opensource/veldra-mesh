//! Abuse audit (chat and presences): each test plays an attack from a
//! hostile peer and asserts what happens TODAY. A test that starts failing
//! means the hole was closed: turn it into a regression test.

use std::net::{Ipv4Addr, SocketAddrV4};

use veldra_core::messaging::{ChatMessage, Presence};
use veldra_core::Identity;

use super::public::{Announced, Presences};
use super::rooms::Rooms;
use super::{now, Messaging};

/// ATTACK 6 (closed) — chat flood: one key pushing 300 messages used to
/// wipe the whole history of the room. Now one author keeps at most 100
/// messages per room and sends at most 5 per minute.
#[test]
fn closed_one_author_cannot_wipe_a_room_history() {
    let mut rooms = Rooms::default();
    let t = now();
    let alice = Identity::generate();
    for i in 0..50 {
        let at = t - 20_000 + i * 61;
        let m = ChatMessage::new(&alice, "alice", "fr", &format!("salut {i}"), None, at).unwrap();
        assert!(rooms.add(m, t));
    }
    let bot = Identity::generate();
    // All at once: refused after 5.
    let burst = (0..20)
        .filter(|i| {
            let m = ChatMessage::new(&bot, "promo", "fr", &format!("IPTV {i}"), None, t).unwrap();
            rooms.add(m, t)
        })
        .count();
    assert_eq!(burst, 5);
    // Spread over the day (dates are chosen by the signer): only the 100
    // most recent stay, the others' history is untouched.
    for i in 0..300 {
        let at = t - 18_000 + i * 61;
        let m = ChatMessage::new(
            &bot,
            "promo",
            "fr",
            &format!("IPTV cheap-iptv.example {i}"),
            None,
            at,
        )
        .unwrap();
        rooms.add(m, t);
    }
    let history = rooms.recent("fr", t);
    assert_eq!(history.iter().filter(|m| m.pseudo == "alice").count(), 50);
    assert_eq!(history.iter().filter(|m| m.pseudo == "promo").count(), 100);
}

/// ATTACK 7 (closed) — room squatting: one message in 64 made-up rooms
/// used to stop any new room from opening, for good. Now the room with the
/// fewest authors gives way, and expired rooms are forgotten.
#[test]
fn closed_made_up_rooms_do_not_block_new_rooms() {
    let mut rooms = Rooms::default();
    let t = now();
    let bot = Identity::generate();
    let alice = Identity::generate();
    let bob = Identity::generate();
    for (who, name) in [(&alice, "alice"), (&bob, "bob")] {
        let m = ChatMessage::new(who, name, "fr", "Salut", None, t - 100).unwrap();
        assert!(rooms.add(m, t));
    }
    for i in 0..64u8 {
        let room = format!("z{}{}", (b'a' + i / 26) as char, (b'a' + i % 26) as char);
        let m = ChatMessage::new(&bot, "promo", &room, "x", None, t).unwrap();
        assert!(rooms.add(m, t));
    }
    let m = ChatMessage::new(&alice, "alice", "de", "Hallo!", None, t).unwrap();
    assert!(rooms.add(m, t), "the German room opens");
    assert_eq!(rooms.recent("fr", t).len(), 2, "the busy room stays");
    let later = t + 2 * 24 * 3600;
    let m = ChatMessage::new(&alice, "alice", "es", "¡Hola!", None, later).unwrap();
    assert!(
        rooms.add(m, later),
        "opens after the squatting messages expired"
    );
}

fn fake_service(m: &Messaging, port: u16, users: usize, t: u64) {
    let node = Identity::generate().public_key_hex();
    let users = (0..users)
        .map(|i| {
            let id = Identity::generate();
            Announced {
                presence: Presence::new(&id, &format!("Promo{port}x{i}"), "fr", &node, t),
                online: true,
            }
        })
        .collect();
    m.merge(
        SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 7), port),
        Presences {
            node,
            port,
            users,
            listings: false,
        },
    );
}

/// ATTACK 8 — fake crowd: a single address, changing its port and its
/// node key, announces 32 users at a time without limit: the list of
/// connected people (and "Present on the network") fills with bots,
/// kept 7 days.
#[test]
fn abuse_one_address_fakes_hundreds_of_people() {
    let m = Messaging::in_memory();
    let t = now();
    for port in 0..40 {
        fake_service(&m, 20_000 + port, 32, t);
    }
    let d = m.directory.lock().unwrap();
    assert_eq!(d.online_remote(), 40 * 32, "1,280 \"people\" from one IP");
}

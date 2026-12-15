//! Abuse audit (chat and presences): each test plays an attack from a
//! hostile peer and asserts what happens TODAY. A test that starts failing
//! means the hole was closed: turn it into a regression test.

use std::net::{Ipv4Addr, SocketAddrV4};

use veldra_core::messaging::{ChatMessage, Presence};
use veldra_core::Identity;

use super::public::{Announced, Presences};
use super::rooms::Rooms;
use super::{now, Messaging};

/// ATTACK 6 — chat flood: one key (no proof of work, no per-author
/// limit in language rooms) pushes 300 messages and the whole history
/// of the room is gone for everyone who joins afterwards.
#[test]
fn abuse_one_author_wipes_a_room_history() {
    let mut rooms = Rooms::default();
    let t = now();
    let alice = Identity::generate();
    for i in 0..50 {
        let m = ChatMessage::new(&alice, "alice", "fr", &format!("salut {i}"), None, t - 600)
            .unwrap();
        assert!(rooms.add(m, t));
    }
    let bot = Identity::generate();
    for i in 0..300 {
        let m = ChatMessage::new(&bot, "promo", "fr", &format!("IPTV 2€ cheap-iptv.example {i}"), None, t)
            .unwrap();
        assert!(rooms.add(m, t), "message {i} accepted");
    }
    let history = rooms.recent("fr", t);
    assert_eq!(history.len(), 300);
    assert!(history.iter().all(|m| m.pseudo == "promo"), "no honest message left");
}

/// ATTACK 7 — room squatting: one message in 64 made-up rooms ("zza",
/// "zzb"...), and no new room can open on this service any more (rooms
/// are never removed, even once empty).
#[test]
fn abuse_made_up_rooms_block_new_rooms() {
    let mut rooms = Rooms::default();
    let t = now();
    let bot = Identity::generate();
    for i in 0..64u8 {
        let room = format!("z{}{}", (b'a' + i / 26) as char, (b'a' + i % 26) as char);
        let m = ChatMessage::new(&bot, "promo", &room, "x", None, t).unwrap();
        assert!(rooms.add(m, t));
    }
    let alice = Identity::generate();
    let m = ChatMessage::new(&alice, "alice", "de", "Hallo!", None, t).unwrap();
    assert!(!rooms.add(m, t), "the German room cannot open");
    // A day later, the squatting messages are too old... and still block.
    let later = t + 2 * 24 * 3600;
    let m = ChatMessage::new(&alice, "alice", "de", "Hallo?", None, later).unwrap();
    assert!(!rooms.add(m, later), "still blocked after the messages expired");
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

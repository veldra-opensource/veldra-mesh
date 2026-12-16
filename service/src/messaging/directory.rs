//! Directory: who is reachable, on which service, and who is online.
//!
//! Users of this PC register here through the local API; those on other
//! PCs arrive through exchanges between services. Nothing is written to disk
//! here (the presences of this PC's users are kept by `presence_file`).

use std::collections::HashMap;
use std::net::SocketAddrV4;

use serde::Serialize;
use veldra_core::messaging::Presence;

/// A remote service not heard from for this long is offline.
const SILENT_AFTER: u64 = 10 * 60;
/// The app sends a heartbeat every minute; beyond that, offline.
const LOCAL_SILENT_AFTER: u64 = 3 * 60;
/// Services announced from one public address (a household with a few
/// PCs): beyond that, one address making up services to fake a crowd.
/// Iroh routes are not counted here (one alias per peer).
const MAX_NODES_PER_IP: usize = 4;
/// People known from other PCs, at most (memory bound).
const MAX_REMOTE: usize = 20_000;

/// How to reach a user's service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// On this PC.
    Local,
    /// Service reachable at this address.
    Direct(SocketAddrV4),
}

struct Entry {
    presence: Presence,
    route: Route,
    online: bool,
    /// The user's service answered recently, chat open or not.
    service: bool,
    seen: u64,
}

/// What the app displays about a user.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Person {
    pub user: String,
    pub pseudo: String,
    pub room: String,
    pub online: bool,
    /// Their Veldra Mesh service is running right now, even with the
    /// application closed or signed out of the chat.
    pub service: bool,
    pub local: bool,
    /// Reached only through an Iroh relay (closed router, CGNAT).
    pub relayed: bool,
    /// Sharing key of their listings, when their service links it (#29).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publisher: Option<String>,
}

#[derive(Default)]
pub struct Directory {
    entries: HashMap<String, Entry>,
}

impl Directory {
    /// Registers (or refreshes) a user of this PC. The presence must
    /// already have been verified.
    pub fn set_local(&mut self, presence: Presence, online: bool, now: u64) {
        let user = presence.user.clone();
        self.entries.insert(
            user,
            Entry {
                presence,
                route: Route::Local,
                online,
                service: true,
                seen: now,
            },
        );
    }

    /// Stores the users announced by another service. A user
    /// of this PC is never replaced by an announcement coming from elsewhere.
    pub fn merge_remote(
        &mut self,
        route: SocketAddrV4,
        users: impl IntoIterator<Item = (Presence, bool)>,
        now: u64,
    ) {
        let by_ip = !crate::quic::is_alias(route);
        for (presence, online) in users {
            let known = self.entries.contains_key(&presence.user);
            if !known && self.entries.len() >= MAX_REMOTE {
                continue;
            }
            if !known && by_ip && !self.node_fits(route, &presence.node) {
                continue;
            }
            if let Some(e) = self.entries.get(&presence.user) {
                // The route is not signed: it is the address of whoever supplied
                // the presence. An already known presence therefore changes
                // route only if it is newer; otherwise anyone
                // could republish it as is from their address and
                // receive that user's mail.
                let newer = presence.expires > e.presence.expires;
                let refresh =
                    presence.expires == e.presence.expires && e.route == Route::Direct(route);
                if e.route == Route::Local || !(newer || refresh) {
                    continue;
                }
            }
            let user = presence.user.clone();
            self.entries.insert(
                user,
                Entry {
                    presence,
                    route: Route::Direct(route),
                    online,
                    service: true,
                    seen: now,
                },
            );
        }
    }

    /// The service `node` may announce people from `route`'s address: it is
    /// already one of the services seen there, or there are fewer than
    /// `MAX_NODES_PER_IP` of them.
    fn node_fits(&self, route: SocketAddrV4, node: &str) -> bool {
        let mut nodes: Vec<&str> = self
            .entries
            .values()
            .filter(|e| matches!(e.route, Route::Direct(a) if a.ip() == route.ip()))
            .map(|e| e.presence.node.as_str())
            .collect();
        nodes.sort_unstable();
        nodes.dedup();
        nodes.contains(&node) || nodes.len() < MAX_NODES_PER_IP
    }

    /// Forgets expired presences and turns off whatever no longer shows a heartbeat.
    pub fn prune(&mut self, now: u64) {
        self.entries.retain(|_, e| e.presence.expires > now);
        for e in self.entries.values_mut() {
            let limit = match e.route {
                Route::Local => LOCAL_SILENT_AFTER,
                Route::Direct(_) => SILENT_AFTER,
            };
            if now.saturating_sub(e.seen) > limit {
                e.online = false;
            }
            // Every exchange round re-announces the presence, chat open or
            // not: a service silent for as long is off.
            if e.route != Route::Local && now.saturating_sub(e.seen) > SILENT_AFTER {
                e.service = false;
            }
        }
    }

    /// Users of other PCs whose service runs right now, chat open or not.
    pub fn online_remote(&self) -> usize {
        self.entries
            .values()
            .filter(|e| e.service && e.route != Route::Local)
            .count()
    }

    pub fn people(&self) -> Vec<Person> {
        let mut list: Vec<Person> = self
            .entries
            .values()
            .map(|e| Person {
                user: e.presence.user.clone(),
                pseudo: e.presence.pseudo.clone(),
                room: e.presence.room.clone(),
                online: e.online,
                service: e.service,
                local: e.route == Route::Local,
                relayed: match e.route {
                    Route::Direct(addr) => crate::quic::is_relayed(addr),
                    Route::Local => false,
                },
                publisher: e.presence.publisher.as_ref().map(|l| l.key.clone()),
            })
            .collect();
        list.sort_by_key(|p| p.pseudo.to_lowercase());
        list
    }

    /// Presences of this PC's users, to announce to the other services.
    pub fn local(&self) -> Vec<(Presence, bool)> {
        self.entries
            .values()
            .filter(|e| e.route == Route::Local)
            .map(|e| (e.presence.clone(), e.online))
            .collect()
    }

    /// Presences of this PC's users, to keep across a restart of the service.
    pub fn local_presences(&self) -> Vec<Presence> {
        let mut list: Vec<Presence> = self
            .entries
            .values()
            .filter(|e| e.route == Route::Local)
            .map(|e| e.presence.clone())
            .collect();
        list.sort_by(|a, b| a.user.cmp(&b.user));
        list
    }

    pub fn is_local(&self, user: &str) -> bool {
        self.entries
            .get(user)
            .is_some_and(|e| e.route == Route::Local)
    }

    /// Rooms where a user of this PC is online.
    pub fn local_rooms(&self) -> Vec<String> {
        let mut rooms: Vec<String> = self
            .entries
            .values()
            .filter(|e| e.route == Route::Local && e.online)
            .map(|e| e.presence.room.clone())
            .collect();
        rooms.sort();
        rooms.dedup();
        rooms
    }

    /// A user's service: its node key and its route.
    pub fn node_of(&self, user: &str) -> Option<(String, Route)> {
        self.entries
            .get(user)
            .map(|e| (e.presence.node.clone(), e.route))
    }

    /// Other services where someone is online in this room (a single send
    /// per service, even if it hosts several accounts).
    pub fn remote_nodes_in(&self, room: &str) -> Vec<String> {
        let mut nodes: Vec<String> = self
            .entries
            .values()
            .filter(|e| e.online && e.presence.room == room && e.route != Route::Local)
            .map(|e| e.presence.node.clone())
            .collect();
        nodes.sort();
        nodes.dedup();
        nodes
    }

    /// Other services where someone is online, whatever their room.
    pub fn online_remote_nodes(&self) -> Vec<String> {
        let mut nodes: Vec<String> = self
            .entries
            .values()
            .filter(|e| e.online && e.route != Route::Local)
            .map(|e| e.presence.node.clone())
            .collect();
        nodes.sort();
        nodes.dedup();
        nodes
    }

    /// Addresses of the other known services (including those that
    /// announced themselves without going through the rendezvous).
    pub fn remote_routes(&self) -> Vec<SocketAddrV4> {
        self.entries
            .values()
            .filter_map(|e| match e.route {
                Route::Direct(addr) => Some(addr),
                Route::Local => None,
            })
            .collect()
    }

    /// Known address of a remote service.
    pub fn route_of_node(&self, node: &str) -> Option<Route> {
        self.entries
            .values()
            .filter(|e| e.presence.node == node)
            .max_by_key(|e| e.seen)
            .map(|e| e.route)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veldra_core::Identity;

    const NOW: u64 = 1_800_000_000;

    fn presence(id: &Identity, pseudo: &str, room: &str, node: &str) -> Presence {
        Presence::new(id, pseudo, room, node, NOW)
    }

    #[test]
    fn local_one_is_not_replaced_by_an_announcement() {
        let alice = Identity::generate();
        let mut d = Directory::default();
        d.set_local(presence(&alice, "alice", "fr", &"aa".repeat(32)), true, NOW);
        let addr: SocketAddrV4 = "1.2.3.4:47812".parse().unwrap();
        d.merge_remote(
            addr,
            [(presence(&alice, "alice", "fr", &"bb".repeat(32)), true)],
            NOW,
        );
        assert!(d.is_local(&alice.public_key_hex()));
        assert_eq!(
            d.node_of(&alice.public_key_hex()).unwrap().0,
            "aa".repeat(32)
        );
    }

    #[test]
    fn presence_republished_elsewhere_does_not_divert_the_route() {
        let bob = Identity::generate();
        let node = "bb".repeat(32);
        let mut d = Directory::default();
        let real: SocketAddrV4 = "1.2.3.4:47812".parse().unwrap();
        let thief: SocketAddrV4 = "5.6.7.8:47812".parse().unwrap();
        let p = presence(&bob, "bob", "fr", &node);
        d.merge_remote(real, [(p.clone(), true)], NOW);
        // The same presence, republished as is by someone else: refused.
        d.merge_remote(thief, [(p.clone(), true)], NOW);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(real)));
        // The real service gives it again: heartbeat accepted.
        d.merge_remote(real, [(p, true)], NOW + 60);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(real)));
        // A newer presence can change address (new router).
        let moved: SocketAddrV4 = "9.9.9.9:47812".parse().unwrap();
        let newer = Presence::new(&bob, "bob", "fr", &node, NOW + 120);
        d.merge_remote(moved, [(newer, true)], NOW + 120);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(moved)));
    }

    #[test]
    fn rooms_and_silence() {
        let (alice, bob, carol) = (
            Identity::generate(),
            Identity::generate(),
            Identity::generate(),
        );
        let mut d = Directory::default();
        let addr: SocketAddrV4 = "1.2.3.4:47812".parse().unwrap();
        d.merge_remote(
            addr,
            [
                (presence(&alice, "alice", "fr", &"aa".repeat(32)), true),
                (presence(&bob, "bob", "fr", &"aa".repeat(32)), true),
                (presence(&carol, "carol", "en", &"cc".repeat(32)), true),
            ],
            NOW,
        );
        assert_eq!(d.remote_nodes_in("fr"), vec!["aa".repeat(32)]);
        let dave = Identity::generate();
        d.set_local(presence(&dave, "dave", "fr", &"dd".repeat(32)), true, NOW);
        assert_eq!(d.online_remote(), 3, "this PC is not counted");
        d.prune(NOW + SILENT_AFTER + 1);
        assert!(d.remote_nodes_in("fr").is_empty());
        assert_eq!(d.online_remote(), 0);
        assert_eq!(d.people().len(), 4);
    }

    #[test]
    fn service_on_with_chat_closed() {
        let (alice, bob) = (Identity::generate(), Identity::generate());
        let mut d = Directory::default();
        let addr: SocketAddrV4 = "1.2.3.4:47812".parse().unwrap();
        let other: SocketAddrV4 = "5.6.7.8:47812".parse().unwrap();
        let pa = presence(&alice, "alice", "fr", &"aa".repeat(32));
        let pb = presence(&bob, "bob", "fr", &"bb".repeat(32));
        // Alice has the chat open, Bob only has the service running.
        d.merge_remote(addr, [(pa.clone(), true)], NOW);
        d.merge_remote(other, [(pb.clone(), false)], NOW);
        let find =
            |d: &Directory, name: &str| d.people().into_iter().find(|p| p.pseudo == name).unwrap();
        assert!(find(&d, "alice").online && find(&d, "alice").service);
        assert!(!find(&d, "bob").online && find(&d, "bob").service);
        // Bob's service keeps answering, Alice's goes quiet.
        d.merge_remote(other, [(pb, false)], NOW + SILENT_AFTER);
        d.prune(NOW + SILENT_AFTER + 1);
        assert!(!find(&d, "alice").online && !find(&d, "alice").service);
        assert!(find(&d, "bob").service);
    }
}

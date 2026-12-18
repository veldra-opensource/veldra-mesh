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
const MAX_REMOTE: usize = if cfg!(test) { 300 } else { 20_000 };
/// People announced from one origin (see `origin`), at most: one rented
/// address block cannot fill the directory on its own.
const MAX_PER_ORIGIN: usize = if cfg!(test) { 160 } else { 512 };

/// Where an announcement comes from: the /24 block of a public address;
/// each loopback address on its own (Iroh peers are local aliases, one per
/// peer).
fn origin(route: SocketAddrV4) -> String {
    if route.ip().is_loopback() {
        route.to_string()
    } else {
        crate::quotas::origin_of(*route.ip())
    }
}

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
    /// Iroh node behind the route when it was taken (its alias, or the
    /// HTTP address it covers): the same node keeps the presence alive
    /// through a new alias after a reconnection (#245).
    peer: Option<String>,
    /// The HTTP address this presence came from, or that the node above
    /// covered: when the Iroh link drops, the same presence back from there
    /// keeps it alive and takes the route back (#245).
    http: Option<SocketAddrV4>,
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
                peer: None,
                http: None,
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
        let from = origin(route);
        let mut counts = self.origin_counts();
        for (presence, online) in users {
            let known = self.entries.contains_key(&presence.user);
            if !known {
                let mine = counts.get(&from).copied().unwrap_or(0);
                if mine >= MAX_PER_ORIGIN {
                    continue;
                }
                if by_ip && !self.node_fits(route, &presence.node) {
                    continue;
                }
                if self.entries.len() >= MAX_REMOTE && !self.evict_for(mine, &mut counts) {
                    continue;
                }
                *counts.entry(from.clone()).or_insert(0) += 1;
            }
            if let Some(e) = self.entries.get_mut(&presence.user) {
                // The route is not signed: it is the address of whoever supplied
                // the presence. An already known presence therefore changes
                // route only if it is newer; otherwise anyone
                // could republish it as is from their address and
                // receive that user's mail.
                let newer = presence.expires > e.presence.expires;
                let same = presence.expires == e.presence.expires;
                let refresh = same && e.route == Route::Direct(route);
                if e.route == Route::Local {
                    continue;
                }
                let via = crate::quic::peer_id(route);
                let known = e.peer.clone().or_else(|| match e.route {
                    Route::Direct(a) => crate::quic::peer_id(a),
                    Route::Local => None,
                });
                if same && !refresh && via.is_some() && via == known {
                    // The same presence from the same Iroh node on another
                    // path: its HTTP address now reached through Iroh, or a
                    // new alias after a reconnection (#245), while its
                    // user's app is closed, so the presence is not
                    // re-signed. The service is still running; the route
                    // follows the node to its alias (the QUIC handshake
                    // proved it) and "in the chat" can only turn off. From anyone else,
                    // ignored as before.
                    e.seen = now;
                    e.service = true;
                    e.online &= online;
                    // Only an alias is proven to be that node: an HTTP
                    // address merely said it was, so the route never moves
                    // there.
                    if crate::quic::alias_id(route).is_some() {
                        e.route = Route::Direct(route);
                        e.peer = via;
                    }
                    continue;
                }
                if same && !refresh && e.http == Some(route) {
                    // Back on the HTTP address the presence first came from
                    // (as good as the same route). The route goes back there
                    // only if it is not on a live Iroh alias: a proven path
                    // is never traded for an unsigned one.
                    e.seen = now;
                    e.service = true;
                    e.online &= online;
                    let on_live_alias =
                        matches!(e.route, Route::Direct(a) if crate::quic::is_alias(a));
                    if !on_live_alias {
                        e.route = Route::Direct(route);
                    }
                    continue;
                }
                if same && !refresh && via.is_some() && known.is_none() {
                    // Through an Iroh alias while the entry's route is an
                    // HTTP address of unknown node: ask that address which
                    // node it is; if it is this one, the next exchange
                    // keeps the presence alive (above).
                    if let Route::Direct(h) = e.route {
                        if !crate::quic::is_alias(h) {
                            crate::quic::ask_about(h);
                        }
                    }
                }
                if !(newer || refresh) {
                    continue;
                }
            }
            let user = presence.user.clone();
            let peer = crate::quic::peer_id(route);
            // Only an address the presence itself came from, never one an
            // Iroh node merely claimed.
            let http = crate::quic::alias_id(route).is_none().then_some(route);
            self.entries.insert(
                user,
                Entry {
                    presence,
                    route: Route::Direct(route),
                    online,
                    service: true,
                    seen: now,
                    peer,
                    http,
                },
            );
        }
    }

    /// People known per origin.
    fn origin_counts(&self) -> HashMap<String, usize> {
        let mut counts = HashMap::new();
        for e in self.entries.values() {
            if let Route::Direct(a) = e.route {
                *counts.entry(origin(a)).or_insert(0) += 1;
            }
        }
        counts
    }

    /// Directory full: makes room for someone from an origin holding `mine`
    /// people by forgetting the least recently seen person of the biggest
    /// origin, if that origin holds more. False if nothing was freed: the
    /// first ones in keep their place against a crowd from one origin, but
    /// a crowd never keeps a smaller origin out.
    fn evict_for(&mut self, mine: usize, counts: &mut HashMap<String, usize>) -> bool {
        let Some((big, n)) = counts
            .iter()
            .max_by_key(|(o, n)| (**n, std::cmp::Reverse((*o).clone())))
            .map(|(o, n)| (o.clone(), *n))
        else {
            return false;
        };
        if n <= mine + 1 {
            return false;
        }
        let victim = self
            .entries
            .iter()
            .filter(|(_, e)| matches!(e.route, Route::Direct(a) if origin(a) == big))
            .min_by_key(|(_, e)| (e.online, e.seen))
            .map(|(user, _)| user.clone());
        let Some(victim) = victim else {
            return false;
        };
        self.entries.remove(&victim);
        if let Some(c) = counts.get_mut(&big) {
            *c -= 1;
        }
        true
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

    /// #245: a service whose HTTP address got covered by Iroh announces the
    /// same presence (app closed: not re-signed) through its Iroh alias. It
    /// stays "service running", without its route changing.
    #[test]
    fn same_presence_from_another_path_keeps_the_service_alive() {
        let bob = Identity::generate();
        let node = "bb".repeat(32);
        let mut d = Directory::default();
        let http: SocketAddrV4 = "1.2.3.4:47812".parse().unwrap();
        let alias: SocketAddrV4 = "127.0.0.1:40123".parse().unwrap();
        let stranger: SocketAddrV4 = "127.0.0.1:40124".parse().unwrap();
        crate::quic::cover_for_test(&"cd".repeat(32), alias, http);
        crate::quic::cover_for_test(&"ef".repeat(32), stranger, "5.6.7.8:47812".parse().unwrap());
        let p = presence(&bob, "bob", "fr", &node);
        d.merge_remote(http, [(p.clone(), false)], NOW);
        // Another Iroh peer republishing it keeps nothing alive.
        d.merge_remote(stranger, [(p.clone(), false)], NOW + SILENT_AFTER);
        d.prune(NOW + SILENT_AFTER + 1);
        assert_eq!(d.online_remote(), 0);
        // From now on only the alias brings it, every exchange round.
        let mut t = NOW;
        while t < NOW + 3 * SILENT_AFTER {
            t += 30;
            d.merge_remote(alias, [(p.clone(), false)], t);
            d.prune(t);
        }
        assert_eq!(d.online_remote(), 1);
        // The route follows the node to its alias (same Iroh node).
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(alias)));
        // Another path cannot turn "in the chat" on, only off, and the
        // route never moves back to the HTTP address (not proven).
        d.merge_remote(http, [(p.clone(), true)], t);
        assert!(!d.people()[0].online);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(alias)));
        // Silent everywhere: off again.
        d.prune(t + SILENT_AFTER + 1);
        assert_eq!(d.online_remote(), 0);
    }

    /// #245: first seen over HTTP, then through the Iroh alias covering that
    /// address; the Iroh link drops and the presence comes back over HTTP:
    /// it stays alive and the route goes back there. Another HTTP address
    /// changes nothing.
    #[test]
    fn back_on_its_http_address_after_the_iroh_link_drops() {
        let dan = Identity::generate();
        let node = "dd".repeat(32);
        let id = "b1".repeat(32);
        let mut d = Directory::default();
        let http: SocketAddrV4 = "198.51.100.21:47812".parse().unwrap();
        let alias: SocketAddrV4 = "127.0.0.1:40301".parse().unwrap();
        let other: SocketAddrV4 = "198.51.100.22:47812".parse().unwrap();
        let p = presence(&dan, "dan", "fr", &node);
        d.merge_remote(http, [(p.clone(), false)], NOW);
        crate::quic::cover_for_test(&id, alias, http);
        d.merge_remote(alias, [(p.clone(), false)], NOW + 60);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(alias)));
        // While the alias lives, the HTTP address keeps it alive but does not
        // take the route back.
        d.merge_remote(http, [(p.clone(), false)], NOW + 90);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(alias)));
        crate::quic::uncover_for_test(&id);
        d.merge_remote(other, [(p.clone(), false)], NOW + SILENT_AFTER);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(alias)));
        d.merge_remote(http, [(p.clone(), false)], NOW + SILENT_AFTER);
        d.prune(NOW + SILENT_AFTER + 61);
        assert_eq!(d.online_remote(), 1);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(http)));
    }

    /// #245: first seen over an HTTP address of unknown Iroh node, then only
    /// through an alias. The address is asked which node it is; once it
    /// names the alias's node, the presence stays alive and the route moves
    /// to the alias.
    #[test]
    fn http_route_of_unknown_node_is_asked_then_followed() {
        let eve = Identity::generate();
        let node = "ee".repeat(32);
        let id = "c1".repeat(32);
        let mut d = Directory::default();
        let http: SocketAddrV4 = "198.51.100.31:47812".parse().unwrap();
        let alias: SocketAddrV4 = "127.0.0.1:40401".parse().unwrap();
        let p = presence(&eve, "eve", "fr", &node);
        d.merge_remote(http, [(p.clone(), false)], NOW);
        // The alias exists, but nothing ties it to the HTTP address yet.
        crate::quic::cover_for_test(&id, alias, "198.51.100.32:47812".parse().unwrap());
        d.merge_remote(alias, [(p.clone(), false)], NOW + 60);
        assert!(crate::quic::is_wanted(http));
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(http)));
        // The HTTP address names that node for itself.
        crate::quic::cover_for_test(&id, alias, http);
        d.merge_remote(alias, [(p.clone(), false)], NOW + SILENT_AFTER);
        d.prune(NOW + SILENT_AFTER + 1);
        assert_eq!(d.online_remote(), 1);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(alias)));
    }

    /// #245: first seen through an Iroh alias; after a reconnection the same
    /// node comes back on a new alias. The presence stays alive and the
    /// route follows the node; another node's alias changes nothing.
    #[test]
    fn same_node_on_a_new_alias_keeps_the_service_alive() {
        let carol = Identity::generate();
        let node = "cc".repeat(32);
        let id = "a1".repeat(32);
        let mut d = Directory::default();
        let first: SocketAddrV4 = "127.0.0.1:40201".parse().unwrap();
        let again: SocketAddrV4 = "127.0.0.1:40202".parse().unwrap();
        let other: SocketAddrV4 = "127.0.0.1:40203".parse().unwrap();
        let unused: SocketAddrV4 = "198.51.100.7:47812".parse().unwrap();
        crate::quic::cover_for_test(&id, first, unused);
        crate::quic::cover_for_test(&id, again, unused);
        crate::quic::cover_for_test(&"a2".repeat(32), other, "198.51.100.8:47812".parse().unwrap());
        let p = presence(&carol, "carol", "fr", &node);
        d.merge_remote(first, [(p.clone(), false)], NOW);
        d.merge_remote(other, [(p.clone(), false)], NOW + SILENT_AFTER);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(first)));
        d.merge_remote(again, [(p.clone(), false)], NOW + SILENT_AFTER);
        d.prune(NOW + SILENT_AFTER + 1);
        assert_eq!(d.online_remote(), 1);
        assert_eq!(d.route_of_node(&node), Some(Route::Direct(again)));
    }

    /// `count` people announced by a node at `route`.
    fn crowd(d: &mut Directory, route: &str, node: u8, count: usize) {
        let route: SocketAddrV4 = route.parse().unwrap();
        let node = format!("{node:02x}").repeat(32);
        let people: Vec<_> = (0..count)
            .map(|i| {
                (
                    presence(&Identity::generate(), &format!("user{i}"), "fr", &node),
                    true,
                )
            })
            .collect();
        d.merge_remote(route, people, NOW);
    }

    #[test]
    fn one_address_block_cannot_fill_the_directory() {
        let mut d = Directory::default();
        // A rented /24: many addresses, 4 services each.
        for host in 1..=5u8 {
            for n in 0..4u8 {
                crowd(
                    &mut d,
                    &format!("203.0.113.{host}:4781{n}"),
                    host * 10 + n,
                    32,
                );
            }
        }
        assert_eq!(d.online_remote(), MAX_PER_ORIGIN);
        // A second block fills the directory...
        for host in 1..=5u8 {
            for n in 0..4u8 {
                crowd(
                    &mut d,
                    &format!("198.51.100.{host}:4781{n}"),
                    100 + host * 10 + n,
                    32,
                );
            }
        }
        assert_eq!(d.online_remote(), MAX_REMOTE);
        // ...yet someone from elsewhere still gets in, at the crowd's expense.
        crowd(&mut d, "192.0.2.9:47812", 250, 2);
        assert_eq!(d.online_remote(), MAX_REMOTE);
        let elsewhere = d
            .entries
            .values()
            .filter(|e| matches!(e.route, Route::Direct(a) if a.ip().octets()[0] == 192))
            .count();
        assert_eq!(elsewhere, 2);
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

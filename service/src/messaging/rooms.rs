//! Chat rooms, in memory only: nothing is written to disk, and
//! a message disappears after 24 hours or when the room has 300 newer ones.

use std::collections::{HashMap, VecDeque};

use veldra_core::messaging::ChatMessage;

const KEEP: usize = 300;
const MAX_AGE: u64 = 24 * 3600;
/// No more rooms are kept than this (flood protection).
const MAX_ROOMS: usize = 64;
/// Bytes of attachments kept per room; beyond that, the oldest ones
/// lose their bytes (the signature stays valid, see `attachment`).
const MAX_ATTACHMENT_BYTES: usize = 16 * 1024 * 1024;
/// Attachments sent with a room's history to another service.
const BACKLOG_ATTACHMENT_BYTES: usize = 2 * 1024 * 1024;
/// Messages of one author kept per room (a third of them): a flood only pushes out the
/// flooder's own older messages, never the others' history.
const PER_AUTHOR: usize = 100;
/// At most this many messages of one author within `BURST_SECS`
/// (dates signed by the author, so checked on both sides).
const BURST: usize = 5;
const BURST_SECS: u64 = 60;

#[derive(Default)]
pub struct Rooms {
    rooms: HashMap<String, VecDeque<ChatMessage>>,
}

impl Rooms {
    /// Adds a verified message; returns false if it is invalid, too old
    /// or already known.
    pub fn add(&mut self, message: ChatMessage, now: u64) -> bool {
        if now.saturating_sub(message.sent_at) > MAX_AGE || !message.is_valid(now) {
            return false;
        }
        if !self.rooms.contains_key(&message.room) && !self.make_room(now) {
            return false;
        }
        let room = self.rooms.entry(message.room.clone()).or_default();
        if room.iter().any(|m| m.id == message.id) {
            return false;
        }
        let burst = room
            .iter()
            .filter(|m| m.from == message.from && m.sent_at.abs_diff(message.sent_at) < BURST_SECS)
            .count();
        if burst >= BURST {
            return false;
        }
        // Sorted by date: a message picked up late takes its place.
        let author = message.from.clone();
        let at = room.partition_point(|m| m.sent_at <= message.sent_at);
        room.insert(at, message);
        let own = room.iter().filter(|m| m.from == author).count();
        if own > PER_AUTHOR {
            if let Some(oldest) = room.iter().position(|m| m.from == author) {
                room.remove(oldest);
            }
        }
        while room.len() > KEEP {
            room.pop_front();
        }
        let mut carried: usize = room
            .iter()
            .filter_map(|m| m.attachment.as_ref())
            .map(|a| a.carried())
            .sum();
        for m in room.iter_mut() {
            if carried <= MAX_ATTACHMENT_BYTES {
                break;
            }
            if let Some(a) = m.attachment.as_mut().filter(|a| a.data.is_some()) {
                carried -= a.carried();
                a.data = None;
            }
        }
        true
    }

    /// Makes space for a new room: forgets the rooms whose messages all
    /// expired, then, if still full, the room with the fewest authors (least
    /// recently active first). Rooms made up by one sender to fill the table
    /// thus give way, while the busy rooms stay.
    fn make_room(&mut self, now: u64) -> bool {
        self.rooms.retain(|_, r| {
            r.back()
                .is_some_and(|m| now.saturating_sub(m.sent_at) <= MAX_AGE)
        });
        if self.rooms.len() < MAX_ROOMS {
            return true;
        }
        let weakest = self
            .rooms
            .iter()
            .map(|(name, r)| {
                let mut authors: Vec<&str> = r.iter().map(|m| m.from.as_str()).collect();
                authors.sort_unstable();
                authors.dedup();
                let last = r.back().map_or(0, |m| m.sent_at);
                (authors.len(), last, name.clone())
            })
            .min();
        if let Some((_, _, name)) = weakest {
            self.rooms.remove(&name);
        }
        true
    }

    /// History to send to another service: only the most recent
    /// attachments keep their bytes.
    pub fn backlog(&self, room: &str, now: u64) -> Vec<ChatMessage> {
        let mut list = self.recent(room, now);
        let mut budget = BACKLOG_ATTACHMENT_BYTES;
        for m in list.iter_mut().rev() {
            if let Some(a) = m.attachment.as_mut() {
                if a.carried() <= budget {
                    budget -= a.carried();
                } else {
                    a.data = None;
                }
            }
        }
        list
    }

    pub fn recent(&self, room: &str, now: u64) -> Vec<ChatMessage> {
        self.rooms
            .get(room)
            .map(|r| {
                r.iter()
                    .filter(|m| now.saturating_sub(m.sent_at) <= MAX_AGE)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veldra_core::Identity;

    const NOW: u64 = 1_800_000_000;

    #[test]
    fn order_duplicates_and_age() {
        let alice = Identity::generate();
        let msg = |t: &str, at: u64| ChatMessage::new(&alice, "alice", "fr", t, None, at).unwrap();
        let mut rooms = Rooms::default();
        let late = msg("deux", NOW - 10);
        assert!(rooms.add(msg("trois", NOW), NOW));
        assert!(rooms.add(late.clone(), NOW));
        assert!(!rooms.add(late, NOW));
        assert!(rooms.add(msg("un", NOW - 20), NOW));
        assert!(!rooms.add(msg("vieux", NOW - MAX_AGE - 1), NOW));
        let texts: Vec<String> = rooms
            .recent("fr", NOW)
            .into_iter()
            .map(|m| m.text)
            .collect();
        assert_eq!(texts, ["un", "deux", "trois"]);
        assert!(rooms.recent("en", NOW).is_empty());
    }
}

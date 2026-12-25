//! Does a torrent have at least one seed? The DHT only gives addresses of
//! peers, complete or not: a torrent shared only by incomplete downloaders
//! can't be downloaded in full. So for the catalogue's health, this PC
//! connects to a few of those peers, does the BitTorrent handshake and reads
//! what each one has (bitfield, or "have all" / "have none" of the fast
//! extension), then hangs up. Nothing is downloaded or uploaded.
//!
//! The connections respect the VPN (same card and address as the torrent
//! engine) and never go to private, loopback or reserved addresses: a DHT
//! node can't make this PC knock on the local network.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream};

/// Peers tried at most per torrent, and at the same time.
const MAX_TRIED: usize = 8;
const PARALLEL: usize = 8;
const CONNECT: Duration = Duration::from_secs(5);
/// Time given to a peer to say what it has after the handshake.
const ANSWER: Duration = Duration::from_secs(8);
/// Messages read at most before the bitfield (extended handshake, unchoke…).
const MAX_MESSAGES: usize = 8;
/// A bitfield longer than this (8 million pieces) is nonsense.
const MAX_MESSAGE: usize = 1 << 20;

/// What a peer said it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Has {
    All,
    Part,
    /// Unreachable, not this torrent, or nothing said in time.
    Unknown,
}

/// Result of a check of the peers of a torrent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seeds {
    /// At least one complete peer answered.
    Found,
    /// Enough peers answered (see `MIN_ANSWERS`), all incomplete.
    None,
    /// Too few peers answered (unreachable, silent): nothing can be said.
    Unknown,
}

/// Incomplete answers needed to say "no seed" (fewer if fewer peers could be
/// tried): one incomplete peer with the others unreachable says nothing.
const MIN_ANSWERS: usize = 3;

/// Checks up to `MAX_TRIED` of `peers`, and stops at the first seed.
pub async fn check(info_hash: [u8; 20], peers: Vec<SocketAddrV4>) -> Seeds {
    let peers: Vec<_> = peers
        .into_iter()
        .filter(|p| is_public(*p.ip()) && p.port() != 0)
        .take(MAX_TRIED)
        .collect();
    let mut answers = Vec::with_capacity(peers.len());
    for batch in peers.chunks(PARALLEL) {
        let mut tasks = tokio::task::JoinSet::new();
        for &peer in batch {
            tasks.spawn(ask(peer, info_hash));
        }
        while let Some(res) = tasks.join_next().await {
            let has = res.unwrap_or(Has::Unknown);
            if has == Has::All {
                return Seeds::Found;
            }
            answers.push(has);
        }
    }
    verdict(&answers)
}

/// "No seed" only if enough of the peers tried answered, all incomplete.
fn verdict(answers: &[Has]) -> Seeds {
    if answers.contains(&Has::All) {
        return Seeds::Found;
    }
    let incomplete = answers.iter().filter(|h| **h == Has::Part).count();
    if incomplete > 0 && incomplete >= MIN_ANSWERS.min(answers.len()) {
        Seeds::None
    } else {
        Seeds::Unknown
    }
}

fn is_public(ip: Ipv4Addr) -> bool {
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        // Shared address space (carrier-grade NAT) and "reserved" 240/4.
        || (ip.octets()[0] == 100 && (ip.octets()[1] & 0xC0) == 64)
        || ip.octets()[0] >= 240
        || ip.octets()[0] == 0)
}

async fn ask(peer: SocketAddrV4, info_hash: [u8; 20]) -> Has {
    let Ok(Ok(mut stream)) = tokio::time::timeout(CONNECT, connect(peer)).await else {
        return Has::Unknown;
    };
    tokio::time::timeout(ANSWER, talk(&mut stream, info_hash))
        .await
        .unwrap_or(Has::Unknown)
}

/// TCP connection from the VPN's card and address when there is one.
async fn connect(peer: SocketAddrV4) -> std::io::Result<TcpStream> {
    let socket = TcpSocket::new_v4()?;
    crate::vpn::bind_socket(socket2::SockRef::from(&socket), false)?;
    if let Some(ip) = crate::vpn::bind_ip() {
        socket.bind(SocketAddr::new(ip.into(), 0))?;
    }
    socket.connect(SocketAddr::V4(peer)).await
}

async fn talk(stream: &mut TcpStream, info_hash: [u8; 20]) -> Has {
    if stream.write_all(&handshake(info_hash)).await.is_err() {
        return Has::Unknown;
    }
    let mut theirs = [0u8; 68];
    if stream.read_exact(&mut theirs).await.is_err() || theirs[28..48] != info_hash {
        return Has::Unknown;
    }
    for _ in 0..MAX_MESSAGES {
        let mut len = [0u8; 4];
        if stream.read_exact(&mut len).await.is_err() {
            return Has::Unknown;
        }
        let len = u32::from_be_bytes(len) as usize;
        if len == 0 {
            continue; // keep-alive
        }
        if len > MAX_MESSAGE {
            return Has::Unknown;
        }
        let mut body = vec![0u8; len];
        if stream.read_exact(&mut body).await.is_err() {
            return Has::Unknown;
        }
        match body[0] {
            // bitfield
            5 => return bitfield(&body[1..]),
            // have all / have none (fast extension, BEP 6)
            14 => return Has::All,
            15 => return Has::Part,
            // have: it lacks something or would have sent its bitfield.
            4 => return Has::Part,
            _ => {}
        }
    }
    Has::Unknown
}

/// Complete if every bit is set, the last byte ending with its padding
/// (the number of pieces is not known without the metadata: a peer missing
/// only the very last pieces passes for complete, which is rare).
fn bitfield(bits: &[u8]) -> Has {
    let Some((last, full)) = bits.split_last() else {
        return Has::Part;
    };
    let ones = last.leading_ones();
    if *last != 0 && full.iter().all(|&b| b == 0xFF) && last.checked_shl(ones).unwrap_or(0) == 0 {
        Has::All
    } else {
        Has::Part
    }
}

fn handshake(info_hash: [u8; 20]) -> [u8; 68] {
    let mut h = [0u8; 68];
    h[0] = 19;
    h[1..20].copy_from_slice(b"BitTorrent protocol");
    // Fast extension (BEP 6): "have all" / "have none".
    h[27] = 0x04;
    h[28..48].copy_from_slice(&info_hash);
    // Azureus-style peer id, the rest random.
    h[48..56].copy_from_slice(b"-VM0001-");
    let mut rest = [0u8; 12];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut rest);
    h[56..68].copy_from_slice(&rest);
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn one_incomplete_peer_among_silent_ones_says_nothing() {
        use Has::*;
        assert_eq!(verdict(&[Part, Unknown, Unknown, Unknown]), Seeds::Unknown);
        assert_eq!(verdict(&[Part, Part, Unknown]), Seeds::Unknown);
        assert_eq!(verdict(&[Part, Part, Part, Unknown, Unknown]), Seeds::None);
        // The only peer the DHT knows, or the only two: all of them answered.
        assert_eq!(verdict(&[Part]), Seeds::None);
        assert_eq!(verdict(&[Part, Part]), Seeds::None);
        assert_eq!(verdict(&[Unknown, Unknown]), Seeds::Unknown);
        assert_eq!(verdict(&[]), Seeds::Unknown);
        assert_eq!(verdict(&[Part, All]), Seeds::Found);
    }

    #[test]
    fn bitfield_reading() {
        assert_eq!(bitfield(&[0xFF, 0xFF, 0xF0]), Has::All);
        assert_eq!(bitfield(&[0xFF, 0xFF]), Has::All);
        assert_eq!(bitfield(&[0xFF, 0x7F, 0xF0]), Has::Part);
        assert_eq!(bitfield(&[0xFF, 0xD0]), Has::Part);
        assert_eq!(bitfield(&[0xFF, 0x00]), Has::Part);
        assert_eq!(bitfield(&[]), Has::Part);
    }

    #[test]
    fn local_and_reserved_addresses_are_never_tried() {
        for ip in ["192.168.1.2", "10.0.0.1", "127.0.0.1", "100.64.0.1", "169.254.1.1", "0.1.2.3"] {
            assert!(!is_public(ip.parse().unwrap()), "{ip}");
        }
        assert!(is_public("8.8.8.8".parse().unwrap()));
    }

    /// A fake peer on this PC that answers the handshake then `reply`.
    async fn fake_peer(info_hash: [u8; 20], reply: Vec<u8>) -> SocketAddrV4 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let SocketAddr::V4(addr) = listener.local_addr().unwrap() else {
            unreachable!()
        };
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut hs = [0u8; 68];
            s.read_exact(&mut hs).await.unwrap();
            let mut answer = handshake(info_hash);
            answer[48..56].copy_from_slice(b"-qB4650-");
            s.write_all(&answer).await.unwrap();
            s.write_all(&reply).await.unwrap();
            let _ = s.read(&mut [0u8; 1]).await;
        });
        addr
    }

    fn message(id: u8, payload: &[u8]) -> Vec<u8> {
        let mut m = ((payload.len() + 1) as u32).to_be_bytes().to_vec();
        m.push(id);
        m.extend_from_slice(payload);
        m
    }

    #[tokio::test]
    async fn peers_say_what_they_have() {
        let hash = [7u8; 20];
        let mut unchoke_then_full = message(1, &[]);
        unchoke_then_full.extend(message(5, &[0xFF, 0xE0]));
        let seed = fake_peer(hash, unchoke_then_full).await;
        assert_eq!(ask(seed, hash).await, Has::All);
        let leecher = fake_peer(hash, message(5, &[0xFF, 0x60])).await;
        assert_eq!(ask(leecher, hash).await, Has::Part);
        let fast_seed = fake_peer(hash, message(14, &[])).await;
        assert_eq!(ask(fast_seed, hash).await, Has::All);
        let other = fake_peer([8u8; 20], message(14, &[])).await;
        assert_eq!(ask(other, hash).await, Has::Unknown, "autre torrent");
    }
}

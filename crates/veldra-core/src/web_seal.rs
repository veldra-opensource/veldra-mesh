//! Sealed messages from the browser to the server's web page.
//!
//! The web page is served over plain HTTP on the local network, where the
//! browser has no WebCrypto. Some steps must still hand a secret to the
//! server (a new password, the password of a `.veldra` backup): the browser
//! seals them for the server's X25519 key, in plain JavaScript
//! (`app/ui/js/web/seal.js`), so they never travel in clear.
//!
//! - The server draws an X25519 key when it starts (kept in memory only).
//! - The browser draws its own key, computes the shared secret, derives
//!   `k = HMAC-SHA256(shared, "veldra-web-seal-v1" ‖ browser key ‖ server key)`,
//!   then `k_enc = HMAC(k, "enc")` and `k_mac = HMAC(k, "mac")`.
//! - Ciphertext: the message XOR the stream `HMAC(k_enc, nonce ‖ counter)`
//!   (32-byte blocks, big-endian 32-bit counter from 0).
//! - Tag: `HMAC(k_mac, nonce ‖ ciphertext)`.
//!
//! Only primitives the page already has in JavaScript (SHA-256, HMAC), plus
//! X25519. A passive listener on the network learns nothing; like any page
//! served over HTTP, it does not stop someone who can change the page itself.

use curve25519_dalek::montgomery::MontgomeryPoint;
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::web_account::hmac;

const CONTEXT: &[u8] = b"veldra-web-seal-v1";
/// Largest sealed message (a password, a small JSON object).
pub const MAX_PLAIN: usize = 64 * 1024;

/// A sealed message, as the browser sends it (all fields in hexadecimal).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sealed {
    /// Browser's ephemeral X25519 public key.
    pub key: String,
    pub nonce: String,
    pub data: String,
    pub tag: String,
}

/// The server's key, drawn at startup.
pub struct ServerKey {
    secret: Zeroizing<[u8; 32]>,
}

impl Default for ServerKey {
    fn default() -> Self {
        Self::generate()
    }
}

impl ServerKey {
    pub fn generate() -> Self {
        let mut secret = Zeroizing::new([0u8; 32]);
        OsRng.fill_bytes(secret.as_mut());
        Self { secret }
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self {
            secret: Zeroizing::new(bytes),
        }
    }

    pub fn public(&self) -> [u8; 32] {
        MontgomeryPoint::mul_base_clamped(*self.secret).to_bytes()
    }

    pub fn public_hex(&self) -> String {
        hex::encode(self.public())
    }

    /// Opens a message sealed for this key; `None` if it was changed on
    /// the way or is not for us.
    pub fn open(&self, sealed: &Sealed) -> Option<Zeroizing<Vec<u8>>> {
        let peer: [u8; 32] = hex::decode(&sealed.key).ok()?.try_into().ok()?;
        let nonce = hex::decode(&sealed.nonce).ok()?;
        let data = hex::decode(&sealed.data).ok()?;
        let tag = hex::decode(&sealed.tag).ok()?;
        if nonce.len() != 16 || data.len() > MAX_PLAIN || tag.len() != 32 {
            return None;
        }
        let shared = Zeroizing::new(MontgomeryPoint(peer).mul_clamped(*self.secret).to_bytes());
        // A low-order browser key gives an all-zero secret: refused.
        if shared.iter().all(|b| *b == 0) {
            return None;
        }
        let (enc, mac) = keys(&shared, &peer, &self.public());
        let mut signed = nonce.clone();
        signed.extend_from_slice(&data);
        if !same(&hmac(mac.as_ref(), &signed), &tag) {
            return None;
        }
        Some(Zeroizing::new(xor_stream(&enc, &nonce, &data)))
    }

    /// Opens a sealed JSON value.
    pub fn open_json<T: serde::de::DeserializeOwned>(&self, sealed: &Sealed) -> Option<T> {
        let plain = self.open(sealed)?;
        serde_json::from_slice(&plain).ok()
    }
}

/// Seals `plain` for `server` (what the browser does; used by tests and by
/// the Rust side of a test page).
pub fn seal(server: &[u8; 32], plain: &[u8]) -> Sealed {
    let mine = ServerKey::generate();
    let mut nonce = [0u8; 16];
    OsRng.fill_bytes(&mut nonce);
    seal_with(&mine, &nonce, server, plain)
}

fn seal_with(mine: &ServerKey, nonce: &[u8; 16], server: &[u8; 32], plain: &[u8]) -> Sealed {
    let public = mine.public();
    let shared = Zeroizing::new(MontgomeryPoint(*server).mul_clamped(*mine.secret).to_bytes());
    let (enc, mac) = keys(&shared, &public, server);
    let data = xor_stream(&enc, nonce, plain);
    let mut signed = nonce.to_vec();
    signed.extend_from_slice(&data);
    Sealed {
        key: hex::encode(public),
        nonce: hex::encode(nonce),
        tag: hex::encode(hmac(mac.as_ref(), &signed)),
        data: hex::encode(data),
    }
}

fn keys(
    shared: &[u8; 32],
    browser: &[u8; 32],
    server: &[u8; 32],
) -> (Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>) {
    let mut info = CONTEXT.to_vec();
    info.extend_from_slice(browser);
    info.extend_from_slice(server);
    let k = Zeroizing::new(hmac(shared, &info));
    (
        Zeroizing::new(hmac(k.as_ref(), b"enc")),
        Zeroizing::new(hmac(k.as_ref(), b"mac")),
    )
}

fn xor_stream(key: &[u8; 32], nonce: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for (i, chunk) in data.chunks(32).enumerate() {
        let mut block = nonce.to_vec();
        block.extend_from_slice(&(i as u32).to_be_bytes());
        let stream = hmac(key, &block);
        out.extend(chunk.iter().zip(stream.iter()).map(|(a, b)| a ^ b));
    }
    out
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let server = ServerKey::generate();
        let plain = br#"{"password":"un mot de passe assez long"}"#.repeat(5);
        let sealed = seal(&server.public(), &plain);
        assert_eq!(server.open(&sealed).unwrap().as_slice(), plain.as_slice());
    }

    #[test]
    fn changed_message_refused() {
        let server = ServerKey::generate();
        let mut sealed = seal(&server.public(), b"secret");
        let mut data = hex::decode(&sealed.data).unwrap();
        data[0] ^= 1;
        sealed.data = hex::encode(data);
        assert!(server.open(&sealed).is_none());
        let other = ServerKey::generate();
        assert!(other.open(&seal(&server.public(), b"secret")).is_none());
    }

    #[test]
    fn low_order_key_refused() {
        let server = ServerKey::generate();
        let mut sealed = seal(&server.public(), b"secret");
        sealed.key = hex::encode([0u8; 32]);
        assert!(server.open(&sealed).is_none());
    }

    /// Fixed vector shared with `app/ui/tests/web-seal.mjs`: the JavaScript
    /// side must produce exactly these bytes.
    #[test]
    fn javascript_vector() {
        let server = ServerKey::from_bytes([7u8; 32]);
        let browser = ServerKey::from_bytes([9u8; 32]);
        let sealed = seal_with(&browser, &[1u8; 16], &server.public(), b"veldra");
        assert_eq!(
            server.public_hex(),
            "13be4feaeaf204c7fd3358fc9c00721881d174278128227ec674f37f7fe97b6d"
        );
        assert_eq!(
            sealed.key,
            "57db4b359f23ae5e146e4e2512056704722506348c150c14753d0c933d04d421"
        );
        assert_eq!(sealed.data, "61945bc84ebd");
        assert_eq!(
            sealed.tag,
            "b8591330a5df2fab1501425ceb93e224250f183e386c36cce7482b31f7273847"
        );
        assert_eq!(server.open(&sealed).unwrap().as_slice(), b"veldra");
    }

    /// RFC 7748, section 5.2, first X25519 vector.
    #[test]
    fn rfc7748() {
        let scalar: [u8; 32] =
            hex::decode("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4")
                .unwrap()
                .try_into()
                .unwrap();
        let point: [u8; 32] =
            hex::decode("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c")
                .unwrap()
                .try_into()
                .unwrap();
        assert_eq!(
            hex::encode(MontgomeryPoint(point).mul_clamped(scalar).to_bytes()),
            "c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552"
        );
    }
}

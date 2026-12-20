//! Removal vote on a catalogue listing.
//!
//! Anyone can propose to remove a listing that is fake, trapped, spam or
//! shocking. A single voice changes nothing: each Veldra counts the votes it
//! received and masks the listing once several people agree (see
//! `service::catalogue::removals`). Nothing is deleted: the listing only
//! leaves the lists, and an exact search still finds it.
//!
//! Like a review, the vote is signed by its author's share key, travels from
//! Veldra to Veldra and targets the torrent (fingerprint "btih") when the
//! listing has one, otherwise the listing itself. An author has one vote per
//! target; the most recent replaces the old one. Withdrawing one's vote means
//! publishing a vote without a reason, so that the withdrawal also propagates.

use serde::{Deserialize, Serialize};

pub use crate::review::is_target;

pub const REMOVAL_VERSION: u32 = 1;

/// Reasons a vote can give. Stored and sent over the network: never rename.
pub const REASONS: [&str; 4] = ["fake", "malware", "spam", "illegal"];

/// "Keep" vote (#238): the author disagrees with the removal. Each keep
/// voice cancels one removal voice of the same weight. Stored and sent over
/// the network: never rename.
pub const KEEP: &str = "keep";

/// Content of a vote, before signing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemovalBody {
    pub version: u32,
    /// Fingerprint of the torrent (40 lowercase hexadecimal characters) or,
    /// for a listing without a torrent, identifier of the listing (32 characters).
    pub target: String,
    /// One of `REASONS`, or `KEEP`; empty = withdrawn vote.
    pub reason: String,
    /// Share key of the author (64 hexadecimal characters).
    pub author: String,
    pub written_at: u64,
}

/// Vote signed by its author.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemovalVote {
    #[serde(flatten)]
    pub body: RemovalBody,
    pub signature: String,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RemovalError {
    #[error("Unsupported vote version.")]
    Version,
    #[error("Unknown reason.")]
    Reason,
    #[error("Invalid vote.")]
    Invalid,
    #[error("Invalid signature.")]
    Signature,
}

fn lower_hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl RemovalBody {
    pub fn validate(&self) -> Result<(), RemovalError> {
        if self.version != REMOVAL_VERSION {
            return Err(RemovalError::Version);
        }
        if !self.reason.is_empty()
            && self.reason != KEEP
            && !REASONS.contains(&self.reason.as_str())
        {
            return Err(RemovalError::Reason);
        }
        if !is_target(&self.target) || self.author.len() != 64 || !lower_hex(&self.author) {
            return Err(RemovalError::Invalid);
        }
        Ok(())
    }

    /// A vote to keep the listing rather than to remove it.
    pub fn is_keep(&self) -> bool {
        self.reason == KEEP
    }

    /// A withdrawal rather than a vote.
    pub fn is_withdrawal(&self) -> bool {
        self.reason.is_empty()
    }

    fn signed_bytes(&self) -> Vec<u8> {
        // Distinct prefix: no other signature (listing, review...) can serve
        // as a vote signature, and conversely.
        let mut bytes = b"veldra-signalement:".to_vec();
        bytes.extend(serde_json::to_vec(self).expect("a vote always serializes"));
        bytes
    }

    pub fn sign(self, identity: &crate::Identity) -> Result<RemovalVote, RemovalError> {
        self.validate()?;
        let signature = hex::encode(identity.sign(&self.signed_bytes()).to_bytes());
        Ok(RemovalVote {
            body: self,
            signature,
        })
    }
}

impl RemovalVote {
    /// Checks the form and the signature. To be called on every received vote.
    pub fn verify(&self) -> Result<(), RemovalError> {
        self.body.validate()?;
        crate::identity::verify_hex(
            &self.body.author,
            &self.body.signed_bytes(),
            &self.signature,
        )
        .then_some(())
        .ok_or(RemovalError::Signature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Identity;

    fn body(id: &Identity, reason: &str) -> RemovalBody {
        RemovalBody {
            version: REMOVAL_VERSION,
            target: "ab".repeat(20),
            reason: reason.into(),
            author: id.public_key_hex(),
            written_at: 1,
        }
    }

    #[test]
    fn vote_signed_and_verified() {
        let id = Identity::generate();
        let vote = body(&id, "fake").sign(&id).unwrap();
        assert_eq!(vote.verify(), Ok(()));
        assert!(!vote.body.is_withdrawal());
        let mut forged = vote.clone();
        forged.body.reason = "spam".into();
        assert_eq!(forged.verify(), Err(RemovalError::Signature));
        // Withdrawal: no reason.
        assert!(body(&id, "").sign(&id).unwrap().body.is_withdrawal());
        assert_eq!(body(&id, "boring").sign(&id), Err(RemovalError::Reason));
        let mut bad = body(&id, "spam");
        bad.target = "AB".repeat(20);
        assert_eq!(bad.sign(&id), Err(RemovalError::Invalid));
        // Signed by a key other than the author's.
        let other = Identity::generate();
        let stolen = body(&id, "malware").sign(&other).unwrap();
        assert_eq!(stolen.verify(), Err(RemovalError::Signature));
        // Round trip through JSON, as between peers.
        let json = serde_json::to_string(&vote).unwrap();
        let back: RemovalVote = serde_json::from_str(&json).unwrap();
        assert_eq!(back, vote);
    }

    #[test]
    fn keep_vote_is_valid() {
        let id = Identity::generate();
        let keep = body(&id, KEEP).sign(&id).unwrap();
        assert_eq!(keep.verify(), Ok(()));
        assert!(keep.body.is_keep() && !keep.body.is_withdrawal());
        assert!(!body(&id, "fake").is_keep());
    }
}

//! Forum without moderators (#230): topics, replies, "useful" marks,
//! reports, blocks and moderation lists.
//!
//! Everything is signed by the author's Ed25519 identity, like the chat:
//! nobody writes, reports or publishes a list under another's name. Each
//! post also carries a proof of work tied to the post itself (it stays
//! valid when the post travels through other services). The rules that fold
//! a post (reports weighted by Trust, quotas by account age, automatic
//! anti-spam) live in the service (`service/src/forum`): this module only
//! defines what travels and how it is checked.
//!
//! Wire names (JSON fields, categories, signal kinds, reasons) stay as they
//! are once released: older versions must keep reading them.

use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};

use crate::identity::{verify_hex, Identity};
use crate::messaging::{is_hex_key, is_id, PublisherLink};

/// Topic categories (wire values).
pub const CATEGORIES: [&str; 4] = ["help", "requests", "veldra", "talk"];
/// Reasons of a report that fold a post (wire values).
pub const REASONS: [&str; 4] = ["spam", "abuse", "scam", "illegal"];
/// Reasons of a report that do not fold (wire values): blurred, sent to the
/// bottom of its topic. Two more carry a value: `duplicate:<topic id>` and
/// `category:<category>` (see [`report_reason_ok`]).
pub const SOFT_REASONS: [&str; 3] = ["spoiler", "sensitive", "offtopic"];
pub const DUPLICATE: &str = "duplicate:";
pub const CATEGORY: &str = "category:";
/// Slow mode of a topic: minutes between two replies of one person.
pub const SLOW_MINUTES: [&str; 3] = ["2", "10", "60"];
/// Why the author of a topic folds a reply in it.
pub const AUTHOR_FOLD_REASONS: [&str; 2] = ["offtopic", "abuse"];
/// Length of an appeal.
pub const MAX_APPEAL: usize = 300;
pub const MAX_TITLE: usize = 120;
pub const MAX_TEXT: usize = 5000;
pub const MAX_LIST_NAME: usize = 60;
pub const MAX_LIST_ABOUT: usize = 300;
/// Entries of a moderation list.
pub const MAX_LIST_POSTS: usize = 2000;
pub const MAX_LIST_AUTHORS: usize = 500;
/// Clock offset tolerated for something dated "in the future".
const CLOCK_SKEW: u64 = 10 * 60;

/// Proof of work of a post: about two million tries, a second or two on a
/// PC, done by the service when the post leaves. The service passes it
/// (lower in its own tests).
pub const WORK_BITS: u32 = 21;
const WORK_DOMAIN: &[u8] = b"veldra-forum-v1";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ForumError {
    #[error("Le message est vide.")]
    Empty,
    #[error("Le message dépasse {MAX_TEXT} caractères.")]
    TooLong,
    #[error("Donnez un titre au sujet (au plus {MAX_TITLE} caractères).")]
    Title,
    #[error("Choisissez une catégorie.")]
    Category,
    #[error("Message invalide.")]
    Invalid,
}

/// What the author writes: a new topic (`topic` absent, with a category and
/// a title) or a reply (`topic` set, `parent` = the post answered, if any).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Draft {
    #[serde(default)]
    pub topic: Option<String>,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub title: String,
    pub text: String,
}

/// A topic (first post) or a reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Post {
    pub id: String,
    /// Topic of a reply; absent for the post that opens a topic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topic: Option<String>,
    /// Post answered, in the same topic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Topic only.
    #[serde(default)]
    pub category: String,
    /// Topic only.
    #[serde(default)]
    pub title: String,
    pub text: String,
    pub author: String,
    pub pseudo: String,
    pub sent_at: u64,
    pub sig: String,
    /// Proof of work (outside the signature: done by the service).
    #[serde(default)]
    pub nonce: u64,
    /// Sharing key of the author's PC, signed by it: gives their Trust even
    /// when they are offline. Outside the signature, like in the presence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher: Option<PublisherLink>,
}

impl Post {
    pub fn new(
        identity: &Identity,
        pseudo: &str,
        draft: Draft,
        now: u64,
    ) -> Result<Self, ForumError> {
        let text = draft.text.trim().to_owned();
        if text.is_empty() {
            return Err(ForumError::Empty);
        }
        if text.chars().count() > MAX_TEXT {
            return Err(ForumError::TooLong);
        }
        let (category, title) = match draft.topic {
            None => {
                let title = draft.title.trim().to_owned();
                if title.is_empty()
                    || title.chars().count() > MAX_TITLE
                    || title.chars().any(char::is_control)
                {
                    return Err(ForumError::Title);
                }
                if !CATEGORIES.contains(&draft.category.as_str()) {
                    return Err(ForumError::Category);
                }
                (draft.category, title)
            }
            Some(_) => (String::new(), String::new()),
        };
        let mut post = Self {
            id: new_id(),
            topic: draft.topic,
            parent: draft.parent,
            category,
            title,
            text,
            author: identity.public_key_hex(),
            pseudo: pseudo.to_owned(),
            sent_at: now,
            sig: String::new(),
            nonce: 0,
            publisher: None,
        };
        if !post.shape_ok() {
            return Err(ForumError::Invalid);
        }
        post.sig = hex::encode(identity.sign(&post.signed_bytes()).to_bytes());
        Ok(post)
    }

    pub fn is_topic(&self) -> bool {
        self.topic.is_none()
    }

    /// Topic this post belongs to (its own id for a topic).
    pub fn topic_id(&self) -> &str {
        self.topic.as_deref().unwrap_or(&self.id)
    }

    fn signed_bytes(&self) -> Vec<u8> {
        signed(
            "forum-post",
            &(
                &self.id,
                &self.topic,
                &self.parent,
                &self.category,
                &self.title,
                &self.text,
                &self.author,
                &self.pseudo,
                self.sent_at,
            ),
        )
    }

    fn work_seed(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(WORK_DOMAIN);
        h.update(self.id.as_bytes());
        h.update(b"\n");
        h.update(self.sig.as_bytes());
        h.finalize().into()
    }

    /// Does the proof of work (blocking: a second or two for [`WORK_BITS`]).
    pub fn do_work(&mut self, bits: u32) {
        self.nonce = crate::work::mine(&self.work_seed(), bits);
    }

    pub fn has_work(&self, bits: u32) -> bool {
        crate::work::check(&self.work_seed(), self.nonce, bits)
    }

    fn shape_ok(&self) -> bool {
        let topic_ok = match &self.topic {
            None => {
                CATEGORIES.contains(&self.category.as_str())
                    && !self.title.trim().is_empty()
                    && self.title.chars().count() <= MAX_TITLE
                    && !self.title.chars().any(char::is_control)
                    && self.parent.is_none()
            }
            Some(t) => {
                is_id(t)
                    && self.category.is_empty()
                    && self.title.is_empty()
                    && self
                        .parent
                        .as_deref()
                        .is_none_or(|p| is_id(p) && p != self.id)
                    && *t != self.id
            }
        };
        topic_ok
            && is_id(&self.id)
            && is_hex_key(&self.author)
            && crate::pseudo::validate(&self.pseudo).is_ok()
            && !self.text.trim().is_empty()
            && self.text.chars().count() <= MAX_TEXT
    }

    /// Well formed, signed by its author, not from the future. The proof of
    /// work is checked apart ([`Post::has_work`]): a post written here does
    /// not have it yet.
    pub fn is_signed(&self, now: u64) -> bool {
        self.shape_ok()
            && self.sent_at <= now + CLOCK_SKEW
            && verify_hex(&self.author, &self.signed_bytes(), &self.sig)
            && self
                .publisher
                .as_ref()
                .is_none_or(|p| p.is_valid_for(&self.author))
    }

    /// Everything a post coming from another service must have.
    pub fn is_valid(&self, now: u64, bits: u32) -> bool {
        self.is_signed(now) && self.has_work(bits)
    }
}

/// Kinds of signals.
pub const USEFUL: &str = "useful";
pub const REPORT: &str = "report";
pub const BLOCK: &str = "block";
/// "Acceptable": a vote against the reports on a post (also "not a
/// duplicate", "unfold it" after an appeal).
pub const OK: &str = "ok";
/// The author of a folded post contests it (reason: one sentence).
pub const APPEAL: &str = "appeal";
/// The author of a topic marks a reply as the solution.
pub const SOLVED: &str = "solved";
/// The author of a topic slows it down (reason: minutes).
pub const SLOW: &str = "slow";
/// The author of a topic closes it.
pub const CLOSED: &str = "closed";
/// The author of a topic folds a reply in it (reason: why).
pub const AUTHOR_FOLD: &str = "author_fold";

/// A reason a report may carry.
pub fn report_reason_ok(reason: &str) -> bool {
    REASONS.contains(&reason)
        || SOFT_REASONS.contains(&reason)
        || reason.strip_prefix(DUPLICATE).is_some_and(is_id)
        || reason
            .strip_prefix(CATEGORY)
            .is_some_and(|c| CATEGORIES.contains(&c))
}

fn appeal_ok(text: &str) -> bool {
    let n = text.chars().count();
    n > 0 && n <= MAX_APPEAL && text.trim() == text && !text.chars().any(char::is_control)
}

/// A "useful" mark, a report, an "acceptable" vote, an appeal or a tool of
/// the topic's author (target: a post), or a block (target: a person). The
/// last one from an author for a target wins: `on: false` withdraws it.
/// Versions before these kinds existed refuse them (and do not pass them
/// on): they only miss the new moderation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signal {
    pub kind: String,
    pub target: String,
    /// Report: see [`report_reason_ok`]. Appeal: its text. Slow mode:
    /// minutes. Fold by the topic's author: one of [`AUTHOR_FOLD_REASONS`].
    #[serde(default)]
    pub reason: String,
    pub on: bool,
    pub author: String,
    pub at: u64,
    pub sig: String,
}

impl Signal {
    pub fn new(
        identity: &Identity,
        kind: &str,
        target: &str,
        reason: &str,
        on: bool,
        now: u64,
    ) -> Result<Self, ForumError> {
        let mut s = Self {
            kind: kind.to_owned(),
            target: target.to_owned(),
            reason: if [REPORT, APPEAL, SLOW, AUTHOR_FOLD].contains(&kind) {
                reason.trim().to_owned()
            } else {
                String::new()
            },
            on,
            author: identity.public_key_hex(),
            at: now,
            sig: String::new(),
        };
        if !s.shape_ok() {
            return Err(ForumError::Invalid);
        }
        s.sig = hex::encode(identity.sign(&s.signed_bytes()).to_bytes());
        Ok(s)
    }

    fn signed_bytes(&self) -> Vec<u8> {
        signed(
            "forum-signal",
            &(
                &self.kind,
                &self.target,
                &self.reason,
                self.on,
                &self.author,
                self.at,
            ),
        )
    }

    fn shape_ok(&self) -> bool {
        let target_ok = match self.kind.as_str() {
            USEFUL => is_id(&self.target) && self.reason.is_empty(),
            REPORT => is_id(&self.target) && report_reason_ok(&self.reason),
            OK | SOLVED | CLOSED => is_id(&self.target) && self.reason.is_empty(),
            APPEAL => is_id(&self.target) && appeal_ok(&self.reason),
            SLOW => is_id(&self.target) && SLOW_MINUTES.contains(&self.reason.as_str()),
            AUTHOR_FOLD => {
                is_id(&self.target) && AUTHOR_FOLD_REASONS.contains(&self.reason.as_str())
            }
            BLOCK => {
                is_hex_key(&self.target) && self.target != self.author && self.reason.is_empty()
            }
            _ => false,
        };
        target_ok && is_hex_key(&self.author)
    }

    pub fn is_valid(&self, now: u64) -> bool {
        self.shape_ok()
            && self.at <= now + CLOCK_SKEW
            && verify_hex(&self.author, &self.signed_bytes(), &self.sig)
    }
}

/// A moderation list: posts and authors its publisher would rather not
/// see. It folds them only for the people who follow it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModList {
    pub author: String,
    pub pseudo: String,
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub posts: Vec<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    pub updated_at: u64,
    pub sig: String,
}

impl ModList {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        identity: &Identity,
        pseudo: &str,
        name: &str,
        about: &str,
        mut posts: Vec<String>,
        mut authors: Vec<String>,
        now: u64,
    ) -> Result<Self, ForumError> {
        posts.sort();
        posts.dedup();
        authors.sort();
        authors.dedup();
        let mut l = Self {
            author: identity.public_key_hex(),
            pseudo: pseudo.to_owned(),
            name: name.trim().to_owned(),
            about: about.trim().to_owned(),
            posts,
            authors,
            updated_at: now,
            sig: String::new(),
        };
        if !l.shape_ok() {
            return Err(ForumError::Invalid);
        }
        l.sig = hex::encode(identity.sign(&l.signed_bytes()).to_bytes());
        Ok(l)
    }

    fn signed_bytes(&self) -> Vec<u8> {
        signed(
            "forum-list",
            &(
                &self.author,
                &self.pseudo,
                &self.name,
                &self.about,
                &self.posts,
                &self.authors,
                self.updated_at,
            ),
        )
    }

    fn shape_ok(&self) -> bool {
        is_hex_key(&self.author)
            && crate::pseudo::validate(&self.pseudo).is_ok()
            && !self.name.is_empty()
            && self.name.chars().count() <= MAX_LIST_NAME
            && !self.name.chars().any(char::is_control)
            && self.about.chars().count() <= MAX_LIST_ABOUT
            && self.posts.len() <= MAX_LIST_POSTS
            && self.authors.len() <= MAX_LIST_AUTHORS
            && self.posts.iter().all(|p| is_id(p))
            && self
                .authors
                .iter()
                .all(|a| is_hex_key(a) && *a != self.author)
    }

    pub fn is_valid(&self, now: u64) -> bool {
        self.shape_ok()
            && self.updated_at <= now + CLOCK_SKEW
            && verify_hex(&self.author, &self.signed_bytes(), &self.sig)
    }
}

fn new_id() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Signed bytes: a prefix specific to each kind (a post signature is not
/// valid for a signal), then the fields.
fn signed<T: Serialize>(kind: &str, fields: &T) -> Vec<u8> {
    let mut out = format!("veldra-mesh:{kind}:v1\0").into_bytes();
    out.extend(serde_json::to_vec(fields).unwrap_or_default());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;
    const BITS: u32 = 6;

    fn topic(id: &Identity) -> Post {
        let draft = Draft {
            category: "help".into(),
            title: "Port fermé".into(),
            text: "Une idée ?".into(),
            ..Draft::default()
        };
        let mut p = Post::new(id, "alice", draft, NOW).unwrap();
        p.do_work(BITS);
        p
    }

    #[test]
    fn topic_and_reply_are_signed_and_proven() {
        let alice = Identity::generate();
        let t = topic(&alice);
        assert!(t.is_topic());
        assert!(t.is_valid(NOW, BITS));
        let mut r = Post::new(
            &alice,
            "alice",
            Draft {
                topic: Some(t.id.clone()),
                parent: Some(t.id.clone()),
                text: "Réglé".into(),
                ..Draft::default()
            },
            NOW,
        )
        .unwrap();
        assert!(r.is_signed(NOW));
        // With the tests' few bits, nonce 0 passes once in 64: make sure it
        // does not (#264).
        while r.has_work(BITS) {
            r.nonce += 1;
        }
        assert!(!r.is_valid(NOW, BITS), "no proof of work yet");
        r.do_work(BITS);
        assert!(r.is_valid(NOW, BITS));
        assert_eq!(r.topic_id(), t.id);
        // Changed text: refused.
        let mut forged = r.clone();
        forged.text = "autre".into();
        assert!(!forged.is_valid(NOW, BITS));
        // From the future: refused.
        assert!(!t.is_valid(NOW - 3600, BITS));
    }

    #[test]
    fn drafts_are_checked() {
        let alice = Identity::generate();
        let bad = |d: Draft| Post::new(&alice, "alice", d, NOW).unwrap_err();
        assert_eq!(
            bad(Draft {
                text: " ".into(),
                ..Draft::default()
            }),
            ForumError::Empty
        );
        assert_eq!(
            bad(Draft {
                category: "help".into(),
                text: "x".into(),
                ..Draft::default()
            }),
            ForumError::Title
        );
        assert_eq!(
            bad(Draft {
                category: "autre".into(),
                title: "t".into(),
                text: "x".into(),
                ..Draft::default()
            }),
            ForumError::Category
        );
        assert_eq!(
            bad(Draft {
                topic: Some("zz".into()),
                text: "x".into(),
                ..Draft::default()
            }),
            ForumError::Invalid
        );
    }

    #[test]
    fn publisher_link_must_be_for_the_author() {
        let (alice, share) = (Identity::generate(), Identity::generate());
        let mut t = topic(&alice);
        t.publisher = Some(PublisherLink::new(&share, &alice.public_key_hex()));
        assert!(t.is_valid(NOW, BITS));
        t.publisher = Some(PublisherLink::new(
            &share,
            &Identity::generate().public_key_hex(),
        ));
        assert!(!t.is_valid(NOW, BITS));
    }

    #[test]
    fn signals() {
        let (alice, bob) = (Identity::generate(), Identity::generate());
        let id = "ab".repeat(16);
        let s = Signal::new(&alice, REPORT, &id, "spam", true, NOW).unwrap();
        assert!(s.is_valid(NOW));
        assert!(Signal::new(&alice, REPORT, &id, "pas une raison", true, NOW).is_err());
        let u = Signal::new(&alice, USEFUL, &id, "spam", true, NOW).unwrap();
        assert!(u.reason.is_empty());
        let b = Signal::new(&alice, BLOCK, &bob.public_key_hex(), "", true, NOW).unwrap();
        assert!(b.is_valid(NOW));
        assert!(Signal::new(&alice, BLOCK, &alice.public_key_hex(), "", true, NOW).is_err());
        let mut forged = s.clone();
        forged.on = false;
        assert!(!forged.is_valid(NOW));
    }

    #[test]
    fn moderation_signals() {
        let alice = Identity::generate();
        let id = "ab".repeat(16);
        let ok = |kind: &str, reason: &str| {
            Signal::new(&alice, kind, &id, reason, true, NOW).is_ok_and(|s| s.is_valid(NOW))
        };
        for r in ["spoiler", "sensitive", "offtopic", "category:talk"] {
            assert!(ok(REPORT, r), "{r}");
        }
        assert!(ok(REPORT, &format!("duplicate:{}", "cd".repeat(16))));
        assert!(!ok(REPORT, "duplicate:nope"));
        assert!(!ok(REPORT, "category:films"));
        assert!(ok(OK, "") && ok(SOLVED, "") && ok(CLOSED, ""));
        assert!(Signal::new(&alice, OK, &id, "spam", true, NOW)
            .unwrap()
            .reason
            .is_empty());
        assert!(ok(APPEAL, "Ce n'est pas une insulte."));
        assert!(!ok(APPEAL, ""));
        assert!(!ok(APPEAL, &"x".repeat(MAX_APPEAL + 1)));
        assert!(!ok(APPEAL, "deux\nlignes"));
        assert!(ok(SLOW, "10") && !ok(SLOW, "5"));
        assert!(ok(AUTHOR_FOLD, "offtopic") && !ok(AUTHOR_FOLD, "spam"));
        assert!(!ok("mute", ""));
    }

    #[test]
    fn moderation_lists() {
        let (alice, bob) = (Identity::generate(), Identity::generate());
        let l = ModList::new(
            &alice,
            "alice",
            "Liste d'alice",
            "Spam",
            vec!["cd".repeat(16), "cd".repeat(16)],
            vec![bob.public_key_hex()],
            NOW,
        )
        .unwrap();
        assert_eq!(l.posts.len(), 1);
        assert!(l.is_valid(NOW));
        let mut forged = l.clone();
        forged.authors.clear();
        assert!(!forged.is_valid(NOW));
        assert!(ModList::new(&alice, "alice", "", "", vec![], vec![], NOW).is_err());
    }
}

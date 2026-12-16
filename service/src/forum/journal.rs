//! Forum side of the moderation log (#238): posts folded by the community
//! and authors whose level the automatic anti-spam lowered. Computed with
//! the same rules as the forum pages (see `rules`), so every Veldra shows
//! the same lines for the same signals.

use serde::Serialize;
use veldra_core::forum::REPORT;

use super::rules::Penalty;
use super::Forum;

/// Most reported posts or recent authors looked at in one request.
const MAX_LOOKED: u32 = 500;
const EXCERPT: usize = 90;

#[derive(Debug, Clone, Serialize)]
pub struct FoldedPost {
    /// Latest report.
    pub at: u64,
    pub id: String,
    pub topic: String,
    pub title: String,
    pub category: String,
    pub pseudo: String,
    pub level: &'static str,
    pub people: usize,
    pub weight: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Lowered {
    /// Latest post.
    pub at: u64,
    pub pseudo: String,
    pub level: &'static str,
    pub penalty: Penalty,
    pub posts: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ForumModeration {
    pub folded: Vec<FoldedPost>,
    pub lowered: Vec<Lowered>,
}

fn excerpt(text: &str) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() <= EXCERPT {
        return line.to_owned();
    }
    let cut: String = line.chars().take(EXCERPT).collect();
    format!("{}…", cut.trim_end())
}

impl Forum {
    /// What the community folded and what the anti-spam lowered since `since`.
    pub fn moderation(&self, since: u64) -> ForumModeration {
        let Ok(store) = self.store.lock() else {
            return ForumModeration::default();
        };
        let judge = self.judge(&store);
        let mut out = ForumModeration::default();

        let reported: Vec<String> = store
            .db
            .prepare(
                "SELECT target FROM forum_signals
                 WHERE kind = ?1 AND active = 1 AND received_at >= ?2
                 GROUP BY target ORDER BY MAX(at) DESC LIMIT ?3",
            )
            .and_then(|mut s| {
                s.query_map(rusqlite::params![REPORT, since as i64, MAX_LOOKED], |r| {
                    r.get(0)
                })?
                .collect()
            })
            .unwrap_or_default();
        for id in reported {
            let Some(post) = store.post(&id) else {
                continue;
            };
            if !judge.folded(&id, &post.author) {
                continue;
            }
            let reports = judge.reports(&id, &post.author, super::rules::Community::Follow);
            let at = store
                .signals_on(REPORT, &id)
                .unwrap_or_default()
                .iter()
                .map(|s| s.2)
                .max()
                .unwrap_or(post.sent_at);
            let topic_id = post.topic.clone().unwrap_or_else(|| post.id.clone());
            let topic = if post.topic.is_some() {
                store.post(&topic_id)
            } else {
                None
            };
            let head = topic.as_ref().unwrap_or(&post);
            let title = if post.topic.is_none() && !post.title.trim().is_empty() {
                post.title.trim().to_owned()
            } else {
                excerpt(&post.text)
            };
            out.folded.push(FoldedPost {
                at,
                id: post.id.clone(),
                topic: topic_id,
                title,
                category: head.category.clone(),
                pseudo: post.pseudo.clone(),
                level: judge.level(&post.author).0,
                people: reports.people,
                weight: reports.weight,
                reason: reports
                    .reasons
                    .first()
                    .map(|r| r.0.clone())
                    .unwrap_or_default(),
            });
        }

        let authors: Vec<(String, i64, usize)> = store
            .db
            .prepare(
                "SELECT author, MAX(sent_at), COUNT(*) FROM forum_posts
                 WHERE received_at >= ?1 GROUP BY author ORDER BY MAX(sent_at) DESC LIMIT ?2",
            )
            .and_then(|mut s| {
                s.query_map(rusqlite::params![since as i64, MAX_LOOKED], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as usize))
                })?
                .collect()
            })
            .unwrap_or_default();
        for (author, at, posts) in authors {
            let (level, penalty) = judge.level(&author);
            if penalty.notches == 0 {
                continue;
            }
            let pseudo = store.author(&author).map(|(p, _)| p).unwrap_or_default();
            out.lowered.push(Lowered {
                at: at.max(0) as u64,
                pseudo,
                level,
                penalty,
                posts,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_keeps_the_first_line_short() {
        assert_eq!(excerpt("\n  Hello there  \nsecond"), "Hello there");
        let long = "a".repeat(200);
        let e = excerpt(&long);
        assert!(e.ends_with('…') && e.chars().count() == EXCERPT + 1);
    }

    #[test]
    fn empty_forum_has_an_empty_log() {
        let forum = Forum::in_memory();
        let log = forum.moderation(0);
        assert!(log.folded.is_empty() && log.lowered.is_empty());
    }
}

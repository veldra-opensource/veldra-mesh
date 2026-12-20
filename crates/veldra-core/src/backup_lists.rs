//! What a user sorted on the network, carried by the profile backup (#236):
//! blocked people, masked sharers, followed channels and series, keyword
//! alerts and the forum filter. The app reads them from the service's
//! local routes and puts them back through the same routes, which check
//! them again. Trust, reviews and votes are signed on the network: they
//! come back with the key and are not here.

use serde::{Deserialize, Serialize};

const MAX_PEOPLE: usize = 1000;
const MAX_SERIES: usize = 200;
const MAX_ALERTS: usize = 200;
const MAX_WORDS: usize = 200;
const MAX_TEXT: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Person {
    /// Messaging key (64 hex characters).
    pub user: String,
    pub pseudo: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sharer {
    /// Publishing key (64 hex characters).
    pub publisher: String,
    #[serde(alias = "publisher_name")]
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Series {
    /// TMDB work ("tv:1403").
    pub work: String,
    pub title: String,
    pub quality: String,
    pub auto: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KeywordAlert {
    pub words: String,
    pub category: Option<String>,
    pub quality: Option<String>,
    pub publishers: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForumFilter {
    pub community: String,
    pub words: Vec<String>,
    pub fold_doubtful: bool,
    pub fold_young: bool,
    /// Masking lists followed (authors' keys).
    pub followed: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lists {
    pub blocked: Vec<Person>,
    pub masked: Vec<Sharer>,
    pub channels: Vec<Sharer>,
    pub series: Vec<Series>,
    pub alerts: Vec<KeywordAlert>,
    pub forum: Option<ForumFilter>,
}

/// How many of each, for the interface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    pub blocked: usize,
    pub masked: usize,
    pub channels: usize,
    pub series: usize,
    pub alerts: usize,
    pub forum_words: usize,
    pub forum_lists: usize,
}

fn is_key(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

fn short(text: &str) -> String {
    text.trim().chars().take(MAX_TEXT).collect()
}

fn keep_keys<T>(list: &mut Vec<T>, max: usize, key: impl Fn(&mut T) -> &mut String) {
    let mut seen = std::collections::HashSet::new();
    list.retain_mut(|item| {
        let k = key(item);
        *k = k.to_ascii_lowercase();
        is_key(k) && seen.insert(k.clone())
    });
    list.truncate(max);
}

impl Lists {
    /// Keeps only well-formed entries, without duplicates, within limits
    /// (file modified by hand, or coming from a newer version).
    pub fn sanitized(mut self) -> Self {
        keep_keys(&mut self.blocked, MAX_PEOPLE, |p| &mut p.user);
        keep_keys(&mut self.masked, MAX_PEOPLE, |s| &mut s.publisher);
        keep_keys(&mut self.channels, MAX_PEOPLE, |s| &mut s.publisher);
        for p in &mut self.blocked {
            p.pseudo = short(&p.pseudo);
        }
        for s in self.masked.iter_mut().chain(self.channels.iter_mut()) {
            s.name = short(&s.name);
        }
        let mut works = std::collections::HashSet::new();
        self.series.retain_mut(|s| {
            s.title = short(&s.title);
            s.work.starts_with("tv:")
                && s.work.len() <= 40
                && s.work[3..].bytes().all(|b| b.is_ascii_digit())
                && s.work.len() > 3
                && works.insert(s.work.clone())
        });
        self.series.truncate(MAX_SERIES);
        self.alerts.retain_mut(|a| {
            a.words = short(&a.words);
            !a.words.is_empty()
        });
        self.alerts.truncate(MAX_ALERTS);
        if let Some(f) = &mut self.forum {
            f.words.retain(|w| !w.trim().is_empty());
            f.words.iter_mut().for_each(|w| *w = short(w));
            f.words.truncate(MAX_WORDS);
            f.followed.retain(|k| is_key(k));
            f.followed.truncate(MAX_PEOPLE);
        }
        self
    }

    pub fn counts(&self) -> Counts {
        Counts {
            blocked: self.blocked.len(),
            masked: self.masked.len(),
            channels: self.channels.len(),
            series: self.series.len(),
            alerts: self.alerts.len(),
            forum_words: self.forum.as_ref().map_or(0, |f| f.words.len()),
            forum_lists: self.forum.as_ref().map_or(0, |f| f.followed.len()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.counts() == Counts::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_service_shapes() {
        let masked: Vec<Sharer> = serde_json::from_str(
            r#"[{"publisher":"AB","publisher_name":"x","publisher_fingerprint":"1","at":3}]"#,
        )
        .unwrap();
        assert_eq!(masked[0].name, "x");
        let blocked: Vec<Person> =
            serde_json::from_str(r#"[{"user":"cd","pseudo":"y","at":1}]"#).unwrap();
        assert_eq!(blocked[0].pseudo, "y");
    }

    #[test]
    fn bad_entries_are_dropped() {
        let k = "Ab".repeat(32);
        let lists = Lists {
            blocked: vec![
                Person {
                    user: k.clone(),
                    pseudo: "a".into(),
                },
                Person {
                    user: k.to_lowercase(),
                    pseudo: "doublon".into(),
                },
                Person {
                    user: "court".into(),
                    pseudo: "b".into(),
                },
            ],
            series: vec![
                Series {
                    work: "tv:1403".into(),
                    ..Series::default()
                },
                Series {
                    work: "movie:12".into(),
                    ..Series::default()
                },
                Series {
                    work: "tv:".into(),
                    ..Series::default()
                },
            ],
            alerts: vec![KeywordAlert {
                words: "  ".into(),
                ..KeywordAlert::default()
            }],
            forum: Some(ForumFilter {
                words: vec!["pub".into(), " ".into()],
                followed: vec![k.to_lowercase(), "x".into()],
                ..ForumFilter::default()
            }),
            ..Lists::default()
        }
        .sanitized();
        assert_eq!(lists.blocked.len(), 1);
        assert_eq!(lists.blocked[0].user, k.to_lowercase());
        assert_eq!(lists.series.len(), 1);
        assert!(lists.alerts.is_empty());
        let c = lists.counts();
        assert_eq!((c.forum_words, c.forum_lists), (1, 1));
        assert!(!lists.is_empty());
        assert!(Lists::default().is_empty());
    }
}

//! Timing of every catalogue filter on a real database (by hand).
//!
//! Each case is the request the "Filters" panel sends, read the way the
//! service reads it (same settings: adult content hidden, badly rated
//! sharers hidden). The database is opened read-only, like the interface
//! reads it: it can be the one of a running Veldra.
//!
//! ```text
//! VELDRA_BENCH_DB=/path/catalogue.sqlite3 \
//!   cargo test -p veldrad --release filters_bench -- --ignored --nocapture
//! ```
//!
//! `VELDRA_BENCH_OUT` also writes the table (tab-separated) to a file.
//! `VELDRA_BENCH_INDEXES` first builds the list indexes of this version
//! (on a copy of the database: it writes to it).
//! A case over `HEAVY_LIMIT` would be cut by the service, so the interface
//! would fall back to the disk read: the test fails.

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::readers::HEAVY_LIMIT;
use super::{Catalogue, SearchQuery};

/// Beyond this, a page of the grid is "slow" in the report.
const SLOW: Duration = Duration::from_secs(2);

fn cases() -> Vec<(String, Value)> {
    let mut cases: Vec<(String, Value)> = vec![("no filter".into(), json!({}))];
    let chips: &[(&str, &[&str])] = &[
        ("quality", &["2160p", "1080p", "720p", "sd"]),
        ("language", &["vf", "vfq", "multi", "vostfr", "vo"]),
        ("source", &["bluray", "web", "hdtv", "dvd"]),
        ("codec", &["x265", "x264", "av1"]),
        ("audio", &["atmos", "dts", "51", "aac", "flac", "mp3"]),
        ("hdr", &["hdr", "dv", "10bit"]),
        ("origins", &["archive", "pair", "perso"]),
        ("licence", &["domaine", "cc", "libre"]),
    ];
    for (group, options) in chips {
        for option in *options {
            cases.push((format!("{group}={option}"), json!({ *group: [option] })));
        }
    }
    for kind in ["episode", "saison"] {
        cases.push((format!("kind={kind}"), json!({ "kind": kind })));
    }
    for days in [1, 7, 30, 365] {
        cases.push((format!("added_days={days}"), json!({ "added_days": days })));
    }
    for owner in ["moi", "autres"] {
        cases.push((format!("owner={owner}"), json!({ "owner": owner })));
    }
    for flag in ["with_image", "with_description"] {
        cases.push((flag.into(), json!({ flag: true })));
    }
    for sort in [
        "recent",
        "ancien",
        "titre",
        "titre_desc",
        "annee",
        "annee_asc",
        "taille",
        "taille_asc",
    ] {
        cases.push((format!("sort={sort}"), json!({ "sort": sort })));
    }
    for (name, min, max) in [
        ("years=this", Some(2026), Some(2026)),
        ("years=2010s", Some(2010), Some(2019)),
        ("years<1990", None, Some(1989)),
    ] {
        cases.push((name.into(), json!({ "year_min": min, "year_max": max })));
    }
    for (name, min, max) in [
        ("size<700MB", None, Some(700)),
        ("size=2-8GB", Some(2048), Some(8192)),
        ("size>20GB", Some(20480), None),
    ] {
        cases.push((
            name.into(),
            json!({ "size_min_mb": min, "size_max_mb": max }),
        ));
    }
    cases.push(("publisher=a".into(), json!({ "publisher": "a" })));
    cases.push((
        "exclude=cam ts".into(),
        json!({ "exclude": "cam ts sample" }),
    ));
    // Combinations seen in use.
    cases.push((
        "film + 1080p + vf + x265".into(),
        json!({ "category": "film", "quality": ["1080p"], "language": ["vf"], "codec": ["x265"] }),
    ));
    cases.push((
        "serie + saison + multi".into(),
        json!({ "category": "serie", "kind": "saison", "language": ["multi"] }),
    ));
    cases.push((
        "autres + 1080p + titre".into(),
        json!({ "owner": "autres", "quality": ["1080p"], "sort": "titre" }),
    ));
    cases.push((
        "autres + film + 30 days".into(),
        json!({ "owner": "autres", "category": "film", "added_days": 30 }),
    ));
    cases.push((
        "moi + with_image + size desc".into(),
        json!({ "owner": "moi", "with_image": true, "sort": "taille" }),
    ));
    cases.push((
        "pair + 2160p + hdr + annee".into(),
        json!({ "origins": ["pair"], "quality": ["2160p"], "hdr": ["hdr"], "sort": "annee" }),
    ));
    cases.push((
        "search + autres".into(),
        json!({ "query": "the", "owner": "autres" }),
    ));
    cases.push((
        "search + 1080p + vf".into(),
        json!({ "query": "la", "quality": ["1080p"], "language": ["vf"] }),
    ));
    // "Load more": a later page of each heavy filter.
    for (name, q) in [
        ("page 6, no filter", json!({})),
        ("page 6, autres", json!({ "owner": "autres" })),
        ("page 6, moi", json!({ "owner": "moi" })),
    ] {
        let mut q = q;
        q["offset"] = json!(5 * 48);
        cases.push((name.into(), q));
    }
    // Text search: one word, a prefix, several words, nothing found
    // (suggestion), with a filter and a sort.
    for (name, q) in [
        ("search: word", json!({ "query": "the" })),
        ("search: prefix", json!({ "query": "mis" })),
        ("search: 3 words", json!({ "query": "le seigneur des" })),
        ("search: no match", json!({ "query": "zzqxw" })),
        (
            "search: word + film + titre",
            json!({ "query": "the", "category": "film", "sort": "titre" }),
        ),
        (
            "search: word + autres + 1080p",
            json!({ "query": "the", "owner": "autres", "quality": ["1080p"] }),
        ),
    ] {
        cases.push((name.into(), q));
    }
    // Deep scrolling ("Load more" 20 times) with each sort.
    for sort in ["recent", "titre", "annee", "taille"] {
        cases.push((
            format!("page 21, sort={sort}"),
            json!({ "sort": sort, "offset": 20 * 48 }),
        ));
    }
    // Each category tab with "Others" (counters per genre).
    for cat in [
        "film", "serie", "musique", "livre", "document", "logiciel", "jeu", "image", "autre",
    ] {
        cases.push((
            format!("autres + {cat}"),
            json!({ "owner": "autres", "category": cat }),
        ));
    }
    cases
}

#[test]
#[ignore = "by hand, on a real database (VELDRA_BENCH_DB)"]
fn filters_bench() {
    let path = std::env::var_os("VELDRA_BENCH_DB").expect("VELDRA_BENCH_DB");
    // On a copy: builds the list indexes of this version first, as the
    // service does after its start (writes to the database).
    if std::env::var_os("VELDRA_BENCH_INDEXES").is_some() {
        let start = Instant::now();
        super::view_indexes::build(&std::path::PathBuf::from(&path)).unwrap();
        println!("indexes built in {} s", start.elapsed().as_secs());
    }
    let cat = Catalogue::open_reader(std::path::Path::new(&path)).unwrap();
    let mut lines = vec!["case\tcold ms\twarm ms\ttotal\titems".to_owned()];
    let mut too_long = Vec::new();
    let mut slow = 0;
    for (name, mut body) in cases() {
        if body.get("limit").is_none() {
            body["limit"] = json!(48);
        }
        let mut q: SearchQuery = serde_json::from_value(body).unwrap();
        q.hide_adult = true;
        q.hide_publishers = Some(super::reputation::BAD);
        let timed = |q: &SearchQuery| {
            let start = Instant::now();
            let found = cat.search(q);
            (start.elapsed(), found)
        };
        let (cold, found) = timed(&q);
        let found = found.unwrap_or_else(|e| panic!("{name}: {e}"));
        let (warm, _) = timed(&q);
        if cold > HEAVY_LIMIT {
            too_long.push(format!("{name} ({} s)", cold.as_secs()));
        }
        if cold > SLOW {
            slow += 1;
        }
        let line = format!(
            "{name}\t{}\t{}\t{}\t{}",
            cold.as_millis(),
            warm.as_millis(),
            found.total,
            found.items.len()
        );
        println!("{line}");
        lines.push(line);
        // A page is never longer than asked.
        assert!(found.items.len() <= 48, "{name}");
    }
    // Genre pages (subcategories) of each category, first page.
    for category in ["film", "serie", "musique", "livre", "jeu", "logiciel"] {
        let mut q: SearchQuery =
            serde_json::from_value(json!({ "category": category, "limit": 48 })).unwrap();
        q.hide_adult = true;
        q.hide_publishers = Some(super::reputation::BAD);
        let genres = cat.search(&q).map(|r| r.genres).unwrap_or_default();
        for (genre, _) in genres.into_iter().take(6) {
            q.genre = Some(genre.clone());
            let start = Instant::now();
            let found = cat.search(&q).unwrap();
            let ms = start.elapsed();
            if ms > SLOW {
                slow += 1;
            }
            let line = format!(
                "genre {category}/{genre}\t{}\t-\t{}\t{}",
                ms.as_millis(),
                found.total,
                found.items.len()
            );
            println!("{line}");
            lines.push(line);
        }
    }
    // What the grid does next: a thumbnail for each card, then opening listings.
    let first: SearchQuery = serde_json::from_value(json!({ "limit": 48 })).unwrap();
    let ids: Vec<String> = cat
        .search(&first)
        .unwrap()
        .items
        .into_iter()
        .map(|i| i.id)
        .collect();
    let (mut total, mut worst) = (Duration::ZERO, Duration::ZERO);
    for id in &ids {
        let start = Instant::now();
        let _ = cat.image(id).unwrap();
        let ms = start.elapsed();
        total += ms;
        worst = worst.max(ms);
    }
    lines.push(format!(
        "48 thumbnails\t{}\tmax {}\t{}\t-",
        total.as_millis(),
        worst.as_millis(),
        ids.len()
    ));
    let (mut total, mut worst) = (Duration::ZERO, Duration::ZERO);
    for id in ids.iter().take(12) {
        let start = Instant::now();
        let _ = cat.current_id(id).unwrap();
        let _ = cat.get(id).unwrap();
        let ms = start.elapsed();
        total += ms;
        worst = worst.max(ms);
    }
    lines.push(format!(
        "open 12 listings\t{}\tmax {}\t-\t-",
        total.as_millis(),
        worst.as_millis()
    ));
    println!("{}\n{}", lines[lines.len() - 2], lines[lines.len() - 1]);
    lines.push(format!("slow (> {} s): {slow}", SLOW.as_secs()));
    if let Some(out) = std::env::var_os("VELDRA_BENCH_OUT") {
        std::fs::write(out, lines.join("\n") + "\n").unwrap();
    }
    assert!(too_long.is_empty(), "cut by the service: {too_long:?}");
}

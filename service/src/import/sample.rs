//! Test listing used by the import tests.

use std::collections::BTreeMap;

use veldra_core::listing::{Category, ListingBody, FORMAT_VERSION};

pub fn sample(publisher: &str) -> ListingBody {
    ListingBody {
        version: FORMAT_VERSION,
        category: Category::Film,
        title: "Night of the Living Dead".into(),
        year: Some(1968),
        description: "Zombies & horreur".into(),
        tags: vec!["horror".into()],
        details: BTreeMap::from([("realisation".to_owned(), "George A. Romero".to_owned())]),
        external_ids: BTreeMap::from([("rss".to_owned(), "night_of_the_living_dead".to_owned())]),
        size_bytes: 2_000_000_000,
        magnet: Some(
            "magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01&dn=Night".into(),
        ),
        image_hex: None,
        licence: "Domaine public".into(),
        publisher: publisher.to_owned(),
        publisher_name: "Test".into(),
        published_at: super::text::now(),
    }
}

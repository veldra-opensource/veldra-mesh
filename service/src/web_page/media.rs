//! Files the app shows through its own address schemes, served by the page
//! (signed-in browsers only):
//!
//! - `/web/media/<fingerprint>/<n>[/compat/<lang>]`: a downloaded file for the
//!   built-in viewer and playback along the way (`media://` in the app);
//! - `/web/boutique/<id>[/capture/<n>]`: an installed shop background and the
//!   screenshots of an item (`boutique://` in the app);
//! - `/web/plugin/<key>/<id>/<file>`: the files of a Shop plugin (`plugin://`
//!   in the app). Its page runs in a `sandbox="allow-scripts"` iframe, and the
//!   `sandbox` policy below keeps it there even when opened on its own: an
//!   opaque origin that never sees the page, its cookie or its storage. That
//!   iframe sends no `SameSite=Strict` cookie, so the address carries the
//!   session's plugin key instead (checked by `web_page.rs`).
//!
//! Same rules as in the app: only video, audio, image, PDF and plain text,
//! with a policy that forbids any script, by `Range` chunks from the service.

use std::time::Duration;

use tiny_http::{Request, Response, StatusCode};
use veldra_core::local_api::{self, ClientError};
use veldra_core::shop::plugin::FILE_TYPES;
use veldra_core::shop::zip::path_ok;
use veldra_core::shop::{is_hex, SERVABLE_MIMES};

/// The service waits up to 40 s for chunks not yet received.
const TIMEOUT: Duration = Duration::from_secs(60);
/// File asked without a range (image, PDF, text): served whole up to this size.
const WHOLE_MAX: u64 = 256 * 1024 * 1024;
const SERVABLE: [&str; 5] = ["video/", "audio/", "image/", "application/pdf", "text/plain"];

struct Piece {
    mime: String,
    start: u64,
    end: u64,
    total: u64,
    bytes: Vec<u8>,
}

/// Answers `/web/media/…` and `/web/boutique/…` (`rest`: what follows `/web/`).
pub fn respond(request: Request, rest: &str) {
    let range_header = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Range"))
        .map(|h| h.value.as_str().to_owned());
    let reply = match rest.split_once('/') {
        Some(("media", path)) => media(path, range_header.as_deref()),
        Some(("boutique", path)) => shop(path, range_header.as_deref()),
        _ => Err(404),
    };
    let _ = match reply {
        Ok((code, piece)) => {
            let mut response = Response::from_data(piece.bytes)
                .with_status_code(StatusCode(code))
                .with_header(super::header("Content-Type", &piece.mime))
                .with_header(super::header("X-Content-Type-Options", "nosniff"))
                .with_header(super::header("Content-Security-Policy", "default-src 'none'; sandbox"))
                .with_header(super::header("Cache-Control", "no-store"))
                .with_header(super::header("Accept-Ranges", "bytes"));
            if code == 206 {
                let span = format!("bytes {}-{}/{}", piece.start, piece.end, piece.total);
                response = response.with_header(super::header("Content-Range", &span));
            }
            request.respond(response)
        }
        Err(code) => request.respond(Response::empty(StatusCode(code))),
    };
}

/// `<fingerprint>/<n>` or `<fingerprint>/<n>/compat/<lang>`.
fn media_target(path: &str) -> Option<(String, usize, Option<String>)> {
    let parts: Vec<&str> = path.split('/').collect();
    let (hash, n, compat) = match parts.as_slice() {
        [hash, n] => (*hash, *n, None),
        [hash, n, "compat", lang] if lang.len() == 2 && lang.bytes().all(|b| b.is_ascii_lowercase()) => {
            (*hash, *n, Some((*lang).to_owned()))
        }
        _ => return None,
    };
    if hash.len() != 40 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) || n.len() > 6 {
        return None;
    }
    Some((hash.to_ascii_lowercase(), n.parse().ok()?, compat))
}

/// Asked range `bytes=a-` or `bytes=a-b` (no "from the end" range).
fn range(header: &str) -> Option<(u64, Option<u64>)> {
    let spec = header.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let start = a.trim().parse().ok()?;
    let end = match b.trim() {
        "" => None,
        b => Some(b.parse().ok()?),
    };
    end.is_none_or(|e| e >= start).then_some((start, end))
}

/// `bytes a-b/total` → (a, b, total).
fn content_range(value: &str) -> Option<(u64, u64, u64)> {
    let (span, total) = value.strip_prefix("bytes ")?.split_once('/')?;
    let (a, b) = span.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?, total.parse().ok()?))
}

fn media(path: &str, range_header: Option<&str>) -> Result<(u16, Piece), u16> {
    let (hash, n, compat) = media_target(path).ok_or(404u16)?;
    match range_header.map(range) {
        None => Ok((200, whole(&hash, n, compat.as_deref())?)),
        Some(Some((start, end))) => Ok((206, fetch(&hash, n, compat.as_deref(), start, end)?)),
        Some(None) => Err(416),
    }
}

fn fetch(hash: &str, n: usize, compat: Option<&str>, start: u64, end: Option<u64>) -> Result<Piece, u16> {
    let mut path = format!("/v1/torrents/{hash}/lire/{n}?debut={start}");
    if let Some(lang) = compat {
        path.push_str(&format!("&compat={lang}"));
    }
    if let Some(end) = end {
        path.push_str(&format!("&fin={end}"));
    }
    let (mime, cr, bytes) = match local_api::request_range(&path, TIMEOUT) {
        Ok(r) => r,
        Err(ClientError::Refused(_)) => return Err(404),
        Err(_) => return Err(503),
    };
    if !SERVABLE.iter().any(|p| mime.starts_with(p)) {
        return Err(415);
    }
    let (start, end, total) = match content_range(&cr) {
        Some(r) => r,
        // Empty file.
        None if bytes.is_empty() => (0, 0, 0),
        None => return Err(502),
    };
    Ok(Piece { mime, start, end, total, bytes })
}

/// Whole file (request without a range), chunk by chunk.
fn whole(hash: &str, n: usize, compat: Option<&str>) -> Result<Piece, u16> {
    let mut first = fetch(hash, n, compat, 0, None)?;
    if first.total > WHOLE_MAX {
        return Err(413);
    }
    while (first.bytes.len() as u64) < first.total {
        let next = fetch(hash, n, compat, first.bytes.len() as u64, None)?;
        if next.bytes.is_empty() {
            return Err(502);
        }
        first.bytes.extend_from_slice(&next.bytes);
    }
    first.end = first.total.saturating_sub(1);
    Ok(first)
}

/// Service address of a shop file: `<id>` or `<id>/capture/<n>`.
fn shop_path(path: &str) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        [id] if is_hex(id, 32) => Some(format!("/v1/boutique/{id}/fichier")),
        [id, "capture", n] if is_hex(id, 32) && n.len() == 1 && n.as_bytes()[0].is_ascii_digit() => {
            Some(format!("/v1/boutique/{id}/capture/{n}"))
        }
        _ => None,
    }
}

fn shop(path: &str, range_header: Option<&str>) -> Result<(u16, Piece), u16> {
    let service_path = shop_path(path).ok_or(404u16)?;
    let (mime, bytes) = local_api::request_with_timeout("GET", &service_path, None, TIMEOUT).map_err(|_| 404u16)?;
    let mime = mime.split(';').next().unwrap_or_default().trim().to_owned();
    if !SERVABLE_MIMES.contains(&mime.as_str()) {
        return Err(404);
    }
    let total = bytes.len() as u64;
    let Some(asked) = range_header else {
        return Ok((200, Piece { mime, start: 0, end: total.saturating_sub(1), total, bytes }));
    };
    let (start, end) = range(asked).ok_or(416u16)?;
    let end = end.unwrap_or(total.saturating_sub(1)).min(total.saturating_sub(1));
    if total == 0 || start > end {
        return Err(416);
    }
    let piece = bytes[start as usize..=end as usize].to_vec();
    Ok((206, Piece { mime, start, end, total, bytes: piece }))
}

/// Answers `/web/plugin/<key>/<id>/<file>` (`rest`: `<id>/<file>`).
pub fn plugin(request: Request, key: &str, rest: &str) {
    let host = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Host"))
        .map(|h| h.value.as_str().to_owned())
        .unwrap_or_default();
    let reply = plugin_file(rest, &host, key);
    let _ = match reply {
        Some((mime, csp, bytes)) => {
            let mut response = Response::from_data(bytes)
                .with_header(super::header("Content-Type", &mime))
                .with_header(super::header("X-Content-Type-Options", "nosniff"))
                .with_header(super::header("Cache-Control", "no-store"))
                // JS modules: the iframe has an opaque origin.
                .with_header(super::header("Access-Control-Allow-Origin", "*"));
            if let Some(csp) = csp {
                response = response.with_header(super::header("Content-Security-Policy", &csp));
            }
            request.respond(response)
        }
        None => request.respond(Response::empty(StatusCode(404))),
    };
}

/// Type, policy (pages and SVG) and bytes of a plugin file.
fn plugin_file(rest: &str, host: &str, key: &str) -> Option<(String, Option<String>, Vec<u8>)> {
    let (id, file) = rest.split_once('/')?;
    if !is_hex(id, 32) || !path_ok(file) {
        return None;
    }
    let url = format!("/v1/boutique/{id}/plugin/{file}");
    let (mime, bytes) = local_api::request_with_timeout("GET", &url, None, TIMEOUT).ok()?;
    let base = |m: &str| m.split(';').next().unwrap_or_default().trim().to_owned();
    if !FILE_TYPES.iter().any(|(_, m)| base(m) == base(&mime)) {
        return None;
    }
    let csp = if mime == "image/svg+xml" {
        Some("default-src 'none'; style-src 'unsafe-inline'; sandbox".to_owned())
    } else if mime.starts_with("text/html") {
        let internet = plugin_permissions(id)?.iter().any(|p| p == "internet");
        Some(page_csp(host, key, id, internet))
    } else {
        None
    };
    Some((mime, csp, bytes))
}

/// Permissions of an installed plugin (None: not installed here).
fn plugin_permissions(id: &str) -> Option<Vec<String>> {
    let (_, raw) = local_api::request_with_timeout("GET", "/v1/boutique/plugins", None, TIMEOUT).ok()?;
    let list: serde_json::Value = serde_json::from_slice(&raw).ok()?;
    let plugin = list.as_array()?.iter().find(|p| p["id"] == id)?;
    Some(plugin["permissions"].as_array()?.iter().filter_map(|p| p.as_str().map(str::to_owned)).collect())
}

/// Policy of a plugin page, as `page_csp` in the app, with its own files
/// served by this page; `sandbox allow-scripts` keeps it in an opaque origin.
fn page_csp(host: &str, key: &str, id: &str, internet: bool) -> String {
    let host: String = host.chars().filter(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(*c)).collect();
    // Public access goes through the TLS relay.
    let scheme = if super::public() { "https" } else { "http" };
    let own = format!("{scheme}://{host}/web/plugin/{key}/{id}/");
    let net = if internet { " https:" } else { "" };
    format!(
        "default-src 'none'; script-src {own}; style-src {own} 'unsafe-inline'; \
         img-src {own} data: blob:{net}; media-src {own} data: blob:{net}; font-src {own}{net}; \
         connect-src {}; frame-src 'none'; worker-src 'none'; object-src 'none'; \
         form-action 'none'; base-uri 'none'; sandbox allow-scripts",
        if internet { "https:" } else { "'none'" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_addresses() {
        let h = "ab".repeat(20);
        assert_eq!(media_target(&format!("{h}/3")), Some((h.clone(), 3, None)));
        assert_eq!(media_target(&format!("{h}/0/compat/fr")), Some((h.clone(), 0, Some("fr".into()))));
        assert!(media_target(&format!("{h}/0/compat/FR")).is_none());
        assert!(media_target("abc/1").is_none());
        assert!(media_target(&format!("{h}/x")).is_none());
    }

    #[test]
    fn shop_addresses() {
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(shop_path(id), Some(format!("/v1/boutique/{id}/fichier")));
        assert_eq!(shop_path(&format!("{id}/capture/2")), Some(format!("/v1/boutique/{id}/capture/2")));
        assert!(shop_path(&format!("{id}/capture/12")).is_none());
        assert!(shop_path("../secret").is_none());
    }

    #[test]
    fn ranges() {
        assert_eq!(range("bytes=10-"), Some((10, None)));
        assert_eq!(range("bytes=10-20"), Some((10, Some(20))));
        assert_eq!(range("bytes=20-10"), None);
        assert_eq!(range("bytes=0-1,4-5"), None);
        assert_eq!(content_range("bytes 0-9/100"), Some((0, 9, 100)));
    }

    #[test]
    fn plugin_policy() {
        let id = "0123456789abcdef0123456789abcdef";
        let key = "k".repeat(32);
        let closed = page_csp("nas.local:47821", &key, id, false);
        assert!(closed.contains(&format!("script-src http://nas.local:47821/web/plugin/{key}/{id}/;")));
        assert!(closed.contains("connect-src 'none'"));
        assert!(closed.ends_with("sandbox allow-scripts"));
        assert!(page_csp("x\"; script-src *", &key, id, true).contains("script-src http://xscript-src/web/plugin/"));
        assert!(page_csp("nas", &key, id, true).contains("connect-src https:"));
        assert!(plugin_file("abc/index.html", "nas", &key).is_none());
        assert!(plugin_file(&format!("{id}/../x"), "nas", &key).is_none());
    }
}

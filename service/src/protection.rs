//! Protection against viruses (issue #212): the programs and archives of a
//! download are checked when it ends, before it is marked ready.
//!
//! 1. Known fingerprints: SHA-256 of each file, looked up on VirusTotal and
//!    MalwareBazaar (the user's own keys) and in the lists of known
//!    software (CIRCL hashlookup). Only the fingerprint leaves this PC.
//! 2. Antivirus of the PC: Microsoft Defender or ClamAV.
//! 3. Authenticode signature of Windows programs.
//! 4. Trap hints: see `traps`, plus the archives really locked by a
//!    password (see `archive`).
//!
//! A threat pauses the torrent (it is no longer shared) and the interface
//! refuses to open it. The results are kept in
//! `veldra-protection.json`, next to the torrents, with the answers of the
//! services by fingerprint (a file already looked up is not asked again
//! for a week). Layers 5 and 6 (reports, age) are read on the listing.

pub mod archive;
pub mod lookup;
pub mod scanner;
pub mod signature;
pub mod traps;

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread;
use std::time::Duration;

use librqbit::ManagedTorrent;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use veldra_core::keychain::Keychain;
use veldra_core::secrets::ApiKey;
use veldra_core::settings::{Protection, Settings};

use crate::catalogue::Readers;
use crate::torrent::Engine;
use lookup::Answer;
use scanner::{Antivirus, Outcome};
use signature::Signature;
use traps::{Item, Trap};

/// Guard frequency.
const TICK: Duration = Duration::from_secs(5);
/// Files checked at most per download (programs first).
const MAX_FILES: usize = 40;
/// VirusTotal lookups at most per download (4 a minute).
const MAX_VT: usize = 20;
/// Text files read at most, looking for a password.
const MAX_NOTE: u64 = 64 * 1024;
/// Answers of the services kept this long.
const FRESH: u64 = 7 * 86_400;

/// Check of one file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileCheck {
    pub path: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virustotal: Option<Answer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub malwarebazaar: Option<Answer>,
    /// Lists of known software (NSRL...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known: Option<Answer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Signature>,
}

impl FileCheck {
    fn answers(&self) -> impl Iterator<Item = &Answer> {
        [&self.virustotal, &self.malwarebazaar, &self.known]
            .into_iter()
            .flatten()
    }

    fn is_bad(&self) -> bool {
        self.answers().any(Answer::is_bad)
    }

    fn is_known_clean(&self) -> bool {
        !self.is_bad()
            && [&self.virustotal, &self.known]
                .into_iter()
                .flatten()
                .any(Answer::is_known_clean)
    }
}

/// Antivirus part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AntivirusCheck {
    /// "defender", "clamav"; absent: none on this PC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<scanner::Engine>,
    /// Absent: not done ("desactive" or no antivirus).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// "desactive" (Settings) or "absent" (no antivirus found).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<String>,
}

/// Check of a download, as the interface shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    /// "analyse" (running) or "fini".
    pub state: String,
    /// Running step: "empreintes", "antivirus", "signature", "pieges".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    pub done: u32,
    pub total: u32,
    /// "verifie", "prudence" or "menace", once finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    pub files: Vec<FileCheck>,
    /// Programs and archives beyond the ones checked.
    #[serde(default)]
    pub more_files: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub antivirus: Option<AntivirusCheck>,
    #[serde(default)]
    pub traps: Vec<Trap>,
    /// Torrent paused because of a threat.
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub checked_at: u64,
}

impl Check {
    fn running(files: Vec<FileCheck>, more_files: u32) -> Self {
        Self {
            state: "analyse".into(),
            step: Some("empreintes".into()),
            done: 0,
            total: files.len() as u32,
            verdict: None,
            files,
            more_files,
            antivirus: None,
            traps: Vec::new(),
            paused: false,
            checked_at: 0,
        }
    }

    /// Threat, caution or verified.
    pub fn conclude(&mut self) {
        let threat = self.files.iter().any(FileCheck::is_bad)
            || self
                .antivirus
                .as_ref()
                .is_some_and(|a| matches!(a.outcome, Some(Outcome::Threat { .. })));
        let all_known = !self.files.is_empty()
            && self.more_files == 0
            && self.files.iter().all(FileCheck::is_known_clean);
        let av_ok = self
            .antivirus
            .as_ref()
            .is_none_or(|a| !matches!(a.outcome, Some(Outcome::Error { .. })));
        let signature_ok = !self
            .files
            .iter()
            .any(|f| matches!(f.signature, Some(Signature::Invalid { .. })));
        self.verdict = Some(
            if threat {
                "menace"
            } else if all_known && av_ok && signature_ok && self.traps.is_empty() {
                "verifie"
            } else {
                "prudence"
            }
            .into(),
        );
        self.state = "fini".into();
        self.step = None;
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Known {
    virustotal: Option<Answer>,
    malwarebazaar: Option<Answer>,
    known: Option<Answer>,
    at: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    checks: BTreeMap<String, Check>,
    /// Answers of the services, by SHA-256.
    #[serde(default)]
    hashes: BTreeMap<String, Known>,
}

struct Store {
    saved: Saved,
    file: Option<PathBuf>,
}

impl Store {
    fn save(&self) {
        let Some(file) = &self.file else { return };
        match serde_json::to_vec(&self.saved) {
            Ok(raw) => {
                if let Err(e) = veldra_core::fsutil::write_private(file, &raw) {
                    eprintln!("protection: could not save: {e}");
                }
            }
            Err(e) => eprintln!("protection: {e}"),
        }
    }
}

fn store() -> &'static Mutex<Store> {
    static S: OnceLock<Mutex<Store>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(Store {
            saved: Saved::default(),
            file: None,
        })
    })
}

fn with_store<T>(f: impl FnOnce(&mut Store) -> T) -> T {
    f(&mut store().lock().unwrap_or_else(|e| e.into_inner()))
}

/// Check of a download, for the interface.
pub fn check_of(id: &str) -> Option<Check> {
    with_store(|s| s.saved.checks.get(id).cloned())
}

/// Forgets a removed download.
pub fn forget(id: &str) {
    with_store(|s| {
        if s.saved.checks.remove(id).is_some() {
            s.save();
        }
    });
}

fn set_check(id: &str, check: &Check) {
    with_store(|s| {
        s.saved.checks.insert(id.to_owned(), check.clone());
        if check.state == "fini" {
            s.save();
        }
    });
}

/// What the Settings show: the antivirus found on this PC.
#[derive(Debug, Serialize)]
pub struct Status {
    pub antivirus: Option<scanner::Engine>,
    pub system: &'static str,
}

pub fn status() -> Status {
    Status {
        antivirus: Antivirus::find().map(|a| a.engine),
        system: std::env::consts::OS,
    }
}

/// Files of a torrent whose metadata we have (without padding files).
pub fn items_of(h: &ManagedTorrent) -> Option<Vec<(Item, PathBuf)>> {
    let folder = h.output_folder().to_path_buf();
    h.with_metadata(|m| {
        m.file_infos
            .iter()
            .filter(|f| !f.attrs.padding)
            .map(|f| {
                (
                    Item {
                        path: f.relative_filename.to_string_lossy().into_owned(),
                        size: f.len,
                        executable: f.attrs.executable,
                    },
                    folder.join(&f.relative_filename),
                )
            })
            .collect()
    })
    .ok()
}

/// Programs and archives to check, programs first, biggest first.
fn to_check(items: &[(Item, PathBuf)]) -> (Vec<(Item, PathBuf)>, u32) {
    let mut picked: Vec<&(Item, PathBuf)> = items
        .iter()
        .filter(|(i, _)| i.is_program() || traps::is_archive(&i.path))
        .collect();
    let total = picked.len();
    picked.sort_by_key(|(i, _)| (!i.is_program(), std::cmp::Reverse(i.size)));
    let kept: Vec<_> = picked.into_iter().take(MAX_FILES).cloned().collect();
    let more = (total - kept.len()) as u32;
    (kept, more)
}

pub fn sha256_of(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn read_note(path: &Path) -> String {
    let mut text = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(MAX_NOTE).read_to_end(&mut text);
    }
    String::from_utf8_lossy(&text).into_owned()
}

/// Archives really locked by a password, with the text file that gives it.
fn locked_archives(items: &[(Item, PathBuf)], spotted: &mut Vec<Trap>) {
    let note = items
        .iter()
        .filter(|(i, _)| matches!(traps::extension(&i.path).as_str(), "txt" | "nfo" | "md"))
        .find(|(i, p)| traps::mentions_password(&i.path) || traps::mentions_password(&read_note(p)))
        .map(|(i, _)| i.path.clone());
    for (item, path) in items.iter().filter(|(i, _)| traps::is_archive(&i.path)) {
        if spotted
            .iter()
            .any(|t| t.file == item.path && t.code.starts_with("archive_"))
        {
            continue;
        }
        if archive::encrypted(path) == Some(true) {
            spotted.push(Trap {
                code: if note.is_some() {
                    "archive_mot_de_passe"
                } else {
                    "archive_chiffree"
                }
                .into(),
                file: item.path.clone(),
                detail: note.clone(),
            });
        }
    }
}

/// Everything the check needs from the outside.
pub struct Context {
    pub engine: Engine,
    pub readers: Readers,
    pub settings: Arc<RwLock<Settings>>,
}

/// Starts the guard: every 5 s, checks the downloads that have just ended,
/// one at a time.
pub fn start(ctx: Context) {
    let file = ctx.engine.torrents_dir().join("veldra-protection.json");
    with_store(|s| {
        s.saved = std::fs::read(&file)
            .ok()
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default();
        // Interrupted by a restart: done again.
        s.saved.checks.retain(|_, c| c.state == "fini");
        s.file = Some(file);
    });
    let _ = thread::Builder::new()
        .name("protection".into())
        .spawn(move || loop {
            for (id, h) in ctx.engine.downloads() {
                if check_of(&id).is_some() || !h.stats().finished {
                    continue;
                }
                let Some(items) = items_of(&h) else { continue };
                let options = ctx
                    .settings
                    .read()
                    .map(|s| s.protection.clone())
                    .unwrap_or_default();
                let (category, announced) = {
                    let r = ctx.readers.heavy();
                    (
                        r.category_of_hash(&id).ok().flatten(),
                        r.announced_size_of_hash(&id).ok().flatten(),
                    )
                };
                let check = run(
                    &ctx.engine,
                    &id,
                    &items,
                    &options,
                    category.as_deref(),
                    announced,
                );
                if check.verdict.as_deref() == Some("menace") {
                    let mut check = check;
                    match ctx.engine.pause(&id) {
                        Ok(()) => check.paused = true,
                        Err(e) => eprintln!("protection: could not pause: {e:#}"),
                    }
                    set_check(&id, &check);
                }
            }
            thread::sleep(TICK);
        });
}

/// Checks a finished download (blocking; can take minutes).
fn run(
    engine: &Engine,
    id: &str,
    items: &[(Item, PathBuf)],
    options: &Protection,
    category: Option<&str>,
    announced: Option<u64>,
) -> Check {
    let (picked, more) = to_check(items);
    let mut check = Check::running(
        picked
            .iter()
            .map(|(i, _)| FileCheck {
                path: i.path.clone(),
                size: i.size,
                sha256: None,
                virustotal: None,
                malwarebazaar: None,
                known: None,
                signature: None,
            })
            .collect(),
        more,
    );
    if picked.is_empty() {
        // Nothing to check: no badge, nothing in the way.
        check.state = "fini".into();
        check.step = None;
        check.checked_at = crate::import::text::now();
        set_check(id, &check);
        return check;
    }
    set_check(id, &check);

    if options.lookup {
        fingerprints(engine, id, &picked, &mut check);
    }

    check.step = Some("antivirus".into());
    check.done = 0;
    check.total = picked.len() as u32;
    set_check(id, &check);
    check.antivirus = Some(if !options.local_scan {
        AntivirusCheck {
            engine: None,
            outcome: None,
            skipped: Some("desactive".into()),
        }
    } else if let Some(av) = Antivirus::find() {
        let mut outcome = Outcome::Clean;
        for (n, (_, path)) in picked.iter().enumerate() {
            match av.scan(path) {
                Outcome::Clean => {}
                found => {
                    outcome = found;
                    if matches!(outcome, Outcome::Threat { .. }) {
                        break;
                    }
                }
            }
            check.done = n as u32 + 1;
            set_check(id, &check);
        }
        AntivirusCheck {
            engine: Some(av.engine),
            outcome: Some(outcome),
            skipped: None,
        }
    } else {
        AntivirusCheck {
            engine: None,
            outcome: None,
            skipped: Some("absent".into()),
        }
    });

    if options.signature {
        check.step = Some("signature".into());
        set_check(id, &check);
        let signed: Vec<usize> = picked
            .iter()
            .enumerate()
            .filter(|(_, (i, _))| {
                signature::SIGNED_KINDS.contains(&traps::extension(&i.path).as_str())
            })
            .map(|(n, _)| n)
            .collect();
        let paths: Vec<&Path> = signed.iter().map(|&n| picked[n].1.as_path()).collect();
        for (n, sig) in signed.into_iter().zip(signature::check(&paths)) {
            check.files[n].signature = Some(sig);
        }
    }

    if options.traps {
        check.step = Some("pieges".into());
        set_check(id, &check);
        let all: Vec<Item> = items.iter().map(|(i, _)| i.clone()).collect();
        let mut spotted = traps::spot(&all, category, announced);
        locked_archives(items, &mut spotted);
        check.traps = spotted;
    }

    check.conclude();
    check.checked_at = crate::import::text::now();
    set_check(id, &check);
    check
}

/// Layer 1: fingerprints and known answers.
fn fingerprints(engine: &Engine, id: &str, picked: &[(Item, PathBuf)], check: &mut Check) {
    let key = |k: ApiKey| k.get(&Keychain).ok().flatten();
    let (vt_key, mb_key) = (key(ApiKey::VirusTotal), key(ApiKey::AbuseCh));
    let client = lookup::client().ok();
    let now = crate::import::text::now();
    let mut vt_asked = 0;
    for (n, (_, path)) in picked.iter().enumerate() {
        let sha = match sha256_of(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("protection: cannot read {}: {e}", path.display());
                continue;
            }
        };
        let mut known = with_store(|s| {
            s.saved
                .hashes
                .get(&sha)
                .filter(|k| now.saturating_sub(k.at) < FRESH)
                .cloned()
                .unwrap_or_default()
        });
        let stale = |a: &Option<Answer>| {
            matches!(
                a,
                None | Some(Answer::NoKey | Answer::Quota | Answer::Error { .. })
            )
        };
        if let Some(client) = &client {
            if stale(&known.virustotal) {
                known.virustotal = Some(match &vt_key {
                    None => Answer::NoKey,
                    Some(_) if vt_asked >= MAX_VT => Answer::Quota,
                    Some(_) if !lookup::vt_turn() => Answer::Quota,
                    Some(k) => {
                        vt_asked += 1;
                        engine.rt().block_on(lookup::virustotal(client, k, &sha))
                    }
                });
            }
            if stale(&known.malwarebazaar) {
                known.malwarebazaar = Some(match &mb_key {
                    None => Answer::NoKey,
                    Some(k) => engine.rt().block_on(lookup::malwarebazaar(client, k, &sha)),
                });
            }
            if stale(&known.known) {
                known.known = Some(engine.rt().block_on(lookup::known_software(client, &sha)));
            }
        }
        known.at = now;
        with_store(|s| {
            s.saved.hashes.insert(sha.clone(), known.clone());
        });
        let f = &mut check.files[n];
        f.sha256 = Some(sha);
        f.virustotal = known.virustotal;
        f.malwarebazaar = known.malwarebazaar;
        f.known = known.known;
        check.done = n as u32 + 1;
        set_check(id, check);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, vt: Option<Answer>, known: Option<Answer>) -> FileCheck {
        FileCheck {
            path: path.into(),
            size: 1,
            sha256: Some("ab".repeat(32)),
            virustotal: vt,
            malwarebazaar: Some(Answer::Unknown),
            known,
            signature: None,
        }
    }

    fn clean() -> Answer {
        Answer::Known {
            malicious: Some(0),
            engines: Some(70),
            label: None,
            bad: false,
        }
    }

    fn finished(files: Vec<FileCheck>, av: Outcome, traps: Vec<Trap>) -> Check {
        let mut c = Check::running(files, 0);
        c.antivirus = Some(AntivirusCheck {
            engine: Some(scanner::Engine::Defender),
            outcome: Some(av),
            skipped: None,
        });
        c.traps = traps;
        c.conclude();
        c
    }

    #[test]
    fn verdicts() {
        let ok = finished(
            vec![file("a.exe", Some(clean()), None)],
            Outcome::Clean,
            vec![],
        );
        assert_eq!(ok.verdict.as_deref(), Some("verifie"));
        assert_eq!(ok.state, "fini");
        // Known from the lists of software, without VirusTotal key.
        let nsrl = Answer::Known {
            malicious: None,
            engines: None,
            label: Some("VLC".into()),
            bad: false,
        };
        let ok = finished(
            vec![file("vlc.exe", Some(Answer::NoKey), Some(nsrl))],
            Outcome::Clean,
            vec![],
        );
        assert_eq!(ok.verdict.as_deref(), Some("verifie"));
        // Unknown file: caution.
        let unknown = finished(
            vec![file("a.exe", Some(Answer::Unknown), None)],
            Outcome::Clean,
            vec![],
        );
        assert_eq!(unknown.verdict.as_deref(), Some("prudence"));
        // A trap is enough for caution.
        let trap = Trap {
            code: "raccourci".into(),
            file: "x.lnk".into(),
            detail: None,
        };
        let c = finished(
            vec![file("a.exe", Some(clean()), None)],
            Outcome::Clean,
            vec![trap],
        );
        assert_eq!(c.verdict.as_deref(), Some("prudence"));
        // Antivirus or known malware: threat.
        let av = Outcome::Threat {
            name: "Trojan".into(),
            file: None,
        };
        assert_eq!(
            finished(vec![file("a.exe", Some(clean()), None)], av, vec![])
                .verdict
                .as_deref(),
            Some("menace")
        );
        let bad = Answer::Known {
            malicious: Some(41),
            engines: Some(72),
            label: None,
            bad: true,
        };
        assert_eq!(
            finished(vec![file("a.exe", Some(bad), None)], Outcome::Clean, vec![])
                .verdict
                .as_deref(),
            Some("menace")
        );
    }

    #[test]
    fn programs_checked_first() {
        let item = |p: &str, size| {
            (
                Item {
                    path: p.into(),
                    size,
                    executable: false,
                },
                PathBuf::from(p),
            )
        };
        let items = [
            item("a/film.mkv", 9),
            item("a/data.zip", 5),
            item("a/setup.exe", 1),
            item("a/b.exe", 3),
        ];
        let (picked, more) = to_check(&items);
        let names: Vec<&str> = picked.iter().map(|(i, _)| i.path.as_str()).collect();
        assert_eq!(names, ["a/b.exe", "a/setup.exe", "a/data.zip"]);
        assert_eq!(more, 0);
    }

    #[test]
    fn fingerprint_of_a_file() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut f, b"abc").unwrap();
        assert_eq!(
            sha256_of(f.path()).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn locked_archive_with_its_note() {
        let dir = tempfile::tempdir().unwrap();
        let zip = dir.path().join("x.zip");
        let mut bytes = b"PK\x03\x04\x14\x00\x01\x00".to_vec();
        bytes.extend([0u8; 30]);
        std::fs::write(&zip, bytes).unwrap();
        let note = dir.path().join("LISEZ-MOI.txt");
        std::fs::write(&note, "Mot de passe : 1234").unwrap();
        let items = vec![
            (
                Item {
                    path: "x/x.zip".into(),
                    size: 38,
                    executable: false,
                },
                zip,
            ),
            (
                Item {
                    path: "x/LISEZ-MOI.txt".into(),
                    size: 19,
                    executable: false,
                },
                note,
            ),
        ];
        let mut spotted = Vec::new();
        locked_archives(&items, &mut spotted);
        assert_eq!(spotted.len(), 1);
        assert_eq!(spotted[0].code, "archive_mot_de_passe");
        assert_eq!(spotted[0].detail.as_deref(), Some("x/LISEZ-MOI.txt"));
    }
}

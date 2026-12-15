//! Scan by the antivirus of the PC when a download ends (issue #212,
//! layer 2): Microsoft Defender in command line on Windows
//! (`MpCmdRun.exe`), ClamAV on Linux (`clamdscan`, else `clamscan`).
//!
//! Defender applies its usual remediation: a threat goes to its
//! quarantine. With ClamAV, nothing is moved: Veldra Mesh pauses the
//! torrent and the interface refuses to open it.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use veldra_core::process::command;

/// A scan longer than this is given up (very big games).
const LIMIT: Duration = Duration::from_secs(2 * 3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Engine {
    #[serde(rename = "defender")]
    Defender,
    #[serde(rename = "clamav")]
    ClamAv,
}

/// Antivirus found on this PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Antivirus {
    pub engine: Engine,
    program: PathBuf,
    /// ClamAV: `clamscan` if the daemon is not there.
    fallback: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state")]
pub enum Outcome {
    #[serde(rename = "propre")]
    Clean,
    #[serde(rename = "menace")]
    Threat {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
    },
    #[serde(rename = "erreur")]
    Error { detail: String },
}

#[cfg(not(windows))]
fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Newest `MpCmdRun.exe`: the platform folder is updated by Windows
/// Update; the one in Program Files is the original.
#[cfg(windows)]
fn defender() -> Option<PathBuf> {
    let data = std::env::var_os("ProgramData").map(PathBuf::from)?;
    let platform = data.join(r"Microsoft\Windows Defender\Platform");
    let mut found: Vec<PathBuf> = std::fs::read_dir(platform)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("MpCmdRun.exe"))
        .filter(|p| p.is_file())
        .collect();
    found.sort();
    found.pop().or_else(|| {
        let files = std::env::var_os("ProgramFiles").map(PathBuf::from)?;
        Some(files.join(r"Windows Defender\MpCmdRun.exe")).filter(|p| p.is_file())
    })
}

impl Antivirus {
    pub fn find() -> Option<Self> {
        #[cfg(windows)]
        {
            defender().map(|program| Self {
                engine: Engine::Defender,
                program,
                fallback: None,
            })
        }
        #[cfg(not(windows))]
        {
            let daemon = which("clamdscan");
            let scan = which("clamscan");
            match (daemon, scan) {
                (Some(program), fallback) => Some(Self {
                    engine: Engine::ClamAv,
                    program,
                    fallback,
                }),
                (None, Some(program)) => Some(Self {
                    engine: Engine::ClamAv,
                    program,
                    fallback: None,
                }),
                (None, None) => None,
            }
        }
    }

    /// Scans a file or a folder (and the archives inside).
    pub fn scan(&self, target: &Path) -> Outcome {
        match self.engine {
            Engine::Defender => {
                let mut cmd = command(&self.program);
                cmd.args(["-Scan", "-ScanType", "3", "-File"]).arg(target);
                match run(cmd) {
                    Ok((0, _)) => Outcome::Clean,
                    Ok((2, out)) => read_defender(&out),
                    Ok((code, out)) => Outcome::Error {
                        detail: format!("Microsoft Defender : code {code:#x} {}", last_line(&out)),
                    },
                    Err(e) => Outcome::Error { detail: e },
                }
            }
            Engine::ClamAv => {
                let clam = |program: &Path| {
                    let mut cmd = command(program);
                    cmd.args(["--no-summary", "--infected"]);
                    if program.file_name().is_some_and(|n| n == "clamdscan") {
                        cmd.args(["--fdpass", "--multiscan"]);
                    } else {
                        cmd.arg("--recursive");
                    }
                    cmd.arg("--").arg(target);
                    run(cmd)
                };
                let mut result = clam(&self.program);
                // Daemon not started: the standalone scanner takes over.
                if matches!(result, Ok((2, _)) | Err(_)) {
                    if let Some(fallback) = &self.fallback {
                        result = clam(fallback);
                    }
                }
                match result {
                    Ok((0, _)) => Outcome::Clean,
                    Ok((1, out)) => read_clamav(&out),
                    Ok((code, out)) => Outcome::Error {
                        detail: format!("ClamAV : code {code} {}", last_line(&out)),
                    },
                    Err(e) => Outcome::Error { detail: e },
                }
            }
        }
    }
}

fn last_line(out: &str) -> &str {
    out.lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
}

/// Runs the scanner and returns its exit code and its output.
fn run(mut cmd: Command) -> Result<(i32, String), String> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().expect("piped");
    let mut stderr = child.stderr.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stdout.read_to_string(&mut out);
        let mut err = String::new();
        let _ = stderr.read_to_string(&mut err);
        out + &err
    });
    let started = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) if started.elapsed() > LIMIT => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("analyse trop longue, abandonnée".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(500)),
            Err(e) => return Err(e.to_string()),
        }
    };
    Ok((code, reader.join().unwrap_or_default()))
}

/// Defender report: "Threat : Name" then "file : path".
pub fn read_defender(out: &str) -> Outcome {
    let value = |key: &str| {
        out.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim().eq_ignore_ascii_case(key)).then(|| v.trim().to_owned())
        })
    };
    Outcome::Threat {
        name: value("Threat").unwrap_or_else(|| "menace".into()),
        file: value("file"),
    }
}

/// ClamAV report: "path: Name FOUND".
pub fn read_clamav(out: &str) -> Outcome {
    let found = out.lines().find_map(|l| {
        let l = l.trim().strip_suffix("FOUND")?.trim_end();
        let (file, name) = l.rsplit_once(": ")?;
        Some((file.to_owned(), name.to_owned()))
    });
    match found {
        Some((file, name)) => Outcome::Threat {
            name,
            file: Some(file),
        },
        None => Outcome::Threat {
            name: "menace".into(),
            file: None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defender_report() {
        let out = "Scan starting...\nScan finished.\nScanning C:\\T found 1 threats.\n\n\
            <===========================LIST OF DETECTED THREATS==========================>\n\
            ----------------------------- Threat information ------------------------------\n\
            Threat                  : Trojan:Win32/Wacatac.B!ml\n\
            Resources               : 1 total\n    \
            file                : C:\\T\\Jeu\\setup.exe\n";
        assert_eq!(
            read_defender(out),
            Outcome::Threat {
                name: "Trojan:Win32/Wacatac.B!ml".into(),
                file: Some("C:\\T\\Jeu\\setup.exe".into())
            }
        );
    }

    #[test]
    fn clamav_report() {
        let out = "/home/a/Jeu/setup.exe: Win.Trojan.Agent-123 FOUND\n";
        assert_eq!(
            read_clamav(out),
            Outcome::Threat {
                name: "Win.Trojan.Agent-123".into(),
                file: Some("/home/a/Jeu/setup.exe".into())
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn runs_and_reads_the_exit_code() {
        let mut cmd = command("sh");
        cmd.args(["-c", "echo found; exit 1"]);
        assert_eq!(run(cmd), Ok((1, "found\n".into())));
    }
}

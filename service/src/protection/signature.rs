//! Digital signature of Windows programs (issue #212, layer 3).
//!
//! On Windows, the system checks the Authenticode signature and its
//! chain of trust (`Get-AuthenticodeSignature`): we keep the status and the
//! publisher's name. Elsewhere, only the presence of a signature can be read
//! from the file (certificate table of the PE format), without checking it.
//! A cracked game is never signed by its publisher: an unsigned program is a
//! hint, not a verdict.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Programs whose signature is read.
pub const SIGNED_KINDS: &[&str] = &["exe", "msi", "msix", "appx", "scr", "sys", "com"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state")]
pub enum Signature {
    /// Valid signature, trusted chain.
    #[serde(rename = "signe")]
    Signed { by: String },
    /// A signature is present but was not checked (outside Windows).
    #[serde(rename = "signe_non_verifie")]
    Present,
    #[serde(rename = "non_signe")]
    Unsigned,
    /// Signature present but wrong: modified file or untrusted certificate.
    #[serde(rename = "invalide")]
    Invalid { detail: String },
    #[serde(rename = "inconnu")]
    Unknown,
}

/// Signatures of several files, in the same order.
pub fn check(files: &[&Path]) -> Vec<Signature> {
    #[cfg(windows)]
    {
        windows::check(files)
    }
    #[cfg(not(windows))]
    {
        files.iter().map(|f| from_pe(f)).collect()
    }
}

/// Presence of a certificate table in a PE file (data directory 4).
pub fn from_pe(path: &Path) -> Signature {
    let read = || -> std::io::Result<Option<bool>> {
        let mut f = std::fs::File::open(path)?;
        let mut dos = [0u8; 64];
        f.read_exact(&mut dos)?;
        if &dos[..2] != b"MZ" {
            return Ok(None);
        }
        let pe = u32::from_le_bytes(dos[60..64].try_into().expect("4 bytes")) as u64;
        f.seek(SeekFrom::Start(pe))?;
        let mut head = [0u8; 24 + 2];
        f.read_exact(&mut head)?;
        if &head[..4] != b"PE\0\0" {
            return Ok(None);
        }
        // Optional header: data directories at 96 (PE32) or 112 (PE32+).
        let dirs = match u16::from_le_bytes([head[24], head[25]]) {
            0x10b => 96,
            0x20b => 112,
            _ => return Ok(None),
        };
        f.seek(SeekFrom::Start(pe + 24 + dirs + 4 * 8))?;
        let mut entry = [0u8; 8];
        f.read_exact(&mut entry)?;
        let size = u32::from_le_bytes(entry[4..8].try_into().expect("4 bytes"));
        Ok(Some(size > 0))
    };
    match read() {
        Ok(Some(true)) => Signature::Present,
        Ok(Some(false)) => Signature::Unsigned,
        _ => Signature::Unknown,
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
/// Publisher name from a certificate subject ("CN=Name, O=..., C=FR").
pub fn common_name(subject: &str) -> Option<String> {
    let mut rest = subject;
    while let Some(i) = rest.find("CN=") {
        let start = &rest[i + 3..];
        let at_boundary = i == 0 || rest[..i].trim_end().ends_with(',');
        if at_boundary {
            let value = if let Some(quoted) = start.strip_prefix('"') {
                quoted.split('"').next().unwrap_or("")
            } else {
                start.split(',').next().unwrap_or("")
            };
            let value = value.trim();
            return (!value.is_empty()).then(|| value.to_owned());
        }
        rest = start;
    }
    None
}

#[cfg_attr(not(windows), allow(dead_code))]
/// One line of the PowerShell answer: "Status|Subject".
pub fn read_line(line: &str) -> Signature {
    let (status, subject) = line.split_once('|').unwrap_or((line, ""));
    match status.trim() {
        "Valid" => Signature::Signed {
            by: common_name(subject).unwrap_or_else(|| subject.trim().to_owned()),
        },
        "NotSigned" => Signature::Unsigned,
        "" | "UnknownError" => Signature::Unknown,
        other => Signature::Invalid {
            detail: other.to_owned(),
        },
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    /// One PowerShell for all the files; paths go through an environment
    /// variable, never through the command line.
    pub fn check(files: &[&Path]) -> Vec<Signature> {
        if files.is_empty() {
            return Vec::new();
        }
        let list = files
            .iter()
            .map(|f| f.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        let script = "$ErrorActionPreference='SilentlyContinue'; \
            [Console]::OutputEncoding=[Text.Encoding]::UTF8; \
            foreach ($p in ($env:VELDRA_SIGNED -split \"`n\")) { \
              $s = Get-AuthenticodeSignature -LiteralPath $p; \
              if ($s) { Write-Output ($s.Status.ToString() + '|' + $s.SignerCertificate.Subject) } \
              else { Write-Output 'UnknownError|' } }";
        let out = veldra_core::process::command("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("VELDRA_SIGNED", list)
            .output();
        let text = match out {
            Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(),
            Err(_) => return files.iter().map(|f| from_pe(f)).collect(),
        };
        let mut lines = text.lines().filter(|l| !l.trim().is_empty());
        files
            .iter()
            .map(|_| lines.next().map(read_line).unwrap_or(Signature::Unknown))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publisher_name() {
        assert_eq!(
            common_name("CN=Wildfire Games, O=Wildfire Games, C=FR").as_deref(),
            Some("Wildfire Games")
        );
        assert_eq!(
            common_name("CN=\"Blender Foundation, NL\", O=Blender").as_deref(),
            Some("Blender Foundation, NL")
        );
        assert_eq!(common_name("O=Nobody"), None);
    }

    #[test]
    fn powershell_lines() {
        assert_eq!(
            read_line("Valid|CN=VideoLAN, O=VideoLAN, C=FR"),
            Signature::Signed {
                by: "VideoLAN".into()
            }
        );
        assert_eq!(read_line("NotSigned|"), Signature::Unsigned);
        assert_eq!(
            read_line("HashMismatch|CN=Evil"),
            Signature::Invalid {
                detail: "HashMismatch".into()
            }
        );
    }

    fn pe(certificates: u32) -> tempfile::NamedTempFile {
        let mut b = vec![0u8; 0x80];
        b[..2].copy_from_slice(b"MZ");
        b[60..64].copy_from_slice(&0x80u32.to_le_bytes());
        b.extend(b"PE\0\0");
        b.extend([0u8; 20]); // file header
        let mut optional = vec![0u8; 112 + 16 * 8];
        optional[..2].copy_from_slice(&0x20bu16.to_le_bytes());
        let at = 112 + 4 * 8;
        optional[at + 4..at + 8].copy_from_slice(&certificates.to_le_bytes());
        b.extend(optional);
        let mut f = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut f, &b).unwrap();
        f
    }

    #[test]
    fn certificate_table_of_a_pe() {
        assert_eq!(from_pe(pe(0x1200).path()), Signature::Present);
        assert_eq!(from_pe(pe(0).path()), Signature::Unsigned);
        let text = tempfile::NamedTempFile::new().unwrap();
        assert_eq!(from_pe(text.path()), Signature::Unknown);
    }
}

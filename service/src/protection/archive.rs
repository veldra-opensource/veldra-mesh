//! Is an archive protected by a password? Read from its first bytes
//! (and, for 7z, from its header at the end), never extracted.
//!
//! - zip: "encrypted" bit of the first file;
//! - rar 5: encryption header (names hidden too) or encrypted file;
//!   rar 4: "password" flags of the main or of the first file header;
//! - 7z: AES coder (06 F1 07 01) named in the header.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// 7z header read at most.
const MAX_7Z_HEADER: u64 = 4 * 1024 * 1024;

/// `Some(true)` if encrypted, `Some(false)` if not, `None` if unreadable.
pub fn encrypted(path: &Path) -> Option<bool> {
    let mut file = File::open(path).ok()?;
    let mut head = [0u8; 64];
    let n = read_up_to(&mut file, &mut head)?;
    let head = &head[..n];
    if head.starts_with(b"PK\x03\x04") {
        let flags = u16::from_le_bytes([*head.get(6)?, *head.get(7)?]);
        return Some(flags & 1 == 1);
    }
    if head.starts_with(b"Rar!\x1a\x07\x01\x00") {
        return Some(rar5(&head[8..]));
    }
    if head.starts_with(b"Rar!\x1a\x07\x00") {
        return rar4(&head[7..]);
    }
    if head.starts_with(b"7z\xbc\xaf\x27\x1c") && head.len() >= 32 {
        let offset = u64::from_le_bytes(head[12..20].try_into().ok()?);
        let size = u64::from_le_bytes(head[20..28].try_into().ok()?);
        if size == 0 || size > MAX_7Z_HEADER {
            return None;
        }
        file.seek(SeekFrom::Start(32u64.checked_add(offset)?))
            .ok()?;
        let mut header = vec![0u8; size as usize];
        file.read_exact(&mut header).ok()?;
        return Some(header.windows(4).any(|w| w == [0x06, 0xf1, 0x07, 0x01]));
    }
    None
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    while n < buf.len() {
        match file.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return None,
        }
    }
    Some(n)
}

/// Variable-length integer of rar 5.
fn vint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        value |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// First header of a rar 5 archive: type 4 = encryption header.
fn rar5(after_signature: &[u8]) -> bool {
    let mut pos = 4; // CRC32
    let _size = vint(after_signature, &mut pos);
    matches!(vint(after_signature, &mut pos), Some(4))
}

/// Main header of rar 4: flag 0x0080 = headers encrypted.
fn rar4(after_signature: &[u8]) -> Option<bool> {
    // CRC (2), type (1, 0x73 = main header), flags (2).
    if *after_signature.get(2)? != 0x73 {
        return None;
    }
    let flags = u16::from_le_bytes([*after_signature.get(3)?, *after_signature.get(4)?]);
    Some(flags & 0x0080 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(bytes: &[u8]) -> tempfile::NamedTempFile {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut f, bytes).unwrap();
        f
    }

    #[test]
    fn zip_flag() {
        let mut plain = b"PK\x03\x04\x14\x00\x00\x00".to_vec();
        plain.extend([0u8; 30]);
        assert_eq!(encrypted(file(&plain).path()), Some(false));
        let mut locked = b"PK\x03\x04\x14\x00\x01\x00".to_vec();
        locked.extend([0u8; 30]);
        assert_eq!(encrypted(file(&locked).path()), Some(true));
    }

    #[test]
    fn rar_headers() {
        // rar 5, first header of type 4 (encryption).
        let mut r5 = b"Rar!\x1a\x07\x01\x00".to_vec();
        r5.extend([0, 0, 0, 0, 0x0c, 0x04, 0x00]);
        assert_eq!(encrypted(file(&r5).path()), Some(true));
        let mut r5 = b"Rar!\x1a\x07\x01\x00".to_vec();
        r5.extend([0, 0, 0, 0, 0x0c, 0x01, 0x00]);
        assert_eq!(encrypted(file(&r5).path()), Some(false));
        // rar 4, main header with the "password" flag.
        let mut r4 = b"Rar!\x1a\x07\x00".to_vec();
        r4.extend([0, 0, 0x73, 0x80, 0x00, 13, 0]);
        assert_eq!(encrypted(file(&r4).path()), Some(true));
        let mut r4 = b"Rar!\x1a\x07\x00".to_vec();
        r4.extend([0, 0, 0x73, 0x00, 0x00, 13, 0]);
        assert_eq!(encrypted(file(&r4).path()), Some(false));
    }

    #[test]
    fn seven_zip_aes_coder() {
        let build = |header: &[u8]| {
            let mut b = b"7z\xbc\xaf\x27\x1c\x00\x04".to_vec();
            b.extend([0u8; 4]); // start header CRC
            b.extend(0u64.to_le_bytes()); // next header offset
            b.extend((header.len() as u64).to_le_bytes());
            b.extend([0u8; 4]); // next header CRC
            b.extend(header);
            b
        };
        assert_eq!(
            encrypted(file(&build(&[0x17, 0x06, 0xf1, 0x07, 0x01, 0x00])).path()),
            Some(true)
        );
        assert_eq!(
            encrypted(file(&build(&[0x01, 0x04, 0x06, 0x00, 0x01, 0x03])).path()),
            Some(false)
        );
        assert_eq!(encrypted(file(b"just text").path()), None);
    }
}

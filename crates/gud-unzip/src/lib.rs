//! `gud-unzip` - zip extraction helper (Phase 6 part 6n).
//!
//! The NSIS installer's optional bundled-git step embeds the pinned
//! MinGit zip and extracts it into `$INSTDIR\git` through this helper
//! (`gud-unzip.exe <archive.zip> <dest-dir>`). Extraction delegates to
//! the zip crate's hardened high-level extractor: paths are resolved
//! one component at a time and stay inside the destination (an unsafe
//! entry fails the whole extraction closed rather than escaping), and
//! symlink entries are omitted (`SymlinkExtractAction::NoExtract` -
//! Windows cannot create them reliably without developer mode; the
//! SHA256-pinned MinGit archive ships none).

use std::fs;
use std::io;
use std::path::Path;

use zip::read::{ExtractOptions, SymlinkExtractAction};
use zip::ZipArchive;

/// Extract `archive` into `dest`, creating `dest` if needed.
///
/// Returns the number of entries in the archive (symlink entries are
/// omitted, so this may overstate what landed on disk). An archive
/// with an unsafe entry path fails the whole call (fail closed); I/O
/// and zip errors do too. The installer treats a non-zero exit as
/// "bundled git unavailable" and keeps going with a system git.
pub fn extract(archive: &Path, dest: &Path) -> io::Result<usize> {
    let file = fs::File::open(archive)
        .map_err(|e| io::Error::new(e.kind(), format!("cannot open archive {}: {e}", archive.display())))?;
    let mut zip = ZipArchive::new(file)
        .map_err(|e| io::Error::other(format!("cannot read zip archive {}: {e}", archive.display())))?;
    let count = zip.len();
    let options = ExtractOptions::default().symlink_action(SymlinkExtractAction::NoExtract);
    zip.extract_with_options(dest, options)
        .map_err(|e| io::Error::other(format!("cannot extract {}: {e}", archive.display())))?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::{SimpleFileOptions, ZipWriter};
    use zip::CompressionMethod;

    /// Build a small archive in memory: a stored file, a deflated file
    /// in nested dirs (implicit parents, like the MinGit zip), an
    /// explicit directory entry, and a symlink entry.
    fn sample_archive(path: &Path) {
        let file = fs::File::create(path).unwrap();
        let mut zip = ZipWriter::new(file);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        zip.add_directory("root/", stored).unwrap();
        zip.start_file("root/top.txt", stored).unwrap();
        zip.write_all(b"top level").unwrap();
        zip.start_file("root/a/b/c.txt", deflated).unwrap();
        zip.write_all(b"nested deflated content").unwrap();
        zip.start_file("root/empty.txt", stored).unwrap();
        zip.add_symlink("root/link.txt", "top.txt", stored).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn round_trip_extracts_files() {
        let dir = tempfile::TempDir::new().unwrap();
        let archive = dir.path().join("sample.zip");
        sample_archive(&archive);
        let dest = dir.path().join("out");

        let count = extract(&archive, &dest).unwrap();
        assert_eq!(count, 5); // dir + 3 files + symlink (symlink omitted on disk)

        assert_eq!(fs::read_to_string(dest.join("root/top.txt")).unwrap(), "top level");
        assert_eq!(fs::read_to_string(dest.join("root/a/b/c.txt")).unwrap(), "nested deflated content");
        assert_eq!(fs::read(dest.join("root/empty.txt")).unwrap(), b"");
        assert!(dest.join("root/a/b").is_dir());
    }

    #[test]
    fn symlink_entries_are_skipped() {
        let dir = tempfile::TempDir::new().unwrap();
        let archive = dir.path().join("sample.zip");
        sample_archive(&archive);
        let dest = dir.path().join("out");

        extract(&archive, &dest).unwrap();
        // NoExtract omits symlinks entirely: no link file, no failure.
        assert!(!dest.join("root/link.txt").exists());
    }

    #[test]
    fn unsafe_entry_path_fails_closed() {
        // Hand-crafted zip (the writer sanitizes names, so a malicious
        // archive cannot be produced through the public API): one stored
        // empty entry whose path escapes the destination.
        let name = b"../evil.txt";
        let mut zip: Vec<u8> = Vec::new();
        // Local file header: stored, empty content, crc 0.
        zip.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]); // sig
        zip.extend_from_slice(&20u16.to_le_bytes()); // version needed
        zip.extend_from_slice(&0u16.to_le_bytes()); // flags
        zip.extend_from_slice(&0u16.to_le_bytes()); // method: stored
        zip.extend_from_slice(&0u16.to_le_bytes()); // time
        zip.extend_from_slice(&0x21u16.to_le_bytes()); // date: 1980-01-01
        zip.extend_from_slice(&0u32.to_le_bytes()); // crc32 (empty)
        zip.extend_from_slice(&0u32.to_le_bytes()); // compressed size
        zip.extend_from_slice(&0u32.to_le_bytes()); // uncompressed size
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes()); // extra len
        zip.extend_from_slice(name);
        let local_offset = 0u32;
        let local_len = 30 + name.len();
        // Central directory header.
        zip.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]); // sig
        zip.extend_from_slice(&20u16.to_le_bytes()); // version made by
        zip.extend_from_slice(&20u16.to_le_bytes()); // version needed
        zip.extend_from_slice(&0u16.to_le_bytes()); // flags
        zip.extend_from_slice(&0u16.to_le_bytes()); // method
        zip.extend_from_slice(&0u16.to_le_bytes()); // time
        zip.extend_from_slice(&0x21u16.to_le_bytes()); // date
        zip.extend_from_slice(&0u32.to_le_bytes()); // crc32
        zip.extend_from_slice(&0u32.to_le_bytes()); // compressed size
        zip.extend_from_slice(&0u32.to_le_bytes()); // uncompressed size
        zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes()); // extra len
        zip.extend_from_slice(&0u16.to_le_bytes()); // comment len
        zip.extend_from_slice(&0u16.to_le_bytes()); // disk number
        zip.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        zip.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        zip.extend_from_slice(&local_offset.to_le_bytes());
        zip.extend_from_slice(name);
        let cd_offset = local_len as u32;
        let cd_size = 46 + name.len();
        // End of central directory.
        zip.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]); // sig
        zip.extend_from_slice(&0u16.to_le_bytes()); // disk number
        zip.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
        zip.extend_from_slice(&1u16.to_le_bytes()); // entries this disk
        zip.extend_from_slice(&1u16.to_le_bytes()); // total entries
        zip.extend_from_slice(&(cd_size as u32).to_le_bytes());
        zip.extend_from_slice(&cd_offset.to_le_bytes());
        zip.extend_from_slice(&0u16.to_le_bytes()); // comment len

        let dir = tempfile::TempDir::new().unwrap();
        let archive = dir.path().join("evil.zip");
        fs::write(&archive, &zip).unwrap();
        let dest = dir.path().join("out");

        let err = extract(&archive, &dest).unwrap_err();
        assert!(err.to_string().contains("cannot extract"), "{err}");
        // Fail closed: nothing escaped the destination.
        assert!(!dir.path().join("evil.txt").exists());
    }

    #[test]
    fn missing_archive_is_an_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let err = extract(&dir.path().join("nope.zip"), &dir.path().join("out")).unwrap_err();
        assert!(err.to_string().contains("cannot open archive"));
    }

    #[test]
    fn corrupt_archive_is_an_error() {
        let dir = tempfile::TempDir::new().unwrap();
        let bad = dir.path().join("bad.zip");
        fs::write(&bad, b"this is not a zip file").unwrap();
        let err = extract(&bad, &dir.path().join("out")).unwrap_err();
        assert!(err.to_string().contains("cannot read zip archive"));
    }
}

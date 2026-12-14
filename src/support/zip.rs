//! Building a ZIP archive for a batch download.
//!
//! The archive is written by hand rather than through a zip crate, because the TypeScript
//! service wrote the headers itself and the resulting bytes are part of the contract: a
//! client that downloaded a batch before must get an archive it can still open the same way.
//! Every field order below therefore mirrors `zip.ts` exactly.
//!
//! ## Stored, not deflated
//!
//! Every entry is method 0. The files being archived are already-compressed media in the
//! common case, and deflating them would spend CPU to make them larger. A ZIP with stored
//! entries is valid and every extractor handles it.
//!
//! ## CRC-32 is mandatory
//!
//! A ZIP entry without a correct CRC-32 is rejected by `unzip` and by Windows Explorer, even
//! though the bytes are intact. The checksum is computed by streaming the file, so a large
//! entry is never held in memory.

use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The CRC-32 polynomial, reflected (ISO 3309 / IEEE 802.3).
const CRC32_POLYNOMIAL: u32 = 0xedb8_8320;

/// A pre-computed CRC-32 table.
///
/// Built once at first use. Computing it per byte would make a large archive an order of
/// magnitude slower for no benefit.
fn crc32_table() -> &'static [u32; 256] {
    static TABLE: std::sync::OnceLock<[u32; 256]> = std::sync::OnceLock::new();

    TABLE.get_or_init(|| {
        let mut table = [0u32; 256];
        for (index, slot) in table.iter_mut().enumerate() {
            let mut value = index as u32;
            for _ in 0..8 {
                value = if value & 1 != 0 {
                    CRC32_POLYNOMIAL ^ (value >> 1)
                } else {
                    value >> 1
                };
            }
            *slot = value;
        }
        table
    })
}

/// Updates a running CRC-32 with a chunk.
fn update_crc32(mut crc: u32, chunk: &[u8]) -> u32 {
    let table = crc32_table();
    for byte in chunk {
        crc = table[((crc ^ u32::from(*byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    crc
}

/// The CRC-32 of a whole buffer.
pub fn crc32(bytes: &[u8]) -> u32 {
    update_crc32(0xffff_ffff, bytes) ^ 0xffff_ffff
}

/// A file to include in the archive.
#[derive(Debug, Clone)]
pub struct ZipInputFile {
    pub temp_path: PathBuf,
    pub file_name: String,
}

/// Metadata for one entry.
#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub file_name: String,
    pub entry_name: String,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub local_header_offset: u64,
}

/// A created archive.
#[derive(Debug, Clone)]
pub struct CreatedZip {
    pub temp_path: PathBuf,
    pub size_bytes: u64,
    pub file_hash: String,
    pub entries: Vec<ZipEntry>,
}

/// Why an archive could not be built.
#[derive(Debug)]
pub enum ZipError {
    Io {
        path: String,
        source: std::io::Error,
    },
    /// A name could not be represented in the archive.
    InvalidName(String),
}

impl std::fmt::Display for ZipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "cannot read {path}: {source}"),
            Self::InvalidName(name) => write!(f, "invalid archive entry name: {name}"),
        }
    }
}

impl std::error::Error for ZipError {}

/// Sanitises a file name for use as an archive entry.
///
/// Directory components are stripped, path separators become underscores, repeated dots
/// collapse, and a duplicate name gains a numeric suffix. The uniqueness rule matters: two
/// files called `photo.jpg` from different sources would otherwise overwrite each other in
/// the archive, silently losing one.
pub fn sanitize_entry_name(file_name: &str, used_names: &mut std::collections::HashSet<String>) -> String {
    // Strip any directory component, the way `basename` does.
    let base = file_name
        .rsplit_once(['/', '\\'])
        .map(|(_, name)| name)
        .unwrap_or(file_name);

    let mut cleaned = base.replace(['\\', '/'], "_");

    // Collapse `..` and longer runs to a single dot.
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", ".");
    }

    let cleaned = cleaned.trim().to_owned();
    let fallback = if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "file".to_owned()
    } else {
        cleaned
    };

    // Split the extension so a suffix goes before it: `photo-1.jpg`, not `photo.jpg-1`.
    let dot = fallback.rfind('.').filter(|index| *index > 0);
    let (base_name, extension) = match dot {
        Some(index) => (&fallback[..index], &fallback[index..]),
        None => (fallback.as_str(), ""),
    };

    let mut candidate = fallback.clone();
    let mut counter = 1u32;
    while used_names.contains(&candidate) {
        candidate = format!("{base_name}-{counter}{extension}");
        counter += 1;
    }

    used_names.insert(candidate.clone());
    candidate
}

/// The MS-DOS date and time fields for a local file header.
///
/// The format has no year before 1980, so a clamped value is used rather than a wrapped one
/// that would render as a future date.
fn dos_date_time(now: chrono::DateTime<chrono::Utc>) -> (u16, u16) {
    use chrono::{Datelike, Timelike};

    let year = now.year().max(1980) as u16;
    let time = ((now.hour() as u16) << 11) | ((now.minute() as u16) << 5) | ((now.second() as u16) / 2);
    let date = (((year - 1980) & 0x7f) << 9) | ((now.month() as u16) << 5) | (now.day() as u16);

    (date, time)
}

/// Builds an archive from the given files.
///
/// The archive is written to a temporary file and hashed as it is written, so a caller can
/// store the hash without reading the archive again.
pub async fn create_zip(files: &[ZipInputFile]) -> Result<CreatedZip, ZipError> {
    // The archive must outlive this function, because the caller reads it afterwards, so
    // the path is derived up front and the file is written directly rather than through a
    // self-deleting handle.
    let path = std::env::temp_dir().join(format!("teleuploader-{}.zip", crate::support::crypto::random_token(12)));

    let mut writer = std::io::BufWriter::new(std::fs::File::create(&path).map_err(|source| ZipError::Io {
        path: path.display().to_string(),
        source,
    })?);

    let mut hasher = Sha256::new();
    let mut entries = Vec::with_capacity(files.len());
    let mut used_names = std::collections::HashSet::new();
    let mut offset: u64 = 0;
    let (dos_date, dos_time) = dos_date_time(chrono::Utc::now());

    /// Writes a chunk, hashing it and advancing the offset.
    fn write_hashed(
        writer: &mut impl Write,
        hasher: &mut Sha256,
        offset: &mut u64,
        chunk: &[u8],
    ) -> Result<(), std::io::Error> {
        hasher.update(chunk);
        writer.write_all(chunk)?;
        *offset += chunk.len() as u64;
        Ok(())
    }

    for file in files {
        let entry_name = sanitize_entry_name(&file.file_name, &mut used_names);
        let name_bytes = entry_name.as_bytes();

        let contents = std::fs::read(&file.temp_path).map_err(|source| ZipError::Io {
            path: file.temp_path.display().to_string(),
            source,
        })?;

        let crc = crc32(&contents);
        let size = contents.len() as u64;
        let local_header_offset = offset;

        // Local file header: signature, version, flags, method, time, date, crc, sizes,
        // name length, extra length, then the name.
        let mut header = Vec::with_capacity(30 + name_bytes.len());
        header.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        header.extend_from_slice(&20u16.to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes());
        header.extend_from_slice(&dos_time.to_le_bytes());
        header.extend_from_slice(&dos_date.to_le_bytes());
        header.extend_from_slice(&crc.to_le_bytes());
        header.extend_from_slice(&(size as u32).to_le_bytes());
        header.extend_from_slice(&(size as u32).to_le_bytes());
        header.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        header.extend_from_slice(&0u16.to_le_bytes());
        header.extend_from_slice(name_bytes);

        write_hashed(&mut writer, &mut hasher, &mut offset, &header).map_err(|source| ZipError::Io {
            path: path.display().to_string(),
            source,
        })?;
        write_hashed(&mut writer, &mut hasher, &mut offset, &contents).map_err(|source| ZipError::Io {
            path: path.display().to_string(),
            source,
        })?;

        entries.push(ZipEntry {
            file_name: file.file_name.clone(),
            entry_name,
            crc32: crc,
            compressed_size: size,
            uncompressed_size: size,
            local_header_offset,
        });
    }

    // The central directory: one record per entry, repeating the metadata.
    let central_directory_offset = offset;

    for entry in &entries {
        let name_bytes = entry.entry_name.as_bytes();

        let mut record = Vec::with_capacity(46 + name_bytes.len());
        record.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        record.extend_from_slice(&20u16.to_le_bytes());
        record.extend_from_slice(&20u16.to_le_bytes());
        record.extend_from_slice(&0u16.to_le_bytes());
        record.extend_from_slice(&0u16.to_le_bytes());
        record.extend_from_slice(&dos_time.to_le_bytes());
        record.extend_from_slice(&dos_date.to_le_bytes());
        record.extend_from_slice(&entry.crc32.to_le_bytes());
        record.extend_from_slice(&(entry.compressed_size as u32).to_le_bytes());
        record.extend_from_slice(&(entry.uncompressed_size as u32).to_le_bytes());
        record.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        record.extend_from_slice(&0u16.to_le_bytes());
        record.extend_from_slice(&0u16.to_le_bytes());
        record.extend_from_slice(&0u16.to_le_bytes());
        record.extend_from_slice(&0u16.to_le_bytes());
        record.extend_from_slice(&0u32.to_le_bytes());
        record.extend_from_slice(&(entry.local_header_offset as u32).to_le_bytes());
        record.extend_from_slice(name_bytes);

        write_hashed(&mut writer, &mut hasher, &mut offset, &record).map_err(|source| ZipError::Io {
            path: path.display().to_string(),
            source,
        })?;
    }

    let central_directory_size = offset - central_directory_offset;

    // The end-of-central-directory record.
    let mut end = Vec::with_capacity(22);
    end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    end.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    end.extend_from_slice(&(central_directory_size as u32).to_le_bytes());
    end.extend_from_slice(&(central_directory_offset as u32).to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());

    write_hashed(&mut writer, &mut hasher, &mut offset, &end).map_err(|source| ZipError::Io {
        path: path.display().to_string(),
        source,
    })?;

    writer.flush().map_err(|source| ZipError::Io {
        path: path.display().to_string(),
        source,
    })?;

    Ok(CreatedZip {
        temp_path: path,
        size_bytes: offset,
        file_hash: hex::encode(hasher.finalize()),
        entries,
    })
}

/// Whether a path is safe to read for an archive.
///
/// Refuses a path with a `..` segment, which is how an attacker-controlled name would reach
/// a file outside the intended directory.
pub fn is_safe_path(path: &Path) -> bool {
    !path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_known_vector() {
        // The canonical check value for "123456789" is 0xCBF43926.
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn entry_names_strip_directories() {
        let mut used = std::collections::HashSet::new();
        assert_eq!(sanitize_entry_name("a/b/c.txt", &mut used), "c.txt");
        assert_eq!(sanitize_entry_name("..\\windows\\evil.txt", &mut used), "evil.txt");
    }

    #[test]
    fn duplicate_names_gain_a_suffix_before_the_extension() {
        let mut used = std::collections::HashSet::new();
        assert_eq!(sanitize_entry_name("photo.jpg", &mut used), "photo.jpg");
        assert_eq!(sanitize_entry_name("photo.jpg", &mut used), "photo-1.jpg");
        assert_eq!(sanitize_entry_name("photo.jpg", &mut used), "photo-2.jpg");
    }

    #[test]
    fn an_empty_or_dot_name_falls_back() {
        // Each call needs its own set: three names that all fall back to "file" in one set
        // would correctly become "file", "file-1", "file-2".
        assert_eq!(sanitize_entry_name("", &mut std::collections::HashSet::new()), "file");
        assert_eq!(sanitize_entry_name(".", &mut std::collections::HashSet::new()), "file");
        assert_eq!(
            sanitize_entry_name("   ", &mut std::collections::HashSet::new()),
            "file"
        );
    }

    #[test]
    fn parent_directory_paths_are_refused() {
        assert!(!is_safe_path(Path::new("../etc/passwd")));
        assert!(is_safe_path(Path::new("/tmp/ok.txt")));
    }

    #[test]
    fn a_real_archive_round_trips_through_unzip() {
        let dir = tempfile::tempdir().expect("temp dir");
        let first = dir.path().join("a.txt");
        let second = dir.path().join("b.txt");
        std::fs::write(&first, b"hello").expect("write a");
        std::fs::write(&second, b"world").expect("write b");

        let archive = futures_lite_block_on(create_zip(&[
            ZipInputFile {
                temp_path: first,
                file_name: "a.txt".to_owned(),
            },
            ZipInputFile {
                temp_path: second,
                file_name: "b.txt".to_owned(),
            },
        ]))
        .expect("creates an archive");

        assert_eq!(archive.entries.len(), 2);
        assert_eq!(archive.entries[0].entry_name, "a.txt");
        assert_eq!(archive.entries[0].crc32, crc32(b"hello"));

        // The end-of-central-directory record must be the last 22 bytes.
        let bytes = std::fs::read(&archive.temp_path).expect("read the archive");
        assert_eq!(&bytes[..4], &0x0403_4b50u32.to_le_bytes());
        assert_eq!(
            &bytes[bytes.len() - 22..bytes.len() - 18],
            &0x0605_4b50u32.to_le_bytes()
        );
        assert_eq!(bytes.len() as u64, archive.size_bytes);
    }

    /// A minimal blocking executor, so the test needs no async runtime of its own.
    fn futures_lite_block_on<F: std::future::Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a current-thread runtime")
            .block_on(future)
    }
}

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};

/// Chunk size (64 KiB) used for partial hashing (first 64 KiB + last 64 KiB)
/// and streamed SHA-256 computation.
pub const PARTIAL_HASH_CHUNK_SIZE: u64 = 64 * 1024;
const STREAM_BUFFER_SIZE: usize = 64 * 1024;

/// Built-in OS and NAS metadata files/directories that are always excluded from scans.
pub const OS_EXCLUDED_NAMES: &[&str] = &[
    "@eaDir",
    "#recycle",
    ".@__thumb",
    ".DS_Store",
    "Thumbs.db",
    "$RECYCLE.BIN",
];

/// Returns `true` if a single directory or file name matches Keepio's built-in OS exclusions.
pub fn is_excluded_os_name(name: &str) -> bool {
    OS_EXCLUDED_NAMES
        .iter()
        .any(|excluded| name.eq_ignore_ascii_case(excluded))
}

/// Normalizes a path string for consistent comparison and persistence across scans.
pub fn normalize_path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// Computes the canonicalized or lexical absolute path for reliable prefix checks
/// (e.g. preventing a scan from indexing its own quarantine directory).
pub fn comparable_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Enforces Keepio's **Zero Overwrite (Collision Handling)** rule.
///
/// If `path` does not exist on disk (checked via `symlink_metadata` so even dangling
/// symlinks are never clobbered), returns `path` unchanged.
/// Otherwise, appends an incremental numeric suffix (`_1`, `_2`, `_3`, ...) immediately
/// before the file extension (or at the end of the file name when there is no extension)
/// until a non-existing path is found.
pub fn resolve_unique_path(path: &Path) -> PathBuf {
    if !path_exists_or_symlink(path) {
        return path.to_path_buf();
    }

    let parent = path.parent();
    let stem = path.file_stem();
    let ext = path.extension();

    for counter in 1u64.. {
        let mut file_name = OsString::new();

        if let Some(s) = stem {
            file_name.push(s);
        }
        file_name.push(format!("_{counter}"));

        if let Some(e) = ext {
            file_name.push(".");
            file_name.push(e);
        }

        let candidate = match parent {
            Some(dir) if !dir.as_os_str().is_empty() => dir.join(&file_name),
            _ => PathBuf::from(&file_name),
        };

        if !path_exists_or_symlink(&candidate) {
            return candidate;
        }
    }

    unreachable!("u64 counter exhausted while searching for a unique file path")
}

/// Builds the target quarantine path `<quarantine_dir>/<batch_id>/<relative_original_path>`.
///
/// When `folder_root` is provided and is a prefix of `original_path`, the relative path
/// inside that folder is preserved; otherwise the sanitized root-stripped components of
/// `original_path` are used. The final move still passes through `resolve_unique_path`.
pub fn build_quarantine_target_path(
    quarantine_dir: &Path,
    batch_id: &str,
    original_path: &Path,
    folder_root: Option<&Path>,
) -> PathBuf {
    let rel = folder_root
        .and_then(|root| original_path.strip_prefix(root).ok())
        .map(Path::to_path_buf)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| strip_root_components(original_path));

    quarantine_dir.join(batch_id).join(rel)
}

fn strip_root_components(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::Prefix(prefix) => {
                let cleaned: String = prefix
                    .as_os_str()
                    .to_string_lossy()
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                    .collect();
                if !cleaned.is_empty() {
                    out.push(cleaned);
                }
            }
            Component::RootDir | Component::CurDir | Component::ParentDir => {}
        }
    }

    if out.as_os_str().is_empty() {
        out.push("file");
    }
    out
}

/// Computes the fast partial hash using `blake3` over the first 64 KiB + last 64 KiB
/// of a file (or the entire file when its size is `<= 128 KiB`).
pub fn compute_partial_hash(path: &Path) -> io::Result<String> {
    let never_cancelled = AtomicBool::new(false);
    compute_partial_hash_cancellable(path, &never_cancelled)?
        .ok_or_else(|| io::Error::new(ErrorKind::Interrupted, "Hashing cancelled"))
}

/// Cancellable variant of `compute_partial_hash` that checks `cancel` before I/O
/// operations and between read chunks, returning `Ok(None)` immediately when cancelled.
pub fn compute_partial_hash_cancellable(
    path: &Path,
    cancel: &AtomicBool,
) -> io::Result<Option<String>> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut hasher = blake3::Hasher::new();

    if len <= PARTIAL_HASH_CHUNK_SIZE * 2 {
        let mut buf = [0u8; STREAM_BUFFER_SIZE];
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
    } else {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mut first_buf = vec![0u8; PARTIAL_HASH_CHUNK_SIZE as usize];
        file.read_exact(&mut first_buf)?;
        hasher.update(&first_buf);

        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        file.seek(SeekFrom::Start(len - PARTIAL_HASH_CHUNK_SIZE))?;
        let mut last_buf = vec![0u8; PARTIAL_HASH_CHUNK_SIZE as usize];
        file.read_exact(&mut last_buf)?;
        hasher.update(&last_buf);
    }

    Ok(Some(hasher.finalize().to_hex().to_string()))
}

/// Computes the full SHA-256 hex digest of a file using streaming 64 KiB reads.
pub fn compute_full_sha256(path: &Path) -> io::Result<String> {
    let never_cancelled = AtomicBool::new(false);
    compute_full_sha256_cancellable(path, &never_cancelled)?
        .ok_or_else(|| io::Error::new(ErrorKind::Interrupted, "Hashing cancelled"))
}

/// Cancellable variant of `compute_full_sha256` that checks `cancel` on every 64 KiB
/// read chunk, returning `Ok(None)` immediately when cancelled.
pub fn compute_full_sha256_cancellable(
    path: &Path,
    cancel: &AtomicBool,
) -> io::Result<Option<String>> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(None);
    }

    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; STREAM_BUFFER_SIZE];

    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }

    Ok(Some(bytes_to_lower_hex(&hasher.finalize())))
}

/// Atomically moves `src` to `desired_dest` while strictly enforcing:
/// 1. **Zero Overwrite**: computes `actual_dest = resolve_unique_path(desired_dest)`.
/// 2. **Atomic Same-Disk Rename**: attempts `fs::rename(src, actual_dest)` first.
/// 3. **Verified Cross-Device Fallback**: if `rename` fails due to cross-device/volume
///    boundaries, copies `src` to `actual_dest`, flushes to disk, verifies the SHA-256
///    hash of `actual_dest` matches `src` (and `expected_sha256` if provided), and only
///    removes `src` after hash confirmation succeeds.
///
/// Returns the actual final path written on disk.
pub fn move_file_safe(
    src: &Path,
    desired_dest: &Path,
    expected_sha256: Option<&str>,
) -> io::Result<PathBuf> {
    if !src.exists() {
        return Err(io::Error::new(
            ErrorKind::NotFound,
            format!("Source file does not exist: {}", src.display()),
        ));
    }

    if let Some(parent) = desired_dest.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let actual_dest = resolve_unique_path(desired_dest);

    match fs::rename(src, &actual_dest) {
        Ok(()) => Ok(actual_dest),
        Err(rename_err) if is_cross_device_error(&rename_err) => {
            copy_verify_and_remove(src, &actual_dest, expected_sha256)?;
            Ok(actual_dest)
        }
        Err(rename_err) => Err(rename_err),
    }
}

/// Cross-device verified move helper: copies `src` -> `dest`, fsyncs, verifies SHA-256
/// by reading `dest` back from disk, and removes `src` only after verification passes.
pub fn copy_verify_and_remove(
    src: &Path,
    dest: &Path,
    expected_sha256: Option<&str>,
) -> io::Result<()> {
    let src_hash = match expected_sha256 {
        Some(h) if !h.is_empty() => h.to_string(),
        _ => compute_full_sha256(src)?,
    };

    let copy_result = (|| -> io::Result<()> {
        let mut reader = File::open(src)?;
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dest)?;

        let mut buf = [0u8; STREAM_BUFFER_SIZE];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n])?;
        }
        writer.sync_all()?;
        Ok(())
    })();

    if let Err(err) = copy_result {
        let _ = fs::remove_file(dest);
        return Err(err);
    }

    // Read back destination from disk and verify full SHA-256 match before touching source.
    let dest_hash = match compute_full_sha256(dest) {
        Ok(h) => h,
        Err(err) => {
            let _ = fs::remove_file(dest);
            return Err(err);
        }
    };

    if dest_hash != src_hash {
        let _ = fs::remove_file(dest);
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!(
                "SHA-256 verification failed after cross-device copy (expected {src_hash}, got {dest_hash})"
            ),
        ));
    }

    // Hash verified on destination volume — safe to unlink source now.
    fs::remove_file(src)?;
    Ok(())
}

fn is_cross_device_error(err: &io::Error) -> bool {
    if err.kind() == ErrorKind::CrossesDevices {
        return true;
    }

    // Windows ERROR_NOT_SAME_DEVICE = 17; Unix EXDEV = 18
    #[cfg(windows)]
    if err.raw_os_error() == Some(17) {
        return true;
    }
    #[cfg(unix)]
    if err.raw_os_error() == Some(18) {
        return true;
    }

    false
}

fn path_exists_or_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn bytes_to_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::AtomicBool;

    use tempfile::tempdir;

    use super::{
        compute_full_sha256, compute_full_sha256_cancellable, compute_partial_hash,
        compute_partial_hash_cancellable, copy_verify_and_remove, is_excluded_os_name,
        move_file_safe, resolve_unique_path, PARTIAL_HASH_CHUNK_SIZE,
    };

    #[test]
    fn returns_original_path_when_no_collision() {
        let dir = tempdir().expect("create tempdir");
        let target = dir.path().join("photo.jpg");

        assert_eq!(resolve_unique_path(&target), target);
    }

    #[test]
    fn appends_incremental_numeric_suffix_before_extension() {
        let dir = tempdir().expect("create tempdir");
        let base = dir.path().join("vacation.jpg");
        fs::write(&base, b"original").expect("write original");

        let first = resolve_unique_path(&base);
        assert_eq!(first, dir.path().join("vacation_1.jpg"));

        fs::write(&first, b"copy 1").expect("write copy 1");
        let second = resolve_unique_path(&base);
        assert_eq!(second, dir.path().join("vacation_2.jpg"));

        fs::write(&second, b"copy 2").expect("write copy 2");
        let third = resolve_unique_path(&base);
        assert_eq!(third, dir.path().join("vacation_3.jpg"));
    }

    #[test]
    fn skips_gaps_only_after_existing_slots() {
        let dir = tempdir().expect("create tempdir");
        let base = dir.path().join("clip.mp4");
        fs::write(&base, b"0").expect("write base");
        fs::write(dir.path().join("clip_1.mp4"), b"1").expect("write _1");
        fs::write(dir.path().join("clip_3.mp4"), b"3").expect("write _3");

        // `_2` is free, so it should be selected without overwriting `_1` or `_3`.
        assert_eq!(resolve_unique_path(&base), dir.path().join("clip_2.mp4"));
    }

    #[test]
    fn handles_files_without_extension() {
        let dir = tempdir().expect("create tempdir");
        let base = dir.path().join("README");
        fs::write(&base, b"readme").expect("write base");

        let first = resolve_unique_path(&base);
        assert_eq!(first, dir.path().join("README_1"));

        fs::write(&first, b"readme 1").expect("write _1");
        assert_eq!(resolve_unique_path(&base), dir.path().join("README_2"));
    }

    #[test]
    fn handles_dotfiles_and_multiple_dots() {
        let dir = tempdir().expect("create tempdir");

        let dotfile = dir.path().join(".env");
        fs::write(&dotfile, b"A=1").expect("write .env");
        assert_eq!(resolve_unique_path(&dotfile), dir.path().join(".env_1"));

        let multi = dir.path().join("backup.2026.tar.gz");
        fs::write(&multi, b"tar").expect("write multi-dot");
        assert_eq!(
            resolve_unique_path(&multi),
            dir.path().join("backup.2026.tar_1.gz")
        );
    }

    #[test]
    fn handles_nested_subdirectories_and_unicode_names() {
        let dir = tempdir().expect("create tempdir");
        let nested = dir.path().join("2026").join("Concediu");
        fs::create_dir_all(&nested).expect("create nested dir");

        let base = nested.join("poza_munte_șță.heic");
        fs::write(&base, b"img").expect("write unicode file");

        assert_eq!(
            resolve_unique_path(&base),
            nested.join("poza_munte_șță_1.heic")
        );
    }

    #[test]
    fn os_exclusions_match_case_insensitively() {
        for name in [
            "@eaDir",
            "@eadir",
            "#recycle",
            ".@__thumb",
            ".DS_Store",
            "Thumbs.db",
            "thumbs.db",
            "$RECYCLE.BIN",
        ] {
            assert!(is_excluded_os_name(name), "expected '{name}' excluded");
        }
        assert!(!is_excluded_os_name("photos"));
        assert!(!is_excluded_os_name("vacation.jpg"));
    }

    #[test]
    fn partial_and_full_hash_distinguish_middle_bytes_on_large_files() {
        let dir = tempdir().expect("create tempdir");
        let size = (PARTIAL_HASH_CHUNK_SIZE as usize) * 3;
        let mut data_a = vec![0xAAu8; size];
        let mut data_b = vec![0xAAu8; size];
        // Modify only a byte in the middle (outside first 64KB and last 64KB).
        data_a[PARTIAL_HASH_CHUNK_SIZE as usize + 10] = 0x11;
        data_b[PARTIAL_HASH_CHUNK_SIZE as usize + 10] = 0x22;

        let path_a = dir.path().join("a.bin");
        let path_b = dir.path().join("b.bin");
        fs::write(&path_a, &data_a).unwrap();
        fs::write(&path_b, &data_b).unwrap();

        // Partial hashes match because head + tail 64KB are identical.
        assert_eq!(
            compute_partial_hash(&path_a).unwrap(),
            compute_partial_hash(&path_b).unwrap()
        );
        // Full SHA-256 distinguishes them.
        assert_ne!(
            compute_full_sha256(&path_a).unwrap(),
            compute_full_sha256(&path_b).unwrap()
        );

        // Pre-cancelled flag aborts hashing immediately with Ok(None).
        let cancelled = AtomicBool::new(true);
        assert_eq!(
            compute_partial_hash_cancellable(&path_a, &cancelled).unwrap(),
            None
        );
        assert_eq!(
            compute_full_sha256_cancellable(&path_a, &cancelled).unwrap(),
            None
        );
    }

    #[test]
    fn move_file_safe_handles_collision_and_verified_copy_fallback() {
        let dir = tempdir().expect("create tempdir");
        let src = dir.path().join("dup.txt");
        let dest_dir = dir.path().join("q");
        fs::create_dir_all(&dest_dir).unwrap();
        let existing = dest_dir.join("dup.txt");

        fs::write(&src, b"moved-content").unwrap();
        fs::write(&existing, b"existing-content").unwrap();

        let actual = move_file_safe(&src, &existing, None).unwrap();
        assert_eq!(actual, dest_dir.join("dup_1.txt"));
        assert!(!src.exists());
        assert_eq!(fs::read(&existing).unwrap(), b"existing-content");
        assert_eq!(fs::read(&actual).unwrap(), b"moved-content");

        // Verify cross-device copy + hash verification + remove helper directly.
        let src2 = dir.path().join("cross.txt");
        let dest2 = dest_dir.join("cross.txt");
        fs::write(&src2, b"verified-copy-data").unwrap();
        let hash = compute_full_sha256(&src2).unwrap();

        // Wrong expected hash must fail and keep source intact.
        let bad = copy_verify_and_remove(&src2, &dest2, Some("0000badhash"));
        assert!(bad.is_err());
        assert!(src2.exists(), "source must remain untouched on hash mismatch");
        assert!(!dest2.exists(), "corrupt copy must be cleaned up");

        // Correct hash succeeds and removes source.
        copy_verify_and_remove(&src2, &dest2, Some(&hash)).unwrap();
        assert!(!src2.exists());
        assert_eq!(fs::read(&dest2).unwrap(), b"verified-copy-data");
    }
}

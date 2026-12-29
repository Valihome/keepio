use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use axum::extract::Query;
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::error::AppError;

#[derive(Debug, Default, Deserialize)]
pub struct BrowseQuery {
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowseEntry {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrowseResponse {
    pub current_path: Option<String>,
    pub parent_path: Option<String>,
    pub entries: Vec<BrowseEntry>,
}

/// `GET /api/v1/fs/browse?path=<optional_path>`
///
/// Lists available drives (on Windows) or root directories (on Linux/macOS/Docker,
/// respecting `KEEPIO_BROWSE_ROOT` when configured), or subdirectories of `path`.
/// Never returns files and silently skips unreadable entries.
pub async fn browse_fs(Query(query): Query<BrowseQuery>) -> Result<Json<BrowseResponse>, AppError> {
    let custom_root = std::env::var("KEEPIO_BROWSE_ROOT")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);

    let requested = query
        .path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty());

    let response = tokio::task::spawn_blocking(move || {
        browse_path_blocking(requested.as_deref(), custom_root.as_deref())
    })
    .await
    .map_err(|err| AppError::Internal(err.to_string()))??;

    Ok(Json(response))
}

/// Core synchronous filesystem browsing logic (separated for direct unit testing).
pub fn browse_path_blocking(
    requested_path: Option<&str>,
    custom_root: Option<&Path>,
) -> Result<BrowseResponse, AppError> {
    match requested_path {
        None => browse_root(custom_root),
        Some(raw) => {
            let target = normalize_requested_path(raw);
            browse_directory(&target, custom_root)
        }
    }
}

fn browse_root(custom_root: Option<&Path>) -> Result<BrowseResponse, AppError> {
    if let Some(root) = custom_root {
        return browse_directory(root, Some(root));
    }

    #[cfg(windows)]
    {
        Ok(BrowseResponse {
            current_path: None,
            parent_path: None,
            entries: list_windows_drives(),
        })
    }

    #[cfg(not(windows))]
    {
        let default_mnt = Path::new("/mnt");
        let root = if default_mnt.is_dir() {
            default_mnt
        } else {
            Path::new("/")
        };
        browse_directory(root, Some(root))
    }
}

fn browse_directory(target: &Path, custom_root: Option<&Path>) -> Result<BrowseResponse, AppError> {
    let metadata = match fs::metadata(target) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return Err(AppError::NotFound(format!(
                "Directory '{}' does not exist",
                target.display()
            )));
        }
        Err(err) if err.kind() == ErrorKind::PermissionDenied => {
            return Err(AppError::BadRequest(format!(
                "Permission denied accessing '{}'",
                target.display()
            )));
        }
        Err(err) => {
            return Err(AppError::BadRequest(format!(
                "Cannot access '{}': {err}",
                target.display()
            )));
        }
    };

    if !metadata.is_dir() {
        return Err(AppError::BadRequest(format!(
            "Path '{}' is not a directory",
            target.display()
        )));
    }

    let entries = read_subdirectories(target);
    let current_path = Some(format_display_path(target));
    let parent_path = compute_parent_path(target, custom_root);

    Ok(BrowseResponse {
        current_path,
        parent_path,
        entries,
    })
}

fn read_subdirectories(dir: &Path) -> Vec<BrowseEntry> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut entries = Vec::new();

    for item in read_dir {
        let Ok(entry) = item else {
            continue;
        };

        let is_dir = match entry.file_type() {
            Ok(ft) if ft.is_dir() => true,
            Ok(ft) if ft.is_symlink() => entry.path().is_dir(),
            _ => false,
        };

        if !is_dir {
            continue;
        }

        let name = entry.file_name().to_string_lossy().into_owned();
        let path = format_display_path(&entry.path());
        entries.push(BrowseEntry { name, path });
    }

    entries.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });

    entries
}

fn compute_parent_path(target: &Path, custom_root: Option<&Path>) -> Option<String> {
    if let Some(root) = custom_root {
        if paths_refer_to_same_dir(target, root) {
            return None;
        }
    }

    target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(format_display_path)
}

fn paths_refer_to_same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => format_display_path(a) == format_display_path(b),
    }
}

fn normalize_requested_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();

    #[cfg(windows)]
    {
        let bytes = trimmed.as_bytes();
        if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return PathBuf::from(format!("{trimmed}\\"));
        }
    }

    PathBuf::from(trimmed)
}

fn format_display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    stripped.to_string()
}

#[cfg(windows)]
fn list_windows_drives() -> Vec<BrowseEntry> {
    let mut drives = Vec::new();
    for letter in b'A'..=b'Z' {
        let drive = format!("{}:\\", letter as char);
        let path = Path::new(&drive);
        if fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false) {
            drives.push(BrowseEntry {
                name: drive.clone(),
                path: drive,
            });
        }
    }
    drives
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::tempdir;

    use super::browse_path_blocking;
    #[cfg(windows)]
    use super::normalize_requested_path;
    use crate::error::AppError;

    #[test]
    fn browse_directory_returns_only_sorted_subdirectories_and_parent() {
        let root = tempdir().expect("create tempdir");
        let sub_b = root.path().join("zeta");
        let sub_a = root.path().join("Alpha");
        let sub_m = root.path().join("media");
        fs::create_dir(&sub_b).unwrap();
        fs::create_dir(&sub_a).unwrap();
        fs::create_dir(&sub_m).unwrap();
        // Files must never be returned by browse.
        fs::write(root.path().join("photo.jpg"), b"img").unwrap();
        fs::write(root.path().join("notes.txt"), b"txt").unwrap();

        let res = browse_path_blocking(Some(&root.path().to_string_lossy()), None)
            .expect("browse tempdir");

        assert_eq!(
            res.current_path.as_deref(),
            Some(root.path().to_string_lossy().as_ref())
        );
        assert!(res.parent_path.is_some());

        let names: Vec<&str> = res.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["Alpha", "media", "zeta"]);
    }

    #[test]
    fn browse_with_custom_root_treats_root_as_top_level() {
        let root = tempdir().expect("create tempdir");
        let child = root.path().join("photos");
        let grandchild = child.join("2026");
        fs::create_dir_all(&grandchild).unwrap();
        fs::write(root.path().join("ignored.bin"), b"123").unwrap();

        // Empty path lists custom_root with parent_path = None
        let at_root = browse_path_blocking(None, Some(root.path())).expect("browse custom root");
        assert_eq!(
            at_root.current_path.as_deref(),
            Some(root.path().to_string_lossy().as_ref())
        );
        assert_eq!(at_root.parent_path, None);
        assert_eq!(at_root.entries.len(), 1);
        assert_eq!(at_root.entries[0].name, "photos");

        // Child folder reports custom_root as parent
        let at_child = browse_path_blocking(Some(&child.to_string_lossy()), Some(root.path()))
            .expect("browse child");
        assert_eq!(
            at_child.parent_path.as_deref(),
            Some(root.path().to_string_lossy().as_ref())
        );
        assert_eq!(at_child.entries.len(), 1);
        assert_eq!(at_child.entries[0].name, "2026");
    }

    #[test]
    fn browse_rejects_missing_path_and_regular_files() {
        let root = tempdir().expect("create tempdir");
        let missing = root.path().join("does_not_exist");
        let file = root.path().join("document.pdf");
        fs::write(&file, b"pdf").unwrap();

        let err_missing =
            browse_path_blocking(Some(&missing.to_string_lossy()), None).unwrap_err();
        assert!(matches!(err_missing, AppError::NotFound(_)));

        let err_file = browse_path_blocking(Some(&file.to_string_lossy()), None).unwrap_err();
        assert!(matches!(err_file, AppError::BadRequest(_)));
    }

    #[test]
    fn browse_root_without_path_succeeds_on_host_os() {
        let res = browse_path_blocking(None, None).expect("browse host root");
        assert!(
            !res.entries.is_empty(),
            "Host OS root should report at least one drive or directory"
        );
        assert_eq!(res.parent_path, None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_drive_shorthand_normalizes_to_root_backslash() {
        let normalized = normalize_requested_path("C:");
        assert_eq!(normalized.to_string_lossy(), "C:\\");
    }
}

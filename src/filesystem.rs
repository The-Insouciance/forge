use std::fs::{self, Metadata};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

pub(crate) const CARGO_MANIFEST: &str = "Cargo.toml";
pub(crate) const CMAKE_LISTS: &str = "CMakeLists.txt";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SkipReason {
    Symlink,
    #[cfg(windows)]
    ReparsePoint,
    Directory,
    UnsupportedFileType,
}

pub(crate) fn resolve_root(root: &Path) -> Result<PathBuf, ErrorKind> {
    let root = fs::canonicalize(root).map_err(filesystem_error_kind)?;
    if !fs::metadata(&root).map_err(filesystem_error_kind)?.is_dir() {
        return Err(ErrorKind::NotADirectory);
    }
    Ok(root)
}

pub(crate) fn skip_reason(metadata: &Metadata) -> Option<SkipReason> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;

        if has_reparse_attribute(metadata.file_attributes()) {
            return Some(SkipReason::ReparsePoint);
        }
    }

    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        Some(SkipReason::Symlink)
    } else if file_type.is_dir() {
        Some(SkipReason::Directory)
    } else if !file_type.is_file() {
        Some(SkipReason::UnsupportedFileType)
    } else {
        None
    }
}

pub(crate) fn filesystem_error_kind(error: io::Error) -> ErrorKind {
    #[cfg(windows)]
    {
        const ERROR_INVALID_DRIVE: i32 = 15;
        const ERROR_BAD_NETPATH: i32 = 53;
        const ERROR_BAD_NET_NAME: i32 = 67;
        // Rust also maps these drive and share errors to NotFound.
        if matches!(
            error.raw_os_error(),
            Some(ERROR_INVALID_DRIVE | ERROR_BAD_NETPATH | ERROR_BAD_NET_NAME)
        ) {
            return ErrorKind::NotConnected;
        }
    }
    error.kind()
}

#[cfg(windows)]
pub(crate) fn has_reparse_attribute(attributes: u32) -> bool {
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(all(test, windows))]
#[test]
fn reparse_attribute_is_detected_with_or_without_other_attributes() {
    assert!(has_reparse_attribute(0x0400));
    assert!(has_reparse_attribute(0x0410));
    assert!(!has_reparse_attribute(0x0010));
    assert!(!has_reparse_attribute(0x0800));
}

use std::fs::{self, Metadata};
use std::io::{self, ErrorKind};
use std::path::Path;

const ECOSYSTEMS: [(Ecosystem, &[&str]); 3] = [
    (
        Ecosystem::Gradle,
        &[
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
        ],
    ),
    (Ecosystem::Rust, &["Cargo.toml"]),
    (Ecosystem::CMake, &["CMakeLists.txt"]),
];

pub(crate) enum Ecosystem {
    Gradle,
    Rust,
    CMake,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SkipReason {
    Symlink,
    #[cfg(windows)]
    ReparsePoint,
    Directory,
    UnsupportedFileType,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Observation {
    Absent,
    RegularFile,
    Skipped(SkipReason),
    Unavailable(ErrorKind),
}

pub(crate) struct MarkerObservation {
    pub name: &'static str,
    pub state: Observation,
}

pub(crate) struct EcosystemObservation {
    pub ecosystem: Ecosystem,
    pub markers: Vec<MarkerObservation>,
}

pub(crate) fn inspect(root: &Path) -> Result<[EcosystemObservation; ECOSYSTEMS.len()], ErrorKind> {
    let root = fs::canonicalize(root).map_err(filesystem_error_kind)?;
    if !fs::metadata(&root).map_err(filesystem_error_kind)?.is_dir() {
        return Err(ErrorKind::NotADirectory);
    }

    Ok(ECOSYSTEMS.map(|(ecosystem, names)| EcosystemObservation {
        ecosystem,
        markers: names
            .iter()
            .map(|&name| MarkerObservation {
                name,
                state: classify_marker(fs::symlink_metadata(root.join(name))),
            })
            .collect(),
    }))
}

fn classify_marker(metadata: io::Result<Metadata>) -> Observation {
    let metadata = match metadata {
        Ok(metadata) => metadata,
        Err(error) => {
            return match filesystem_error_kind(error) {
                ErrorKind::NotFound => Observation::Absent,
                kind => Observation::Unavailable(kind),
            };
        }
    };

    #[cfg(windows)]
    if windows::is_reparse_point(&metadata) {
        return Observation::Skipped(SkipReason::ReparsePoint);
    }

    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        Observation::Skipped(SkipReason::Symlink)
    } else if file_type.is_dir() {
        Observation::Skipped(SkipReason::Directory)
    } else if file_type.is_file() {
        Observation::RegularFile
    } else {
        Observation::Skipped(SkipReason::UnsupportedFileType)
    }
}

fn filesystem_error_kind(error: io::Error) -> ErrorKind {
    #[cfg(windows)]
    if windows::storage_unavailable(&error) {
        return ErrorKind::NotConnected;
    }
    error.kind()
}

#[cfg(windows)]
mod windows {
    use std::fs::Metadata;
    use std::io;
    use std::os::windows::fs::MetadataExt;

    pub(super) fn storage_unavailable(error: &io::Error) -> bool {
        const ERROR_INVALID_DRIVE: i32 = 15;
        const ERROR_BAD_NETPATH: i32 = 53;
        const ERROR_BAD_NET_NAME: i32 = 67;
        // Rust also maps these drive and share errors to NotFound.
        matches!(
            error.raw_os_error(),
            Some(ERROR_INVALID_DRIVE | ERROR_BAD_NETPATH | ERROR_BAD_NET_NAME)
        )
    }

    pub(super) fn is_reparse_point(metadata: &Metadata) -> bool {
        has_reparse_attribute(metadata.file_attributes())
    }

    fn has_reparse_attribute(attributes: u32) -> bool {
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    #[cfg(test)]
    #[test]
    fn reparse_attribute_is_detected_with_or_without_other_attributes() {
        assert!(has_reparse_attribute(0x0400));
        assert!(has_reparse_attribute(0x0410));
        assert!(!has_reparse_attribute(0x0010));
        assert!(!has_reparse_attribute(0x0800));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_not_found_counts_as_absent() {
        assert_eq!(
            classify_marker(Err(ErrorKind::NotFound.into())),
            Observation::Absent
        );
        for kind in [
            ErrorKind::PermissionDenied,
            ErrorKind::NotADirectory,
            ErrorKind::Other,
        ] {
            assert_eq!(
                classify_marker(Err(kind.into())),
                Observation::Unavailable(kind)
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn unavailable_windows_drive_or_share_does_not_count_as_absent() {
        for code in [15, 53, 67] {
            assert_eq!(
                classify_marker(Err(io::Error::from_raw_os_error(code))),
                Observation::Unavailable(ErrorKind::NotConnected)
            );
        }
    }
}

use std::fs::{self, Metadata};
use std::io::{self, ErrorKind};
use std::path::Path;

use crate::filesystem::{
    CARGO_MANIFEST, CMAKE_LISTS, SkipReason, filesystem_error_kind, resolve_root, skip_reason,
};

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
    (Ecosystem::Rust, &[CARGO_MANIFEST]),
    (Ecosystem::CMake, &[CMAKE_LISTS]),
];

pub(crate) enum Ecosystem {
    Gradle,
    Rust,
    CMake,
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
    let root = resolve_root(root)?;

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

    skip_reason(&metadata).map_or(Observation::RegularFile, Observation::Skipped)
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

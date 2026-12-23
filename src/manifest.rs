use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::path::Path;

use crate::filesystem::{CARGO_MANIFEST, SkipReason, filesystem_error_kind, skip_reason};

pub(crate) const MAX_MANIFEST_BYTES: usize = 1024 * 1024;

pub(crate) enum Manifest {
    Missing,
    Skipped(SkipReason),
    Contents(Vec<u8>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ManifestError {
    Inaccessible(ErrorKind),
    TooLarge,
}

pub(crate) fn read(root: &Path) -> Result<Manifest, ManifestError> {
    let path = root.join(CARGO_MANIFEST);
    // Avoid opening known special files for reading. This check can go stale.
    match precheck(&path) {
        Ok(Some(reason)) => return Ok(Manifest::Skipped(reason)),
        Ok(None) => {}
        Err(error) => {
            let kind = filesystem_error_kind(error);
            return if kind == ErrorKind::NotFound {
                Ok(Manifest::Missing)
            } else {
                Err(ManifestError::Inaccessible(kind))
            };
        }
    }

    let file = open(&path).map_err(inaccessible)?;
    read_opened(file)
}

#[cfg(unix)]
fn precheck(path: &Path) -> io::Result<Option<SkipReason>> {
    Ok(skip_reason(&std::fs::symlink_metadata(path)?))
}

#[cfg(unix)]
fn open(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;

    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
}

#[cfg(windows)]
fn no_follow_options(extra_flags: u32) -> OpenOptions {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const SECURITY_ANONYMOUS: u32 = 0;
    let mut options = OpenOptions::new();
    options
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | extra_flags)
        // std adds SECURITY_SQOS_PRESENT to deny local pipe impersonation.
        .security_qos_flags(SECURITY_ANONYMOUS);
    options
}

#[cfg(windows)]
fn precheck(path: &Path) -> io::Result<Option<SkipReason>> {
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    // Permit directory handles here, but request no data access.
    // The content-reading open does not request backup semantics.
    let file = no_follow_options(FILE_FLAG_BACKUP_SEMANTICS)
        .access_mode(0)
        .open(path)?;
    Ok(opened_metadata(&file)?.err())
}

#[cfg(windows)]
fn open(path: &Path) -> io::Result<File> {
    no_follow_options(0).read(true).open(path)
}

fn opened_metadata(file: &File) -> io::Result<Result<Metadata, SkipReason>> {
    // Windows FileType::is_file alone does not distinguish disk files from pipes or devices.
    #[cfg(windows)]
    if !winapi_util::file::typ(file)?.is_disk() {
        return Ok(Err(SkipReason::UnsupportedFileType));
    }

    let metadata = file.metadata()?;
    Ok(match skip_reason(&metadata) {
        Some(reason) => Err(reason),
        None => Ok(metadata),
    })
}

fn read_opened(file: File) -> Result<Manifest, ManifestError> {
    match opened_metadata(&file).map_err(inaccessible)? {
        Ok(metadata) => read_bounded(file, metadata.len()).map(Manifest::Contents),
        Err(reason) => Ok(Manifest::Skipped(reason)),
    }
}

fn read_bounded(reader: impl Read, size_hint: u64) -> Result<Vec<u8>, ManifestError> {
    if size_hint > MAX_MANIFEST_BYTES as u64 {
        return Err(ManifestError::TooLarge);
    }
    let mut contents = Vec::new();
    reader
        .take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut contents)
        .map_err(inaccessible)?;
    if contents.len() > MAX_MANIFEST_BYTES {
        return Err(ManifestError::TooLarge);
    }
    Ok(contents)
}

fn inaccessible(error: io::Error) -> ManifestError {
    ManifestError::Inaccessible(filesystem_error_kind(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_streaming_limit_independently_of_metadata() {
        let mut reader = io::repeat(b'x');
        let exact = read_bounded((&mut reader).take(MAX_MANIFEST_BYTES as u64), 0).unwrap();
        assert_eq!(exact.len(), MAX_MANIFEST_BYTES);

        let mut oversized = io::repeat(b'x').take(MAX_MANIFEST_BYTES as u64 + 2);
        assert_eq!(
            read_bounded(&mut oversized, 0),
            Err(ManifestError::TooLarge)
        );
        // Stop at the sentinel byte rather than reading the rest of the input.
        assert_eq!(oversized.limit(), 1);
    }

    #[test]
    fn read_failures_are_not_absences_or_partial_contents() {
        struct Denied;
        impl Read for Denied {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(ErrorKind::PermissionDenied.into())
            }
        }

        assert_eq!(
            read_bounded(io::Cursor::new(b"[package]").chain(Denied), 0),
            Err(ManifestError::Inaccessible(ErrorKind::PermissionDenied))
        );
    }

    #[test]
    fn validates_the_opened_object_even_after_a_regular_file_precheck() {
        #[cfg(unix)]
        use std::os::fd::OwnedFd as OwnedFile;
        #[cfg(windows)]
        use std::os::windows::io::OwnedHandle as OwnedFile;

        let (reader, writer) = io::pipe().unwrap();
        // EOF is immediate if a regression causes a read from this handle.
        drop(writer);
        let file = File::from(OwnedFile::from(reader));
        assert!(matches!(
            read_opened(file),
            Ok(Manifest::Skipped(SkipReason::UnsupportedFileType))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn no_follow_rejects_a_symlink_substituted_after_the_precheck() {
        use std::fs;
        use std::os::unix::fs::symlink;
        use std::path::PathBuf;

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        let root = std::env::temp_dir().join(format!("forge-open-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let fixture = Fixture(root);
        let path = fixture.0.join(CARGO_MANIFEST);
        let target = fixture.0.join("target.toml");
        fs::write(&path, b"").unwrap();
        fs::write(&target, b"").unwrap();
        assert_eq!(precheck(&path).unwrap(), None);
        fs::remove_file(&path).unwrap();
        symlink(&target, &path).unwrap();
        assert_eq!(open(&path).unwrap_err().raw_os_error(), Some(libc::ELOOP));
    }
}

use std::fs::{File, Metadata};
use std::io::{self, ErrorKind, Read};
use std::path::Path;

use crate::filesystem::{
    CARGO_MANIFEST, CMAKE_LISTS, SkipReason, filesystem_error_kind, skip_reason,
};

pub(crate) const MAX_INPUT_BYTES: usize = 1024 * 1024;
pub(crate) const WRAPPER_PROPERTIES: &str = "gradle/wrapper/gradle-wrapper.properties";
pub(crate) const DAEMON_PROPERTIES: &str = "gradle/gradle-daemon-jvm.properties";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Cargo,
    Wrapper,
    Daemon,
    CMake,
}

impl Source {
    pub(crate) fn path(self) -> &'static str {
        match self {
            Self::Cargo => CARGO_MANIFEST,
            Self::Wrapper => WRAPPER_PROPERTIES,
            Self::Daemon => DAEMON_PROPERTIES,
            Self::CMake => CMAKE_LISTS,
        }
    }
}

pub(crate) struct Root(File);

pub(crate) enum Input {
    Missing,
    Skipped(SkipReason),
    Contents(Vec<u8>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ReadError {
    Inaccessible(ErrorKind),
    NotTraversable(SkipReason),
    TooLarge,
}

impl Root {
    pub(crate) fn open(path: &Path) -> Result<Self, ErrorKind> {
        platform::open_root(path)
            .map(Self)
            .map_err(filesystem_error_kind)
    }

    pub(crate) fn read(&self, source: Source) -> Result<Input, ReadError> {
        // Split compile-time names only: repository contents never supply a path
        // or a component. Each intermediate open starts from a retained handle.
        let mut components = source.path().rsplitn(2, '/');
        let file_name = components.next().expect("every source has a file name");
        let mut directory = None;
        if let Some(parents) = components.next() {
            for name in parents.split('/') {
                let parent = directory.as_ref().unwrap_or(&self.0);
                let Some(next) = platform::open_directory(parent, name)? else {
                    return Ok(Input::Missing);
                };
                directory = Some(next);
            }
        }
        let directory = directory.as_ref().unwrap_or(&self.0);

        // Avoid requesting data access to known special files. This check can
        // go stale, so the content open and the opened handle are guarded too.
        match platform::precheck(directory, file_name) {
            Ok(Some(reason)) => return Ok(Input::Skipped(reason)),
            Ok(None) => {}
            Err(error) => return missing_or_error(error).map(|()| Input::Missing),
        }
        let file = platform::open_content(directory, file_name).map_err(inaccessible)?;
        read_opened(file)
    }
}

fn missing_or_error(error: io::Error) -> Result<(), ReadError> {
    let kind = filesystem_error_kind(error);
    if kind == ErrorKind::NotFound {
        Ok(())
    } else {
        Err(ReadError::Inaccessible(kind))
    }
}

#[cfg(unix)]
mod platform {
    use rustix::fs::{self, AtFlags, FileType, Mode, OFlags};

    use super::*;

    const SAFE_OPEN: OFlags = OFlags::NOFOLLOW
        .union(OFlags::NONBLOCK)
        .union(OFlags::NOCTTY)
        .union(OFlags::CLOEXEC);

    fn directory_flags() -> OFlags {
        // A search-only handle preserves access through non-listable directories.
        #[cfg(target_os = "macos")]
        let access = OFlags::from_bits_retain(libc::O_SEARCH as _);
        #[cfg(target_os = "linux")]
        let access = OFlags::PATH;
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let access = OFlags::RDONLY;
        SAFE_OPEN | OFlags::DIRECTORY | access
    }

    pub(super) fn open_root(path: &Path) -> io::Result<File> {
        Ok(File::from(fs::open(
            path,
            directory_flags(),
            Mode::empty(),
        )?))
    }

    pub(super) fn open_directory(parent: &File, name: &str) -> Result<Option<File>, ReadError> {
        let kind = match entry_type(parent, name) {
            Ok(kind) => kind,
            Err(error) => return missing_or_error(error).map(|()| None),
        };
        if kind != FileType::Directory {
            return Err(ReadError::NotTraversable(match kind {
                FileType::Symlink => SkipReason::Symlink,
                _ => SkipReason::UnsupportedFileType,
            }));
        }

        // The flags require a directory and refuse a substituted symbolic link.
        let fd = fs::openat(parent, name, directory_flags(), Mode::empty())
            .map_err(|error| inaccessible(error.into()))?;
        Ok(Some(File::from(fd)))
    }

    fn entry_type(parent: &File, name: &str) -> io::Result<FileType> {
        let stat = fs::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        Ok(FileType::from_raw_mode(stat.st_mode))
    }

    pub(super) fn precheck(parent: &File, name: &str) -> io::Result<Option<SkipReason>> {
        Ok(match entry_type(parent, name)? {
            FileType::RegularFile => None,
            FileType::Directory => Some(SkipReason::Directory),
            FileType::Symlink => Some(SkipReason::Symlink),
            _ => Some(SkipReason::UnsupportedFileType),
        })
    }

    pub(super) fn open_content(parent: &File, name: &str) -> io::Result<File> {
        Ok(File::from(fs::openat(
            parent,
            name,
            SAFE_OPEN | OFlags::RDONLY,
            Mode::empty(),
        )?))
    }
}

#[cfg(windows)]
mod platform {
    use std::fs::OpenOptions;
    use std::os::windows::fs::MetadataExt as _;
    use std::os::windows::fs::OpenOptionsExt as _;

    use fs_at::os::windows::OpenOptionsExt as _;

    use super::*;

    // Win32 flags for the canonical root; NT create options for relative opens.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_NON_DIRECTORY_FILE: u32 = 0x0000_0040;
    const OBJ_CASE_INSENSITIVE: u32 = 0x0000_0040;
    const FILE_READ_ATTRIBUTES: u32 = 0x0080;
    const FILE_TRAVERSE: u32 = 0x0020;
    const SECURITY_ANONYMOUS: u32 = 0;

    pub(super) fn open_root(path: &Path) -> io::Result<File> {
        let directory = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES | FILE_TRAVERSE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .security_qos_flags(SECURITY_ANONYMOUS)
            .open(path)?;
        if directory_rejection(&directory)?.is_some() {
            return Err(ErrorKind::NotADirectory.into());
        }
        Ok(directory)
    }

    fn relative_options() -> fs_at::OpenOptions {
        let mut options = fs_at::OpenOptions::default();
        options
            .object_attributes(OBJ_CASE_INSENSITIVE)
            .security_qos_impersonation(SECURITY_ANONYMOUS);
        options
    }

    pub(super) fn open_directory(parent: &File, name: &str) -> Result<Option<File>, ReadError> {
        // Open the entry itself, without data access. It is traversable only
        // after the disk type, reparse attribute, and directory checks.
        let directory = match relative_options()
            .desired_access(FILE_READ_ATTRIBUTES | FILE_TRAVERSE)
            .open_path_at(parent, name)
        {
            Ok(directory) => directory,
            Err(error) => return missing_or_error(error).map(|()| None),
        };
        if let Some(reason) = directory_rejection(&directory).map_err(inaccessible)? {
            return Err(ReadError::NotTraversable(reason));
        }
        Ok(Some(directory))
    }

    fn directory_rejection(file: &File) -> io::Result<Option<SkipReason>> {
        let Some(metadata) = disk_metadata(file)? else {
            return Ok(Some(SkipReason::UnsupportedFileType));
        };
        Ok(
            if crate::filesystem::has_reparse_attribute(metadata.file_attributes()) {
                Some(SkipReason::ReparsePoint)
            } else if !metadata.is_dir() {
                Some(SkipReason::UnsupportedFileType)
            } else {
                None
            },
        )
    }

    pub(super) fn precheck(parent: &File, name: &str) -> io::Result<Option<SkipReason>> {
        let file = relative_options()
            .desired_access(FILE_READ_ATTRIBUTES)
            .open_path_at(parent, name)?;
        Ok(opened_metadata(&file)?.err())
    }

    pub(super) fn open_content(parent: &File, name: &str) -> io::Result<File> {
        relative_options()
            .read(true)
            .create_options(FILE_OPEN_REPARSE_POINT | FILE_NON_DIRECTORY_FILE)
            .open_at(parent, name)
    }
}

fn disk_metadata(file: &File) -> io::Result<Option<Metadata>> {
    // Windows FileType::is_file alone cannot distinguish disk files from pipes.
    #[cfg(windows)]
    if !winapi_util::file::typ(file)?.is_disk() {
        return Ok(None);
    }
    file.metadata().map(Some)
}

fn opened_metadata(file: &File) -> io::Result<Result<Metadata, SkipReason>> {
    let Some(metadata) = disk_metadata(file)? else {
        return Ok(Err(SkipReason::UnsupportedFileType));
    };
    Ok(match skip_reason(&metadata) {
        Some(reason) => Err(reason),
        None => Ok(metadata),
    })
}

fn read_opened(file: File) -> Result<Input, ReadError> {
    match opened_metadata(&file).map_err(inaccessible)? {
        Ok(metadata) => read_bounded(file, metadata.len()).map(Input::Contents),
        Err(reason) => Ok(Input::Skipped(reason)),
    }
}

fn read_bounded(reader: impl Read, size_hint: u64) -> Result<Vec<u8>, ReadError> {
    if size_hint > MAX_INPUT_BYTES as u64 {
        return Err(ReadError::TooLarge);
    }
    let mut contents = Vec::new();
    reader
        .take(MAX_INPUT_BYTES as u64 + 1)
        .read_to_end(&mut contents)
        .map_err(inaccessible)?;
    if contents.len() > MAX_INPUT_BYTES {
        return Err(ReadError::TooLarge);
    }
    Ok(contents)
}

fn inaccessible(error: io::Error) -> ReadError {
    ReadError::Inaccessible(filesystem_error_kind(error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    struct Fixture(std::path::PathBuf);

    #[cfg(unix)]
    impl Fixture {
        fn new(test: &str) -> Self {
            let path = std::env::temp_dir().join(format!("forge-{test}-{}", std::process::id()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    #[cfg(unix)]
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn enforces_streaming_limit_independently_of_metadata() {
        let mut reader = io::repeat(b'x');
        let exact = read_bounded((&mut reader).take(MAX_INPUT_BYTES as u64), 0).unwrap();
        assert_eq!(exact.len(), MAX_INPUT_BYTES);

        let mut oversized = io::repeat(b'x').take(MAX_INPUT_BYTES as u64 + 2);
        assert_eq!(read_bounded(&mut oversized, 0), Err(ReadError::TooLarge));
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
            Err(ReadError::Inaccessible(ErrorKind::PermissionDenied))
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
            Ok(Input::Skipped(SkipReason::UnsupportedFileType))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn no_follow_rejects_a_symlink_substituted_after_the_precheck() {
        use std::fs;
        use std::os::unix::fs::symlink;

        let fixture = Fixture::new("open-test");
        let directory = platform::open_root(&fixture.0).unwrap();
        let path = fixture.0.join(CARGO_MANIFEST);
        let target = fixture.0.join("target.toml");
        fs::write(&path, b"").unwrap();
        fs::write(&target, b"").unwrap();
        assert_eq!(
            platform::precheck(&directory, CARGO_MANIFEST).unwrap(),
            None
        );
        fs::remove_file(&path).unwrap();
        symlink(&target, &path).unwrap();
        let error = platform::open_content(&directory, CARGO_MANIFEST).unwrap_err();
        assert_eq!(
            error.raw_os_error(),
            Some(rustix::io::Errno::LOOP.raw_os_error())
        );
    }

    #[cfg(unix)]
    #[test]
    fn relative_reads_stay_with_the_opened_directory_after_rename() {
        use std::fs;
        use std::os::unix::fs::symlink;

        let fixture = Fixture::new("rename-test");
        let root = platform::open_root(&fixture.0).unwrap();
        let gradle = fixture.0.join("gradle");
        fs::create_dir_all(gradle.join("wrapper")).unwrap();
        fs::write(fixture.0.join(WRAPPER_PROPERTIES), b"original").unwrap();
        let opened_gradle = platform::open_directory(&root, "gradle").unwrap().unwrap();

        fs::rename(&gradle, fixture.0.join("renamed")).unwrap();
        let replacement = fixture.0.join("replacement");
        fs::create_dir_all(replacement.join("wrapper")).unwrap();
        fs::write(
            replacement.join("wrapper/gradle-wrapper.properties"),
            b"replacement",
        )
        .unwrap();
        symlink(replacement, gradle).unwrap();

        let wrapper = platform::open_directory(&opened_gradle, "wrapper")
            .unwrap()
            .unwrap();
        let file = platform::open_content(&wrapper, "gradle-wrapper.properties").unwrap();
        assert!(matches!(read_opened(file), Ok(Input::Contents(bytes)) if bytes == b"original"));
        assert!(matches!(
            Root(root).read(Source::Wrapper),
            Err(ReadError::NotTraversable(SkipReason::Symlink))
        ));
    }
}

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const NO_ECOSYSTEM: &str = "No supported ecosystem detected.\n";
const REQUIREMENTS_NOT_EVALUATED: &str = "Project requirements have not been evaluated.\n";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        Self::new_in(&std::env::temp_dir())
    }

    fn new_in(directory: &Path) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = directory.join(format!("forge-test-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("cannot create inspect test fixture: {error}"),
            }
        }
    }

    fn write(&self, name: &str, contents: &[u8]) {
        fs::write(self.0.join(name), contents).unwrap();
    }

    fn inspect(&self) -> Output {
        forge().arg("inspect").arg(&self.0).output().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            assert!(
                std::thread::panicking(),
                "cannot remove inspect test fixture: {error}"
            );
        }
    }
}

fn forge() -> Command {
    Command::new(env!("CARGO_BIN_EXE_forge"))
}

fn assert_rejected(output: Output) {
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, b"forge: unsupported arguments; see --help\n");
}

#[test]
fn help_flags_succeed_on_stdout() {
    for flag in ["-h", "--help"] {
        let output = forge().arg(flag).output().unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let help = std::str::from_utf8(&output.stdout).unwrap();
        assert!(help.contains("Usage: forge [OPTION]"));
        assert!(help.contains("-h, --help"));
        assert!(help.contains("-V, --version"));
        assert!(help.contains("inspect"));
    }
}

#[test]
fn version_flags_succeed_on_stdout() {
    for flag in ["-V", "--version"] {
        let output = forge().arg(flag).output().unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        assert_eq!(
            output.stdout,
            concat!("forge ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
        );
    }
}

#[test]
fn no_arguments_displays_help() {
    let output = forge().output().unwrap();
    let help = forge().arg("--help").output().unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert!(!output.stdout.is_empty());
    assert_eq!(output.stdout, help.stdout);
}

#[test]
fn unknown_argument_is_rejected_on_stderr() {
    assert_rejected(forge().arg("--unknown").output().unwrap());
}

#[test]
fn extra_argument_is_rejected_even_after_a_supported_flag() {
    assert_rejected(forge().args(["--help", "--version"]).output().unwrap());
}

#[cfg(unix)]
#[test]
fn non_unicode_argument_is_rejected() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let argument = OsString::from_vec(vec![0xff]);
    assert_rejected(forge().arg(argument).output().unwrap());
}

#[cfg(windows)]
#[test]
fn non_unicode_argument_is_rejected() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    let argument = OsString::from_wide(&[0xd800]);
    assert_rejected(forge().arg(argument).output().unwrap());
}

fn assert_inspection(output: Output, expected: &str) {
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    assert_eq!(
        output.stdout,
        format!("{expected}{REQUIREMENTS_NOT_EVALUATED}").as_bytes()
    );
}

fn assert_root_error(output: Output, expected: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        output.stderr,
        format!("forge inspect: cannot inspect directory: {expected}\n").as_bytes()
    );
}

#[test]
fn detects_only_gradle_with_all_markers_in_fixed_order() {
    let fixture = Fixture::new();
    for name in [
        "settings.gradle.kts",
        "settings.gradle",
        "build.gradle.kts",
        "build.gradle",
    ] {
        fixture.write(name, b"");
    }
    assert_inspection(
        fixture.inspect(),
        "Detected candidate ecosystems:\n  Java / Gradle:\n    - build.gradle\n    - build.gradle.kts\n    - settings.gradle\n    - settings.gradle.kts\n",
    );
}

#[test]
fn detects_only_rust_without_parsing_invalid_contents() {
    let fixture = Fixture::new();
    fixture.write("Cargo.toml", b"\xff\0not a manifest");
    assert_inspection(
        fixture.inspect(),
        "Detected candidate ecosystems:\n  Rust:\n    - Cargo.toml\n",
    );
}

#[test]
fn detects_only_cmake_from_an_empty_marker() {
    let fixture = Fixture::new();
    fixture.write("CMakeLists.txt", b"");
    assert_inspection(
        fixture.inspect(),
        "Detected candidate ecosystems:\n  C/C++ / CMake:\n    - CMakeLists.txt\n",
    );
}

#[test]
fn groups_mixed_ecosystems_and_reports_skipped_markers_after_evidence() {
    let fixture = Fixture::new();
    for name in [
        "CMakeLists.txt",
        "Cargo.toml",
        "settings.gradle",
        "build.gradle.kts",
    ] {
        fixture.write(name, b"");
    }
    fs::create_dir(fixture.0.join("build.gradle")).unwrap();
    assert_inspection(
        fixture.inspect(),
        concat!(
            "Detected candidate ecosystems:\n",
            "  Java / Gradle:\n    - build.gradle.kts\n    - settings.gradle\n",
            "  Rust:\n    - Cargo.toml\n",
            "  C/C++ / CMake:\n    - CMakeLists.txt\n",
            "Skipped markers:\n  - build.gradle: directory\n",
        ),
    );
}

#[test]
fn empty_directory_is_a_completed_inspection() {
    assert_inspection(Fixture::new().inspect(), NO_ECOSYSTEM);
}

#[test]
fn defaults_to_current_directory_and_accepts_an_explicit_directory() {
    let fixture = Fixture::new();
    fixture.write("Cargo.toml", b"");
    let selected = fixture.0.join("selected");
    fs::create_dir(&selected).unwrap();
    fs::write(selected.join("CMakeLists.txt"), b"").unwrap();
    assert_inspection(
        forge()
            .arg("inspect")
            .current_dir(&fixture.0)
            .output()
            .unwrap(),
        "Detected candidate ecosystems:\n  Rust:\n    - Cargo.toml\n",
    );
    assert_inspection(
        forge()
            .args(["inspect", "selected"])
            .current_dir(&fixture.0)
            .output()
            .unwrap(),
        "Detected candidate ecosystems:\n  C/C++ / CMake:\n    - CMakeLists.txt\n",
    );
}

#[test]
fn delimiter_selects_a_directory_named_like_an_option() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("--help")).unwrap();
    fixture.write("--help/Cargo.toml", b"");
    assert_inspection(
        forge()
            .args(["inspect", "--", "--help"])
            .current_dir(&fixture.0)
            .output()
            .unwrap(),
        "Detected candidate ecosystems:\n  Rust:\n    - Cargo.toml\n",
    );
}

#[test]
fn does_not_search_nested_sibling_or_parent_directories() {
    let fixture = Fixture::new();
    fixture.write("Cargo.toml", b"");
    fs::create_dir_all(fixture.0.join("selected/nested")).unwrap();
    fixture.write("selected/nested/build.gradle", b"");
    fs::create_dir(fixture.0.join("sibling")).unwrap();
    fixture.write("sibling/CMakeLists.txt", b"");
    assert_inspection(
        forge()
            .arg("inspect")
            .arg(fixture.0.join("selected"))
            .output()
            .unwrap(),
        NO_ECOSYSTEM,
    );
}

#[test]
fn does_not_modify_the_fixture() {
    let fixture = Fixture::new();
    let contents = b"fixture contents";
    fixture.write("Cargo.toml", contents);
    let marker = fixture.0.join("Cargo.toml");
    let before = fs::metadata(&marker).unwrap().modified().unwrap();
    assert_inspection(
        fixture.inspect(),
        "Detected candidate ecosystems:\n  Rust:\n    - Cargo.toml\n",
    );
    let entries: Vec<_> = fs::read_dir(&fixture.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(entries, ["Cargo.toml"]);
    assert_eq!(fs::metadata(&marker).unwrap().modified().unwrap(), before);
    assert_eq!(fs::read(marker).unwrap(), contents);
}

#[test]
fn missing_and_non_directory_roots_fail_without_disclosing_the_path() {
    let fixture = Fixture::new();
    let path = fixture.0.join("private-project-path");
    assert_root_error(
        forge().arg("inspect").arg(&path).output().unwrap(),
        "not found",
    );
    fs::write(&path, b"").unwrap();
    assert_root_error(
        forge().arg("inspect").arg(&path).output().unwrap(),
        "not a directory",
    );
}

#[test]
fn directories_named_like_markers_are_not_evidence() {
    let fixture = Fixture::new();
    for name in ["CMakeLists.txt", "Cargo.toml", "settings.gradle"] {
        fs::create_dir(fixture.0.join(name)).unwrap();
    }
    assert_inspection(
        fixture.inspect(),
        concat!(
            "No supported ecosystem detected.\nSkipped markers:\n",
            "  - settings.gradle: directory\n",
            "  - Cargo.toml: directory\n",
            "  - CMakeLists.txt: directory\n",
        ),
    );
}

#[cfg(unix)]
#[test]
fn resolves_the_selected_root_alias_but_skips_marker_symlinks() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let selected = fixture.0.join("selected");
    let alias = fixture.0.join("alias");
    fs::create_dir(&selected).unwrap();
    fixture.write("selected/CMakeLists.txt", b"");
    fixture.write("target", b"");
    symlink(&selected, &alias).unwrap();
    symlink(fixture.0.join("target"), selected.join("build.gradle")).unwrap();
    symlink(fixture.0.join("missing"), selected.join("settings.gradle")).unwrap();
    symlink(&fixture.0, selected.join("Cargo.toml")).unwrap();
    assert_inspection(
        forge().arg("inspect").arg(alias).output().unwrap(),
        concat!(
            "Detected candidate ecosystems:\n  C/C++ / CMake:\n    - CMakeLists.txt\n",
            "Skipped markers:\n",
            "  - build.gradle: symbolic link\n",
            "  - settings.gradle: symbolic link\n",
            "  - Cargo.toml: symbolic link\n",
        ),
    );
}

#[cfg(unix)]
#[test]
fn skips_unix_domain_sockets_named_like_markers() {
    use std::os::unix::net::UnixListener;

    // Unix socket addresses have a shorter path limit than regular files.
    let fixture = Fixture::new_in(Path::new("/tmp"));
    let _socket = UnixListener::bind(fixture.0.join("Cargo.toml")).unwrap();
    assert_inspection(
        fixture.inspect(),
        "No supported ecosystem detected.\nSkipped markers:\n  - Cargo.toml: unsupported file type\n",
    );
}

#[cfg(windows)]
#[test]
fn skips_windows_marker_reparse_points_when_symlink_creation_is_available() {
    use std::io::Write;
    use std::os::windows::fs::{symlink_dir, symlink_file};

    let fixture = Fixture::new();
    fixture.write("target", b"");
    let mut expected = String::from(NO_ECOSYSTEM);
    let mut skipped = String::new();
    for (name, result) in [
        (
            "build.gradle",
            symlink_file(fixture.0.join("target"), fixture.0.join("build.gradle")),
        ),
        (
            "settings.gradle",
            symlink_dir(&fixture.0, fixture.0.join("settings.gradle")),
        ),
        (
            "Cargo.toml",
            symlink_file(fixture.0.join("missing"), fixture.0.join("Cargo.toml")),
        ),
    ] {
        match result {
            Ok(()) => {
                use std::fmt::Write as _;
                writeln!(skipped, "  - {name}: Windows reparse point").unwrap();
            }
            Err(error)
                if error.kind() == io::ErrorKind::PermissionDenied
                    || error.raw_os_error() == Some(1314) =>
            {
                // Write directly to stderr so this limitation is visible even under libtest capture.
                writeln!(
                    io::stderr().lock(),
                    "Windows symlink fixture {name} unavailable: creation requires host permission"
                )
                .unwrap();
            }
            Err(error) => panic!("could not create Windows symlink fixture {name}: {error}"),
        }
    }
    if !skipped.is_empty() {
        expected.push_str("Skipped markers:\n");
        expected.push_str(&skipped);
    }
    assert_inspection(fixture.inspect(), &expected);
}

#[test]
fn invalid_inspect_arguments_are_rejected_without_echoing_them() {
    let cases: &[&[&str]] = &[
        &["--unknown\nprivate"],
        &["-directory"],
        &["--version"],
        &["--help", "extra"],
        &["directory", "-h"],
        &["one", "two"],
        &["--"],
        &["--", "one", "two"],
        &[""],
        &["--", ""],
    ];
    for args in cases {
        let output = forge().arg("inspect").args(*args).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(
            output.stderr,
            b"forge inspect: unsupported arguments; see forge inspect --help\n",
        );
    }
}

#[test]
fn inspect_help_succeeds_on_stdout() {
    for flag in ["-h", "--help"] {
        let output = forge().args(["inspect", flag]).output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        let help = std::str::from_utf8(&output.stdout).unwrap();
        assert!(help.contains("Usage: forge inspect [DIRECTORY]"));
        assert!(help.contains("forge inspect -- DIRECTORY"));
        assert!(help.contains("-h, --help"));
    }
}

#[cfg(any(unix, windows))]
#[test]
fn accepts_a_non_unicode_inspection_path_where_supported() {
    use std::ffi::OsString;

    #[cfg(unix)]
    use std::os::unix::ffi::OsStringExt;
    #[cfg(windows)]
    use std::os::windows::ffi::OsStringExt;

    let fixture = Fixture::new();
    #[cfg(unix)]
    let name = OsString::from_vec(vec![0xff]);
    #[cfg(windows)]
    let name = OsString::from_wide(&[0xd800]);
    let path = fixture.0.join(name);
    let rejects_name = |error: &io::Error| {
        #[cfg(target_os = "macos")]
        {
            const EILSEQ: i32 = 92;
            if error.raw_os_error() == Some(EILSEQ) {
                return true;
            }
        }
        matches!(
            error.kind(),
            io::ErrorKind::InvalidInput | io::ErrorKind::InvalidFilename
        )
    };
    match fs::create_dir(&path) {
        Ok(()) => {
            fs::write(path.join("Cargo.toml"), b"").unwrap();
            assert_inspection(
                forge().arg("inspect").arg(path).output().unwrap(),
                "Detected candidate ecosystems:\n  Rust:\n    - Cargo.toml\n",
            );
        }
        Err(error) if rejects_name(&error) => {
            use std::io::Write;

            writeln!(
                io::stderr().lock(),
                "The fixture filesystem rejected the non-Unicode directory name; checking only CLI path handling"
            )
            .unwrap();
            let output = forge().arg("inspect").arg(path).output().unwrap();
            assert_eq!(output.status.code(), Some(1));
            assert!(output.stdout.is_empty());
            assert!(
                output
                    .stderr
                    .starts_with(b"forge inspect: cannot inspect directory: ")
            );
            assert!(output.stderr.is_ascii());
        }
        Err(error) => panic!("could not create non-Unicode fixture: {error}"),
    }
}

#[cfg(unix)]
#[test]
fn inspection_returns_status_one_when_output_cannot_be_written() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;

    let fixture = Fixture::new();
    let (reader, writer) = UnixStream::pair().unwrap();
    drop(reader);
    let stdout: OwnedFd = writer.into();
    let output = forge()
        .arg("inspect")
        .arg(&fixture.0)
        .stdout(stdout)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());

    let (reader, writer) = UnixStream::pair().unwrap();
    drop(reader);
    let stderr: OwnedFd = writer.into();
    let output = forge()
        .args(["inspect", "--unknown"])
        .stderr(stderr)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
}

use std::fs;
use std::io::{self, Seek, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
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

    fn requirements(&self) -> Output {
        forge().arg("requirements").arg(&self.0).output().unwrap()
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

#[cfg(unix)]
fn disabled_output() -> (UnixStream, Stdio) {
    use std::net::Shutdown;
    use std::os::fd::OwnedFd;

    let (peer, mut writer) = UnixStream::pair().unwrap();
    // Disable writes on the socket itself. Callers keep the peer alive until
    // the child exits, so this does not depend on when the peer closes.
    writer.shutdown(Shutdown::Write).unwrap();
    let error = writer
        .write_all(b"probe")
        .expect_err("the disabled writer accepted output");
    assert_eq!(error.kind(), io::ErrorKind::BrokenPipe);
    (peer, Stdio::from(OwnedFd::from(writer)))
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
        assert!(help.contains("requirements"));
        assert!(help.contains("doctor"));
        assert!(help.contains("forge doctor --gradle-distribution-version VERSION [DIRECTORY]"));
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
    let output = forge()
        .args(["doctor", "--rustc-version"])
        .arg(&name)
        .output()
        .unwrap();
    assert_doctor_error(output, 2, INVALID_COMPILER);
    let output = forge()
        .args(["doctor", "--gradle-distribution-version"])
        .arg(&name)
        .output()
        .unwrap();
    assert_doctor_error(output, 2, INVALID_DISTRIBUTION_VERSION);
    let output = forge()
        .args(["doctor", "--gradle-daemon-jvm-version"])
        .arg(&name)
        .output()
        .unwrap();
    assert_doctor_error(output, 2, INVALID_JAVA_VERSION);
    let output = forge()
        .args(["doctor", "--cmake-version"])
        .arg(&name)
        .output()
        .unwrap();
    assert_doctor_error(output, 2, INVALID_CMAKE_VERSION);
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
            fs::write(path.join("Cargo.toml"), RUST_MANIFEST).unwrap();
            assert_inspection(
                forge().arg("inspect").arg(&path).output().unwrap(),
                "Detected candidate ecosystems:\n  Rust:\n    - Cargo.toml\n",
            );
            assert_requirement_report(
                forge().arg("requirements").arg(&path).output().unwrap(),
                DECLARED_RUST,
            );
            fs::create_dir_all(path.join("gradle/wrapper")).unwrap();
            fs::write(path.join(WRAPPER_PATH), WRAPPER).unwrap();
            assert_requirement_report(
                forge().arg("requirements").arg(&path).output().unwrap(),
                &format!("{DECLARED_RUST}\n{DECLARED_GRADLE}"),
            );
            fs::write(path.join(CMAKE_PATH), CMAKE_PROJECT).unwrap();
            assert_requirement_report(
                forge().arg("requirements").arg(&path).output().unwrap(),
                &format!("{DECLARED_RUST}\n{DECLARED_GRADLE}\n{DECLARED_CMAKE}"),
            );
            fs::write(path.join(DAEMON_PATH), DAEMON).unwrap();
            for separator in [None, Some("--")] {
                assert_distribution_comparison(
                    doctor_distribution("8.14.3")
                        .args(separator)
                        .arg(&path)
                        .output()
                        .unwrap(),
                    "8.14.3",
                    "8.14.3",
                    0,
                );
                assert_cmake_comparison(
                    doctor_cmake("4.1.0")
                        .args(separator)
                        .arg(&path)
                        .output()
                        .unwrap(),
                    "4.1.0",
                    "3.20",
                    Some("4.0"),
                    0,
                );
                assert_gradle_comparison(
                    doctor_gradle("21")
                        .args(separator)
                        .arg(&path)
                        .output()
                        .unwrap(),
                    "21",
                    "21",
                    0,
                );
                assert_doctor_comparison(
                    doctor("1.85.0")
                        .args(separator)
                        .arg(&path)
                        .output()
                        .unwrap(),
                    "1.85.0",
                    "1.85.0",
                    0,
                );
                let output =
                    with_record(doctor_stdin().args(separator).arg(&path), b"rustc 1.85.0\n");
                assert!(output.status.success());
                assert!(output.stderr.is_empty());
                assert_cmake_report(
                    with_record(
                        doctor_cmake_stdin().args(separator).arg(&path),
                        CMAKE_STDIN_VERSION,
                    ),
                    "CMake version supplied via stdin: 4.1.0",
                    "3.20",
                    Some("4.0"),
                    0,
                );
            }
        }
        Err(error) if rejects_name(&error) => {
            use std::io::Write;

            writeln!(
                io::stderr().lock(),
                "The fixture filesystem rejected the non-Unicode directory name; checking only CLI path handling"
            )
            .unwrap();
            for command in ["inspect", "requirements"] {
                let output = forge().arg(command).arg(&path).output().unwrap();
                assert_eq!(output.status.code(), Some(1));
                assert!(output.stdout.is_empty());
                let prefix = format!("forge {command}: cannot inspect directory: ");
                assert!(output.stderr.starts_with(prefix.as_bytes()));
                assert!(output.stderr.is_ascii());
            }
            for separator in [None, Some("--")] {
                let wrapper = doctor_distribution("8.14.3")
                    .args(separator)
                    .arg(&path)
                    .output()
                    .unwrap();
                assert_eq!(wrapper.status.code(), Some(1));
                assert!(wrapper.stdout.is_empty());
                assert!(
                    wrapper
                        .stderr
                        .starts_with(b"forge doctor: cannot inspect directory: ")
                );
                assert!(wrapper.stderr.is_ascii());
                let cmake = doctor_cmake("4.1.0")
                    .args(separator)
                    .arg(&path)
                    .output()
                    .unwrap();
                assert_eq!(cmake.status.code(), Some(1));
                assert!(cmake.stdout.is_empty());
                assert!(
                    cmake
                        .stderr
                        .starts_with(b"forge doctor: cannot inspect directory: ")
                );
                assert!(cmake.stderr.is_ascii());
                let cmake = with_record(
                    doctor_cmake_stdin().args(separator).arg(&path),
                    CMAKE_STDIN_VERSION,
                );
                assert_eq!(cmake.status.code(), Some(1));
                assert!(cmake.stdout.is_empty());
                assert!(
                    cmake
                        .stderr
                        .starts_with(b"forge doctor: cannot inspect directory: ")
                );
                assert!(cmake.stderr.is_ascii());
                let gradle = doctor_gradle("21")
                    .args(separator)
                    .arg(&path)
                    .output()
                    .unwrap();
                assert_eq!(gradle.status.code(), Some(1));
                assert!(gradle.stdout.is_empty());
                assert!(
                    gradle
                        .stderr
                        .starts_with(b"forge doctor: cannot inspect directory: ")
                );
                assert!(gradle.stderr.is_ascii());
                let output = doctor("1.85.0")
                    .args(separator)
                    .arg(&path)
                    .output()
                    .unwrap();
                assert_eq!(output.status.code(), Some(1));
                assert!(output.stdout.is_empty());
                assert!(
                    output
                        .stderr
                        .starts_with(b"forge doctor: cannot inspect directory: ")
                );
                assert!(output.stderr.is_ascii());
                let output =
                    with_record(doctor_stdin().args(separator).arg(&path), b"rustc 1.85.0\n");
                assert_eq!(output.status.code(), Some(1));
                assert!(output.stdout.is_empty());
                assert!(
                    output
                        .stderr
                        .starts_with(b"forge doctor: cannot inspect directory: ")
                );
                assert!(output.stderr.is_ascii());
            }
        }
        Err(error) => panic!("could not create non-Unicode fixture: {error}"),
    }
}

const RUST_MANIFEST: &[u8] =
    b"[package]\nname = 'fixture'\nversion = '9.0.0'\nrust-version = '1.85'";
const DECLARED_RUST: &str =
    "Declared requirements:\n  Rust >= 1.85.0\n    Source: Cargo.toml [package].rust-version";
const NO_RUST: &str = "No explicit Rust requirement in Cargo.toml [package].rust-version.";
const MISSING_MANIFEST: &str = "Cargo.toml is missing; no Rust requirement was read.";

fn assert_requirement_report(output: Output, expected: &str) {
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    assert_eq!(
        output.stdout,
        format!("{expected}\n\nLocal environment has not been evaluated.\n").as_bytes()
    );
}

fn assert_requirement_error(output: Output, expected: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(
        output.stderr,
        format!("forge requirements: {expected}\n").as_bytes()
    );
}

#[test]
fn requirements_default_and_explicit_directory_use_the_same_contract() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("-package")).unwrap();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    fixture.write("-package/Cargo.toml", b"");
    assert_requirement_report(fixture.requirements(), DECLARED_RUST);
    let mut command = forge();
    command.arg("requirements").current_dir(&fixture.0);
    assert_requirement_report(command.output().unwrap(), DECLARED_RUST);
    assert_requirement_report(command.args(["--", "-package"]).output().unwrap(), NO_RUST);
}

#[test]
fn requirements_help_and_invalid_usage_keep_streams_separate() {
    for flag in ["-h", "--help"] {
        let output = forge().args(["requirements", flag]).output().unwrap();
        assert!(output.status.success());
        assert!(output.stderr.is_empty());
        let help = str::from_utf8(&output.stdout).unwrap();
        assert!(help.contains("Usage: forge requirements [DIRECTORY]"));
        assert!(help.contains("forge requirements -- DIRECTORY"));
    }
    for args in [
        &["--private\nargument"][..],
        &["--help", "one"],
        &["one", "two"],
        &["--"],
        &["--", ""],
        &["--", "one", "two"],
        &[""],
    ] {
        let output = forge().arg("requirements").args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(
            output.stderr,
            b"forge requirements: unsupported arguments; see forge requirements --help\n",
        );
    }
}

const INVALID_COMPILER: &str =
    "--rustc-version requires a stable MAJOR.MINOR.PATCH; see forge doctor --help";

fn doctor(version: &str) -> Command {
    let mut command = forge();
    command.args(["doctor", "--rustc-version", version]);
    command
}

fn doctor_stdin() -> Command {
    let mut command = forge();
    command.args(["doctor", "--rustc-version-stdin"]);
    command
}

fn with_record(command: &mut Command, record: &[u8]) -> Output {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Taking and dropping the writer here delivers EOF before waiting for the report.
    child.stdin.take().unwrap().write_all(record).unwrap();
    wait_bounded(child)
}

fn assert_doctor_error(output: Output, code: i32, message: &str) {
    assert_eq!(output.status.code(), Some(code));
    assert!(output.stdout.is_empty(), "{:?}", output.stdout);
    assert_eq!(
        output.stderr,
        format!("forge doctor: {message}\n").as_bytes()
    );
}

fn assert_doctor_comparison(output: Output, supplied: &str, minimum: &str, code: i32) {
    assert_eq!(output.status.code(), Some(code));
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    let result = if code == 0 { "meets" } else { "falls below" };
    assert_eq!(
        output.stdout,
        format!(
            "User-provided Rust compiler version: {supplied}\n\
             Declared Rust minimum: {minimum}\n\
             Source: Cargo.toml [package].rust-version\n\
             Result: the supplied version {result} the declared minimum.\n\
             This check does not establish buildability or full project compatibility.\n"
        )
        .as_bytes()
    );
}

fn assert_doctor_unknown(output: Output, note: &str) {
    assert_eq!(output.status.code(), Some(4));
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    assert_eq!(
        output.stdout,
        format!(
            "User-provided Rust compiler version: 1.85.0\n{note}\n\
             Result: no definitive comparison is possible.\n"
        )
        .as_bytes()
    );
}

#[test]
fn doctor_compares_versions_numerically_and_only_reads_cargo() {
    let fixture = gradle_fixture();
    fixture.write(CMAKE_PATH, b"cmake_minimum_required(VERSION");
    fixture.write(WRAPPER_PATH, b"bad=\\uZZZZ");
    fixture.write(DAEMON_PATH, b"toolchainVersion=not-a-version");
    fixture.write("build.gradle", b"malformed {");
    for (declared, minimum, supplied, code) in [
        ("1.10", "1.10.0", "1.9.0", 3),
        ("1.10", "1.10.0", "1.10.0", 0),
        ("1.10", "1.10.0", "1.10.1", 0),
        ("1.10.2", "1.10.2", "1.10.1", 3),
        ("1", "1.0.0", "1.0.0", 0),
        (
            "18446744073709551615.18446744073709551615.18446744073709551615",
            "18446744073709551615.18446744073709551615.18446744073709551615",
            "18446744073709551615.18446744073709551615.18446744073709551615",
            0,
        ),
    ] {
        fixture.write(
            "Cargo.toml",
            format!("[package]\nrust-version = '{declared}'").as_bytes(),
        );
        let output = doctor(supplied).arg(&fixture.0).output().unwrap();
        assert_doctor_comparison(output, supplied, minimum, code);
    }
}

#[test]
fn doctor_defaults_to_current_directory_and_accepts_delimited_paths() {
    let fixture = Fixture::new();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    fs::create_dir(fixture.0.join("--rustc-version")).unwrap();
    assert_doctor_comparison(
        doctor("1.85.0").current_dir(&fixture.0).output().unwrap(),
        "1.85.0",
        "1.85.0",
        0,
    );
    assert_doctor_unknown(
        doctor("1.85.0")
            .current_dir(&fixture.0)
            .args(["--", "--rustc-version"])
            .output()
            .unwrap(),
        MISSING_MANIFEST,
    );
}

#[test]
fn doctor_help_and_usage_errors_do_not_echo_inputs() {
    for flag in ["-h", "--help"] {
        let output = forge().args(["doctor", flag]).output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        let help = str::from_utf8(&output.stdout).unwrap();
        assert!(help.contains("forge doctor --rustc-version VERSION [DIRECTORY]"));
        assert!(help.contains("forge doctor --rustc-version VERSION -- DIRECTORY"));
        assert!(help.contains("forge doctor --rustc-version-stdin [DIRECTORY]"));
        assert!(help.contains("forge doctor --rustc-version-stdin -- DIRECTORY"));
        assert!(help.contains("forge doctor --gradle-distribution-version VERSION [DIRECTORY]"));
        assert!(help.contains("forge doctor --gradle-distribution-version VERSION -- DIRECTORY"));
        assert!(help.contains("forge doctor --gradle-daemon-jvm-version VERSION [DIRECTORY]"));
        assert!(help.contains("forge doctor --gradle-daemon-jvm-version VERSION -- DIRECTORY"));
        assert!(help.contains("forge doctor --cmake-version VERSION [DIRECTORY]"));
        assert!(help.contains("forge doctor --cmake-version VERSION -- DIRECTORY"));
        assert!(help.contains("forge doctor --cmake-version-stdin [DIRECTORY]"));
        assert!(help.contains("forge doctor --cmake-version-stdin -- DIRECTORY"));
    }
    for args in [&[][..], &["private-directory"], &["--private\nargument"]] {
        assert_doctor_error(
            forge().arg("doctor").args(args).output().unwrap(),
            2,
            "expected --rustc-version VERSION, --rustc-version-stdin, --gradle-distribution-version VERSION, --gradle-daemon-jvm-version VERSION, --cmake-version VERSION, or --cmake-version-stdin; see forge doctor --help",
        );
    }
    assert_doctor_error(
        forge()
            .args(["doctor", "--rustc-version"])
            .output()
            .unwrap(),
        2,
        INVALID_COMPILER,
    );
    for version in [
        "",
        "1.85",
        "1.85.00",
        "1.85.0.0",
        "1.-85.0",
        "+1.85.0",
        " 1.85.0",
        "v1.85.0",
        "1.85.0-nightly",
        "1.85.0+private\nvalue",
        "1.８５.0",
        "18446744073709551616.0.0",
        "1111111111111111111111111111111111111111111111111111111111111.0.0",
    ] {
        assert_doctor_error(doctor(version).output().unwrap(), 2, INVALID_COMPILER);
    }
    for args in [
        &["--help", "private-directory"][..],
        &["--rustc-version", "1.85.0", "--rustc-version", "2.0.0"],
        &["--rustc-version", "1.85.0", "--help"],
        &["--rustc-version", "1.85.0", "--"],
        &["--rustc-version", "1.85.0", ""],
        &["--rustc-version", "1.85.0", "--", ""],
        &["--rustc-version", "1.85.0", "one", "two"],
        &["--rustc-version", "1.85.0", "--", "one", "two"],
    ] {
        assert_doctor_error(
            forge().arg("doctor").args(args).output().unwrap(),
            2,
            "unsupported arguments; see forge doctor --help",
        );
    }
}

#[test]
fn doctor_distinguishes_why_a_comparison_is_unknown() {
    let fixture = Fixture::new();
    let run = || doctor("1.85.0").arg(&fixture.0).output().unwrap();
    assert_doctor_unknown(run(), MISSING_MANIFEST);
    for (manifest, note) in [
        ("[package]\nedition = '2024'", NO_RUST),
        (
            "[workspace]\n[workspace.package]\nrust-version = '1.85'",
            "Cargo.toml is a virtual workspace manifest; no package Rust requirement was read.",
        ),
        (
            "[workspace.package]\nrust-version = '1.85'\n[package]\nrust-version.workspace = true",
            "Cargo.toml [package].rust-version uses workspace inheritance; Forge does not resolve it.",
        ),
        (
            "[package]\nrust-version = '1.85.0+private '",
            "Cargo.toml [package].rust-version uses unsupported version syntax.",
        ),
    ] {
        fixture.write("Cargo.toml", manifest.as_bytes());
        assert_doctor_unknown(run(), note);
    }
    let manifest = fixture.0.join("Cargo.toml");
    fs::remove_file(&manifest).unwrap();
    fs::create_dir(&manifest).unwrap();
    assert_doctor_unknown(run(), "Skipped Cargo.toml: directory.");
}

#[test]
fn doctor_input_failures_are_redacted_and_not_reported_as_unknown() {
    let fixture = Fixture::new();
    let run = || doctor("1.85.0").arg(&fixture.0).output().unwrap();
    assert_doctor_error(
        doctor("1.85.0")
            .arg(fixture.0.join("private-directory"))
            .output()
            .unwrap(),
        1,
        "cannot inspect directory: not found",
    );
    for (manifest, reason) in [
        (&b"[package]\nname = 'private\n"[..], "malformed TOML"),
        (&b"# \xff"[..], "manifest is not UTF-8"),
        (
            &b"[package]\nrust-version = '1.85.0+private'"[..],
            "invalid [package].rust-version declaration",
        ),
        (&vec![b'x'; 1024 * 1024 + 1], "manifest exceeds 1 MiB"),
    ] {
        fixture.write("Cargo.toml", manifest);
        assert_doctor_error(run(), 1, &format!("Cargo.toml: {reason}"));
    }
}

#[cfg(unix)]
#[test]
fn doctor_output_failure_overrides_normal_outcomes() {
    let fixture = Fixture::new();
    let run = |supplied| {
        let (_peer, stdout) = disabled_output();
        doctor(supplied)
            .arg(&fixture.0)
            .stdout(stdout)
            .output()
            .unwrap()
    };
    assert_doctor_error(run("1.85.0"), 1, "cannot write report");
    fixture.write("Cargo.toml", RUST_MANIFEST);
    assert_doctor_error(run("1.84.0"), 1, "cannot write report");
    assert_doctor_error(run("1.85.0"), 1, "cannot write report");
}

#[test]
fn doctor_stdin_compares_stable_versions_with_each_directory_form() {
    use std::ffi::OsStr;

    let fixture = gradle_fixture();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    fixture.write(WRAPPER_PATH, b"bad=\\uZZZZ");
    fixture.write(CMAKE_PATH, b"cmake_minimum_required(VERSION");
    fs::create_dir(fixture.0.join("--rustc-version")).unwrap();
    fixture.write("--rustc-version/Cargo.toml", RUST_MANIFEST);
    for (args, record, supplied, result, code) in [
        (
            &[][..],
            "rustc 1.85.0 (012345678 2026-01-02)\n",
            "1.85.0",
            "meets",
            0,
        ),
        (
            &[fixture.0.as_os_str()][..],
            "rustc 1.84.99\r\n",
            "1.84.99",
            "falls below",
            3,
        ),
        (
            &[OsStr::new("--"), OsStr::new("--rustc-version")][..],
            "rustc 2.0.0",
            "2.0.0",
            "meets",
            0,
        ),
    ] {
        let output = with_record(
            doctor_stdin().current_dir(&fixture.0).args(args),
            record.as_bytes(),
        );
        assert_eq!(output.status.code(), Some(code));
        assert!(output.stderr.is_empty());
        assert_eq!(
            output.stdout,
            format!(
                "Rust compiler version supplied via stdin: {supplied}\n\
                 Declared Rust minimum: 1.85.0\n\
                 Source: Cargo.toml [package].rust-version\n\
                 Result: the supplied version {result} the declared minimum.\n\
                 This check does not establish buildability or full project compatibility.\n"
            )
            .as_bytes()
        );
    }
}

#[test]
fn doctor_stdin_preserves_unknown_and_failed_project_observations() {
    let fixture = Fixture::new();
    let stable = b"rustc 1.85.0\n";
    let nightly = b"rustc 1.99.0-nightly (abcdef123 2026-01-02)\n";
    let run = |record| with_record(doctor_stdin().arg(&fixture.0), record);
    for (manifest, note) in [
        (None, MISSING_MANIFEST),
        (Some("[package]\nedition = '2024'"), NO_RUST),
        (
            Some("[package]\nrust-version.workspace = true"),
            "Cargo.toml [package].rust-version uses workspace inheritance; Forge does not resolve it.",
        ),
        (
            Some("[package]\nrust-version = '1.85.0+private '"),
            "Cargo.toml [package].rust-version uses unsupported version syntax.",
        ),
    ] {
        if let Some(manifest) = manifest {
            fixture.write("Cargo.toml", manifest.as_bytes());
        }
        let output = run(stable);
        assert_eq!(output.status.code(), Some(4));
        assert!(output.stderr.is_empty());
        assert_eq!(output.stdout, format!("Rust compiler version supplied via stdin: 1.85.0\n{note}\nResult: no definitive comparison is possible.\n").as_bytes());
    }
    fixture.write("Cargo.toml", RUST_MANIFEST);
    let output = run(nightly);
    assert_eq!(output.status.code(), Some(4));
    assert!(output.stderr.is_empty());
    assert_eq!(
        output.stdout,
        b"Rust compiler version supplied via stdin uses an unsupported channel: nightly.\n\
        Declared Rust minimum: 1.85.0\nSource: Cargo.toml [package].rust-version\n\
        Result: no definitive comparison is possible.\n"
    );
    fixture.write("Cargo.toml", b"[package]\nname = 'private\n");
    for record in [stable.as_slice(), nightly.as_slice()] {
        assert_doctor_error(run(record), 1, "Cargo.toml: malformed TOML");
    }
}

#[test]
fn doctor_stdin_rejects_bad_input_without_echoing_it_or_opening_the_project() {
    let fixture = Fixture::new();
    let run = |record| {
        with_record(
            doctor_stdin().arg(fixture.0.join("private-directory")),
            record,
        )
    };
    for record in [
        &b""[..],
        &b"rustc 1.85.0\xff"[..],
        &b"rustc 1.85.0\0private"[..],
        &b"rustc 1.85.0\nprivate\n"[..],
        &b"rustc 1.85.0 (private vendor)"[..],
        &b"rustc 1.85.0-nightly private"[..],
        &[b'x'; 140][..],
    ] {
        assert_doctor_error(
            run(record),
            1,
            "malformed Rust compiler version record from stdin",
        );
    }
    assert_doctor_error(
        run(&[b'x'; 141]),
        1,
        "Rust compiler version record from stdin exceeds 140 bytes",
    );
    let stdin = fs::File::create(fixture.0.join("write-only-input")).unwrap();
    assert_doctor_error(
        doctor_stdin()
            .arg(&fixture.0)
            .stdin(stdin)
            .output()
            .unwrap(),
        1,
        "cannot read Rust compiler version from stdin",
    );
    assert_doctor_error(
        run(b"rustc 1.85.0\n"),
        1,
        "cannot inspect directory: not found",
    );
}

#[test]
fn doctor_validates_arguments_and_only_reads_stdin_for_the_stdin_mode() {
    let fixture = Fixture::new();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    fs::create_dir_all(fixture.0.join("gradle/wrapper")).unwrap();
    fixture.write(DAEMON_PATH, DAEMON);
    fixture.write(WRAPPER_PATH, WRAPPER);
    fixture.write("input", b"private input that must not be read");
    let mut input = fs::File::open(fixture.0.join("input")).unwrap();
    let mut run = |args: &[&str]| {
        let mut command = forge();
        command
            .args(args)
            .current_dir(&fixture.0)
            .stdin(input.try_clone().unwrap());
        let output = bounded_output(command);
        assert_eq!(input.stream_position().unwrap(), 0, "{args:?}");
        output
    };
    for args in [
        &["doctor", "--rustc-version-stdin", "--rustc-version-stdin"][..],
        &[
            "doctor",
            "--rustc-version-stdin",
            "--rustc-version",
            "1.85.0",
        ],
        &[
            "doctor",
            "--rustc-version",
            "1.85.0",
            "--rustc-version-stdin",
        ],
        &[
            "doctor",
            "--rustc-version-stdin",
            "--gradle-daemon-jvm-version",
            "21",
        ],
        &[
            "doctor",
            "--rustc-version",
            "1.85.0",
            "--gradle-daemon-jvm-version",
            "21",
        ],
        &[
            "doctor",
            "--gradle-daemon-jvm-version",
            "21",
            "--rustc-version-stdin",
        ],
        &[
            "doctor",
            "--gradle-daemon-jvm-version",
            "21",
            "--rustc-version",
            "1.85.0",
        ],
        &[
            "doctor",
            "--gradle-daemon-jvm-version",
            "21",
            "--gradle-daemon-jvm-version",
            "21",
        ],
        &["doctor", "--rustc-version-stdin", "--help"],
        &["doctor", "--rustc-version-stdin", "--"],
        &["doctor", "--rustc-version-stdin", ""],
        &["doctor", "--rustc-version-stdin", "--", ""],
        &["doctor", "--rustc-version-stdin", "--", "private", "extra"],
        &["doctor", "--rustc-version-stdin", "private", "extra"],
    ] {
        assert_doctor_error(
            run(args),
            2,
            "unsupported arguments; see forge doctor --help",
        );
    }
    for args in [
        &["doctor", "--help"][..],
        &["inspect"],
        &["requirements"],
        &["--help"],
        &["--version"],
    ] {
        assert!(run(args).status.success(), "{args:?}");
    }
    assert_doctor_comparison(
        run(&["doctor", "--rustc-version", "1.85.0"]),
        "1.85.0",
        "1.85.0",
        0,
    );
    assert_gradle_comparison(
        run(&["doctor", "--gradle-daemon-jvm-version", "21"]),
        "21",
        "21",
        0,
    );
    let distribution = ["--gradle-distribution-version", "8.14.3"];
    for other in [
        &distribution[..],
        &["--rustc-version", "1.85.0"],
        &["--rustc-version-stdin"],
        &["--gradle-daemon-jvm-version", "21"],
        &["--cmake-version", "4.1.0"],
    ] {
        for (first, second) in [(&distribution[..], other), (other, &distribution[..])] {
            let args = [&["doctor"][..], first, second].concat();
            assert_doctor_error(
                run(&args),
                2,
                "unsupported arguments; see forge doctor --help",
            );
        }
    }
    assert_doctor_error(
        run(&["doctor", "--gradle-distribution-version", "08.14"]),
        2,
        INVALID_DISTRIBUTION_VERSION,
    );
    assert_distribution_comparison(
        run(&["doctor", distribution[0], distribution[1]]),
        "8.14.3",
        "8.14.3",
        0,
    );
    let cmake = ["--cmake-version", "4.1.0"];
    for other in [
        &cmake[..],
        &["--rustc-version", "1.85.0"],
        &["--rustc-version-stdin"],
        &["--gradle-daemon-jvm-version", "21"],
    ] {
        for (first, second) in [(&cmake[..], other), (other, &cmake[..])] {
            let args = [&["doctor"][..], first, second].concat();
            assert_doctor_error(
                run(&args),
                2,
                "unsupported arguments; see forge doctor --help",
            );
        }
    }
    assert_cmake_comparison(
        run(&["doctor", "--cmake-version", "4.1.0"]),
        "4.1.0",
        "3.20",
        Some("4.0"),
        0,
    );
    for other in [
        &[CMAKE_STDIN_FLAG][..],
        &cmake,
        &["--rustc-version", "1.85.0"],
        &["--rustc-version-stdin"],
        &distribution,
        &["--gradle-daemon-jvm-version", "21"],
    ] {
        for (first, second) in [
            (&[CMAKE_STDIN_FLAG][..], other),
            (other, &[CMAKE_STDIN_FLAG][..]),
        ] {
            let args = [&["doctor"][..], first, second].concat();
            assert_doctor_error(
                run(&args),
                2,
                "unsupported arguments; see forge doctor --help",
            );
        }
    }
    for invalid in [
        &["--"][..],
        &["--private"],
        &[""],
        &["--", ""],
        &["private", "extra"],
        &["--", "private", "extra"],
    ] {
        let args = [&["doctor", CMAKE_STDIN_FLAG][..], invalid].concat();
        assert_doctor_error(
            run(&args),
            2,
            "unsupported arguments; see forge doctor --help",
        );
    }
}

#[cfg(unix)]
#[test]
fn doctor_stdin_output_failure_overrides_normal_outcomes() {
    let fixture = Fixture::new();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    for record in ["rustc 1.85.0\n", "rustc 1.84.0\n", "rustc 1.85.0-beta.1\n"] {
        fixture.write("version", record.as_bytes());
        let (_peer, stdout) = disabled_output();
        let output = doctor_stdin()
            .arg(&fixture.0)
            .stdin(fs::File::open(fixture.0.join("version")).unwrap())
            .stdout(stdout)
            .output()
            .unwrap();
        assert_doctor_error(output, 1, "cannot write report");
    }
}

#[test]
fn requirements_stop_at_the_selected_manifest_without_running_project_code() {
    let fixture = Fixture::new();
    let selected = fixture.0.join("selected");
    fs::create_dir_all(selected.join("nested")).unwrap();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    fixture.write("selected/nested/Cargo.toml", RUST_MANIFEST);
    fixture.write("selected/build.gradle", b"not TOML");
    fixture.write("selected/nested/CMakeLists.txt", b"\0 not a CMake input");
    fixture.write(
        "selected/rust-toolchain.toml",
        b"[toolchain]\nchannel = '1.99.0'",
    );
    let run = || forge().arg("requirements").arg(&selected).output().unwrap();
    assert_requirement_report(run(), MISSING_MANIFEST);

    let contents = concat!(
        "[package]\nname = 'fixture'\nversion = '9.0.0'\nbuild = 'build.rs'\n",
        "workspace = '..'\nrust-version.workspace = true\n",
        "[package.metadata]\nsecret = 'dummy-private-value'\n",
    )
    .as_bytes();
    fixture.write("selected/Cargo.toml", contents);
    fixture.write(
        "selected/build.rs",
        b"fn main() { std::fs::write(\"executed\", b\"executed\").unwrap(); }",
    );
    let entries = || {
        let mut entries: Vec<_> = fs::read_dir(&selected)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        entries
    };
    let before = entries();
    let manifest = selected.join("Cargo.toml");
    let modified = fs::metadata(&manifest).unwrap().modified().unwrap();
    assert_requirement_report(
        run(),
        "Cargo.toml [package].rust-version uses workspace inheritance; Forge does not resolve it.",
    );
    assert_eq!(entries(), before);
    assert_eq!(
        fs::metadata(&manifest).unwrap().modified().unwrap(),
        modified
    );
    assert_eq!(fs::read(manifest).unwrap(), contents);

    fixture.write(
        "selected/Cargo.toml",
        b"[workspace]\nmembers = ['nested']\n[workspace.package]\nrust-version = '9.9'",
    );
    assert_requirement_report(
        run(),
        "Cargo.toml is a virtual workspace manifest; no package Rust requirement was read.",
    );
}

#[test]
fn requirements_report_malformed_and_unsupported_data_without_disclosure() {
    let fixture = Fixture::new();
    for (contents, reason) in [
        (&b"# \xff"[..], "manifest is not UTF-8"),
        (
            b"[package]\nrust-version = '1.85'\nprivate-token = 'malformed",
            "malformed TOML",
        ),
        (
            b"[package]\nrust-version = 'secret\x1b-value'",
            "malformed TOML",
        ),
        (
            b"[package]\nrust-version = 'private-token'",
            "invalid [package].rust-version declaration",
        ),
        (b"package = 'private-token'", "[package] must be a table"),
    ] {
        fixture.write("Cargo.toml", contents);
        assert_requirement_error(fixture.requirements(), &format!("Cargo.toml: {reason}"));
    }
    fixture.write("Cargo.toml", b"[package]\nrust-version = ' ^1.85'");
    assert_requirement_report(
        fixture.requirements(),
        "Cargo.toml [package].rust-version uses unsupported version syntax.",
    );

    let missing = fixture.0.join("private-directory");
    assert_requirement_error(
        forge().arg("requirements").arg(missing).output().unwrap(),
        "cannot inspect directory: not found",
    );
}

#[test]
fn requirements_validate_the_entire_version_before_reporting_unsupported_syntax() {
    let fixture = Fixture::new();
    for text in [" 1.85.. ", "1.85.0+ ", " 1.85.0+dummy_private_value "] {
        let manifest = format!("[package]\nrust-version = \"{text}\"\n");
        fixture.write("Cargo.toml", manifest.as_bytes());
        assert_requirement_error(
            fixture.requirements(),
            "Cargo.toml: invalid [package].rust-version declaration",
        );
    }

    for text in [" 1.85.0+dummy-private-value ", " ^1.85.*"] {
        let manifest = format!("[package]\nrust-version = \"{text}\"\n");
        fixture.write("Cargo.toml", manifest.as_bytes());
        assert_requirement_report(
            fixture.requirements(),
            "Cargo.toml [package].rust-version uses unsupported version syntax.",
        );
    }

    fixture.write("Cargo.toml", RUST_MANIFEST);
    assert_requirement_report(fixture.requirements(), DECLARED_RUST);
}

#[test]
fn requirements_enforce_byte_and_parser_limits() {
    let fixture = Fixture::new();
    let mut contents = RUST_MANIFEST.to_vec();
    contents.extend_from_slice(b"\n#");
    contents.resize(1024 * 1024, b'x');
    fixture.write("Cargo.toml", &contents);
    assert_requirement_report(fixture.requirements(), DECLARED_RUST);
    contents.push(b'x');
    fixture.write("Cargo.toml", &contents);
    assert_requirement_error(fixture.requirements(), "Cargo.toml: manifest exceeds 1 MiB");
    fixture.write(
        "Cargo.toml",
        format!("{}a = 0", "a.".repeat(1_000)).as_bytes(),
    );
    assert_requirement_error(
        fixture.requirements(),
        "Cargo.toml: TOML exceeds the parsing limits",
    );
    assert_doctor_error(
        doctor("1.85.0").arg(&fixture.0).output().unwrap(),
        1,
        "Cargo.toml: TOML exceeds the parsing limits",
    );
}

#[test]
fn requirements_skip_a_directory_named_like_a_manifest() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("Cargo.toml")).unwrap();
    assert_requirement_report(fixture.requirements(), "Skipped Cargo.toml: directory.");
}

#[cfg(unix)]
#[test]
fn requirements_accept_root_aliases_but_skip_manifest_symlinks() {
    use std::os::unix::fs::symlink;

    let fixture = Fixture::new();
    let selected = fixture.0.join("selected");
    let alias = fixture.0.join("alias");
    fs::create_dir(&selected).unwrap();
    fixture.write("selected/Cargo.toml", RUST_MANIFEST);
    symlink(&selected, &alias).unwrap();
    let run = || forge().arg("requirements").arg(&alias).output().unwrap();
    assert_requirement_report(run(), DECLARED_RUST);
    let run_doctor = || doctor("1.85.0").arg(&alias).output().unwrap();
    assert_doctor_comparison(run_doctor(), "1.85.0", "1.85.0", 0);
    fixture.write("outside.toml", RUST_MANIFEST);

    let manifest = selected.join("Cargo.toml");
    fs::remove_file(&manifest).unwrap();
    for name in ["outside.toml", "missing.toml"] {
        symlink(fixture.0.join(name), &manifest).unwrap();
        assert_requirement_report(run(), "Skipped Cargo.toml: symbolic link.");
        assert_doctor_unknown(run_doctor(), "Skipped Cargo.toml: symbolic link.");
        fs::remove_file(&manifest).unwrap();
    }
}

fn bounded_output(mut command: Command) -> Output {
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_bounded(child)
}

fn wait_bounded(mut child: Child) -> Output {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().unwrap().is_some() {
            return child.wait_with_output().unwrap();
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            child.wait().unwrap();
            panic!("Forge did not exit within five seconds");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
#[test]
fn requirements_skip_sockets_and_fifos_without_blocking() {
    use std::os::unix::net::UnixListener;

    let fixture = Fixture::new_in(Path::new("/tmp"));
    let path = fixture.0.join("Cargo.toml");
    let run = || {
        let mut command = forge();
        command.arg("requirements").arg(&fixture.0);
        bounded_output(command)
    };
    let socket = UnixListener::bind(&path).unwrap();
    assert_requirement_report(run(), "Skipped Cargo.toml: unsupported file type.");
    drop(socket);
    fs::remove_file(&path).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    assert_requirement_report(run(), "Skipped Cargo.toml: unsupported file type.");
}

#[cfg(unix)]
#[test]
fn requirements_report_manifest_permissions_without_revealing_paths() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Fixture::new();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    let manifest = fixture.0.join("Cargo.toml");
    fs::set_permissions(&manifest, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&manifest).is_ok() {
        use std::io::Write as _;

        writeln!(
            io::stderr().lock(),
            "Host privileges bypass the Unix permission fixture"
        )
        .unwrap();
        return;
    }
    assert_requirement_error(
        fixture.requirements(),
        "cannot read Cargo.toml: permission denied",
    );
    assert_doctor_error(
        doctor("1.85.0").arg(&fixture.0).output().unwrap(),
        1,
        "cannot read Cargo.toml: permission denied",
    );
    assert_doctor_error(
        with_record(doctor_stdin().arg(&fixture.0), b"rustc 1.85.0-dev\n"),
        1,
        "cannot read Cargo.toml: permission denied",
    );
}

#[cfg(unix)]
#[test]
fn requirements_fail_if_stdout_cannot_be_written() {
    let fixture = Fixture::new();
    let (_peer, stdout) = disabled_output();
    let output = forge()
        .arg("requirements")
        .arg(&fixture.0)
        .stdout(stdout)
        .output()
        .unwrap();
    assert_requirement_error(output, "cannot write report");
}

#[cfg(windows)]
#[test]
fn requirements_skip_native_windows_manifest_links_when_available() {
    use std::io::Write as _;
    use std::os::windows::fs::{symlink_dir, symlink_file};

    let fixture = Fixture::new();
    let selected = fixture.0.join("selected");
    let alias = fixture.0.join("alias");
    fs::create_dir(&selected).unwrap();
    fixture.write("selected/Cargo.toml", RUST_MANIFEST);
    let link_available = |result: io::Result<()>| match result {
        Ok(()) => true,
        Err(error)
            if error.kind() == io::ErrorKind::PermissionDenied
                || error.raw_os_error() == Some(1314) =>
        {
            writeln!(
                io::stderr().lock(),
                "Windows requirements link fixture unavailable: host permission"
            )
            .unwrap();
            false
        }
        Err(error) => panic!("cannot create Windows requirements link fixture: {error}"),
    };

    if link_available(symlink_dir(&selected, &alias)) {
        assert_requirement_report(
            forge().arg("requirements").arg(&alias).output().unwrap(),
            DECLARED_RUST,
        );
    }
    let manifest = selected.join("Cargo.toml");
    fs::remove_file(&manifest).unwrap();
    fixture.write("outside.toml", RUST_MANIFEST);
    for name in ["outside.toml", "missing.toml"] {
        if link_available(symlink_file(fixture.0.join(name), &manifest)) {
            assert_requirement_report(
                forge().arg("requirements").arg(&selected).output().unwrap(),
                "Skipped Cargo.toml: Windows reparse point.",
            );
            fs::remove_file(&manifest).unwrap();
        }
    }
    fs::write(selected.join(CMAKE_PATH), CMAKE_PROJECT).unwrap();
    if alias.is_dir() {
        assert_requirement_report(
            forge().arg("requirements").arg(&alias).output().unwrap(),
            &format!("Declared requirements:\n{DECLARED_CMAKE}"),
        );
    }
    fs::remove_file(selected.join(CMAKE_PATH)).unwrap();
    fixture.write("outside.cmake", CMAKE_PROJECT);
    for name in ["outside.cmake", "missing.cmake"] {
        let path = selected.join(CMAKE_PATH);
        if link_available(symlink_file(fixture.0.join(name), &path)) {
            assert_requirement_error(
                forge().arg("requirements").arg(&selected).output().unwrap(),
                "cannot read CMakeLists.txt: Windows reparse point",
            );
            fs::remove_file(path).unwrap();
        }
    }
}

#[cfg(windows)]
#[test]
fn requirements_report_a_windows_sharing_denial_as_inaccessible() {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = Fixture::new();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    let _locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(fixture.0.join("Cargo.toml"))
        .unwrap();
    let output = fixture.requirements();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        output
            .stderr
            .starts_with(b"forge requirements: cannot read Cargo.toml: ")
    );
}

#[cfg(windows)]
#[test]
fn requirements_report_a_windows_cmake_sharing_denial_as_inaccessible() {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = Fixture::new();
    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    let _locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(fixture.0.join(CMAKE_PATH))
        .unwrap();
    let output = fixture.requirements();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(
        output.stderr == b"forge requirements: cannot read CMakeLists.txt: filesystem error\n"
            || output.stderr
                == b"forge requirements: cannot read CMakeLists.txt: permission denied\n"
    );
}

#[cfg(unix)]
#[test]
fn inspection_returns_status_one_when_output_cannot_be_written() {
    let fixture = Fixture::new();
    let (_stdout_peer, stdout) = disabled_output();
    let output = forge()
        .arg("inspect")
        .arg(&fixture.0)
        .stdout(stdout)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());

    let (_stderr_peer, stderr) = disabled_output();
    let output = forge()
        .args(["inspect", "--unknown"])
        .stderr(stderr)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stderr.is_empty());
}

const WRAPPER_PATH: &str = "gradle/wrapper/gradle-wrapper.properties";
const DAEMON_PATH: &str = "gradle/gradle-daemon-jvm.properties";
const WRAPPER: &[u8] = b"distributionBase=GRADLE_USER_HOME\ndistributionPath=wrapper/dists\ndistributionUrl=https\\://services.gradle.org/distributions/gradle-8.14.3-bin.zip\n";
const DAEMON: &[u8] = b"# Generated daemon properties\ntoolchainVersion=21\ntoolchainVendor=ADOPTIUM\ntoolchainImplementation=VENDOR_SPECIFIC\ntoolchainUrl.LINUX.AARCH64=https\\://user:dummy-secret@mirror.invalid/path\n";
const DECLARED_GRADLE: &str = "  Gradle distribution 8.14.3\n    Source: gradle/wrapper/gradle-wrapper.properties distributionUrl";
const DECLARED_DAEMON: &str = "  Gradle daemon JVM: Java 21\n    Source: gradle/gradle-daemon-jvm.properties toolchainVersion";

fn gradle_fixture() -> Fixture {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.0.join("gradle/wrapper")).unwrap();
    fixture
}

const INVALID_DISTRIBUTION_VERSION: &str = "--gradle-distribution-version requires a bare stable MAJOR.MINOR[.PATCH] (MAJOR.MINOR.PATCH from Gradle 9 onward); see forge doctor --help";

fn doctor_distribution(version: &str) -> Command {
    let mut command = forge();
    command.args(["doctor", "--gradle-distribution-version", version]);
    command
}

fn assert_distribution_comparison(output: Output, expected: &str, declared: &str, code: i32) {
    let result = match code {
        0 => "matches",
        3 => "differs from",
        _ => panic!("expected comparison status, got {code}"),
    };
    assert_eq!(output.status.code(), Some(code));
    assert!(output.stderr.is_empty());
    assert_eq!(
        output.stdout,
        format!(
            "Expected Gradle Wrapper distribution version: {expected}\n\
             Declared Gradle distribution version: {declared}\n\
             Source: {WRAPPER_PATH} distributionUrl\n\
             Result: the declared version {result} the expected version.\n\
             This check compares only the declared pin; it does not verify a Gradle installation or run the wrapper.\n"
        )
        .as_bytes()
    );
}

#[test]
fn doctor_distribution_compares_exact_pins_and_ignores_other_sources() {
    let fixture = gradle_fixture();
    fixture.write("Cargo.toml", b"[broken");
    fixture.write(CMAKE_PATH, b"cmake_minimum_required(");
    fixture.write(DAEMON_PATH, br"toolchainVersion=\uZZZZ");
    fixture.write(
        WRAPPER_PATH,
        b"distributionUrl=https://mirror.invalid/secret\r\n\
          distrib\\\r\n ution\\u0055rl : https\\://services.gradle.org/distributions/gradle-8.14-bin.zip",
    );

    let run = |expected| {
        doctor_distribution(expected)
            .arg(&fixture.0)
            .output()
            .unwrap()
    };
    for (expected, code) in [("8.14", 0), ("8.13", 3), ("8.15", 3), ("8.14.0", 3)] {
        assert_distribution_comparison(run(expected), expected, "8.14", code);
    }

    for (declared, archive, expected, code) in [
        ("8.14.0", "all", "8.14", 3),
        ("9.0.0", "bin", "9.0.0", 0),
        ("9.0.0", "all", "9.0.0", 0),
        (
            "2147483647.2147483647.2147483647",
            "all",
            "2147483647.2147483647.2147483647",
            0,
        ),
    ] {
        fixture.write(
            WRAPPER_PATH,
            format!("distributionUrl=https://services.gradle.org/distributions/gradle-{declared}-{archive}.zip").as_bytes(),
        );
        assert_distribution_comparison(run(expected), expected, declared, code);
    }
}

#[test]
fn doctor_distribution_validates_arguments_before_opening_the_root() {
    let fixture = Fixture::new();
    let missing = fixture.0.join("private-missing-root");
    assert_doctor_error(
        forge()
            .args(["doctor", "--gradle-distribution-version"])
            .output()
            .unwrap(),
        2,
        INVALID_DISTRIBUTION_VERSION,
    );
    for version in [
        "",
        "latest",
        "https://user:secret@mirror.invalid/gradle-8.14-bin.zip",
        "8.14-bin",
        "9.0.0-rc-1",
        " 8.14",
        "8.14 ",
        "+8.14",
        "8.０",
        "8.014",
        "8..14",
        "8.14.0.0",
        "9.0",
        "8.2147483648",
        "2147483647.2147483647.21474836470",
    ] {
        assert_doctor_error(
            doctor_distribution(version).arg(&missing).output().unwrap(),
            2,
            INVALID_DISTRIBUTION_VERSION,
        );
    }
    for extra in [&["extra"][..], &["--", "extra"]] {
        assert_doctor_error(
            doctor_distribution("8.14")
                .arg(&missing)
                .args(extra)
                .output()
                .unwrap(),
            2,
            "unsupported arguments; see forge doctor --help",
        );
    }
    assert_doctor_error(
        doctor_distribution("8.14").arg(missing).output().unwrap(),
        1,
        "cannot inspect directory: not found",
    );
}

#[test]
fn doctor_distribution_accepts_directory_forms_and_explains_unknown_results() {
    let fixture = Fixture::new();
    let project = fixture.0.join("-project");
    fs::create_dir_all(project.join("gradle/wrapper")).unwrap();
    let run = || {
        doctor_distribution("8.14.3")
            .current_dir(&project)
            .output()
            .unwrap()
    };
    let assert_unknown = |note: &str| {
        let output = run();
        assert_eq!(output.status.code(), Some(4));
        assert!(output.stderr.is_empty());
        assert_eq!(
            output.stdout,
            format!(
                "Expected Gradle Wrapper distribution version: 8.14.3\n\
                 {note}\n\
                 Result: no definitive comparison is possible.\n"
            )
            .as_bytes()
        );
    };
    assert_unknown(&format!(
        "{WRAPPER_PATH} is missing; no distributionUrl declaration was read."
    ));

    let path = project.join(WRAPPER_PATH);
    fs::write(&path, b"distributionBase=GRADLE_USER_HOME").unwrap();
    assert_unknown(&format!(
        "No distributionUrl declaration in {WRAPPER_PATH}."
    ));
    for url in [
        "https://user:secret@mirror.invalid/gradle-8.14.3-bin.zip",
        "https://services.gradle.org/distributions/gradle-9.0-bin.zip",
        "https://services.gradle.org/distributions/gradle-9.0.0-rc-1-all.zip",
    ] {
        fs::write(&path, format!("distributionUrl={url}")).unwrap();
        assert_unknown(&format!(
            "{WRAPPER_PATH} distributionUrl is an unsupported distribution declaration."
        ));
    }
    fs::write(&path, WRAPPER).unwrap();
    assert_distribution_comparison(run(), "8.14.3", "8.14.3", 0);
    assert_distribution_comparison(
        doctor_distribution("8.14.3")
            .args(["--", "-project"])
            .current_dir(&fixture.0)
            .output()
            .unwrap(),
        "8.14.3",
        "8.14.3",
        0,
    );
}

#[test]
fn doctor_distribution_reports_malformed_properties_without_disclosure() {
    let fixture = gradle_fixture();
    for (contents, reason) in [
        (b"distributionUrl=".as_slice(), "invalid distributionUrl declaration"),
        (b"distributionUrl=https://services.gradle.org/distributions/gradle-private-version-bin.zip", "invalid distributionUrl declaration"),
        (b"distributionUrl=https://services.gradle.org/distributions/gradle-8.2147483648-bin.zip", "invalid distributionUrl declaration"),
        (b"distributionUrl=https://services.gradle.org/distributions/gradle-8.14-bin.zip\nprivate=\\uZZZZ", "malformed Java properties escape"),
        (b"\\\n# private\n", "ambiguous Java properties continuation"),
    ] {
        fixture.write(WRAPPER_PATH, contents);
        assert_doctor_error(
            doctor_distribution("8.14").arg(&fixture.0).output().unwrap(),
            1,
            &format!("{WRAPPER_PATH}: {reason}"),
        );
    }
}

#[cfg(unix)]
#[test]
fn doctor_distribution_output_failure_overrides_normal_outcomes() {
    let fixture = gradle_fixture();
    let run = |version| {
        let (_peer, stdout) = disabled_output();
        doctor_distribution(version)
            .arg(&fixture.0)
            .stdout(stdout)
            .output()
            .unwrap()
    };
    assert_doctor_error(run("8.14.3"), 1, "cannot write report");
    fixture.write(WRAPPER_PATH, WRAPPER);
    assert_doctor_error(run("8.14"), 1, "cannot write report");
    assert_doctor_error(run("8.14.3"), 1, "cannot write report");
}

const INVALID_JAVA_VERSION: &str = "--gradle-daemon-jvm-version requires a bare decimal Java language version in 1..=2147483647; see forge doctor --help";

fn doctor_gradle(version: &str) -> Command {
    let mut command = forge();
    command.args(["doctor", "--gradle-daemon-jvm-version", version]);
    command
}

fn assert_gradle_comparison(output: Output, supplied: &str, declared: &str, code: i32) {
    assert_eq!(output.status.code(), Some(code));
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    let result = if code == 0 { "matches" } else { "differs from" };
    assert_eq!(
        output.stdout,
        format!(
            "User-provided Java language version: {supplied}\n\
             Declared Gradle daemon JVM language version: {declared}\n\
             Source: {DAEMON_PATH} toolchainVersion\n\
             Result: the supplied version {result} the declared language version.\n\
             This check compares only the declared field, not installed Java or other daemon criteria.\n"
        )
        .as_bytes()
    );
}

#[test]
fn doctor_gradle_compares_only_the_effective_daemon_language_version() {
    let fixture = gradle_fixture();
    fixture.write("Cargo.toml", b"private malformed TOML [");
    fixture.write(WRAPPER_PATH, br"distributionUrl=\uZZZZ");
    fixture.write(CMAKE_PATH, b"cmake_minimum_required(");
    fixture.write("build.gradle", b"invalid Gradle script");
    fixture.write(
        DAEMON_PATH,
        b"toolchainVersion=21\r\ntoolchain\\u0056ersion : \\u0031\\\r\n  7\r\n\
          toolchainVendor=private-vendor\r\n",
    );
    for (supplied, status) in [("17", 0), ("16", 3), ("21", 3)] {
        let output = doctor_gradle(supplied).arg(&fixture.0).output().unwrap();
        assert_gradle_comparison(output, supplied, "17", status);
    }
    for version in ["1", "2147483647"] {
        fixture.write(
            DAEMON_PATH,
            format!("toolchainVersion={version}").as_bytes(),
        );
        let output = doctor_gradle(version).arg(&fixture.0).output().unwrap();
        assert_gradle_comparison(output, version, version, 0);
    }
}

#[test]
fn doctor_gradle_accepts_directory_forms_and_does_not_search_parents() {
    let fixture = gradle_fixture();
    let nested = fixture.0.join("-projet-é");
    fs::create_dir(&nested).unwrap();
    fixture.write(DAEMON_PATH, b"toolchainVersion=17");
    let output = doctor_gradle("21").current_dir(&nested).output().unwrap();
    assert_eq!(output.status.code(), Some(4));
    assert!(output.stderr.is_empty());
    assert!(
        output
            .stdout
            .ends_with(b"Result: no definitive comparison is possible.\n")
    );

    fs::create_dir(nested.join("gradle")).unwrap();
    fs::write(nested.join(DAEMON_PATH), DAEMON).unwrap();
    assert_gradle_comparison(
        doctor_gradle("21").current_dir(&nested).output().unwrap(),
        "21",
        "21",
        0,
    );
    assert_gradle_comparison(
        doctor_gradle("21")
            .args(["--", "-projet-é"])
            .current_dir(&fixture.0)
            .output()
            .unwrap(),
        "21",
        "21",
        0,
    );
    for args in [
        &["-projet-é"][..],
        &["--"],
        &["private-directory", "extra"],
        &["--", "private-directory", "extra"],
    ] {
        assert_doctor_error(
            doctor_gradle("21")
                .args(args)
                .current_dir(&fixture.0)
                .output()
                .unwrap(),
            2,
            "unsupported arguments; see forge doctor --help",
        );
    }
}

#[test]
fn doctor_gradle_rejects_noncanonical_or_out_of_range_arguments_without_echoing_them() {
    assert_doctor_error(
        forge()
            .args(["doctor", "--gradle-daemon-jvm-version"])
            .output()
            .unwrap(),
        2,
        INVALID_JAVA_VERSION,
    );
    for version in [
        "",
        "0",
        "017",
        "+17",
        "-17",
        " 17",
        "17 ",
        "17\t",
        "17.0.1",
        "1.8.0_442",
        "17-private\nversion",
        "17+8",
        "１７",
        "2147483648",
        "10000000000",
    ] {
        assert_doctor_error(
            doctor_gradle(version).output().unwrap(),
            2,
            INVALID_JAVA_VERSION,
        );
    }
}

#[test]
fn doctor_gradle_explains_why_no_comparison_is_possible() {
    let fixture = gradle_fixture();
    for (contents, note) in [
        (
            None,
            format!("{DAEMON_PATH} is missing; no toolchainVersion declaration was read."),
        ),
        (
            Some("toolchainVendor=private"),
            format!("No toolchainVersion declaration in {DAEMON_PATH}."),
        ),
        (
            Some("toolchainVersion=17.0.1+8-private"),
            format!("{DAEMON_PATH} toolchainVersion uses unsupported JVM version syntax."),
        ),
    ] {
        if let Some(contents) = contents {
            fixture.write(DAEMON_PATH, contents.as_bytes());
        }
        let output = doctor_gradle("17").arg(&fixture.0).output().unwrap();
        assert_eq!(output.status.code(), Some(4));
        assert!(output.stderr.is_empty());
        assert_eq!(
            output.stdout,
            format!("User-provided Java language version: 17\n{note}\nResult: no definitive comparison is possible.\n").as_bytes(),
        );
    }
}

#[test]
fn doctor_gradle_reports_redacted_input_and_resource_failures() {
    let fixture = gradle_fixture();
    let run = || doctor_gradle("17").arg(&fixture.0).output().unwrap();
    for (contents, reason) in [
        (
            &b"toolchainVersion=private-version"[..],
            "invalid toolchainVersion declaration",
        ),
        (
            b"toolchainVersion=2147483648",
            "invalid toolchainVersion declaration",
        ),
        (
            b"toolchainVersion=17\nunrelated=private\\uZZZZ",
            "malformed Java properties escape",
        ),
    ] {
        fixture.write(DAEMON_PATH, contents);
        assert_doctor_error(run(), 1, &format!("{DAEMON_PATH}: {reason}"));
    }

    let mut contents = b"toolchainVersion=17\n#".to_vec();
    contents.resize(1024 * 1024, b'x');
    fixture.write(DAEMON_PATH, &contents);
    assert_gradle_comparison(run(), "17", "17", 0);
    contents.push(b'x');
    fixture.write(DAEMON_PATH, &contents);
    assert_doctor_error(
        run(),
        1,
        &format!("{DAEMON_PATH}: properties file exceeds 1 MiB"),
    );

    fs::remove_file(fixture.0.join(DAEMON_PATH)).unwrap();
    fs::create_dir(fixture.0.join(DAEMON_PATH)).unwrap();
    assert_doctor_error(run(), 1, &format!("cannot read {DAEMON_PATH}: directory"));
    let fixture = Fixture::new();
    fixture.write("gradle", b"not a directory");
    let output = doctor_gradle("17").arg(&fixture.0).output().unwrap();
    assert_doctor_error(
        output,
        1,
        &format!(
            "cannot read {DAEMON_PATH}: parent is not a traversable directory (unsupported file type)"
        ),
    );
}

#[cfg(unix)]
#[test]
fn doctor_gradle_rejects_links_and_unreadable_files_beneath_the_root() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let outside = gradle_fixture();
    outside.write(DAEMON_PATH, DAEMON);
    let fixture = Fixture::new();
    let run = || doctor_gradle("21").arg(&fixture.0).output().unwrap();
    let alias = fixture.0.join("alias");
    symlink(&outside.0, &alias).unwrap();
    assert_gradle_comparison(
        doctor_gradle("21").arg(alias).output().unwrap(),
        "21",
        "21",
        0,
    );

    let gradle = fixture.0.join("gradle");
    symlink(outside.0.join("gradle"), &gradle).unwrap();
    assert_doctor_error(
        run(),
        1,
        &format!(
            "cannot read {DAEMON_PATH}: parent is not a traversable directory (symbolic link)"
        ),
    );
    fs::remove_file(&gradle).unwrap();
    fs::create_dir(&gradle).unwrap();
    let path = fixture.0.join(DAEMON_PATH);
    symlink(outside.0.join(DAEMON_PATH), &path).unwrap();
    assert_doctor_error(
        run(),
        1,
        &format!("cannot read {DAEMON_PATH}: symbolic link"),
    );
    fs::remove_file(&path).unwrap();
    fixture.write(DAEMON_PATH, DAEMON);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&path).is_err() {
        assert_doctor_error(
            run(),
            1,
            &format!("cannot read {DAEMON_PATH}: permission denied"),
        );
    }
}

#[cfg(unix)]
#[test]
fn doctor_gradle_output_failure_overrides_normal_outcomes() {
    let fixture = gradle_fixture();
    let run = |version| {
        let (_peer, stdout) = disabled_output();
        doctor_gradle(version)
            .arg(&fixture.0)
            .stdout(stdout)
            .output()
            .unwrap()
    };
    assert_doctor_error(run("21"), 1, "cannot write report");
    fixture.write(DAEMON_PATH, DAEMON);
    assert_doctor_error(run("17"), 1, "cannot write report");
    assert_doctor_error(run("21"), 1, "cannot write report");
}

fn assert_partial_requirements(output: Output, report: &str, errors: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        output.stdout,
        format!("{report}\n\nLocal environment has not been evaluated.\n").as_bytes()
    );
    assert_eq!(output.stderr, errors.as_bytes());
}

#[test]
fn requirements_report_gradle_only_and_mixed_projects_in_fixed_order() {
    let fixture = gradle_fixture();
    fixture.write(DAEMON_PATH, DAEMON);
    fixture.write(WRAPPER_PATH, WRAPPER);
    fixture.write("gradle/wrapper/gradle-wrapper.jar", b"do not open");
    let paths = [
        DAEMON_PATH,
        WRAPPER_PATH,
        "gradle/wrapper/gradle-wrapper.jar",
    ];
    let modified = paths.map(|path| {
        fs::metadata(fixture.0.join(path))
            .unwrap()
            .modified()
            .unwrap()
    });

    // Nested requirements do not add markers to the metadata-only command.
    assert_inspection(fixture.inspect(), NO_ECOSYSTEM);
    assert_requirement_report(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_GRADLE}\n{DECLARED_DAEMON}"),
    );
    fixture.write("Cargo.toml", RUST_MANIFEST);
    assert_requirement_report(
        fixture.requirements(),
        &format!("{DECLARED_RUST}\n{DECLARED_GRADLE}\n{DECLARED_DAEMON}"),
    );
    for (index, contents) in [DAEMON, WRAPPER, b"do not open"].into_iter().enumerate() {
        let path = fixture.0.join(paths[index]);
        assert_eq!(
            fs::metadata(&path).unwrap().modified().unwrap(),
            modified[index]
        );
        assert_eq!(fs::read(path).unwrap(), contents);
    }
}

#[test]
fn requirements_only_use_fixed_gradle_paths_and_distinguish_absences() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.0.join("nested/gradle/wrapper")).unwrap();
    fixture.write("nested/gradle/wrapper/gradle-wrapper.properties", WRAPPER);
    fixture.write("nested/gradle/gradle-daemon-jvm.properties", DAEMON);
    fixture.write("gradle-wrapper.properties", WRAPPER);
    fixture.write("gradle-daemon-jvm.properties", DAEMON);
    assert_requirement_report(fixture.requirements(), MISSING_MANIFEST);
    fs::create_dir(fixture.0.join("gradle")).unwrap();
    assert_requirement_report(fixture.requirements(), MISSING_MANIFEST);
    fixture.write(DAEMON_PATH, b"toolchainVendor=ADOPTIUM");
    fs::create_dir(fixture.0.join("gradle/wrapper")).unwrap();
    fixture.write(WRAPPER_PATH, b"# no URL");
    assert_requirement_report(
        fixture.requirements(),
        &format!(
            "No distributionUrl declaration in {WRAPPER_PATH}.\nNo toolchainVersion declaration in {DAEMON_PATH}."
        ),
    );
}

#[test]
fn requirements_decode_effective_keys_and_report_unsupported_forms_without_disclosure() {
    let fixture = gradle_fixture();
    fixture.write(
        WRAPPER_PATH,
        b"distributionUrl=https://custom.invalid/dummy-secret\r\n\t! ignored\\\rdistribu\\\r\n tion\\u0055rl : https\\://services.gradle.org/distributions/gradle-8.14.\\u0033-bin.zip",
    );
    fixture.write(
        DAEMON_PATH,
        b"toolchainVersion=17\ntoolchain\\Version=2\\\r 1",
    );
    assert_requirement_report(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_GRADLE}\n{DECLARED_DAEMON}"),
    );

    fixture.write(
        WRAPPER_PATH,
        b"distributionUrl=https://user:dummy-secret@mirror.invalid/gradle-9.0.0-bin.zip",
    );
    fixture.write(DAEMON_PATH, b"toolchainVersion=21.0.2+13-LTS");
    assert_requirement_report(
        fixture.requirements(),
        &format!(
            "{WRAPPER_PATH} distributionUrl is an unsupported distribution declaration.\n{DAEMON_PATH} toolchainVersion uses unsupported JVM version syntax."
        ),
    );
}

#[test]
fn requirements_keep_successful_sources_on_independent_failures() {
    let fixture = gradle_fixture();
    fixture.write("Cargo.toml", b"private-data = 'broken");
    fixture.write(WRAPPER_PATH, b"distributionUrl=https://services.gradle.org/distributions/gradle-8.14.3-bin.zip\nprivate-data=\\uXX00");
    fixture.write(DAEMON_PATH, DAEMON);
    assert_partial_requirements(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_DAEMON}"),
        &format!(
            "forge requirements: Cargo.toml: malformed TOML\nforge requirements: {WRAPPER_PATH}: malformed Java properties escape\n"
        ),
    );

    fixture.write("Cargo.toml", RUST_MANIFEST);
    fixture.write(WRAPPER_PATH, WRAPPER);
    fixture.write(DAEMON_PATH, b"toolchainVersion=dummy-secret");
    assert_partial_requirements(
        fixture.requirements(),
        &format!("{DECLARED_RUST}\n{DECLARED_GRADLE}"),
        &format!("forge requirements: {DAEMON_PATH}: invalid toolchainVersion declaration\n"),
    );

    fixture.write(DAEMON_PATH, DAEMON);
    fixture.write(
        WRAPPER_PATH,
        b"distributionUrl=https://services.gradle.org/distributions/gradle-dummy-secret-bin.zip",
    );
    assert_partial_requirements(
        fixture.requirements(),
        &format!("{DECLARED_RUST}\n{DECLARED_DAEMON}"),
        &format!("forge requirements: {WRAPPER_PATH}: invalid distributionUrl declaration\n"),
    );
}

#[test]
fn requirements_do_not_report_a_declaration_inside_an_ambiguous_continuation() {
    let fixture = gradle_fixture();
    fixture.write(DAEMON_PATH, DAEMON);
    fixture.write(
        WRAPPER_PATH,
        b"\\\n# may be property text\\\ndistributionUrl=https://services.gradle.org/distributions/gradle-8.14.3-bin.zip\n",
    );
    assert_partial_requirements(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_DAEMON}"),
        &format!("forge requirements: {WRAPPER_PATH}: ambiguous Java properties continuation\n"),
    );
}

#[test]
fn requirements_enforce_each_gradle_files_size_limit() {
    let fixture = gradle_fixture();
    let run_wrapper = || {
        doctor_distribution("8.14.3")
            .arg(&fixture.0)
            .output()
            .unwrap()
    };
    let mut wrapper = WRAPPER.to_vec();
    wrapper.push(b'#');
    wrapper.resize(1024 * 1024, b'x');
    let mut daemon = DAEMON.to_vec();
    daemon.push(b'#');
    daemon.resize(1024 * 1024, b'x');
    fixture.write(WRAPPER_PATH, &wrapper);
    fixture.write(DAEMON_PATH, &daemon);
    assert_distribution_comparison(run_wrapper(), "8.14.3", "8.14.3", 0);
    assert_requirement_report(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_GRADLE}\n{DECLARED_DAEMON}"),
    );

    wrapper.push(b'x');
    fixture.write(WRAPPER_PATH, &wrapper);
    assert_doctor_error(
        run_wrapper(),
        1,
        &format!("{WRAPPER_PATH}: properties file exceeds 1 MiB"),
    );
    assert_partial_requirements(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_DAEMON}"),
        &format!("forge requirements: {WRAPPER_PATH}: properties file exceeds 1 MiB\n"),
    );
    daemon.push(b'x');
    fixture.write(DAEMON_PATH, &daemon);
    let output = fixture.requirements();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(output.stderr, format!("forge requirements: {WRAPPER_PATH}: properties file exceeds 1 MiB\nforge requirements: {DAEMON_PATH}: properties file exceeds 1 MiB\n").as_bytes());
}

#[test]
fn requirements_reject_non_directory_parents_and_directory_final_entries() {
    let fixture = Fixture::new();
    let run_wrapper = || {
        doctor_distribution("8.14.3")
            .arg(&fixture.0)
            .output()
            .unwrap()
    };
    fixture.write("gradle", b"private path");
    let output = fixture.requirements();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let reason = "parent is not a traversable directory (unsupported file type)";
    assert_eq!(output.stderr, format!("forge requirements: cannot read {WRAPPER_PATH}: {reason}\nforge requirements: cannot read {DAEMON_PATH}: {reason}\n").as_bytes());
    assert_doctor_error(
        run_wrapper(),
        1,
        &format!("cannot read {WRAPPER_PATH}: {reason}"),
    );

    fs::remove_file(fixture.0.join("gradle")).unwrap();
    fs::create_dir(fixture.0.join("gradle")).unwrap();
    fixture.write("gradle/wrapper", b"not a directory");
    assert_doctor_error(
        run_wrapper(),
        1,
        &format!("cannot read {WRAPPER_PATH}: {reason}"),
    );
    fs::remove_file(fixture.0.join("gradle/wrapper")).unwrap();
    fs::create_dir_all(fixture.0.join(WRAPPER_PATH)).unwrap();
    fixture.write(DAEMON_PATH, DAEMON);
    assert_partial_requirements(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_DAEMON}"),
        &format!("forge requirements: cannot read {WRAPPER_PATH}: directory\n"),
    );
    assert_doctor_error(
        run_wrapper(),
        1,
        &format!("cannot read {WRAPPER_PATH}: directory"),
    );
}

#[cfg(unix)]
#[test]
fn requirements_follow_root_aliases_but_not_nested_links() {
    use std::os::unix::fs::symlink;

    let outside = gradle_fixture();
    outside.write(DAEMON_PATH, DAEMON);
    outside.write(WRAPPER_PATH, WRAPPER);

    let fixture = Fixture::new();
    let run_wrapper = || {
        doctor_distribution("8.14.3")
            .arg(&fixture.0)
            .output()
            .unwrap()
    };
    let alias = fixture.0.join("alias");
    symlink(&outside.0, &alias).unwrap();
    assert_requirement_report(
        forge().arg("requirements").arg(&alias).output().unwrap(),
        &format!("Declared requirements:\n{DECLARED_GRADLE}\n{DECLARED_DAEMON}"),
    );
    assert_distribution_comparison(
        doctor_distribution("8.14.3").arg(alias).output().unwrap(),
        "8.14.3",
        "8.14.3",
        0,
    );

    symlink(outside.0.join("gradle"), fixture.0.join("gradle")).unwrap();
    let result = fixture.requirements();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    let reason = "parent is not a traversable directory (symbolic link)";
    assert_eq!(result.stderr, format!("forge requirements: cannot read {WRAPPER_PATH}: {reason}\nforge requirements: cannot read {DAEMON_PATH}: {reason}\n").as_bytes());
    assert_doctor_error(
        run_wrapper(),
        1,
        &format!("cannot read {WRAPPER_PATH}: {reason}"),
    );

    fs::remove_file(fixture.0.join("gradle")).unwrap();
    fs::create_dir(fixture.0.join("gradle")).unwrap();
    symlink(
        outside.0.join("gradle/wrapper"),
        fixture.0.join("gradle/wrapper"),
    )
    .unwrap();
    fixture.write(DAEMON_PATH, DAEMON);
    assert_partial_requirements(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_DAEMON}"),
        &format!("forge requirements: cannot read {WRAPPER_PATH}: {reason}\n"),
    );
    assert_doctor_error(
        run_wrapper(),
        1,
        &format!("cannot read {WRAPPER_PATH}: {reason}"),
    );

    fs::remove_file(fixture.0.join("gradle/wrapper")).unwrap();
    fs::create_dir(fixture.0.join("gradle/wrapper")).unwrap();
    symlink(outside.0.join(WRAPPER_PATH), fixture.0.join(WRAPPER_PATH)).unwrap();
    assert_partial_requirements(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_DAEMON}"),
        &format!("forge requirements: cannot read {WRAPPER_PATH}: symbolic link\n"),
    );
    assert_doctor_error(
        run_wrapper(),
        1,
        &format!("cannot read {WRAPPER_PATH}: symbolic link"),
    );
}

#[cfg(unix)]
#[test]
fn requirements_refuse_nested_fifo_and_denied_file_without_losing_cargo() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = gradle_fixture();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    let path = fixture.0.join(WRAPPER_PATH);
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    let mut command = forge();
    command.arg("requirements").arg(&fixture.0);
    assert_partial_requirements(
        bounded_output(command),
        DECLARED_RUST,
        &format!("forge requirements: cannot read {WRAPPER_PATH}: unsupported file type\n"),
    );
    let mut command = doctor_distribution("8.14.3");
    command.arg(&fixture.0);
    assert_doctor_error(
        bounded_output(command),
        1,
        &format!("cannot read {WRAPPER_PATH}: unsupported file type"),
    );
    fs::remove_file(&path).unwrap();
    fixture.write(WRAPPER_PATH, WRAPPER);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&path).is_err() {
        assert_partial_requirements(
            fixture.requirements(),
            DECLARED_RUST,
            &format!("forge requirements: cannot read {WRAPPER_PATH}: permission denied\n"),
        );
        assert_doctor_error(
            doctor_distribution("8.14.3")
                .arg(&fixture.0)
                .output()
                .unwrap(),
            1,
            &format!("cannot read {WRAPPER_PATH}: permission denied"),
        );
    }
}

#[cfg(windows)]
#[test]
fn requirements_reject_nested_windows_junctions() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("outside")).unwrap();
    fixture.write("outside/gradle-daemon-jvm.properties", DAEMON);
    // Directory junctions in an NTFS fixture do not require symlink privilege.
    // Only fixed literals go through cmd; the fixture path is the working directory.
    let junction = Command::new("cmd")
        .args(["/D", "/C", "mklink", "/J", "gradle", "outside"])
        .current_dir(&fixture.0)
        .output()
        .unwrap();
    assert!(
        junction.status.success(),
        "could not create the junction fixture"
    );
    let output = fixture.requirements();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let reason = "parent is not a traversable directory (Windows reparse point)";
    assert_eq!(output.stderr, format!("forge requirements: cannot read {WRAPPER_PATH}: {reason}\nforge requirements: cannot read {DAEMON_PATH}: {reason}\n").as_bytes());
    let output = doctor_gradle("21").arg(&fixture.0).output().unwrap();
    assert_doctor_error(output, 1, &format!("cannot read {DAEMON_PATH}: {reason}"));
    let run_wrapper = || {
        doctor_distribution("8.14.3")
            .arg(&fixture.0)
            .output()
            .unwrap()
    };
    assert_doctor_error(
        run_wrapper(),
        1,
        &format!("cannot read {WRAPPER_PATH}: {reason}"),
    );

    fs::remove_dir(fixture.0.join("gradle")).unwrap();
    let wrapper = fixture.0.join("gradle/wrapper");
    fs::create_dir_all(&wrapper).unwrap();
    let junction = Command::new("cmd")
        .args([
            "/D",
            "/C",
            "mklink",
            "/J",
            "gradle-wrapper.properties",
            r"..\..\outside",
        ])
        .current_dir(wrapper)
        .output()
        .unwrap();
    assert!(
        junction.status.success(),
        "could not create the wrapper junction fixture"
    );
    assert_doctor_error(
        run_wrapper(),
        1,
        &format!("cannot read {WRAPPER_PATH}: Windows reparse point"),
    );

    let junction = Command::new("cmd")
        .args([
            "/D",
            "/C",
            "mklink",
            "/J",
            "gradle-daemon-jvm.properties",
            r"..\outside",
        ])
        .current_dir(fixture.0.join("gradle"))
        .output()
        .unwrap();
    assert!(
        junction.status.success(),
        "could not create the final-component junction fixture"
    );
    let output = doctor_gradle("21").arg(&fixture.0).output().unwrap();
    assert_doctor_error(
        output,
        1,
        &format!("cannot read {DAEMON_PATH}: Windows reparse point"),
    );

    let junction = Command::new("cmd")
        .args(["/D", "/C", "mklink", "/J", CMAKE_PATH, "outside"])
        .current_dir(&fixture.0)
        .output()
        .unwrap();
    assert!(
        junction.status.success(),
        "could not create the CMake junction fixture"
    );
    assert_doctor_error(
        doctor_cmake("3.20").arg(&fixture.0).output().unwrap(),
        1,
        "cannot read CMakeLists.txt: Windows reparse point",
    );
}

#[cfg(windows)]
#[test]
fn requirements_keep_daemon_declaration_when_a_windows_wrapper_open_is_denied() {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = gradle_fixture();
    fixture.write(WRAPPER_PATH, WRAPPER);
    fixture.write(DAEMON_PATH, DAEMON);
    let _locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(fixture.0.join(WRAPPER_PATH))
        .unwrap();
    let output = fixture.requirements();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, format!("Declared requirements:\n{DECLARED_DAEMON}\n\nLocal environment has not been evaluated.\n").as_bytes());
    assert!(
        output
            .stderr
            .starts_with(format!("forge requirements: cannot read {WRAPPER_PATH}: ").as_bytes())
    );
    assert!(output.stderr.is_ascii());
}

const CMAKE_PATH: &str = "CMakeLists.txt";
const CMAKE_PROJECT: &[u8] = b"#[=[ cmake_minimum_required(VERSION 99.0) ]=]\n\
cmake_minimum_required(VERSION \"3.20...4.0\")\n\
project(Fixture LANGUAGES C CXX)\n\
set(CMAKE_CXX_STANDARD 23)\n\
include(private.cmake)\n\
add_subdirectory(nested)\n";
const DECLARED_CMAKE: &str = "  CMake >= 3.20\n    Source: CMakeLists.txt cmake_minimum_required(VERSION)\n    Declared policy compatibility version: 4.0";
const UNSUPPORTED_CMAKE: &str = "No supported leading static cmake_minimum_required(VERSION) declaration recognized in CMakeLists.txt.";

#[test]
fn requirements_read_only_the_selected_cmake_lists() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("nested")).unwrap();
    let files = [
        CMAKE_PATH,
        "private.cmake",
        "nested/CMakeLists.txt",
        "CMakeCache.txt",
        "CMakePresets.json",
        "toolchain.cmake",
    ];
    for file in files.into_iter().skip(1) {
        fixture.write(file, b"\0 malformed if treated as CMake");
    }
    assert_requirement_report(fixture.requirements(), MISSING_MANIFEST);
    fixture.write(CMAKE_PATH, b"");
    assert_requirement_report(fixture.requirements(), "No declaration in CMakeLists.txt.");
    fixture.write(
        CMAKE_PATH,
        b"include(private.cmake)\ncmake_minimum_required(VERSION 3.20)",
    );
    assert_requirement_report(fixture.requirements(), UNSUPPORTED_CMAKE);

    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    let modified = files.map(|file| {
        fs::metadata(fixture.0.join(file))
            .unwrap()
            .modified()
            .unwrap()
    });
    assert_inspection(
        fixture.inspect(),
        "Detected candidate ecosystems:\n  C/C++ / CMake:\n    - CMakeLists.txt\n",
    );
    assert_requirement_report(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_CMAKE}"),
    );
    for (index, file) in files.into_iter().enumerate() {
        let path = fixture.0.join(file);
        let expected = if file == CMAKE_PATH {
            CMAKE_PROJECT
        } else {
            b"\0 malformed if treated as CMake"
        };
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert_eq!(
            fs::metadata(path).unwrap().modified().unwrap(),
            modified[index]
        );
    }
}

#[test]
fn requirements_keep_cmake_and_other_sources_independent() {
    let fixture = gradle_fixture();
    fixture.write("Cargo.toml", RUST_MANIFEST);
    fixture.write(WRAPPER_PATH, WRAPPER);
    fixture.write(DAEMON_PATH, DAEMON);
    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    let other = format!("{DECLARED_RUST}\n{DECLARED_GRADLE}\n{DECLARED_DAEMON}");
    assert_requirement_report(
        fixture.requirements(),
        &format!("{other}\n{DECLARED_CMAKE}"),
    );

    fixture.write(
        CMAKE_PATH,
        b"cmake_minimum_required(VERSION $ENV{PRIVATE_VALUE})",
    );
    assert_requirement_report(
        fixture.requirements(),
        &format!("{other}\n\n{UNSUPPORTED_CMAKE}"),
    );

    fixture.write(
        CMAKE_PATH,
        b"cmake_minimum_required(VERSION 3.20private-value)",
    );
    assert_partial_requirements(
        fixture.requirements(),
        &other,
        "forge requirements: CMakeLists.txt: malformed leading CMake declaration\n",
    );

    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    fixture.write("Cargo.toml", b"[private\n");
    assert_partial_requirements(
        fixture.requirements(),
        &format!("Declared requirements:\n{DECLARED_GRADLE}\n{DECLARED_DAEMON}\n{DECLARED_CMAKE}"),
        "forge requirements: Cargo.toml: malformed TOML\n",
    );
}

#[test]
fn requirements_reject_oversized_cmake_input_and_directory_entries() {
    let fixture = Fixture::new();
    let mut oversized = CMAKE_PROJECT.to_vec();
    oversized.resize(1024 * 1024 + 1, b' ');
    fixture.write(CMAKE_PATH, &oversized);
    assert_requirement_error(fixture.requirements(), "CMakeLists.txt: file exceeds 1 MiB");
    let path = fixture.0.join(CMAKE_PATH);
    fs::remove_file(&path).unwrap();
    fs::create_dir(path).unwrap();
    assert_requirement_error(
        fixture.requirements(),
        "cannot read CMakeLists.txt: directory",
    );
}

#[cfg(unix)]
#[test]
fn requirements_preserve_root_aliases_but_reject_special_and_denied_cmake_files() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;

    let fixture = Fixture::new_in(Path::new("/tmp"));
    let alias_root = Fixture::new();
    let alias = alias_root.0.join("alias");
    symlink(&fixture.0, &alias).unwrap();
    let run = || {
        let mut command = forge();
        command.arg("requirements").arg(&alias);
        bounded_output(command)
    };
    let run_doctor = || {
        let mut command = doctor_cmake("4.1.0");
        command.arg(&alias);
        bounded_output(command)
    };
    let assert_rejected = |reason| {
        let message = format!("cannot read CMakeLists.txt: {reason}");
        assert_requirement_error(run(), &message);
        assert_doctor_error(run_doctor(), 1, &message);
    };
    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    assert_requirement_report(run(), &format!("Declared requirements:\n{DECLARED_CMAKE}"));
    assert_cmake_comparison(run_doctor(), "4.1.0", "3.20", Some("4.0"), 0);

    let path = fixture.0.join(CMAKE_PATH);
    fs::rename(&path, fixture.0.join("outside.cmake")).unwrap();
    for target in ["outside.cmake", "missing.cmake"] {
        symlink(target, &path).unwrap();
        assert_rejected("symbolic link");
        fs::remove_file(&path).unwrap();
    }

    let socket = UnixListener::bind(&path).unwrap();
    assert_rejected("unsupported file type");
    drop(socket);
    fs::remove_file(&path).unwrap();
    assert!(
        Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    assert_rejected("unsupported file type");
    fs::remove_file(&path).unwrap();

    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::File::open(&path).is_err() {
        assert_rejected("permission denied");
    }
}

const INVALID_CMAKE_VERSION: &str =
    "--cmake-version requires a numeric MAJOR.MINOR[.PATCH[.TWEAK]]; see forge doctor --help";
const CMAKE_STDIN_FLAG: &str = "--cmake-version-stdin";
const CMAKE_STDIN_VERSION: &[u8] = b"cmake version 4.1.0";

fn doctor_cmake(version: &str) -> Command {
    let mut command = forge();
    command.args(["doctor", "--cmake-version", version]);
    command
}

fn doctor_cmake_stdin() -> Command {
    let mut command = forge();
    command.args(["doctor", CMAKE_STDIN_FLAG]);
    command
}

fn assert_cmake_comparison(
    output: Output,
    supplied: &str,
    minimum: &str,
    policy: Option<&str>,
    code: i32,
) {
    assert_cmake_report(
        output,
        &format!("User-provided CMake version: {supplied}"),
        minimum,
        policy,
        code,
    );
}

fn assert_cmake_report(
    output: Output,
    supplied_line: &str,
    minimum: &str,
    policy: Option<&str>,
    code: i32,
) {
    assert_eq!(output.status.code(), Some(code));
    assert!(output.stderr.is_empty(), "{:?}", output.stderr);
    let policy = policy.map_or(String::new(), |version| {
        format!("Declared policy compatibility version: {version}\n")
    });
    let result = if code == 0 { "meets" } else { "falls below" };
    assert_eq!(
        output.stdout,
        format!(
            "{supplied_line}\n\
             Declared CMake minimum: {minimum}\n\
             Source: CMakeLists.txt cmake_minimum_required(VERSION)\n\
             {policy}Result: the supplied version {result} the declared minimum.\n\
             This check does not verify installed CMake, effective policies, or buildability.\n"
        )
        .as_bytes()
    );
}

#[test]
fn doctor_cmake_compares_only_the_minimum_and_reads_only_cmake_lists() {
    let fixture = gradle_fixture();
    fixture.write("Cargo.toml", b"[private");
    fixture.write(WRAPPER_PATH, b"unrelated=\\uZZZZ");
    fixture.write(DAEMON_PATH, b"toolchainVersion=private");
    fs::create_dir(fixture.0.join("nested")).unwrap();
    for file in [
        "private.cmake",
        "nested/CMakeLists.txt",
        "CMakeCache.txt",
        "CMakePresets.json",
    ] {
        fixture.write(file, b"\0 invalid if read as CMake");
    }
    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    let run = |version| doctor_cmake(version).arg(&fixture.0).output().unwrap();
    for (supplied, code) in [
        ("3.19.99", 3),
        ("3.20", 0),
        ("3.20.0", 0),
        ("3.20.0.0", 0),
        ("4.0", 0),
        ("4.1.0", 0),
    ] {
        assert_cmake_comparison(run(supplied), supplied, "3.20", Some("4.0"), code);
    }
    let max = "4294967295.4294967295.4294967295.4294967295";
    for (declared, displayed, supplied, code) in [
        ("03.010", "3.10", "3.9", 3),
        ("3.20.1", "3.20.1", "3.20.0.4294967295", 3),
        ("3.20.0.1", "3.20.0.1", "3.20", 3),
        ("3.20.0.1", "3.20.0.1", "3.20.0.2", 0),
        ("3.20.0.0", "3.20.0.0", "3.20", 0),
        (max, max, max, 0),
    ] {
        fixture.write(
            CMAKE_PATH,
            format!("cmake_minimum_required(VERSION {declared})").as_bytes(),
        );
        assert_cmake_comparison(run(supplied), supplied, displayed, None, code);
    }
}

#[test]
fn doctor_cmake_validates_versions_and_directory_arguments_before_observation() {
    let fixture = Fixture::new();
    let missing = fixture.0.join("private-missing-root");
    assert_doctor_error(
        forge()
            .args(["doctor", "--cmake-version"])
            .output()
            .unwrap(),
        2,
        INVALID_CMAKE_VERSION,
    );
    for version in [
        "",
        "3",
        "3.2.1.0.0",
        "3..2",
        "3.2.",
        "03.2",
        "3.02",
        "+3.2",
        "3.-2",
        " 3.2",
        "3.2\t",
        "v3.2",
        "3.2-private\nversion",
        "3.2+private",
        "3.2...4.0",
        "3.4294967296",
        "３.2",
        "4294967295.4294967295.4294967295.42949672950",
    ] {
        assert_doctor_error(
            doctor_cmake(version).arg(&missing).output().unwrap(),
            2,
            INVALID_CMAKE_VERSION,
        );
    }
    for args in [
        &["--"][..],
        &["-projet-é"],
        &[""],
        &["--", ""],
        &["private", "extra"],
        &["--", "private", "extra"],
    ] {
        assert_doctor_error(
            doctor_cmake("3.20").args(args).output().unwrap(),
            2,
            "unsupported arguments; see forge doctor --help",
        );
    }
    assert_doctor_error(
        doctor_cmake("3.20").arg(missing).output().unwrap(),
        1,
        "cannot inspect directory: not found",
    );
}

#[test]
fn doctor_cmake_accepts_directory_forms_and_explains_unknown_results() {
    let fixture = Fixture::new();
    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    let path = fixture.0.join("-projet-é");
    fs::create_dir(&path).unwrap();
    let run = || doctor_cmake("4.1.0").current_dir(&path).output().unwrap();
    for (contents, note) in [
        (
            None,
            "CMakeLists.txt is missing; no cmake_minimum_required(VERSION) declaration was read.",
        ),
        (Some("# no command"), "No declaration in CMakeLists.txt."),
        (
            Some(
                "cmake_minimum_required(VERSION ${PRIVATE})\ncmake_minimum_required(VERSION 3.20)",
            ),
            UNSUPPORTED_CMAKE,
        ),
        (
            Some("project(Private)\ncmake_minimum_required(VERSION 3.20)"),
            UNSUPPORTED_CMAKE,
        ),
    ] {
        if let Some(contents) = contents {
            fs::write(path.join(CMAKE_PATH), contents).unwrap();
        }
        let output = run();
        assert_eq!(output.status.code(), Some(4));
        assert!(output.stderr.is_empty());
        assert_eq!(
            output.stdout,
            format!("User-provided CMake version: 4.1.0\n{note}\nResult: no definitive comparison is possible.\n").as_bytes(),
        );
    }
    fs::write(path.join(CMAKE_PATH), CMAKE_PROJECT).unwrap();
    for output in [
        run(),
        doctor_cmake("4.1.0").arg(&path).output().unwrap(),
        doctor_cmake("4.1.0")
            .args(["--", "-projet-é"])
            .current_dir(&fixture.0)
            .output()
            .unwrap(),
    ] {
        assert_cmake_comparison(output, "4.1.0", "3.20", Some("4.0"), 0);
    }
}

#[test]
fn cmake_nested_arguments_are_unsupported_with_or_without_whitespace() {
    let fixture = Fixture::new();
    let run_explicit = || doctor_cmake("4.1.0").arg(&fixture.0).output().unwrap();
    let run_stdin = || with_record(doctor_cmake_stdin().arg(&fixture.0), CMAKE_STDIN_VERSION);

    fixture.write(
        CMAKE_PATH,
        br#"cmake_minimum_required(VERSION "3.20"FATAL_ERROR)"#,
    );
    let malformed = "CMakeLists.txt: malformed leading CMake declaration";
    assert_requirement_error(fixture.requirements(), malformed);
    assert_doctor_error(run_explicit(), 1, malformed);
    assert_doctor_error(run_stdin(), 1, malformed);

    for first in [
        "cmake_minimum_required(VERSION (3.20))",
        "cmake_minimum_required(VERSION(3.20))",
    ] {
        let contents = format!("{first}\ncmake_minimum_required(VERSION 3.20)\n");
        fixture.write(CMAKE_PATH, contents.as_bytes());

        let requirements = fixture.requirements();
        let explicit = run_explicit();
        let stdin = run_stdin();
        assert_eq!(
            [
                requirements.status.code(),
                explicit.status.code(),
                stdin.status.code()
            ],
            [Some(0), Some(4), Some(4)],
            "{first}",
        );
        assert_requirement_report(requirements, UNSUPPORTED_CMAKE);
        for (output, label) in [
            (explicit, "User-provided CMake version"),
            (stdin, "CMake version supplied via stdin"),
        ] {
            assert!(output.stderr.is_empty());
            assert_eq!(
                output.stdout,
                format!("{label}: 4.1.0\n{UNSUPPORTED_CMAKE}\nResult: no definitive comparison is possible.\n").as_bytes(),
                "{first}",
            );
        }
    }
}

#[test]
fn doctor_cmake_reports_redacted_input_and_resource_failures() {
    let fixture = Fixture::new();
    let run = || doctor_cmake("4.1.0").arg(&fixture.0).output().unwrap();
    for (contents, reason) in [
        (
            &b"cmake_minimum_required(VERSION 4.0...3.20)"[..],
            "malformed leading CMake declaration",
        ),
        (
            b"cmake_minimum_required(VERSION 3.20-private)",
            "malformed leading CMake declaration",
        ),
        (
            b"cmake_minimum_required(VERSION 3.20)\n\0private",
            "expected UTF-8 text without NUL bytes",
        ),
    ] {
        fixture.write(CMAKE_PATH, contents);
        assert_doctor_error(run(), 1, &format!("{CMAKE_PATH}: {reason}"));
    }
    let mut contents = CMAKE_PROJECT.to_vec();
    contents.resize(1024 * 1024, b' ');
    fixture.write(CMAKE_PATH, &contents);
    assert_cmake_comparison(run(), "4.1.0", "3.20", Some("4.0"), 0);
    contents.push(b' ');
    fixture.write(CMAKE_PATH, &contents);
    assert_doctor_error(run(), 1, "CMakeLists.txt: file exceeds 1 MiB");

    let path = fixture.0.join(CMAKE_PATH);
    fs::remove_file(&path).unwrap();
    fs::create_dir(path).unwrap();
    assert_doctor_error(run(), 1, "cannot read CMakeLists.txt: directory");
}

#[cfg(unix)]
#[test]
fn doctor_cmake_output_failure_overrides_normal_outcomes() {
    let fixture = Fixture::new();
    let run = |version| {
        let (_peer, stdout) = disabled_output();
        doctor_cmake(version)
            .arg(&fixture.0)
            .stdout(stdout)
            .output()
            .unwrap()
    };
    assert_doctor_error(run("3.20"), 1, "cannot write report");
    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    assert_doctor_error(run("3.20"), 1, "cannot write report");
    assert_doctor_error(run("3.19.99"), 1, "cannot write report");
}

#[test]
fn doctor_cmake_stdin_compares_only_the_declared_minimum() {
    let fixture = gradle_fixture();
    fixture.write("Cargo.toml", b"[private");
    fixture.write(WRAPPER_PATH, b"unrelated=\\uZZZZ");
    fixture.write(DAEMON_PATH, b"toolchainVersion=private");
    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    let dirname = "-projet-é";
    let project = fixture.0.join(dirname);
    fs::create_dir(&project).unwrap();
    fs::write(project.join(CMAKE_PATH), CMAKE_PROJECT).unwrap();
    for (output, supplied, code) in [
        (
            with_record(
                doctor_cmake_stdin().current_dir(&fixture.0),
                b"cmake version 3.20.0\n",
            ),
            "3.20.0",
            0,
        ),
        (
            with_record(
                doctor_cmake_stdin().arg(&fixture.0),
                b"cmake version 3.19.99\r\n\r\nCMake suite maintained and supported by Kitware (kitware.com/cmake).\r\n",
            ),
            "3.19.99",
            3,
        ),
        (
            with_record(
                doctor_cmake_stdin().current_dir(&fixture.0).args(["--", dirname]),
                CMAKE_STDIN_VERSION,
            ),
            "4.1.0",
            0,
        ),
        (
            with_record(
                doctor_cmake_stdin().arg(&fixture.0),
                b"cmake version 4294967295.4294967295.19999999",
            ),
            "4294967295.4294967295.19999999",
            0,
        ),
    ] {
        assert_cmake_report(
            output,
            &format!("CMake version supplied via stdin: {supplied}"),
            "3.20",
            Some("4.0"),
            code,
        );
    }
}

#[test]
fn doctor_cmake_stdin_distinguishes_unknown_and_failed_project_observations() {
    let fixture = Fixture::new();
    let run = || with_record(doctor_cmake_stdin().arg(&fixture.0), CMAKE_STDIN_VERSION);
    for (contents, note) in [
        (
            None,
            "CMakeLists.txt is missing; no cmake_minimum_required(VERSION) declaration was read.",
        ),
        (Some("# no command"), "No declaration in CMakeLists.txt."),
        (
            Some("cmake_minimum_required(VERSION ${PRIVATE})"),
            UNSUPPORTED_CMAKE,
        ),
    ] {
        if let Some(contents) = contents {
            fixture.write(CMAKE_PATH, contents.as_bytes());
        }
        let output = run();
        assert_eq!(output.status.code(), Some(4));
        assert!(output.stderr.is_empty());
        assert_eq!(
            output.stdout,
            format!("CMake version supplied via stdin: 4.1.0\n{note}\nResult: no definitive comparison is possible.\n").as_bytes()
        );
    }
    fixture.write(CMAKE_PATH, b"cmake_minimum_required(VERSION 3.20-private)");
    assert_doctor_error(
        run(),
        1,
        "CMakeLists.txt: malformed leading CMake declaration",
    );
}

#[test]
fn doctor_cmake_stdin_rejects_bad_input_before_project_io_without_disclosure() {
    let fixture = Fixture::new();
    let missing = fixture.0.join("private-missing-root");
    let run = |record| with_record(doctor_cmake_stdin().arg(&missing), record);
    for record in [
        &b""[..],
        b"cmake version 4.1.0-rc1",
        b"cmake version 4.1.20261226\n",
        b"cmake version 4294967296.1.0",
        b"cmake version 4.1.20000000",
        b"cmake version 4.1.0-private\r\n",
        b"cmake version 4.1.0\0private",
        b"cmake version 4.1.0\xffprivate",
        b"cmake version 4.1.0\n\nCMake suite maintained and supported by Kitware (kitware.com/cmake).\nprivate",
        &[b'x'; 256],
    ] {
        assert_doctor_error(run(record), 1, "malformed CMake version record from stdin");
    }
    assert_doctor_error(
        run(CMAKE_STDIN_VERSION),
        1,
        "cannot inspect directory: not found",
    );

    let input = fs::File::create(fixture.0.join("write-only-input")).unwrap();
    let mut command = doctor_cmake_stdin();
    command.arg(&missing).stdin(input);
    assert_doctor_error(
        bounded_output(command),
        1,
        "cannot read CMake version from stdin",
    );
}

#[test]
fn doctor_stdin_does_not_read_past_either_overflow_probe() {
    let fixture = Fixture::new();
    fixture.write("input", &[b'x'; 1024]);
    for (mut command, position, diagnostic) in [
        (
            doctor_cmake_stdin(),
            257,
            "CMake version record from stdin exceeds 256 bytes",
        ),
        (
            doctor_stdin(),
            141,
            "Rust compiler version record from stdin exceeds 140 bytes",
        ),
    ] {
        let mut input = fs::File::open(fixture.0.join("input")).unwrap();
        command
            .arg(fixture.0.join("private-missing-root"))
            .stdin(input.try_clone().unwrap());
        assert_doctor_error(bounded_output(command), 1, diagnostic);
        assert_eq!(input.stream_position().unwrap(), position);
    }
}

#[cfg(unix)]
#[test]
fn doctor_cmake_stdin_output_failure_overrides_normal_outcomes() {
    let fixture = Fixture::new();
    let run = |record| {
        fixture.write("input", record);
        let (_peer, stdout) = disabled_output();
        let child = doctor_cmake_stdin()
            .arg(&fixture.0)
            .stdin(fs::File::open(fixture.0.join("input")).unwrap())
            .stdout(stdout)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        assert_doctor_error(wait_bounded(child), 1, "cannot write report");
    };
    run(CMAKE_STDIN_VERSION);
    fixture.write(CMAKE_PATH, CMAKE_PROJECT);
    run(CMAKE_STDIN_VERSION);
    run(b"cmake version 3.19.99");
}

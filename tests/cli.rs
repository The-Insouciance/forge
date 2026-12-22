use std::process::{Command, Output};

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

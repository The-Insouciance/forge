mod cargo_requirements;
mod cmake_requirements;
mod cmake_stdin;
mod compiler_stdin;
mod discovery;
mod filesystem;
mod gradle_requirements;
mod properties;
mod requirement_input;
mod requirement_observations;
mod version_stdin;

use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, ErrorKind, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use cargo_requirements::{InterpretationError, RUST_VERSION_SOURCE, Requirement, RustVersion};
use cmake_requirements::{
    Declaration as CMakeDeclaration, Error as CMakeError, MINIMUM_FIELD, Version as CMakeVersion,
};
use compiler_stdin::CompilerVersion;
use discovery::{Ecosystem, EcosystemObservation, Observation};
use filesystem::SkipReason;
use gradle_requirements::{
    DAEMON_FIELD, DISTRIBUTION_FIELD, Declaration, GradleError, GradleVersion, JavaLanguageVersion,
};
use properties::ParseError;
use requirement_input::{ReadError, Source};
use requirement_observations::{Failure, Observation as RequirementObservation, State};
use version_stdin::InputError;

const HELP: &str = "\
Forge — development environment diagnostics

Usage: forge [OPTION]
       forge inspect [DIRECTORY]
       forge requirements [DIRECTORY]
       forge doctor --rustc-version VERSION [DIRECTORY]
       forge doctor --rustc-version-stdin [DIRECTORY]
       forge doctor --gradle-distribution-version VERSION [DIRECTORY]
       forge doctor --gradle-daemon-jvm-version VERSION [DIRECTORY]
       forge doctor --cmake-version VERSION [DIRECTORY]
       forge doctor --cmake-version-stdin [DIRECTORY]

Commands:
  inspect        Identify candidate project ecosystems
  requirements   Report explicitly declared project requirements
  doctor         Compare supplied Rust, Gradle, Java, or CMake versions with project declarations

Options:
  -h, --help     Print help
  -V, --version  Print version
";
const INSPECT_HELP: &str = "\
Usage: forge inspect [DIRECTORY]
       forge inspect -- DIRECTORY

Identify candidate project ecosystems from marker files directly in DIRECTORY.
Defaults to the current directory. Project requirements are not evaluated.

Options:
  -h, --help     Print help
";
const REQUIREMENTS_HELP: &str = "\
Usage: forge requirements [DIRECTORY]
       forge requirements -- DIRECTORY

Report declared Rust, Gradle distribution, Gradle daemon JVM, and CMake versions in DIRECTORY.
Defaults to the current directory. The local environment is not evaluated.

Options:
  -h, --help     Print help
";
const DOCTOR_HELP: &str = "\
Usage: forge doctor --rustc-version VERSION [DIRECTORY]
       forge doctor --rustc-version VERSION -- DIRECTORY
       forge doctor --rustc-version-stdin [DIRECTORY]
       forge doctor --rustc-version-stdin -- DIRECTORY
       forge doctor --gradle-distribution-version VERSION [DIRECTORY]
       forge doctor --gradle-distribution-version VERSION -- DIRECTORY
       forge doctor --gradle-daemon-jvm-version VERSION [DIRECTORY]
       forge doctor --gradle-daemon-jvm-version VERSION -- DIRECTORY
       forge doctor --cmake-version VERSION [DIRECTORY]
       forge doctor --cmake-version VERSION -- DIRECTORY
       forge doctor --cmake-version-stdin [DIRECTORY]
       forge doctor --cmake-version-stdin -- DIRECTORY

Compare a supplied Rust or CMake version with the declared minimum in Cargo.toml
or CMakeLists.txt. Check for an exact match against an expected Gradle Wrapper
distribution version or a supplied Gradle daemon JVM language version.
DIRECTORY defaults to the current directory. No installed tools are checked.

Options:
  --rustc-version VERSION                MAJOR.MINOR.PATCH (up to 62 ASCII bytes)
  --rustc-version-stdin                  Read one non-verbose rustc --version record from stdin
  --gradle-distribution-version VERSION  MAJOR.MINOR[.PATCH] before Gradle 9; MAJOR.MINOR.PATCH otherwise
                                         (0..=2147483647 each, no leading zeros, up to 32 ASCII bytes)
  --gradle-daemon-jvm-version VERSION    ASCII decimal 1..=2147483647, no leading zeros
  --cmake-version VERSION                2–4 dot-separated ASCII decimal components
                                         (0..=4294967295 each, no leading zeros, up to 43 bytes)
  --cmake-version-stdin                  Read one plain release-form cmake --version banner from stdin
  -h, --help                             Print help

Choose exactly one version source. For stdin, pipe or redirect a record (up to
140 bytes for Rust or 256 bytes for CMake). Forge reads through EOF unless the
input exceeds the limit; a stalled pipe can block.
";
const VERSION: &str = concat!("forge ", env!("CARGO_PKG_VERSION"), "\n");

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let argument = arguments.next();
    match argument.as_deref() {
        Some(arg) if arg == "inspect" => {
            return directory_command(arguments, "inspect", INSPECT_HELP, inspect_command);
        }
        Some(arg) if arg == "requirements" => {
            return directory_command(
                arguments,
                "requirements",
                REQUIREMENTS_HELP,
                requirements_command,
            );
        }
        Some(arg) if arg == "doctor" => return doctor_arguments(arguments),
        _ => {}
    }

    let output = match (argument.as_deref(), arguments.next()) {
        (None, None) => HELP,
        (Some(flag), None) if flag == "-h" || flag == "--help" => HELP,
        (Some(flag), None) if flag == "-V" || flag == "--version" => VERSION,
        _ => {
            let _ = writeln!(io::stderr(), "forge: unsupported arguments; see --help");
            return ExitCode::from(2);
        }
    };
    write_stdout(output)
}

fn directory_command(
    mut arguments: impl Iterator<Item = OsString>,
    command: &str,
    help: &str,
    run: fn(&Path) -> ExitCode,
) -> ExitCode {
    let first = arguments.next();
    if matches!(first.as_deref(), Some(flag) if flag == "-h" || flag == "--help") {
        if arguments.next().is_none() {
            return write_stdout(help);
        }
        return usage_error(command, "unsupported arguments");
    }
    match directory_argument(first, arguments) {
        Some(root) => run(&root),
        None => usage_error(command, "unsupported arguments"),
    }
}

fn directory_argument(
    first: Option<OsString>,
    mut remaining: impl Iterator<Item = OsString>,
) -> Option<PathBuf> {
    match (first, remaining.next()) {
        (None, None) => Some(PathBuf::from(".")),
        (Some(flag), Some(path))
            if flag == "--" && !path.is_empty() && remaining.next().is_none() =>
        {
            Some(PathBuf::from(path))
        }
        (Some(path), None) if !path.is_empty() && !path.as_encoded_bytes().starts_with(b"-") => {
            Some(PathBuf::from(path))
        }
        _ => None,
    }
}

fn usage_error(command: &str, message: &str) -> ExitCode {
    match write_command_error(
        command,
        format_args!("{message}; see forge {command} --help"),
    ) {
        Ok(()) => ExitCode::from(2),
        Err(_) => ExitCode::FAILURE,
    }
}

fn doctor_arguments(mut arguments: impl Iterator<Item = OsString>) -> ExitCode {
    let source = match arguments.next().as_deref() {
        Some(flag) if flag == "-h" || flag == "--help" => {
            if arguments.next().is_some() {
                return usage_error("doctor", "unsupported arguments");
            }
            let status = write_stdout(DOCTOR_HELP);
            if status == ExitCode::FAILURE {
                let _ = write_command_error("doctor", format_args!("cannot write help"));
            }
            return status;
        }
        Some(flag) if flag == "--rustc-version" => {
            let version = arguments.next();
            let Some(version) = version
                .as_deref()
                .and_then(OsStr::to_str)
                .and_then(RustVersion::parse_compiler)
            else {
                return usage_error(
                    "doctor",
                    "--rustc-version requires a stable MAJOR.MINOR.PATCH",
                );
            };
            VersionSource::Argument(SuppliedVersion::RustArgument(version))
        }
        Some(flag) if flag == "--rustc-version-stdin" => VersionSource::Stdin(StdinVersion::Rust),
        Some(flag) if flag == "--gradle-distribution-version" => {
            let version = arguments.next();
            let Some(version) = version
                .as_deref()
                .map(OsStr::as_encoded_bytes)
                .and_then(GradleVersion::parse_argument)
            else {
                return usage_error(
                    "doctor",
                    "--gradle-distribution-version requires a bare stable MAJOR.MINOR[.PATCH] (MAJOR.MINOR.PATCH from Gradle 9 onward)",
                );
            };
            VersionSource::Argument(SuppliedVersion::GradleDistribution(version))
        }
        Some(flag) if flag == "--gradle-daemon-jvm-version" => {
            let version = arguments.next();
            let Some(version) = version
                .as_deref()
                .and_then(OsStr::to_str)
                .and_then(JavaLanguageVersion::parse_argument)
            else {
                return usage_error(
                    "doctor",
                    "--gradle-daemon-jvm-version requires a bare decimal Java language version in 1..=2147483647",
                );
            };
            VersionSource::Argument(SuppliedVersion::GradleArgument(version))
        }
        Some(flag) if flag == "--cmake-version" => {
            let version = arguments.next();
            let Some(version) = version
                .as_deref()
                .and_then(OsStr::to_str)
                .and_then(CMakeVersion::parse_argument)
            else {
                return usage_error(
                    "doctor",
                    "--cmake-version requires a numeric MAJOR.MINOR[.PATCH[.TWEAK]]",
                );
            };
            VersionSource::Argument(SuppliedVersion::CMakeArgument(version))
        }
        Some(flag) if flag == "--cmake-version-stdin" => VersionSource::Stdin(StdinVersion::CMake),
        _ => {
            return usage_error(
                "doctor",
                "expected --rustc-version VERSION, --rustc-version-stdin, --gradle-distribution-version VERSION, --gradle-daemon-jvm-version VERSION, --cmake-version VERSION, or --cmake-version-stdin",
            );
        }
    };
    let Some(root) = directory_argument(arguments.next(), arguments) else {
        return usage_error("doctor", "unsupported arguments");
    };
    let supplied = match source {
        VersionSource::Argument(version) => version,
        VersionSource::Stdin(kind) => match read_doctor_stdin(kind) {
            Ok(version) => version,
            Err(status) => return status,
        },
    };
    doctor_command(&root, &supplied)
}

enum VersionSource {
    Argument(SuppliedVersion),
    Stdin(StdinVersion),
}

enum StdinVersion {
    Rust,
    CMake,
}

fn read_doctor_stdin(kind: StdinVersion) -> Result<SuppliedVersion, ExitCode> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        let message = match kind {
            StdinVersion::Rust => {
                "--rustc-version-stdin requires a pipe or redirected input, not a terminal"
            }
            StdinVersion::CMake => {
                "--cmake-version-stdin requires a pipe or redirected input, not a terminal"
            }
        };
        return Err(usage_error("doctor", message));
    }
    let (version, label, limit) = match kind {
        StdinVersion::Rust => (
            compiler_stdin::read_stdin(&stdin).map(SuppliedVersion::RustStdin),
            "Rust compiler version",
            compiler_stdin::MAX_BYTES,
        ),
        StdinVersion::CMake => (
            cmake_stdin::read_stdin(&stdin).map(SuppliedVersion::CMakeStdin),
            "CMake version",
            cmake_stdin::MAX_BYTES,
        ),
    };
    version.map_err(|error| {
        let _ = match error {
            InputError::Unreadable => {
                write_command_error("doctor", format_args!("cannot read {label} from stdin"))
            }
            InputError::Oversized => write_command_error(
                "doctor",
                format_args!("{label} record from stdin exceeds {limit} bytes"),
            ),
            InputError::Malformed => write_command_error(
                "doctor",
                format_args!("malformed {label} record from stdin"),
            ),
        };
        ExitCode::FAILURE
    })
}

enum SuppliedVersion {
    RustArgument(RustVersion),
    RustStdin(CompilerVersion),
    GradleDistribution(GradleVersion),
    GradleArgument(JavaLanguageVersion),
    CMakeArgument(CMakeVersion),
    CMakeStdin(CMakeVersion),
}

fn doctor_command(root: &Path, supplied: &SuppliedVersion) -> ExitCode {
    let source = match supplied {
        SuppliedVersion::RustArgument(_) | SuppliedVersion::RustStdin(_) => Source::Cargo,
        SuppliedVersion::GradleDistribution(_) => Source::Wrapper,
        SuppliedVersion::GradleArgument(_) => Source::Daemon,
        SuppliedVersion::CMakeArgument(_) | SuppliedVersion::CMakeStdin(_) => Source::CMake,
    };
    let observation = match requirement_observations::observe_one(root, source) {
        Ok(observation) => observation,
        Err(error) => {
            let _ = write_command_error(
                "doctor",
                format_args!("cannot inspect directory: {}", error_label(error)),
            );
            return ExitCode::FAILURE;
        }
    };
    let state = match observation.outcome {
        Ok(state) => state,
        Err(error) => {
            report_requirement_error("doctor", observation.source, &error);
            return ExitCode::FAILURE;
        }
    };
    let result = write_doctor_output(&mut io::stdout().lock(), supplied, &state);
    result.unwrap_or_else(|_| {
        let _ = write_command_error("doctor", format_args!("cannot write report"));
        ExitCode::FAILURE
    })
}

fn write_doctor_output(
    output: &mut impl Write,
    supplied: &SuppliedVersion,
    state: &State,
) -> io::Result<ExitCode> {
    let stable_version = match supplied {
        SuppliedVersion::RustArgument(version) => {
            writeln!(output, "User-provided Rust compiler version: {version}")?;
            Some(version)
        }
        SuppliedVersion::RustStdin(CompilerVersion::Stable(version)) => {
            writeln!(
                output,
                "Rust compiler version supplied via stdin: {version}"
            )?;
            Some(version)
        }
        SuppliedVersion::RustStdin(CompilerVersion::UnsupportedChannel(channel)) => {
            writeln!(
                output,
                "Rust compiler version supplied via stdin uses an unsupported channel: {channel}."
            )?;
            None
        }
        SuppliedVersion::GradleDistribution(version) => {
            return write_distribution_doctor_output(output, version, state);
        }
        SuppliedVersion::GradleArgument(version) => {
            return write_gradle_doctor_output(output, version, state);
        }
        SuppliedVersion::CMakeArgument(version) => {
            writeln!(output, "User-provided CMake version: {version}")?;
            return write_cmake_doctor_output(output, version, state);
        }
        SuppliedVersion::CMakeStdin(version) => {
            writeln!(output, "CMake version supplied via stdin: {version}")?;
            return write_cmake_doctor_output(output, version, state);
        }
    };
    if let State::Cargo(Requirement::Rust(minimum)) = state {
        writeln!(output, "Declared Rust minimum: {}", minimum.version)?;
        writeln!(
            output,
            "Source: {} {}",
            minimum.source.file, minimum.source.field
        )?;
        if let Some(version) = stable_version {
            let (result, status) = if minimum.is_met_by(version) {
                ("meets", ExitCode::SUCCESS)
            } else {
                ("falls below", ExitCode::from(3))
            };
            writeln!(
                output,
                "Result: the supplied version {result} the declared minimum.\n\
                 This check does not establish buildability or full project compatibility."
            )?;
            output.flush()?;
            return Ok(status);
        }
    } else if let Some(note) = requirement_note(Source::Cargo, state, false) {
        writeln!(output, "{note}")?;
    }
    writeln!(output, "Result: no definitive comparison is possible.")?;
    output.flush()?;
    Ok(ExitCode::from(4))
}

fn write_distribution_doctor_output(
    output: &mut impl Write,
    expected: &GradleVersion,
    state: &State,
) -> io::Result<ExitCode> {
    let file = Source::Wrapper.path();
    writeln!(
        output,
        "Expected Gradle Wrapper distribution version: {expected}"
    )?;
    let status = if let State::Distribution(Declaration::Declared(declared)) = state {
        let (result, status) = if expected == declared {
            ("matches", ExitCode::SUCCESS)
        } else {
            ("differs from", ExitCode::from(3))
        };
        writeln!(
            output,
            "Declared Gradle distribution version: {declared}\n\
             Source: {file} {DISTRIBUTION_FIELD}\n\
             Result: the declared version {result} the expected version.\n\
             This check compares only the declared pin; it does not verify a Gradle installation or run the wrapper."
        )?;
        status
    } else {
        if matches!(state, State::Missing) {
            writeln!(
                output,
                "{file} is missing; no {DISTRIBUTION_FIELD} declaration was read."
            )?;
        } else if let Some(note) = requirement_note(Source::Wrapper, state, false) {
            writeln!(output, "{note}")?;
        }
        writeln!(output, "Result: no definitive comparison is possible.")?;
        ExitCode::from(4)
    };
    output.flush()?;
    Ok(status)
}

fn compare_daemon_version<'a>(
    supplied: &JavaLanguageVersion,
    state: &'a State,
) -> Option<(&'a JavaLanguageVersion, bool)> {
    match state {
        State::Daemon(Declaration::Declared(declared)) => Some((declared, supplied == declared)),
        _ => None,
    }
}

fn write_gradle_doctor_output(
    output: &mut impl Write,
    supplied: &JavaLanguageVersion,
    state: &State,
) -> io::Result<ExitCode> {
    let comparison = compare_daemon_version(supplied, state);
    let file = Source::Daemon.path();
    writeln!(output, "User-provided Java language version: {supplied}")?;
    let status = if let Some((declared, matches)) = comparison {
        let result = if matches { "matches" } else { "differs from" };
        writeln!(
            output,
            "Declared Gradle daemon JVM language version: {declared}\n\
             Source: {file} {DAEMON_FIELD}\n\
             Result: the supplied version {result} the declared language version.\n\
             This check compares only the declared field, not installed Java or other daemon criteria."
        )?;
        if matches {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(3)
        }
    } else {
        if matches!(state, State::Missing) {
            writeln!(
                output,
                "{file} is missing; no {DAEMON_FIELD} declaration was read."
            )?;
        } else if let Some(note) = requirement_note(Source::Daemon, state, false) {
            writeln!(output, "{note}")?;
        }
        writeln!(output, "Result: no definitive comparison is possible.")?;
        ExitCode::from(4)
    };
    output.flush()?;
    Ok(status)
}

fn write_cmake_doctor_output(
    output: &mut impl Write,
    supplied: &CMakeVersion,
    state: &State,
) -> io::Result<ExitCode> {
    let file = Source::CMake.path();
    let status = if let State::CMake(CMakeDeclaration::Declared {
        minimum,
        policy_max,
    }) = state
    {
        writeln!(
            output,
            "Declared CMake minimum: {minimum}\nSource: {file} {MINIMUM_FIELD}"
        )?;
        if let Some(version) = policy_max {
            writeln!(output, "Declared policy compatibility version: {version}")?;
        }
        let (result, status) = if supplied.compare(minimum).is_lt() {
            ("falls below", ExitCode::from(3))
        } else {
            ("meets", ExitCode::SUCCESS)
        };
        writeln!(
            output,
            "Result: the supplied version {result} the declared minimum.\n\
             This check does not verify installed CMake, effective policies, or buildability."
        )?;
        status
    } else {
        if matches!(state, State::Missing) {
            writeln!(
                output,
                "{file} is missing; no {MINIMUM_FIELD} declaration was read."
            )?;
        } else if let Some(note) = requirement_note(Source::CMake, state, false) {
            writeln!(output, "{note}")?;
        }
        writeln!(output, "Result: no definitive comparison is possible.")?;
        ExitCode::from(4)
    };
    output.flush()?;
    Ok(status)
}

fn inspect_command(root: &Path) -> ExitCode {
    match discovery::inspect(root) {
        Ok(inspection) => report_inspection(&mut io::stdout().lock(), &inspection),
        Err(error) => {
            let _ = writeln!(
                io::stderr(),
                "forge inspect: cannot inspect directory: {}",
                error_label(error)
            );
            ExitCode::FAILURE
        }
    }
}

fn requirements_command(root: &Path) -> ExitCode {
    let observations = match requirement_observations::observe(root) {
        Ok(observations) => observations,
        Err(error) => {
            let _ = write_command_error(
                "requirements",
                format_args!("cannot inspect directory: {}", error_label(error)),
            );
            return ExitCode::FAILURE;
        }
    };

    let mut failed = false;
    for observation in &observations {
        if let Err(error) = &observation.outcome {
            report_requirement_error("requirements", observation.source, error);
            failed = true;
        }
    }
    if write_requirement_output(&mut io::stdout().lock(), &observations).is_err() {
        let _ = write_command_error("requirements", format_args!("cannot write report"));
        failed = true;
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn write_requirement_output(
    output: &mut impl Write,
    observations: &[RequirementObservation],
) -> io::Result<()> {
    let mut has_declarations = false;
    for observation in observations {
        let Ok(state) = &observation.outcome else {
            continue;
        };
        let file = observation.source.path();
        let (label, version, field): (&str, &dyn fmt::Display, &str) = match state {
            State::Cargo(Requirement::Rust(minimum)) => {
                ("Rust >=", &minimum.version, minimum.source.field)
            }
            State::Distribution(Declaration::Declared(version)) => {
                ("Gradle distribution", version, DISTRIBUTION_FIELD)
            }
            State::Daemon(Declaration::Declared(version)) => {
                ("Gradle daemon JVM: Java", version, DAEMON_FIELD)
            }
            State::CMake(CMakeDeclaration::Declared { minimum, .. }) => {
                ("CMake >=", minimum, MINIMUM_FIELD)
            }
            _ => continue,
        };
        if !has_declarations {
            writeln!(output, "Declared requirements:")?;
            has_declarations = true;
        }
        writeln!(output, "  {label} {version}\n    Source: {file} {field}")?;
        if let State::CMake(CMakeDeclaration::Declared {
            policy_max: Some(version),
            ..
        }) = state
        {
            writeln!(
                output,
                "    Declared policy compatibility version: {version}"
            )?;
        }
    }

    let has_non_cargo_input = observations.iter().any(|observation| {
        observation.source != Source::Cargo && !matches!(observation.outcome, Ok(State::Missing))
    });
    let mut has_notes = false;
    for observation in observations {
        let Ok(state) = &observation.outcome else {
            continue;
        };
        if let Some(note) = requirement_note(observation.source, state, has_non_cargo_input) {
            if !has_notes && has_declarations {
                writeln!(output)?;
            }
            writeln!(output, "{note}")?;
            has_notes = true;
        }
    }
    if has_declarations || has_notes {
        writeln!(output, "\nLocal environment has not been evaluated.")?;
        output.flush()?;
    }
    Ok(())
}

fn requirement_note(source: Source, state: &State, has_non_cargo_input: bool) -> Option<String> {
    let file = source.path();
    let field = RUST_VERSION_SOURCE.field;
    Some(match state {
        State::Missing if source == Source::Cargo && !has_non_cargo_input => {
            format!("{file} is missing; no Rust requirement was read.")
        }
        State::Skipped(reason) => format!("Skipped {file}: {}.", skip_label(reason)),
        State::Cargo(Requirement::NotDeclared) => {
            format!("No explicit Rust requirement in {file} {field}.")
        }
        State::Cargo(Requirement::VirtualWorkspace) => {
            format!("{file} is a virtual workspace manifest; no package Rust requirement was read.")
        }
        State::Cargo(Requirement::Inherited) => {
            format!("{file} {field} uses workspace inheritance; Forge does not resolve it.")
        }
        State::Cargo(Requirement::UnsupportedVersion) => {
            format!("{file} {field} uses unsupported version syntax.")
        }
        State::Distribution(Declaration::NotDeclared) => {
            format!("No {DISTRIBUTION_FIELD} declaration in {file}.")
        }
        State::Distribution(Declaration::Unsupported) => {
            format!("{file} {DISTRIBUTION_FIELD} is an unsupported distribution declaration.")
        }
        State::Daemon(Declaration::NotDeclared) => {
            format!("No {DAEMON_FIELD} declaration in {file}.")
        }
        State::Daemon(Declaration::Unsupported) => {
            format!("{file} {DAEMON_FIELD} uses unsupported JVM version syntax.")
        }
        State::CMake(CMakeDeclaration::NotDeclared) => {
            format!("No declaration in {file}.")
        }
        State::CMake(CMakeDeclaration::Unsupported) => {
            format!("No supported leading static {MINIMUM_FIELD} declaration recognized in {file}.")
        }
        _ => return None,
    })
}

fn report_requirement_error(command: &str, source: Source, error: &Failure) {
    let report = |message: fmt::Arguments<'_>| {
        let _ = write_command_error(command, message);
    };
    let file = source.path();
    match error {
        Failure::Read(ReadError::Inaccessible(error)) => {
            report(format_args!("cannot read {file}: {}", error_label(*error)));
        }
        Failure::Read(ReadError::NotTraversable(reason)) => {
            report(format_args!(
                "cannot read {file}: parent is not a traversable directory ({})",
                skip_label(reason)
            ));
        }
        Failure::FileType(reason) => {
            report(format_args!("cannot read {file}: {}", skip_label(reason)));
        }
        Failure::Read(ReadError::TooLarge) => {
            let input = match source {
                Source::Cargo => "manifest",
                Source::Wrapper | Source::Daemon => "properties file",
                Source::CMake => "file",
            };
            report(format_args!("{file}: {input} exceeds 1 MiB"));
        }
        Failure::Cargo(error) => {
            report(format_args!(
                "{file}: {}",
                interpretation_error_label(error)
            ));
        }
        Failure::Gradle(error) => {
            let reason = match error {
                GradleError::Properties(ParseError::TooLarge) => "properties file exceeds 1 MiB",
                GradleError::Properties(ParseError::MalformedEscape) => {
                    "malformed Java properties escape"
                }
                GradleError::Properties(ParseError::AmbiguousContinuation) => {
                    "ambiguous Java properties continuation"
                }
                GradleError::InvalidDistribution => "invalid distributionUrl declaration",
                GradleError::InvalidDaemonVersion => "invalid toolchainVersion declaration",
            };
            report(format_args!("{file}: {reason}"));
        }
        Failure::CMake(error) => {
            let reason = match error {
                CMakeError::TooLarge => "file exceeds 1 MiB",
                CMakeError::InvalidText => "expected UTF-8 text without NUL bytes",
                CMakeError::Malformed => "malformed leading CMake declaration",
            };
            report(format_args!("{file}: {reason}"));
        }
    }
}

fn write_command_error(command: &str, message: fmt::Arguments<'_>) -> io::Result<()> {
    writeln!(io::stderr(), "forge {command}: {message}")
}

fn interpretation_error_label(error: &InterpretationError) -> &'static str {
    match error {
        InterpretationError::TooLarge => "manifest exceeds 1 MiB",
        InterpretationError::TooComplex => "TOML exceeds the parsing limits",
        InterpretationError::InvalidUtf8 => "manifest is not UTF-8",
        InterpretationError::InvalidToml => "malformed TOML",
        InterpretationError::InvalidPackage => "[package] must be a table",
        InterpretationError::InvalidWorkspace => "[workspace] must be a table",
        InterpretationError::InvalidRustVersion => "invalid [package].rust-version declaration",
    }
}

fn write_stdout(text: &str) -> ExitCode {
    let mut output = io::stdout().lock();
    if output
        .write_all(text.as_bytes())
        .and_then(|()| output.flush())
        .is_ok()
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn report_inspection(output: &mut impl Write, inspection: &[EcosystemObservation]) -> ExitCode {
    match write_inspection(output, inspection) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) | Err(_) => ExitCode::FAILURE,
    }
}

fn write_inspection(
    output: &mut impl Write,
    inspection: &[EcosystemObservation],
) -> io::Result<bool> {
    let mut detected = inspection
        .iter()
        .filter(|group| {
            group
                .markers
                .iter()
                .any(|marker| marker.state == Observation::RegularFile)
        })
        .peekable();

    if detected.peek().is_some() {
        writeln!(output, "Detected candidate ecosystems:")?;
        for group in detected {
            let name = match group.ecosystem {
                Ecosystem::Gradle => "Java / Gradle",
                Ecosystem::Rust => "Rust",
                Ecosystem::CMake => "C/C++ / CMake",
            };
            writeln!(output, "  {name}:")?;
            for marker in group
                .markers
                .iter()
                .filter(|marker| marker.state == Observation::RegularFile)
            {
                writeln!(output, "    - {}", marker.name)?;
            }
        }
    } else {
        writeln!(output, "No supported ecosystem detected.")?;
    }

    let markers = inspection.iter().flat_map(|group| &group.markers);
    let skipped = markers.clone().filter_map(|marker| match marker.state {
        Observation::Skipped(ref reason) => Some((marker.name, skip_label(reason))),
        _ => None,
    });
    write_notes(output, "Skipped markers", skipped)?;

    let unavailable = markers.filter_map(|marker| match marker.state {
        Observation::Unavailable(error) => Some((marker.name, error_label(error))),
        _ => None,
    });
    let incomplete = write_notes(output, "Unavailable markers", unavailable)?;
    writeln!(output, "Project requirements have not been evaluated.")?;
    output.flush()?;
    Ok(!incomplete)
}

fn skip_label(reason: &SkipReason) -> &'static str {
    match reason {
        SkipReason::Symlink => "symbolic link",
        #[cfg(windows)]
        SkipReason::ReparsePoint => "Windows reparse point",
        SkipReason::Directory => "directory",
        SkipReason::UnsupportedFileType => "unsupported file type",
    }
}

fn write_notes(
    output: &mut impl Write,
    title: &str,
    mut notes: impl Iterator<Item = (&'static str, &'static str)>,
) -> io::Result<bool> {
    let Some((name, reason)) = notes.next() else {
        return Ok(false);
    };
    writeln!(output, "{title}:\n  - {name}: {reason}")?;
    for (name, reason) in notes {
        writeln!(output, "  - {name}: {reason}")?;
    }
    Ok(true)
}

fn error_label(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::NotFound => "not found",
        ErrorKind::NotADirectory => "not a directory",
        ErrorKind::PermissionDenied => "permission denied",
        ErrorKind::NotConnected => "filesystem unavailable",
        ErrorKind::InvalidInput | ErrorKind::InvalidFilename => "invalid path",
        _ => "filesystem error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use discovery::MarkerObservation;

    #[test]
    fn unavailable_marker_is_reported_and_fails_inspection() {
        let inspection = [EcosystemObservation {
            ecosystem: Ecosystem::Gradle,
            markers: vec![
                MarkerObservation {
                    name: "build.gradle",
                    state: Observation::RegularFile,
                },
                MarkerObservation {
                    name: "settings.gradle",
                    state: Observation::Unavailable(ErrorKind::PermissionDenied),
                },
            ],
        }];
        let mut output = Vec::new();
        assert_eq!(
            report_inspection(&mut output, &inspection),
            ExitCode::FAILURE
        );
        assert_eq!(
            output,
            b"Detected candidate ecosystems:\n  Java / Gradle:\n    - build.gradle\n\
Unavailable markers:\n  - settings.gradle: permission denied\n\
Project requirements have not been evaluated.\n"
        );
    }

    #[test]
    fn output_failure_fails_inspection() {
        struct FailsOnFlush;

        impl Write for FailsOnFlush {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                Ok(bytes.len())
            }

            fn flush(&mut self) -> io::Result<()> {
                Err(ErrorKind::BrokenPipe.into())
            }
        }

        assert_eq!(report_inspection(&mut FailsOnFlush, &[]), ExitCode::FAILURE);
    }
}

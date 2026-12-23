mod discovery;

use std::env;
use std::ffi::OsString;
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::process::ExitCode;

use discovery::{Ecosystem, EcosystemObservation, Observation, SkipReason};

const HELP: &str = "\
Forge — development environment diagnostics

Usage: forge [OPTION]
       forge inspect [DIRECTORY]

Commands:
  inspect        Identify candidate project ecosystems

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
const VERSION: &str = concat!("forge ", env!("CARGO_PKG_VERSION"), "\n");

fn main() -> ExitCode {
    let mut arguments = env::args_os().skip(1);
    let argument = arguments.next();
    if argument.as_deref().is_some_and(|arg| arg == "inspect") {
        return inspect_command(arguments);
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

fn inspect_command(mut arguments: impl Iterator<Item = OsString>) -> ExitCode {
    let first = arguments.next();
    let second = arguments.next();
    let root = match (first.as_deref(), second.as_deref()) {
        (None, None) => Path::new("."),
        (Some(flag), None) if flag == "-h" || flag == "--help" => {
            return write_stdout(INSPECT_HELP);
        }
        (Some(flag), Some(path))
            if flag == "--" && !path.is_empty() && arguments.next().is_none() =>
        {
            Path::new(path)
        }
        (Some(path), None) if !path.is_empty() && !path.as_encoded_bytes().starts_with(b"-") => {
            Path::new(path)
        }
        _ => {
            return match writeln!(
                io::stderr(),
                "forge inspect: unsupported arguments; see forge inspect --help"
            ) {
                Ok(()) => ExitCode::from(2),
                Err(_) => ExitCode::FAILURE,
            };
        }
    };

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
        Observation::Skipped(ref reason) => {
            let label = match reason {
                SkipReason::Symlink => "symbolic link",
                #[cfg(windows)]
                SkipReason::ReparsePoint => "Windows reparse point",
                SkipReason::Directory => "directory",
                SkipReason::UnsupportedFileType => "unsupported file type",
            };
            Some((marker.name, label))
        }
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

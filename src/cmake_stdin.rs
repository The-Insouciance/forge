use std::io::{self, Read};

use crate::cmake_requirements::Version;
use crate::version_stdin::{self, InputError};

pub(crate) const MAX_BYTES: usize = 256;
const FOOTER: &str = "CMake suite maintained and supported by Kitware (kitware.com/cmake).";

pub(crate) fn read_stdin(stdin: &io::Stdin) -> Result<Version, InputError> {
    read_record(version_stdin::unbuffered(stdin)?)
}

fn read_record(input: impl Read) -> Result<Version, InputError> {
    let mut bytes = [0; MAX_BYTES + 1];
    parse_record(version_stdin::read_bounded(input, &mut bytes)?).ok_or(InputError::Malformed)
}

fn parse_record(bytes: &[u8]) -> Option<Version> {
    let mut lines = str::from_utf8(bytes).ok()?.lines();
    let version = lines.next()?.strip_prefix("cmake version ")?;
    match (lines.next(), lines.next(), lines.next()) {
        (None, None, None) | (Some(""), Some(FOOTER), None) => Version::parse_release(version),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, ErrorKind};

    use super::*;

    #[test]
    fn accepts_both_forms_with_exact_line_endings_and_bounded_components() {
        for version in ["0.0.0", "3.31.9", "4294967295.4294967295.19999999"] {
            let first = format!("cmake version {version}");
            for end in ["", "\n", "\r\n"] {
                for footer in [
                    String::new(),
                    format!("\n\n{FOOTER}"),
                    format!("\r\n\r\n{FOOTER}"),
                    format!("\r\n\n{FOOTER}"),
                ] {
                    let record = format!("{first}{footer}{end}");
                    assert_eq!(
                        read_record(record.as_bytes()),
                        Ok(Version::parse_argument(version).unwrap()),
                        "{record:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn rejects_anything_outside_the_complete_release_banner_grammar() {
        for record in [
            "",
            "4.5.2",
            "CMake version 4.5.2",
            " cmake version 4.5.2",
            "cmake  version 4.5.2",
            "cmake version\t4.5.2",
            "cmake version 4.5.2 ",
            "cmake version 04.5.2",
            "cmake version 4.05.2",
            "cmake version 4.5.02",
            "cmake version +4.5.2",
            "cmake version ４.5.2",
            "cmake version 4..2",
            "cmake version 4.5",
            "cmake version 2.8.12.2",
            "cmake version 4294967296.5.2",
            "cmake version 4.4294967296.2",
            "cmake version 4.5.4294967296",
            "cmake version 4.5.20000000",
            "cmake version 4.5.20261226",
            "cmake version 4.5.20261226-gabcdef",
            "cmake version 4.5.2-rc1",
            "cmake version 4.5.2-private",
            "cmake version 4.5.2+private",
            "cmake version 4.5.2\0",
            "\u{feff}cmake version 4.5.2",
            "{\"version\":\"4.5.2\"}",
            "cmake version 4.5.2\r",
            "cmake version 4.5.2\r\r\n",
            "cmake version 4.5.2\n\n",
            "cmake version 4.5.2\nprivate footer",
            "cmake version 4.5.2\ncmake version 4.5.2",
            &format!("cmake version 4.5.2\n{FOOTER}"),
            &format!("cmake version 4.5.2\n \n{FOOTER}"),
            &format!("cmake version 4.5.2\n\n{FOOTER}\r"),
            &format!("cmake version 4.5.2\n\n{FOOTER} "),
            &format!("cmake version 4.5.2\n\n{FOOTER}\n\n"),
            &format!("cmake version 4.5.2\n\n{FOOTER}\nprivate trailing data"),
        ] {
            assert_eq!(
                read_record(record.as_bytes()),
                Err(InputError::Malformed),
                "{record:?}"
            );
        }
        assert_eq!(
            read_record(&b"cmake version 4.5.2\xff"[..]),
            Err(InputError::Malformed)
        );
    }

    #[test]
    fn probes_once_for_overflow_after_the_complete_input_limit() {
        // No valid banner can reach the byte limit; a record at the limit is
        // parsed and rejected as malformed rather than oversized.
        let mut input = Cursor::new([b'x'; MAX_BYTES]);
        assert_eq!(read_record(&mut input), Err(InputError::Malformed));
        assert_eq!(input.position(), 256);

        let mut input = Cursor::new([b'x'; MAX_BYTES + 20]);
        assert_eq!(read_record(&mut input), Err(InputError::Oversized));
        assert_eq!(input.position(), 257);
    }

    #[test]
    fn handles_split_lines_and_interrupts_but_requires_eof() {
        let banner = format!("cmake version 4.5.2\r\n\r\n{FOOTER}\r\n");
        let (first, rest) = banner.as_bytes().split_at(20); // Between CR and LF.
        let interrupted = Fault(Some(ErrorKind::Interrupted));
        assert_eq!(
            read_record(first.chain(interrupted).chain(rest)),
            Ok(Version::parse_argument("4.5.2").unwrap())
        );
        let fail = Fault(Some(ErrorKind::PermissionDenied));
        assert_eq!(
            read_record(banner.as_bytes().chain(fail)),
            Err(InputError::Unreadable)
        );
    }

    struct Fault(Option<ErrorKind>);

    impl Read for Fault {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            match self.0.take() {
                Some(kind) => Err(kind.into()),
                None => Ok(0),
            }
        }
    }
}

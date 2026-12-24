use std::fs::File;
use std::io::{self, ErrorKind, Read};

use crate::cargo_requirements::RustVersion;

// Prefix (6), version (62), beta suffix (16), metadata (54), CRLF (2).
const MAX_BYTES: usize = 140;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CompilerVersion {
    Stable(RustVersion),
    UnsupportedChannel(&'static str),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InputError {
    Unreadable,
    Oversized,
    Malformed,
}

pub(crate) fn read_stdin(stdin: &io::Stdin) -> Result<CompilerVersion, InputError> {
    // Bypass Stdin's buffered reader so no bytes beyond the overflow probe are read.
    #[cfg(unix)]
    let handle = {
        use std::os::fd::AsFd;
        stdin.as_fd().try_clone_to_owned()
    };
    #[cfg(windows)]
    let handle = {
        use std::os::windows::io::AsHandle;
        stdin.as_handle().try_clone_to_owned()
    };
    let input = File::from(handle.map_err(|_| InputError::Unreadable)?);
    read_record(input)
}

fn read_record(mut input: impl Read) -> Result<CompilerVersion, InputError> {
    let mut bytes = [0; MAX_BYTES + 1];
    let mut filled = 0;
    loop {
        match input.read(&mut bytes[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(_) => return Err(InputError::Unreadable),
        }
        if filled > MAX_BYTES {
            return Err(InputError::Oversized);
        }
    }
    parse_record(&bytes[..filled]).ok_or(InputError::Malformed)
}

fn parse_record(bytes: &[u8]) -> Option<CompilerVersion> {
    let raw = str::from_utf8(bytes).ok()?;
    let record = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw);
    let version = record.strip_prefix("rustc ")?;
    let version = match version.split_once(' ') {
        Some((version, metadata)) if valid_metadata(metadata) => version,
        Some(_) => return None,
        None => version,
    };
    let Some((version, suffix)) = version.split_once('-') else {
        return RustVersion::parse_compiler(version).map(CompilerVersion::Stable);
    };
    RustVersion::parse_compiler(version)?;
    let channel = match suffix {
        "nightly" => "nightly",
        "dev" => "dev",
        "beta" => "beta",
        _ if suffix
            .strip_prefix("beta.")
            .is_some_and(valid_beta_revision) =>
        {
            "beta"
        }
        _ => return None,
    };
    Some(CompilerVersion::UnsupportedChannel(channel))
}

fn valid_beta_revision(revision: &str) -> bool {
    (revision.len() == 1 || !revision.starts_with('0'))
        && revision.bytes().all(|byte| byte.is_ascii_digit())
        && revision.parse::<u32>().is_ok()
}

fn valid_metadata(metadata: &str) -> bool {
    let Some((hash, date)) = metadata
        .strip_prefix('(')
        .and_then(|inner| inner.strip_suffix(')'))
        .and_then(|inner| inner.split_once(' '))
    else {
        return false;
    };
    (9..=40).contains(&hash.len())
        && hash
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        && valid_date(date)
}

fn valid_date(date: &str) -> bool {
    let [y1, y2, y3, y4, b'-', m1, m2, b'-', d1, d2] = date.as_bytes() else {
        return false;
    };
    if ![y1, y2, y3, y4, m1, m2, d1, d2]
        .into_iter()
        .all(u8::is_ascii_digit)
    {
        return false;
    }
    let two_digits = |first, second| (first - b'0') * 10 + (second - b'0');
    let year = u16::from(two_digits(*y1, *y2)) * 100 + u16::from(two_digits(*y3, *y4));
    let month = two_digits(*m1, *m2);
    let day = two_digits(*d1, *d2);
    let last_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => return false,
    };
    year != 0 && (1..=last_day).contains(&day)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read};

    use super::*;

    #[test]
    fn accepts_complete_stable_records_and_line_endings() {
        for (record, version) in [
            ("rustc 0.0.0", "0.0.0"),
            ("rustc 1.100.1 (20ddd0171 2026-11-25)\n", "1.100.1"),
            ("rustc 1.2.3 (abcdef1234 2000-02-29)\r\n", "1.2.3"),
            (
                "rustc 18446744073709551615.18446744073709551615.18446744073709551615",
                "18446744073709551615.18446744073709551615.18446744073709551615",
            ),
        ] {
            assert_eq!(
                read_record(record.as_bytes()),
                Ok(CompilerVersion::Stable(
                    RustVersion::parse_compiler(version).unwrap()
                ))
            );
        }
    }

    #[test]
    fn recognizes_only_complete_upstream_channel_forms() {
        for (record, channel) in [
            ("rustc 1.3.0-nightly (abcdef123 2026-01-02)\n", "nightly"),
            ("rustc 1.3.0-dev\r\n", "dev"),
            ("rustc 1.3.0-beta", "beta"),
            ("rustc 1.3.0-beta.0", "beta"),
            ("rustc 1.3.0-beta.4294967295", "beta"),
        ] {
            assert_eq!(
                read_record(record.as_bytes()),
                Ok(CompilerVersion::UnsupportedChannel(channel))
            );
        }
    }

    #[test]
    fn rejects_invalid_or_unsupported_banners_without_using_a_valid_prefix() {
        for record in [
            "",
            "\n",
            "1.2.3",
            "other rustc 1.2.3",
            " rustc 1.2.3",
            "rustc  1.2.3",
            "rustc\t1.2.3",
            "rustc 1.2.3 ",
            "rustc 1.2.3\r",
            "rustc 1.2.3\n\n",
            "rustc 1.2.3\nrelease: 1.2.3",
            "rustc 1.2.3\rrustc 1.2.3",
            "rustc 1.2.3\0",
            "\u{feff}rustc 1.2.3",
            "rustc 1.２.3",
            "rustc 1.2",
            "rustc 1.2.3.4",
            "rustc 1..3",
            "rustc 01.2.3",
            "rustc +1.2.3",
            "rustc 18446744073709551616.0.0-nightly",
            "rustc 1.2.3-rc.1",
            "rustc 1.2.3-nightly.1",
            "rustc 1.2.3-nightly+vendor",
            "rustc 1.2.3-beta.",
            "rustc 1.2.3-beta.01",
            "rustc 1.2.3-beta.+1",
            "rustc 1.2.3-beta.4294967296",
            "rustc 1.2.3-custom",
            "rustc 1.2.3+vendor",
            "rustc 1.2.3 (custom)",
            "rustc 1.2.3 (abcdef123 2026-01-02) (custom)",
            "rustc 1.2.3 (abcdef123 2026-01-02) ",
            "rustc 1.2.3 (abcdef123 2026-01-02",
            "rustc 1.2.3 (abcdef123  2026-01-02)",
            "rustc 1.2.3 (abcdef12 2026-01-02)",
            "rustc 1.2.3 (0123456789abcdef0123456789abcdef012345678 2026-01-02)",
            "rustc 1.2.3 (ABCDEF123 2026-01-02)",
            "rustc 1.2.3 (abcdef123 2026-1-02)",
            "rustc 1.2.3 (abcdef123 0000-01-02)",
            "rustc 1.2.3 (abcdef123 2026-13-02)",
            "rustc 1.2.3 (abcdef123 2026-01-00)",
            "rustc 1.2.3 (abcdef123 2026-04-31)",
            "rustc 1.2.3 (abcdef123 1900-02-29)",
            "rustc 1.2.3 (abcdef123 ２０26-01-02)",
        ] {
            assert_eq!(
                read_record(record.as_bytes()),
                Err(InputError::Malformed),
                "{record:?}"
            );
        }
        assert_eq!(
            read_record(&b"rustc 1.2.3\xff"[..]),
            Err(InputError::Malformed)
        );
    }

    #[test]
    fn reads_at_most_one_byte_beyond_the_limit() {
        let max = u64::MAX;
        let beta_revision = u32::MAX;
        let hash = "a".repeat(40);
        let mut record =
            format!("rustc {max}.{max}.{max}-beta.{beta_revision} ({hash} 2026-01-02)\r\n");
        assert_eq!(record.len(), MAX_BYTES);
        assert_eq!(
            read_record(record.as_bytes()),
            Ok(CompilerVersion::UnsupportedChannel("beta"))
        );
        record.push_str("oversized");
        let mut input = Cursor::new(record);
        assert_eq!(read_record(&mut input), Err(InputError::Oversized));
        assert_eq!(input.position(), MAX_BYTES as u64 + 1);
        assert_eq!(
            read_record(&[b'x'; MAX_BYTES][..]),
            Err(InputError::Malformed)
        );
    }

    #[test]
    fn handles_short_reads_and_does_not_accept_a_record_before_eof() {
        struct Fault(Option<ErrorKind>);

        impl Read for Fault {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                match self.0.take() {
                    Some(kind) => Err(kind.into()),
                    None => Ok(0),
                }
            }
        }

        let stable = b"rustc 1.2.3\n";
        let interrupted = Fault(Some(ErrorKind::Interrupted));
        let short_reads = stable.as_slice().take(3).chain(&stable[3..]);
        assert_eq!(
            read_record(interrupted.chain(short_reads)),
            Ok(CompilerVersion::Stable(
                RustVersion::parse_compiler("1.2.3").unwrap()
            ))
        );
        let fail = Fault(Some(ErrorKind::PermissionDenied));
        assert_eq!(
            read_record(stable.as_slice().chain(fail)),
            Err(InputError::Unreadable)
        );
    }
}

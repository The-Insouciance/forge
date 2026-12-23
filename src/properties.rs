use crate::requirement_input::MAX_INPUT_BYTES;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ParseError {
    TooLarge,
    MalformedEscape,
    AmbiguousContinuation,
}

/// Reads one effective Java Properties.load(InputStream) property, rejecting
/// the backslash-only line form whose continuation can differ across JDKs.
/// Validate all entries, but retain only the last decoded value for the wanted key.
pub(crate) fn effective_value(
    mut input: &[u8],
    wanted_key: &str,
) -> Result<Option<Vec<u16>>, ParseError> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(ParseError::TooLarge);
    }

    let mut effective = None;
    let mut logical = Vec::new();
    while !input.is_empty() {
        let line = trim_leading(take_natural_line(&mut input));
        if logical.is_empty() && (line.is_empty() || matches!(line[0], b'#' | b'!')) {
            continue;
        }

        let trailing_slashes = line.iter().rev().take_while(|&&byte| byte == b'\\').count();
        // Older JDKs can carry a comment's backslash parity to the next line
        // or treat a comment after an empty continuation as property text.
        if logical.is_empty() && trailing_slashes == line.len() {
            return Err(ParseError::AmbiguousContinuation);
        }
        let continued = trailing_slashes % 2 != 0;
        logical.extend_from_slice(&line[..line.len() - usize::from(continued)]);
        // Java also discards an unmatched backslash at end of input.
        if continued && !input.is_empty() {
            continue;
        }

        let (key, value) = split_property(&logical);
        let mut wanted_units = wanted_key.encode_utf16();
        let mut matches = true;
        decode(key, |unit| matches &= wanted_units.next() == Some(unit))?;
        if matches && wanted_units.next().is_none() {
            let buffer = effective.get_or_insert_with(Vec::new);
            buffer.clear();
            decode(value, |unit| buffer.push(unit))?;
        } else {
            decode(value, |_| {})?;
        }
        logical.clear();
    }
    Ok(effective)
}

fn take_natural_line<'a>(input: &mut &'a [u8]) -> &'a [u8] {
    let end = input
        .iter()
        .position(|&byte| matches!(byte, b'\r' | b'\n'))
        .unwrap_or(input.len());
    let (line, ending) = input.split_at(end);
    *input = match ending {
        [b'\r', b'\n', rest @ ..] | [_, rest @ ..] => rest,
        [] => ending,
    };
    line
}

fn whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | 0x0c)
}

fn trim_leading(bytes: &[u8]) -> &[u8] {
    let count = bytes.iter().take_while(|&&byte| whitespace(byte)).count();
    &bytes[count..]
}

fn separator(byte: u8) -> bool {
    matches!(byte, b'=' | b':')
}

fn split_property(line: &[u8]) -> (&[u8], &[u8]) {
    let mut escaped = false;
    for (index, &byte) in line.iter().enumerate() {
        if !escaped && (whitespace(byte) || separator(byte)) {
            let mut value = &line[index + 1..];
            if whitespace(byte) {
                value = trim_leading(value);
                if let [first, rest @ ..] = value
                    && separator(*first)
                {
                    value = rest;
                }
            }
            return (&line[..index], trim_leading(value));
        }
        escaped = !escaped && byte == b'\\';
    }
    (line, &[])
}

// Java strings are sequences of UTF-16 units, including unpaired surrogates.
// Bytes are Latin-1; decode escapes without transcoding or replacing any units.
fn decode(bytes: &[u8], mut emit: impl FnMut(u16)) -> Result<(), ParseError> {
    let mut bytes = bytes.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            emit(u16::from(byte));
            continue;
        }
        let unit = match bytes.next().ok_or(ParseError::MalformedEscape)? {
            b'u' => {
                let mut unit = 0;
                for _ in 0..4 {
                    let digit = bytes
                        .next()
                        .and_then(|byte| char::from(byte).to_digit(16))
                        .ok_or(ParseError::MalformedEscape)?;
                    unit = (unit << 4) | digit as u16;
                }
                unit
            }
            b't' => u16::from(b'\t'),
            b'n' => u16::from(b'\n'),
            b'r' => u16::from(b'\r'),
            b'f' => 0x0c,
            // For all other escapes Java drops the backslash.
            byte => u16::from(byte),
        };
        emit(unit);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expect(input: &[u8], key: &str, value: Option<&str>) {
        assert_eq!(
            effective_value(input, key).unwrap(),
            value.map(|text| text.encode_utf16().collect())
        );
    }

    #[test]
    fn uses_java_separators_and_byte_encoding() {
        expect(
            b"# ignore\\uQ\r! comment\\\n\r\n \x0ckey\t : \xff\x85\r",
            "key",
            Some("ÿ\u{85}"),
        );
        expect(
            br"key\ name\:\= = https\://host/a\\b",
            "key name:=",
            Some("https://host/a\\b"),
        );
        expect(
            br"\u006b\ey\u003a=\u0031\t\n\r\f",
            "key:",
            Some("1\t\n\r\x0c"),
        );
        expect(b"key\t= :value  ", "key", Some(":value  "));
        expect(b"key", "key", Some(""));
        expect(b"\xef\xbb\xbfkey=17", "key", None);
        expect(b"\xff\xfek\0e\0y\0=\0\x31\0", "key", None);
        assert_eq!(
            effective_value(br"key=\ud800", "key"),
            Ok(Some(vec![0xd800]))
        );
    }

    #[test]
    fn combines_lines_before_decoding_and_replaces_effective_keys() {
        expect(
            b"ke\\\r\n \ty:1\\\r\x0c7\rkey=18\n\\u006bey=21",
            "key",
            Some("21"),
        );
        expect(b"ke\\\r y:1\\\n 7", "key", Some("17"));
        expect(b"other=x\\\r\n key=99\r", "key", None);
        expect(b"other=x\\\n # not a comment\\\nkey=99", "key", None);
        expect(b"other=x\\\\\nkey=21", "key", Some("21"));
        expect(b"other=x\\\n  \nkey=21", "key", Some("21"));
        expect(b"key=21\\", "key", Some("21"));
        expect(b"key=21\\\r\n \t", "key", Some("21"));
    }

    #[test]
    fn rejects_cross_jdk_ambiguous_continuations() {
        for input in [
            b"\\\n# continued property on older JDKs\\\nkey=21".as_slice(),
            b"# odd comment backslash\\\r\n \t\\\\\rkey=21",
        ] {
            assert_eq!(
                effective_value(input, "key"),
                Err(ParseError::AmbiguousContinuation)
            );
        }
        expect(b"key=\\\n \\ \n", "key", Some(" "));
    }

    #[test]
    fn validates_the_entire_file_with_bounded_work() {
        for input in [
            br"key=\uu0031".as_slice(),
            br"\u00x1=17",
            b"key=17\nother=\\u1",
            b"key=\\uabc\\\nX",
        ] {
            assert_eq!(
                effective_value(input, "key"),
                Err(ParseError::MalformedEscape)
            );
        }
        let mut input = b"other=".to_vec();
        for _ in 0..(MAX_INPUT_BYTES / 3 - 2) {
            input.extend_from_slice(b"x\\\n");
        }
        input.resize(MAX_INPUT_BYTES, b'x');
        expect(&input, "key", None);
        input.push(b'x');
        assert_eq!(effective_value(&input, "key"), Err(ParseError::TooLarge));
    }
}

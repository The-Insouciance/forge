use std::cmp::Ordering;
use std::fmt;

use crate::requirement_input::MAX_INPUT_BYTES;

pub(crate) const MINIMUM_FIELD: &str = "cmake_minimum_required(VERSION)";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Declaration {
    NotDeclared,
    Unsupported,
    Declared {
        minimum: Version,
        policy_max: Option<Version>,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    TooLarge,
    InvalidText,
    Malformed,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Version {
    components: [u32; 4],
    count: usize,
}

impl Version {
    pub(crate) fn parse_argument(text: &str) -> Option<Self> {
        if text.len() > 43
            || text
                .split('.')
                .any(|part| part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        Self::parse(text)
    }

    pub(crate) fn parse_release(text: &str) -> Option<Self> {
        let version = Self::parse_argument(text)?;
        (version.count == 3 && version.components[2] < 20_000_000).then_some(version)
    }

    pub(crate) fn compare(&self, other: &Self) -> Ordering {
        self.components.cmp(&other.components)
    }

    fn parse(text: &str) -> Option<Self> {
        let mut components = [0; 4];
        let mut count = 0;
        for part in text.split('.') {
            let component = components.get_mut(count)?;
            if !part.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            *component = part.parse().ok()?;
            count += 1;
        }
        (count >= 2).then_some(Self { components, count })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(output, "{}", self.components[0])?;
        for component in &self.components[1..self.count] {
            write!(output, ".{component}")?;
        }
        Ok(())
    }
}

pub(crate) fn interpret(input: &[u8]) -> Result<Declaration, Error> {
    if input.len() > MAX_INPUT_BYTES {
        return Err(Error::TooLarge);
    }
    let text = str::from_utf8(input).map_err(|_| Error::InvalidText)?;
    if input.contains(&0) {
        return Err(Error::InvalidText);
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    match Prefix(text).declaration() {
        Ok(result) => Ok(result),
        Err(Stop::Unsupported) => Ok(Declaration::Unsupported),
        Err(Stop::Malformed) => Err(Error::Malformed),
    }
}

enum Stop {
    Unsupported,
    Malformed,
}

// A cursor over the leading syntax only. Unsupported tokens stop the scan;
// in particular, the reader never balances nested arguments or scans for a
// later command. The only retained arguments are borrowed slices.
struct Prefix<'a>(&'a str);

impl<'a> Prefix<'a> {
    fn declaration(&mut self) -> Result<Declaration, Stop> {
        let at_line_start = self.skip_trivia(true, true)?;
        if self.0.is_empty() {
            return Ok(Declaration::NotDeclared);
        }
        let rest = self
            .0
            .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
        let name = &self.0[..self.0.len() - rest.len()];
        if !name.eq_ignore_ascii_case("cmake_minimum_required") {
            return Err(Stop::Unsupported);
        }
        self.0 = rest;
        self.skip_horizontal();
        if !at_line_start || !self.consume("(") {
            return Err(Stop::Malformed);
        }

        let mut args = [None; 3];
        let mut count = 0;
        let mut separated = true;
        loop {
            separated = self.skip_trivia(separated, false)?;
            if self.consume(")") {
                break;
            }
            if self.0.starts_with('(') {
                return Err(Stop::Unsupported);
            }
            if !separated {
                return Err(Stop::Malformed);
            }
            let argument = self.argument()?;
            *args.get_mut(count).ok_or(Stop::Malformed)? = Some(argument);
            count += 1;
            separated = false;
        }
        self.finish_line()?;

        let [Some("VERSION"), Some(version), None | Some("FATAL_ERROR")] = args else {
            return Err(Stop::Malformed);
        };
        let (minimum, policy_max) = match version.split_once("...") {
            Some((minimum, policy_max)) => (
                Version::parse(minimum).ok_or(Stop::Malformed)?,
                Some(Version::parse(policy_max).ok_or(Stop::Malformed)?),
            ),
            None => (Version::parse(version).ok_or(Stop::Malformed)?, None),
        };
        if policy_max
            .as_ref()
            .is_some_and(|max| max.compare(&minimum).is_lt())
        {
            return Err(Stop::Malformed);
        }
        Ok(Declaration::Declared {
            minimum,
            policy_max,
        })
    }

    fn argument(&mut self) -> Result<&'a str, Stop> {
        let argument = if self.consume("\"") {
            match self.0.find(['"', '\\']) {
                Some(end) if self.0.as_bytes()[end] == b'"' => {
                    let (argument, rest) = self.0.split_at(end);
                    self.0 = &rest[1..];
                    argument
                }
                Some(_) => return Err(Stop::Unsupported),
                None => return Err(Stop::Malformed),
            }
        } else {
            let end = self
                .0
                .find([' ', '\t', '\r', '\n', '(', ')', '#'])
                .unwrap_or(self.0.len());
            let (argument, rest) = self.0.split_at(end);
            self.0 = rest;
            if argument.is_empty() {
                return Err(Stop::Malformed);
            }
            if argument.contains(['[', '"', '\\', ';']) {
                return Err(Stop::Unsupported);
            }
            argument
        };
        if argument.contains('$') {
            return Err(Stop::Unsupported);
        }
        Ok(argument)
    }

    fn finish_line(&mut self) -> Result<(), Stop> {
        self.skip_horizontal();
        if self.consume("#") {
            if bracket_open(self.0).is_some() {
                return Err(Stop::Unsupported);
            }
            self.skip_line_comment();
        }
        if self.0.is_empty() || self.newline() {
            Ok(())
        } else {
            Err(Stop::Malformed)
        }
    }

    // At file scope a bracket comment requires an actual newline before
    // the command, even if the comment itself spans lines. In an invocation
    // it does not stand in for whitespace before another argument either.
    fn skip_trivia(&mut self, mut separated: bool, file_scope: bool) -> Result<bool, Stop> {
        loop {
            let horizontal = self.skip_horizontal();
            if self.newline() || (horizontal && !file_scope) {
                separated = true;
            } else if self.consume("#") {
                if let Some(equals) = bracket_open(self.0) {
                    self.0 = &self.0[equals + 2..];
                    self.skip_bracket_comment(equals)?;
                    separated = false;
                } else {
                    self.skip_line_comment();
                }
            } else {
                return Ok(separated);
            }
        }
    }

    fn skip_bracket_comment(&mut self, equals: usize) -> Result<(), Stop> {
        // A failed candidate consumes the entire run of '=' bytes, but
        // leaves any following ']' as a possible new candidate.
        while let Some(close) = self.0.find(']') {
            let after = &self.0[close + 1..];
            self.0 = after.trim_start_matches('=');
            if after.len() - self.0.len() == equals && self.consume("]") {
                return Ok(());
            }
        }
        Err(Stop::Malformed)
    }

    fn skip_line_comment(&mut self) {
        self.0 = self.0.find('\n').map_or("", |end| &self.0[end..]);
    }

    fn skip_horizontal(&mut self) -> bool {
        let rest = self.0.trim_start_matches([' ', '\t']);
        let skipped = rest.len() != self.0.len();
        self.0 = rest;
        skipped
    }

    fn newline(&mut self) -> bool {
        self.consume("\n") || self.consume("\r\n")
    }

    fn consume(&mut self, token: &str) -> bool {
        if let Some(rest) = self.0.strip_prefix(token) {
            self.0 = rest;
            true
        } else {
            false
        }
    }
}

fn bracket_open(text: &str) -> Option<usize> {
    let after = text.strip_prefix('[')?;
    let rest = after.trim_start_matches('=');
    rest.starts_with('[').then_some(after.len() - rest.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supplied_versions_use_bounded_canonical_components() {
        let max = "4294967295.4294967295.4294967295.4294967295";
        assert_eq!(max.len(), 43);
        for text in ["0.0", "3.20.0", "3.20.1.2", max] {
            assert_eq!(Version::parse_argument(text).unwrap().to_string(), text);
        }
        assert!(Version::parse_argument(&format!("{max}0")).is_none());
        for text in [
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
            "3.2\n",
            "v3.2",
            "3.2-rc1",
            "3.2...4.0",
            "3.4294967296",
            "３.2",
        ] {
            assert!(Version::parse_argument(text).is_none(), "{text:?}");
        }
    }

    #[test]
    fn compares_numeric_components_without_using_the_display_count() {
        for (left, right, expected) in [
            ("3.9", "3.10", Ordering::Less),
            ("3.20", "3.20.0", Ordering::Equal),
            ("3.20.0", "3.20.0.0", Ordering::Equal),
            ("3.20.1", "3.20.0.4294967295", Ordering::Greater),
            ("3.20", "3.20.0.1", Ordering::Less),
            ("3.4294967295", "4.0", Ordering::Less),
        ] {
            let left = Version::parse_argument(left).unwrap();
            let right = Version::parse_argument(right).unwrap();
            assert_eq!(left.compare(&right), expected);
            assert_eq!(right.compare(&left), expected.reverse());
        }
    }

    fn versions(text: &str) -> (String, Option<String>) {
        let Declaration::Declared {
            minimum,
            policy_max,
        } = interpret(text.as_bytes()).unwrap()
        else {
            panic!("expected a literal declaration");
        };
        (minimum.to_string(), policy_max.map(|max| max.to_string()))
    }

    #[test]
    fn recognizes_documented_literal_forms() {
        for (text, minimum, policy_max) in [
            ("cmake_minimum_required(VERSION 3.20)", "3.20", None),
            ("CMAKE_MINIMUM_REQUIRED (VERSION 3.20.1)", "3.20.1", None),
            (
                "CmAkE_mInImUm_ReQuIrEd(\"VERSION\" \"3.20.1.2\" \"FATAL_ERROR\")",
                "3.20.1.2",
                None,
            ),
            (
                "\u{feff}\t# café\r\n\r\n  cmake_minimum_required(\r\n\tVERSION \"3.20...4.0\"\r\n FATAL_ERROR\r\n) # end\r\nproject(Fixture LANGUAGES C CXX)",
                "3.20",
                Some("4.0"),
            ),
            (
                "cmake_minimum_required(VERSION 03.020.0.0...3.20)",
                "3.20.0.0",
                Some("3.20"),
            ),
            (
                "cmake_minimum_required(VERSION 3.4294967295)",
                "3.4294967295",
                None,
            ),
        ] {
            assert_eq!(
                versions(text),
                (minimum.to_owned(), policy_max.map(str::to_owned))
            );
        }
    }

    #[test]
    fn reports_no_declaration_in_empty_and_comment_only_files() {
        for text in [
            "",
            "\u{feff}\t \r\n",
            "# cmake_minimum_required(VERSION 99.0)",
            "#[==[cmake_minimum_required(VERSION 99.0)]==]",
            "#[====== not a bracket opener",
        ] {
            assert_eq!(interpret(text.as_bytes()), Ok(Declaration::NotDeclared));
        }
    }

    #[test]
    fn skips_comments_without_interpreting_their_contents() {
        let text = concat!(
            "#[===[\n",
            "]==]\ncmake_minimum_required(VERSION 99.0)\n",
            "#[[this does not nest\n]==][===]====]===]\n",
            "#[== not a bracket opener\r\n",
            "cmake_minimum_required( # VERSION 99.0)\n",
            "  VERSION #[=[ a misleading ) ]=] 3.21 # 99.0\n",
            ") # trailing comment\n",
            "not lexed at all (\"",
        );
        assert_eq!(versions(text), ("3.21".to_owned(), None));
        assert_eq!(
            versions("#[=[ ]]=]\ncmake_minimum_required(VERSION 3.21)"),
            ("3.21".to_owned(), None),
        );
    }

    #[test]
    fn does_not_recover_from_unsupported_leading_syntax() {
        let nested = "(".repeat(100_000);
        for text in [
            "project(Fixture)\ncmake_minimum_required(VERSION 99.0)",
            "if(TRUE)\ncmake_minimum_required(VERSION 99.0)\nendif()",
            "function(f)\ncmake_minimum_required(VERSION 99.0)\nendfunction()\nf()",
            "macro(m)\ncmake_minimum_required(VERSION 99.0)\nendmacro()\nm()",
            "message(\"cmake_minimum_required(VERSION 99.0)\")",
            "message([=[ cmake_minimum_required(VERSION 99.0) ]=])",
            "unrelated(cmake_minimum_required(VERSION 99.0))",
            "\"cmake_minimum_required(VERSION 99.0)\"",
            "[=[cmake_minimum_required(VERSION 99.0)]=]",
            "cmake_minimum_required(VERSION ${MIN})",
            "cmake_minimum_required(VERSION \"${MIN}\")",
            "cmake_minimum_required(VERSION $ENV{MIN})",
            "cmake_minimum_required(VERSION $CACHE{MIN})",
            "cmake_minimum_required(VERSION $<IF:1,3.20,4.0>)",
            "cmake_minimum_required(VERSION $(MIN))",
            "cmake_minimum_required(VERSION (3.20))\ncmake_minimum_required(VERSION 3.20)",
            "cmake_minimum_required(VERSION(3.20))\ncmake_minimum_required(VERSION 3.20)",
            "cmake_minimum_required(${MINIMUM_ARGUMENTS})",
            "cmake_minimum_required(VERSION;3.20;FATAL_ERROR)",
            "cmake_minimum_required(VERSION [[3.20]])",
            "cmake_minimum_required(VERSION [===3.20)",
            "cmake_minimum_required(VERSION 3.20\\))",
            "cmake_minimum_required(VERSION \"3.\\\r\n20\")",
            "cmake_minimum_required(VERSION \"3.20\\\"99.0\")",
            "cmake_minimum_required(VERSION 3.\"20\")",
            "cmake_minimum_required(VERSION\"3.20\")",
            "cmake_minimum_required(VERSION 3.20) #[[not a line comment]]",
            &format!("cmake_minimum_required(VERSION 3.20 {nested}"),
        ] {
            assert_eq!(
                interpret(text.as_bytes()),
                Ok(Declaration::Unsupported),
                "{text}"
            );
        }
    }

    #[test]
    fn rejects_incomplete_or_malformed_literal_declarations() {
        for text in [
            "cmake_minimum_required",
            "cmake_minimum_required\n(VERSION 3.20)",
            "cmake_minimum_required(VERSION 3.20",
            "cmake_minimum_required(VERSION \"3.20)",
            "cmake_minimum_required(VERSION 3.20 # closing paren was commented out: )",
            "cmake_minimum_required(VERSION \"3.20\"FATAL_ERROR)",
            "cmake_minimum_required(VERSION 3.20))",
            "cmake_minimum_required(VERSION 3.20) message(oops)",
            "cmake_minimum_required(VERSION 3.20)\rproject(Fixture)",
            "#[[a\nbracket comment]]  cmake_minimum_required(VERSION 3.20)",
            "#[==[mismatched ]=]\ncmake_minimum_required(VERSION 3.20)",
            "cmake_minimum_required(VERSION #[[comment]]3.20)",
            "cmake_minimum_required()",
            "cmake_minimum_required(VERSION)",
            "cmake_minimum_required(VERSION \"\")",
            "cmake_minimum_required(version 3.20)",
            "cmake_minimum_required(VERSION 3.20 fatal_error)",
            "cmake_minimum_required(FATAL_ERROR VERSION 3.20)",
            "cmake_minimum_required(VERSION 3.20 FATAL_ERROR FATAL_ERROR)",
            "cmake_minimum_required(VERSION 3.20 nonsense)",
            "cmake_minimum_required(VERSION 3.20 \"FATAL_ERROR;extra\")",
        ] {
            assert_eq!(interpret(text.as_bytes()), Err(Error::Malformed), "{text}");
        }

        for version in [
            "3",
            "3.",
            ".20",
            "3.20.",
            "3.20.0.0.0",
            "3.20.0.4294967296",
            "4294967296.20",
            "+3.20",
            "3,-20",
            "3.-20",
            "3.２",
            "3.20rc1",
            "3.20.0x",
            "3.20...4.0.0x",
            "3.20..4.0",
            "3.20....4.0",
            "...4.0",
            "3.20...",
            "3.20...4.0...5.0",
            "3.20...4",
            "3.20...3.19.99",
            "3.20.0.2...3.20.0.1",
        ] {
            let text = format!("cmake_minimum_required(VERSION {version})");
            assert_eq!(
                interpret(text.as_bytes()),
                Err(Error::Malformed),
                "{version}"
            );
        }
    }

    #[test]
    fn handles_large_inputs_and_bracket_delimiters_with_bounded_work() {
        let equals = "=".repeat(4096);
        let nearly_closed = format!("]{}x", &equals[1..]);
        let mut text = format!("#[{equals}[");
        text.push_str(&nearly_closed.repeat(240));
        text.push_str(&format!("]{equals}]\ncmake_minimum_required(VERSION 3.20)"));
        assert_eq!(versions(&text), ("3.20".to_owned(), None));

        let mut text = "cmake_minimum_required(VERSION 3.20)\n#".to_owned();
        text.push_str(&"x".repeat(MAX_INPUT_BYTES - text.len()));
        assert_eq!(versions(&text), ("3.20".to_owned(), None));
        text.push('x');
        assert_eq!(interpret(text.as_bytes()), Err(Error::TooLarge));

        for input in [
            b"\xff\xfe".as_slice(),
            b"#\0\ncmake_minimum_required(VERSION 3.20)",
            b"cmake_minimum_required(VERSION 3.20)\n#\xff",
        ] {
            assert_eq!(interpret(input), Err(Error::InvalidText));
        }
    }
}

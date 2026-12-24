use std::fmt;

use toml::de::{DeTable, DeValue};
use toml_parser::Source;
use toml_parser::parser::{Event, EventKind, RecursionGuard, parse_document};

use crate::filesystem::CARGO_MANIFEST;
use crate::requirement_input::MAX_INPUT_BYTES;

const MAX_TOML_TOKENS: usize = 65_536;
const MAX_TOML_DEPTH: usize = 32;
const RUST_VERSION_KEY: &str = "rust-version";

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct SourceField {
    pub file: &'static str,
    pub field: &'static str,
}

pub(crate) const RUST_VERSION_SOURCE: SourceField = SourceField {
    file: CARGO_MANIFEST,
    field: "[package].rust-version",
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RustMinimum {
    pub version: RustVersion,
    pub source: SourceField,
}

impl RustMinimum {
    pub(crate) fn is_met_by(&self, supplied: &RustVersion) -> bool {
        supplied >= &self.version
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RustVersion {
    major: u64,
    minor: u64,
    patch: u64,
}

impl RustVersion {
    pub(crate) fn parse_compiler(text: &str) -> Option<Self> {
        // Three u64 components of at most 20 digits, plus two separators.
        if text.len() > 62 || text.bytes().filter(|&byte| byte == b'.').count() != 2 {
            return None;
        }
        Self::parse(text)
    }

    fn parse(text: &str) -> Option<Self> {
        fn number(component: &str) -> Option<u64> {
            if (component.len() > 1 && component.starts_with('0'))
                || !component.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            component.parse().ok()
        }

        let mut components = text.split('.');
        let major = number(components.next()?)?;
        let minor = number(components.next().unwrap_or("0"))?;
        let patch = number(components.next().unwrap_or("0"))?;
        components.next().is_none().then_some(Self {
            major,
            minor,
            patch,
        })
    }
}

impl fmt::Display for RustVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Requirement {
    Rust(RustMinimum),
    NotDeclared,
    VirtualWorkspace,
    Inherited,
    UnsupportedVersion,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum InterpretationError {
    TooLarge,
    TooComplex,
    InvalidUtf8,
    InvalidToml,
    InvalidPackage,
    InvalidWorkspace,
    InvalidRustVersion,
}

pub(crate) fn interpret(contents: &[u8]) -> Result<Requirement, InterpretationError> {
    use InterpretationError as Error;

    if contents.len() > MAX_INPUT_BYTES {
        return Err(Error::TooLarge);
    }
    let text = str::from_utf8(contents).map_err(|_| Error::InvalidUtf8)?;
    check_toml_budget(text)?;
    let table = DeTable::parse(text).map_err(|_| Error::InvalidToml)?;
    let manifest = DeValue::Table(table.into_inner());

    let Some(package) = manifest.get("package").map(|value| value.get_ref()) else {
        return match manifest.get("workspace").map(|value| value.get_ref()) {
            None => Ok(Requirement::NotDeclared),
            Some(DeValue::Table(_)) => Ok(Requirement::VirtualWorkspace),
            Some(_) => Err(Error::InvalidWorkspace),
        };
    };
    if !package.is_table() {
        return Err(Error::InvalidPackage);
    }
    let Some(declaration) = package.get(RUST_VERSION_KEY).map(|value| value.get_ref()) else {
        return Ok(Requirement::NotDeclared);
    };

    match declaration {
        DeValue::String(text) => {
            if let Some(version) = RustVersion::parse(text) {
                return Ok(Requirement::Rust(RustMinimum {
                    version,
                    source: RUST_VERSION_SOURCE,
                }));
            }
            if is_cargo_compatibility_version(text) {
                return Ok(Requirement::UnsupportedVersion);
            }
            Err(Error::InvalidRustVersion)
        }
        DeValue::Table(_)
            if declaration
                .get("workspace")
                .and_then(|v| v.get_ref().as_bool())
                == Some(true) =>
        {
            Ok(Requirement::Inherited)
        }
        _ => Err(Error::InvalidRustVersion),
    }
}

fn is_cargo_compatibility_version(text: &str) -> bool {
    // After Forge's bare parse fails, a full SemVer version can only have
    // decorations Cargo's RustVersion rejects. Do not retry it as a range.
    if semver::Version::parse(text).is_ok() || text.starts_with('^') {
        return false;
    }

    // Cargo accepts only a single caret comparator from its VersionReq fallback.
    // Parse exactly one, with no trailing input, and apply the prerelease rule.
    let Ok(comparator) = semver::Comparator::parse(text) else {
        return false;
    };
    comparator.op == semver::Op::Caret && comparator.pre.is_empty()
}

fn check_toml_budget(text: &str) -> Result<(), InterpretationError> {
    let tokens: Vec<_> = Source::new(text).lex().take(MAX_TOML_TOKENS + 1).collect();
    if tokens.len() > MAX_TOML_TOKENS {
        return Err(InterpretationError::TooComplex);
    }

    // The upstream guard caps literal nesting and each key path separately.
    // Before materializing a tree, also bound their *combined* depth. Use
    // grammar events so punctuation in strings and comments never counts.
    let mut depth: usize = 0;
    let mut key_segments = 0;
    let mut containers = Vec::new();
    let mut too_deep = false;
    let mut count_depth = |event: Event| {
        if too_deep {
            return;
        }
        match event.kind() {
            EventKind::StdTableOpen | EventKind::ArrayTableOpen => {
                depth = 0;
                key_segments = 0;
            }
            EventKind::StdTableClose | EventKind::ArrayTableClose => {
                // Every segment could be an array of tables (array + table).
                depth = 2 * std::mem::take(&mut key_segments);
            }
            EventKind::SimpleKey => key_segments += 1,
            EventKind::InlineTableOpen | EventKind::ArrayOpen => {
                let cost = 1 + std::mem::take(&mut key_segments);
                depth += cost;
                containers.push(cost);
            }
            EventKind::InlineTableClose | EventKind::ArrayClose => {
                // Syntax errors can produce unbalanced recovery events.
                depth = depth.saturating_sub(containers.pop().unwrap_or_default());
                key_segments = 0;
            }
            EventKind::Scalar => key_segments = 0,
            _ => {}
        }
        too_deep = depth + key_segments > MAX_TOML_DEPTH;
    };
    let mut invalid = false;
    parse_document(
        &tokens,
        &mut RecursionGuard::new(&mut count_depth, MAX_TOML_DEPTH as u32),
        &mut |_| invalid = true,
    );
    if too_deep {
        Err(InterpretationError::TooComplex)
    } else if invalid {
        Err(InterpretationError::InvalidToml)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use InterpretationError as Error;

    fn declared(major: u64, minor: u64, patch: u64) -> Result<Requirement, Error> {
        Ok(Requirement::Rust(RustMinimum {
            version: RustVersion {
                major,
                minor,
                patch,
            },
            source: RUST_VERSION_SOURCE,
        }))
    }

    #[test]
    fn interprets_bare_versions_with_one_to_three_components() {
        for (text, expected) in [
            ("1", declared(1, 0, 0)),
            ("1.85", declared(1, 85, 0)),
            ("1.85.2", declared(1, 85, 2)),
            ("1.18446744073709551615", declared(1, u64::MAX, 0)),
        ] {
            let manifest = format!("[package]\nrust-version = '{text}'");
            assert_eq!(interpret(manifest.as_bytes()), expected);
        }
    }

    #[test]
    fn compiler_versions_require_complete_bounded_numeric_components() {
        let max = "18446744073709551615.18446744073709551615.18446744073709551615";
        assert_eq!(max.len(), 62);
        assert_eq!(RustVersion::parse_compiler(max).unwrap().to_string(), max);
        assert_eq!(
            RustVersion::parse_compiler("0.0.0").unwrap().to_string(),
            "0.0.0"
        );
        for text in [
            "",
            "1",
            "1.2",
            "1..2",
            ".1.2",
            "1.2.",
            "1.2.3.4",
            "v1.2.3",
            "+1.2.3",
            "1.-2.3",
            "1.2.3 ",
            " 1.2.3",
            "1.2.3\n",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "1.２.3",
            "1.2.3-nightly",
            "1.2.3+build",
            "18446744073709551616.0.0",
            "0.18446744073709551616.0",
            "0.0.18446744073709551616",
        ] {
            assert_eq!(RustVersion::parse_compiler(text), None, "{text:?}");
        }
        assert_eq!(RustVersion::parse_compiler(&format!("{max}0")), None);
    }

    #[test]
    fn compares_compilers_with_normalized_minimums_numerically() {
        for (declared, supplied, meets) in [
            ("1.10", "1.9.0", false),
            ("1.10", "1.10.0", true),
            ("1.10", "1.10.1", true),
            ("1", "1.0.0", true),
            ("1.10.2", "1.10.1", false),
            ("1.99.99", "2.0.0", true),
            ("1.18446744073709551615", "1.18446744073709551614.0", false),
        ] {
            let manifest = format!("[package]\nrust-version = '{declared}'");
            let Requirement::Rust(minimum) = interpret(manifest.as_bytes()).unwrap() else {
                panic!("expected a Rust minimum");
            };
            let supplied = RustVersion::parse_compiler(supplied).unwrap();
            assert_eq!(minimum.is_met_by(&supplied), meets);
        }
    }

    #[test]
    fn uses_toml_key_semantics_and_ignores_irrelevant_fields() {
        for manifest in [
            "[\"pack\\u0061ge\"]\n'rust-version' = \"1.85\"",
            "\"package\" . \"rust-version\" = '1.85'",
            "package = { rust-version = '1.85', version = '99.0.0' }",
            concat!(
                "\u{feff}# commentaire\r\n[package]\r\n",
                "rust-version = '1.85' # commentaire\r\n",
                "name = 'café'\r\n",
                "description = \"dummy-credential\\u001b\"\r\n",
                "[dependencies.example]\r\nrust-version = '8.0'\r\n"
            ),
            "[workspace.package]\nrust-version = '2.0'\n[package]\nrust-version = '1.85'",
        ] {
            assert_eq!(interpret(manifest.as_bytes()), declared(1, 85, 0));
        }
    }

    #[test]
    fn distinguishes_absent_inherited_and_virtual_declarations() {
        for manifest in [
            "",
            "[package]\nversion = '99.0.0'\nedition = '2024'",
            "[dependencies.foo]\nrust-version = '9.0'",
            "[package.metadata]\nrust-version = '99.0.0'",
            "[workspace.package]\nrust-version = '2.0'\n[package]\nname = 'fixture'",
        ] {
            assert_eq!(interpret(manifest.as_bytes()), Ok(Requirement::NotDeclared));
        }
        for manifest in [
            "[package]\nrust-version.workspace = true",
            "package = { rust-version = { workspace = true } }",
            "[package.rust-version]\nworkspace = true",
        ] {
            assert_eq!(interpret(manifest.as_bytes()), Ok(Requirement::Inherited));
        }
        assert_eq!(
            interpret(b"[workspace.package]\nrust-version = '9.0'"),
            Ok(Requirement::VirtualWorkspace)
        );
    }

    #[test]
    fn rejects_malformed_data_without_recovering_a_partial_result() {
        for (manifest, expected) in [
            ("[package", Error::InvalidToml),
            (
                "[package]\nrust-version = '1.85'\nrust-version = '1.90'",
                Error::InvalidToml,
            ),
            (
                "package.rust-version = '1.85'\n[package]\nrust-version = '1.90'",
                Error::InvalidToml,
            ),
            (
                "[package]\nrust-version = '1.85'\n[other]\nkey = '\n",
                Error::InvalidToml,
            ),
            ("package = []", Error::InvalidPackage),
            ("workspace = false", Error::InvalidWorkspace),
            ("[package]\nrust-version = 1.85", Error::InvalidRustVersion),
            (
                "[package]\nrust-version = ['1.85']",
                Error::InvalidRustVersion,
            ),
            (
                "[package]\nrust-version.workspace = false",
                Error::InvalidRustVersion,
            ),
            (
                "[package]\nrust-version.workspace = 'true'",
                Error::InvalidRustVersion,
            ),
            ("[package]\nrust-version = {}", Error::InvalidRustVersion),
        ] {
            assert_eq!(interpret(manifest.as_bytes()), Err(expected));
        }
        assert_eq!(interpret(b"# \xff"), Err(Error::InvalidUtf8));
    }

    #[test]
    fn distinguishes_cargo_compatibility_syntax_from_invalid_versions() {
        for text in [
            " 1.85",
            "1.85 ",
            " ^ 1.85",
            " 1.85.0+build",
            "1.85.0+build ",
            " ^1.85.*",
            " ^1.*.x",
        ] {
            let manifest = format!("[package]\nrust-version = '{text}'");
            assert_eq!(
                interpret(manifest.as_bytes()),
                Ok(Requirement::UnsupportedVersion)
            );
        }
        for text in [
            "",
            "1..85",
            "1.2.3.4",
            "01.85",
            "1.085",
            "1.85.00",
            "1.８５",
            "1.85.*",
            "^1.85",
            ">=1.85",
            "1.85.0-nightly",
            "1.85.0+build",
            " 1.85.0-nightly",
            " private ",
            "18446744073709551616",
            "1.18446744073709551616",
            "1.85.18446744073709551616",
            " 1.85.18446744073709551616 ",
            " 1.85.. ",
            "1.85.0+ ",
            " 1.85.0+build..tag ",
            " 1.85.0+build_tag ",
            " 1.85.0.1+build ",
            " 1.85.x.0 ",
            " ^1.85.*.x ",
            " 1.85.* ",
            " 1.85 , 2.0 ",
            "^1.85 ",
        ] {
            let manifest = format!("[package]\nrust-version = '{text}'");
            assert_eq!(
                interpret(manifest.as_bytes()),
                Err(Error::InvalidRustVersion),
                "{text:?}"
            );
        }
    }

    #[test]
    fn bounds_tree_construction_before_materializing_toml() {
        let deep_key = "a.".repeat(1_000);
        let half_depth_key = "a.".repeat(MAX_TOML_DEPTH / 2);
        let many_values = "0,".repeat(MAX_TOML_TOKENS);
        for manifest in [
            format!("other = {}0{}", "[".repeat(1_000), "]".repeat(1_000)),
            format!("other = {}0{}", "{ a = ".repeat(1_000), " }".repeat(1_000)),
            format!("{deep_key}a = 0"),
            format!("[{deep_key}a]"),
            format!("[[{deep_key}a]]"),
            format!("[{half_depth_key}last]\nother = 0"),
            format!("other = {{ {half_depth_key}b = {{ {half_depth_key}c = 0 }} }}"),
            format!("other = [{many_values}]"),
            "\n".repeat(MAX_TOML_TOKENS),
        ] {
            assert!(manifest.len() < MAX_INPUT_BYTES);
            assert_eq!(interpret(manifest.as_bytes()), Err(Error::TooComplex));
        }

        let text = format!(
            "[package]\nrust-version = '1.85'\nother = '{}'",
            "[{{.".repeat(1_000)
        );
        assert_eq!(interpret(text.as_bytes()), declared(1, 85, 0));
        let accepted_depth = format!("other = {}0{}", "[".repeat(31), "]".repeat(31));
        assert_eq!(
            interpret(accepted_depth.as_bytes()),
            Ok(Requirement::NotDeclared)
        );
    }
}

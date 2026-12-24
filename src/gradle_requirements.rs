use std::fmt;
use std::num::NonZeroI32;

use crate::properties::{self, ParseError};

pub(crate) const DISTRIBUTION_FIELD: &str = "distributionUrl";
pub(crate) const DAEMON_FIELD: &str = "toolchainVersion";
const DISTRIBUTION_PREFIX: &str = "https://services.gradle.org/distributions/gradle-";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Declaration<T> {
    NotDeclared,
    Unsupported,
    Declared(T),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GradleError {
    Properties(ParseError),
    InvalidDistribution,
    InvalidDaemonVersion,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct GradleVersion {
    major: i32,
    minor: i32,
    patch: Option<i32>,
}

impl GradleVersion {
    pub(crate) fn parse_argument(bytes: &[u8]) -> Option<Self> {
        // Three nonnegative i32 components of up to 10 digits, plus two dots.
        if bytes.len() > 32 {
            return None;
        }
        let version = std::str::from_utf8(bytes).ok()?;
        match distribution_version(version)? {
            Declaration::Declared(version) => Some(version),
            Declaration::NotDeclared | Declaration::Unsupported => None,
        }
    }
}

impl fmt::Display for GradleVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}", self.major, self.minor)?;
        if let Some(patch) = self.patch {
            write!(formatter, ".{patch}")?;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct JavaLanguageVersion(NonZeroI32);

impl JavaLanguageVersion {
    pub(crate) fn parse_argument(text: &str) -> Option<Self> {
        if text.len() > 10 {
            return None;
        }
        Self::parse_bare(text)
    }

    fn parse_bare(text: &str) -> Option<Self> {
        decimal(text).and_then(NonZeroI32::new).map(Self)
    }
}

impl fmt::Display for JavaLanguageVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

pub(crate) fn distribution(contents: &[u8]) -> Result<Declaration<GradleVersion>, GradleError> {
    let Some(value) = property(
        contents,
        DISTRIBUTION_FIELD,
        GradleError::InvalidDistribution,
    )?
    else {
        return Ok(Declaration::NotDeclared);
    };
    if !is_distribution_reference(&value) {
        return Err(GradleError::InvalidDistribution);
    }
    let Some(file) = value.strip_prefix(DISTRIBUTION_PREFIX) else {
        return Ok(Declaration::Unsupported);
    };
    // Never decode URL escapes or accept alternate paths, queries or fragments.
    if file.contains(['/', '%', '?', '#']) {
        return Ok(Declaration::Unsupported);
    }
    let version = file
        .strip_suffix("-bin.zip")
        .or_else(|| file.strip_suffix("-all.zip"))
        .ok_or(GradleError::InvalidDistribution)?;
    distribution_version(version).ok_or(GradleError::InvalidDistribution)
}

fn property(
    contents: &[u8],
    field: &str,
    invalid: GradleError,
) -> Result<Option<String>, GradleError> {
    properties::effective_value(contents, field)
        .map_err(GradleError::Properties)?
        .map(|units| String::from_utf16(&units).map_err(|_| invalid))
        .transpose()
}

// Screen obvious malformed references, not arbitrary URI schemes. Only the
// fixed URL grammar above can produce a version; mirrors/paths stay unverified.
fn is_distribution_reference(value: &str) -> bool {
    if value.is_empty()
        || value
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || "<>\"{}|\\^`".contains(ch))
        || value.as_bytes().iter().enumerate().any(|(index, &byte)| {
            byte == b'%'
                && !value
                    .as_bytes()
                    .get(index + 1..index + 3)
                    .is_some_and(|escape| escape.iter().all(u8::is_ascii_hexdigit))
        })
    {
        return false;
    }

    let first_segment = value.split(['/', '?', '#']).next().unwrap_or_default();
    let Some((scheme, rest)) = first_segment.split_once(':') else {
        return true;
    };
    if !scheme.starts_with(|ch: char| ch.is_ascii_alphabetic())
        || !scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-.".contains(&byte))
    {
        return false;
    }
    if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") {
        return value[scheme.len() + 1..]
            .strip_prefix("//")
            .is_some_and(|tail| !tail.is_empty() && !tail.starts_with(['/', '?', '#']));
    }
    !rest.is_empty() || value.len() > first_segment.len()
}

fn decimal(text: &str) -> Option<i32> {
    if (text.len() > 1 && text.starts_with('0')) || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}

fn distribution_version(version: &str) -> Option<Declaration<GradleVersion>> {
    if matches!(
        version,
        "latest" | "release-candidate" | "release-nightly" | "nightly"
    ) {
        return Some(Declaration::Unsupported);
    }
    let (base, qualifier) = version.split_once('-').unwrap_or((version, ""));
    let mut components = base.split('.').map(decimal);
    let major = components.next()??;
    let minor = match components.next() {
        Some(number) => number?,
        None if base == version => return Some(Declaration::Unsupported),
        None => return None,
    };
    let patch = match components.next() {
        Some(number) => Some(number?),
        None => None,
    };
    let mut extra = false;
    for component in components {
        component?;
        extra = true;
    }
    if base != version && !is_gradle_qualifier(qualifier) {
        return None;
    }
    if base != version || extra || (major >= 9 && patch.is_none()) {
        return Some(Declaration::Unsupported);
    }
    Some(Declaration::Declared(GradleVersion {
        major,
        minor,
        patch,
    }))
}

fn is_gradle_qualifier(text: &str) -> bool {
    // Gradle allows a stage and build identifier, a snapshot marker or
    // timestamp, or both. None of these forms constitutes a stable release.
    if is_snapshot(text) {
        return true;
    }
    let Some((stage, after_stage)) = text.split_once('-') else {
        return false;
    };
    let (build, snapshot) = after_stage.split_once('-').unwrap_or((after_stage, ""));
    !stage.is_empty()
        && stage.bytes().all(|byte| byte.is_ascii_alphabetic())
        && !build.is_empty()
        && build
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && (build == after_stage || is_snapshot(snapshot))
}

fn is_snapshot(text: &str) -> bool {
    if text.eq_ignore_ascii_case("snapshot") {
        return true;
    }
    let (timestamp, offset) = text.split_once(['+', '-']).unwrap_or((text, ""));
    timestamp.len() == 14
        && timestamp.bytes().all(|byte| byte.is_ascii_digit())
        && (timestamp == text
            || (offset.len() == 4 && offset.bytes().all(|byte| byte.is_ascii_digit())))
}

pub(crate) fn daemon(contents: &[u8]) -> Result<Declaration<JavaLanguageVersion>, GradleError> {
    let Some(value) = property(contents, DAEMON_FIELD, GradleError::InvalidDaemonVersion)? else {
        return Ok(Declaration::NotDeclared);
    };
    if let Some(version) = JavaLanguageVersion::parse_bare(&value) {
        return Ok(Declaration::Declared(version));
    }
    if is_full_java_version(&value) {
        return Ok(Declaration::Unsupported);
    }
    Err(GradleError::InvalidDaemonVersion)
}

fn is_full_java_version(value: &str) -> bool {
    // Recognize legacy and full runtime versions without importing Gradle's
    // permissive major-prefix parser or treating the major alone as declared.
    let end = value.find(['-', '+', '_']).unwrap_or(value.len());
    let (base, suffix) = value.split_at(end);
    let mut numbers = base.split('.').map(decimal);
    let Some(Some(major)) = numbers.next() else {
        return false;
    };
    let minor = numbers.next();
    major > 0
        && (minor.is_some() || !suffix.is_empty())
        && minor.is_none_or(|number| number.is_some_and(|number| major != 1 || number > 0))
        && numbers.all(|number| number.is_some())
        && (suffix.is_empty()
            || suffix[1..].split(['-', '+', '_', '.']).all(|part| {
                !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric())
            }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distribution_arguments_use_the_same_stable_version_as_both_archive_variants() {
        for text in [
            "0.0",
            "8.14",
            "8.14.0",
            "8.2147483647.2147483647",
            "9.0.0",
            "2147483647.2147483647.2147483647",
        ] {
            let version = GradleVersion::parse_argument(text.as_bytes()).unwrap();
            assert_eq!(version.to_string(), text);
            let declared = Declaration::Declared(version);
            for archive in ["bin", "all"] {
                let properties =
                    format!("distributionUrl={DISTRIBUTION_PREFIX}{text}-{archive}.zip");
                assert_eq!(distribution(properties.as_bytes()).as_ref(), Ok(&declared));
            }
        }
        assert_ne!(
            GradleVersion::parse_argument(b"8.14"),
            GradleVersion::parse_argument(b"8.14.0")
        );
    }

    #[test]
    fn distribution_arguments_reject_invalid_and_unsupported_versions() {
        for text in [
            "",
            "8",
            "8..14",
            "8.14.",
            "8.14.0.1",
            "9.0",
            "09.0.0",
            "8.014",
            "8.14.00",
            "2147483648.0.0",
            "8.2147483648",
            "8.14.2147483648",
            "2147483647.2147483647.21474836470",
            "8.１４",
            "+8.14",
            "8.-14",
            " 8.14",
            "8.14 ",
            "8.14\n",
            "9.0.0-rc-1",
            "9.0.0+build",
            "latest",
            "https://services.gradle.org/distributions/gradle-8.14-bin.zip",
        ] {
            assert_eq!(
                GradleVersion::parse_argument(text.as_bytes()),
                None,
                "{text:?}"
            );
        }
        assert_eq!(GradleVersion::parse_argument(b"8.\xff"), None);
    }

    #[test]
    fn recognizes_complete_stable_distribution_urls() {
        for (archive, expected) in [
            ("8.14-bin.zip", "8.14"),
            ("8.14.3-all.zip", "8.14.3"),
            ("9.0.0-bin.zip", "9.0.0"),
        ] {
            let input = format!("distributionUrl={DISTRIBUTION_PREFIX}{archive}");
            let Declaration::Declared(version) = distribution(input.as_bytes()).unwrap() else {
                panic!("expected a declared Gradle version");
            };
            assert_eq!(version.to_string(), expected);
        }
        assert_eq!(
            distribution(b"distributionBase=GRADLE_USER_HOME"),
            Ok(Declaration::NotDeclared)
        );
    }

    #[test]
    fn refuses_to_extract_versions_from_unsupported_references() {
        for value in [
            "https://mirror.invalid/distributions/gradle-8.14-bin.zip",
            "https://services.gradle.org.invalid/distributions/gradle-8.14-bin.zip",
            "https://services.gradle.org:443/distributions/gradle-8.14-bin.zip",
            "https://user:secret@services.gradle.org/distributions/gradle-8.14-bin.zip",
            "https://services.gradle.org/other/gradle-8.14-bin.zip",
            "https://services.gradle.org/distributions/gradle-other/gradle-8.14-bin.zip",
            "https://services.gradle.org/distributions/gradle-8.14-bin.zip?token=secret",
            "https://services.gradle.org/distributions/gradle-8.14-bin.zip#secret",
            "https://services.gradle.org/distributions/gradle-%38.14-bin.zip",
            "file:///private/gradle-8.14-bin.zip",
            "../gradle-8.14-bin.zip",
        ] {
            let input = format!("distributionUrl={value}");
            assert_eq!(
                distribution(input.as_bytes()),
                Ok(Declaration::Unsupported),
                "{value}"
            );
        }

        for version in [
            "9.2",
            "9",
            "8.14.0.1",
            "9.0.0-rc-1",
            "9.0.0-SNAPSHOT",
            "9.0.0-20261201000000+0000",
            "9.0.0-milestone-2-SNAPSHOT",
            "latest",
        ] {
            let input = format!("distributionUrl={DISTRIBUTION_PREFIX}{version}-bin.zip");
            assert_eq!(
                distribution(input.as_bytes()),
                Ok(Declaration::Unsupported),
                "{version}"
            );
        }
    }

    #[test]
    fn rejects_malformed_distribution_declarations() {
        for file in [
            "-bin.zip",
            "8..14-bin.zip",
            "8.14.-bin.zip",
            "8.014-bin.zip",
            "9.2147483648.0-bin.zip",
            "8.14-rc--bin.zip",
            "8.14-foo.zip",
            "8.14-bin.zip.tail",
            "8.14-bin.zip ",
            "8.14%zz-bin.zip",
        ] {
            let input = format!("distributionUrl={DISTRIBUTION_PREFIX}{file}");
            assert_eq!(
                distribution(input.as_bytes()),
                Err(GradleError::InvalidDistribution),
                "{file}"
            );
        }
        for value in [
            "",
            "https://",
            "https:///missing-host",
            "https://bad host/path",
        ] {
            assert_eq!(
                distribution(format!("distributionUrl={value}").as_bytes()),
                Err(GradleError::InvalidDistribution)
            );
        }
    }

    #[test]
    fn distinguishes_daemon_versions_from_other_daemon_criteria() {
        assert_eq!(daemon(b"toolchainVendor=private\ntoolchainImplementation=J9\ntoolchainUrl.LINUX.AARCH64=file:/dummy"), Ok(Declaration::NotDeclared));
        for version in [1, 17, 21, i32::MAX] {
            let input = format!("toolchainVersion={version}\ntoolchainVendor=private");
            assert_eq!(
                daemon(input.as_bytes()),
                Ok(Declaration::Declared(JavaLanguageVersion(
                    NonZeroI32::new(version).unwrap()
                )))
            );
        }
        for text in ["1.8", "1.8.0_345", "17.0.1", "21-ea", "21.0.2+13-LTS"] {
            assert_eq!(
                daemon(format!("toolchainVersion={text}").as_bytes()),
                Ok(Declaration::Unsupported)
            );
        }
        for text in [
            "",
            "0",
            "-17",
            "+17",
            "017",
            "17 ",
            "17abc",
            "17.",
            "17..0",
            "abc",
            "2147483648",
            "1.0.1",
            "17.2147483648",
        ] {
            assert_eq!(
                daemon(format!("toolchainVersion={text}").as_bytes()),
                Err(GradleError::InvalidDaemonVersion),
                "{text}"
            );
        }
        assert_eq!(
            daemon(br"toolchainVersion=\uFF11\uFF17"),
            Err(GradleError::InvalidDaemonVersion)
        );
    }
}

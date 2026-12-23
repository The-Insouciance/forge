use std::io::ErrorKind;
use std::path::Path;

use crate::cargo_requirements::{self, InterpretationError, Requirement};
use crate::filesystem::{SkipReason, resolve_root};
use crate::gradle_requirements::{
    self, Declaration, GradleError, GradleVersion, JavaLanguageVersion,
};
use crate::requirement_input::{Input, ReadError, Root, Source};

pub(crate) struct Observation {
    pub source: Source,
    pub outcome: Result<State, Failure>,
}

pub(crate) enum State {
    Missing,
    Skipped(SkipReason),
    Cargo(Requirement),
    Distribution(Declaration<GradleVersion>),
    Daemon(Declaration<JavaLanguageVersion>),
}

pub(crate) enum Failure {
    Read(ReadError),
    FileType(SkipReason),
    Cargo(InterpretationError),
    Gradle(GradleError),
}

pub(crate) fn observe(path: &Path) -> Result<[Observation; 3], ErrorKind> {
    let root = Root::open(&resolve_root(path)?)?;
    Ok(
        [Source::Cargo, Source::Wrapper, Source::Daemon].map(|source| Observation {
            source,
            outcome: read(&root, source),
        }),
    )
}

fn read(root: &Root, source: Source) -> Result<State, Failure> {
    match root.read(source).map_err(Failure::Read)? {
        Input::Missing => Ok(State::Missing),
        Input::Skipped(reason) if source == Source::Cargo => Ok(State::Skipped(reason)),
        Input::Skipped(reason) => Err(Failure::FileType(reason)),
        Input::Contents(contents) => match source {
            Source::Cargo => cargo_requirements::interpret(&contents)
                .map(State::Cargo)
                .map_err(Failure::Cargo),
            Source::Wrapper => gradle_requirements::distribution(&contents)
                .map(State::Distribution)
                .map_err(Failure::Gradle),
            Source::Daemon => gradle_requirements::daemon(&contents)
                .map(State::Daemon)
                .map_err(Failure::Gradle),
        },
    }
}

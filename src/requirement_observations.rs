use std::io::ErrorKind;
use std::path::Path;

use crate::cargo_requirements::{self, InterpretationError, Requirement};
use crate::cmake_requirements;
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
    CMake(cmake_requirements::Declaration),
}

pub(crate) enum Failure {
    Read(ReadError),
    FileType(SkipReason),
    Cargo(InterpretationError),
    Gradle(GradleError),
    CMake(cmake_requirements::Error),
}

const SOURCES: [Source; 4] = [
    Source::Cargo,
    Source::Wrapper,
    Source::Daemon,
    Source::CMake,
];

pub(crate) fn observe(path: &Path) -> Result<[Observation; SOURCES.len()], ErrorKind> {
    let root = Root::open(&resolve_root(path)?)?;
    Ok(SOURCES.map(|source| observe_source(&root, source)))
}

pub(crate) fn observe_one(path: &Path, source: Source) -> Result<Observation, ErrorKind> {
    let root = Root::open(&resolve_root(path)?)?;
    Ok(observe_source(&root, source))
}

fn observe_source(root: &Root, source: Source) -> Observation {
    Observation {
        source,
        outcome: read(root, source),
    }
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
            Source::CMake => cmake_requirements::interpret(&contents)
                .map(State::CMake)
                .map_err(Failure::CMake),
        },
    }
}

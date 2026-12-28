# Contributing to Forge

## Issue to pull request

Start with an issue describing the problem and scope. Implement it on a focused
feature branch, run the relevant checks, review the full diff before committing,
and push a PR to `main` with a closing issue reference. When asked to integrate a
change, carry these routine steps and PR updates through without separate
approval for each. For independent investigations, use bounded delegation only
when it saves time; integrate and verify the results yourself.

The [specification](docs/specification.md) defines behavior, the
[architecture](docs/architecture.md) owns design boundaries, and the
[threat model](docs/threat-model.md) owns security constraints. Use idiomatic
Rust and justify new dependencies, including their licenses, transitive
dependencies, and build-time behavior. The
[release runbook](docs/release-candidates.md) owns archive verification and
release constraints; [distribution design](docs/distribution.md) owns channel
policy and the delivery roadmap.

Every change needs substantive independent review before merge. Review may be
AI-assisted; independent human review is encouraged and qualified human review
is strongly recommended for security-sensitive changes such as installation,
privilege boundaries, subprocess execution, and environment remediation.
Record what was reviewed and resolve findings before asking for merge
authorization. Passing CI is not a review. Do not approve your own changes or
approve on someone else's behalf.

The primary maintainer is [@itssuross](https://github.com/itssuross).
Only merge with explicit maintainer authorization for that PR. The `main`
ruleset requires an up-to-date PR, resolved review conversations, and the five
checks below, even though it requires zero approving reviews. Squash is the
only merge method; auto-merge is disabled. Do not bypass protections, force-push
protected refs, or delete them.

## Verification

Run from a trusted Forge checkout with rustup (the stable Rust, rustfmt and
Clippy versions are pinned in `rust-toolchain.toml`) and Python 3.11 or newer.
Use `python` in place of `python3` on Windows.

| When | Command | Coverage |
| --- | --- | --- |
| Routine editing | `python3 -B scripts/check.py quick` | Rust formatting and Python release-helper tests |
| Before opening a PR with Rust changes | `python3 -B scripts/check.py full` | Quick checks, locked Clippy and tests with all features, locked release build |
| Relevant Rust or packaging changes on macOS | `python3 -B scripts/check.py macos-arm64` | On native Apple Silicon from a clean checkout: quick checks, native Clippy and tests, release tests, and archive verification |
| Native release rehearsal | See the [release runbook](docs/release-candidates.md#rehearse-locally) | Native release tests, archive, runtime linkage, license inventory, and extracted-binary smoke |

Add focused regression coverage when existing tests would miss a failure. Tests
should not depend on the network, local ecosystem installations, or a
contributor's filesystem layout. For CLI changes, exercise the actual build
output, not `forge` from `PATH`. Native Apple Silicon evidence is local and
should identify the exact commit, OS version and result. Intel macOS is
unverified; a cross-build or Rosetta result is not native evidence.

### CI and status reporting

Every PR to `main` runs `Formatting`, `Native / Linux x64`,
`Native / Linux ARM64`, `Native / Windows x64` and `Native / Windows ARM64`
without path filters, including documentation-only changes. A new push cancels
superseded work for that PR; each `main` commit keeps its own run. Linux checks
GNU development and musl release behavior, including loaderless execution.
Native jobs verify the archive and exercise the direct installer against it
without uploading it by default. Run the [installer tests](docs/installers.md#maintainer-verification)
locally for installer changes. A same-repo
PR with the `distribution-compatibility` label can share its Linux archives
with non-required distribution jobs and run the Windows inbox-tool verifier
on the next PR CI run. Hosted macOS is not scheduled in routine CI. No shared
build cache is used; measure restore, save and build costs before proposing one.

Inspect the exact PR head's checks once with `gh pr checks PR`. If still in
progress, make at most one follow-up (within five minutes of starting
observation), then record unresolved checks with links rather than watching
indefinitely. For a diagnosed transient runner or service problem, retry only
the affected job (or failed jobs once capacity is restored). Fix implementation
failures before rerunning; a required failure or known unresolved regression
blocks merge.

Report: what changed, checks and platforms actually verified (with failures,
pending or unrun checks called out), issue/PR and run links, review outcome,
and the remaining blocker or next action. Forge contributors remain
responsible for understanding, testing and reviewing AI-assisted changes.

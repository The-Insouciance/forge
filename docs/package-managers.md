# Homebrew and WinGet metadata

Metadata generation is a read-only post-publication step, not a release
workflow. It needs no Rust, builds no binaries, and contacts neither package
registry. The CLI writes a new local directory; it does not edit a tap
checkout, commit, submit, tag, or publish anything. There are no published
packages. See [canonical release promotion](release-promotion.md) for the
independent release authorization and verification procedure.

## Generate from an exact stable release

Use a trusted checkout, Python 3.11+, and authenticated GitHub CLI with read
access. After an independently authorized immutable stable release exists,
download **all** assets for its exact tag into a new directory:

```sh
gh release download "$tag" --repo github.com/The-Insouciance/forge --dir "$assets"
python3 -B scripts/package_managers.py homebrew \
  --release "$release_id" --source "$full_commit" \
  --run "$candidate_run" --attempt "$candidate_attempt" \
  --ci-run "$ci_run" --ci-attempt "$ci_attempt" \
  --approved-sha256 "$approved_inventory_sha256" --assets "$assets" --output "$new_directory"
```

The numeric release ID, full protected-main commit, CI and candidate
run/attempts, and approved inventory digest are from the promotion record.
The committed stable version determines the exact `vMAJOR.MINOR.PATCH` tag.
The generator rejects drafts, mutable releases, a prerelease flag, mismatched
tags or bytes, stale or unavailable verification evidence, and missing or
unexpected assets. It uses both the candidate build attestation and GitHub's
immutable release attestation for the inventory, then pins the archive
digests from that inventory. No `Latest` URL, arbitrary download URL, local
checksum override, or fallback architecture is accepted as an input.

Use a nonexistent output path in an existing trusted directory. A failed
verification or interrupted write does not publish partial metadata. Retry
against the same release, digest, and assets; if the output is already
present, compare it or regenerate into a fresh directory. After a forced
termination, a dot-prefixed `.forge-metadata-*` staging directory may remain;
it is not an output tree or safe to submit. Keep the approved inventory
digest and verification evidence with each reviewed registry change.

Stable metadata never follows beta or nightly tags, even when a nightly
contains a stable Cargo version. Keep prerelease installs opt-in via the exact
archives as described in [distribution design](distribution.md). If
package-managed prereleases are added later, use separate formula names and
WinGet package identifiers; do not use the stable IDs or rely on WinGet's
manifest `Channel` to filter upgrades.

## Homebrew

The planned project-owned tap is `The-Insouciance/forge`, backed by a
separately authorized `The-Insouciance/homebrew-forge` repository. The
generated file is `Formula/insouciance-forge.rb`. Review each version bump
as a tap change, keeping history in Git. No Homebrew bottles or bot that
rebuilds the release are needed. Use [Homebrew tap trust and review
guidance](https://docs.brew.sh/How-to-Create-and-Maintain-a-Tap).

The formula selects the pinned Linux musl x64 or ARM64 tarball on native
Linux. It includes Apple Silicon only if present in the canonical inventory;
no Intel macOS formula asset is emitted. The binary stays at
`libexec/forge`, with build information and license materials retained in the
keg. Only the `insouciance-forge` symlink is linked into Homebrew's bin
directory. No shell setup, `forge` link, or Homebrew `link_overwrite` is
performed. The formula checks the shared alias before install or upgrade and
refuses an unrelated file or symlink, including a dangling link. Do not use
`brew link` or overwrite flags to bypass that check. Inspect the owner of
the existing entry before retrying. Homebrew does not resolve a similarly
named alias in another PATH directory; check command resolution without
moving PATH entries.

Once the tap and release are authorized and published, the lifecycle is:

```sh
brew tap The-Insouciance/forge
brew trust --formula The-Insouciance/forge/insouciance-forge  # after reviewing the tap formula
brew install The-Insouciance/forge/insouciance-forge
insouciance-forge --version
brew update
brew upgrade The-Insouciance/forge/insouciance-forge
brew uninstall The-Insouciance/forge/insouciance-forge
```

For a local rehearsal, run the following with a trusted native stable
[release candidate](release-candidates.md) and its adjacent checksum file:

```sh
python3 -B scripts/verify_homebrew.py --candidate "$archive"
```

The test copies the installed Homebrew checkout and runtime into an isolated
prefix, uses local formula and archive URLs, and never updates or writes to
the installed prefix. It tests the actual candidate without rebuilding,
a fixture upgrade, a truncated archive before retry, wrong checksums,
occupied and dangling links, removal, and a Foundry command stand-in. It
checks formula URL selection under simulated Linux x64 and ARM64. Apple Silicon also checks
refusal of a Linux-only formula. A local file rehearsal is not
a quarantined first launch test, an OS floor, or evidence for Intel macOS.
Do not add macOS to promotion without an approved Gatekeeper, signing and
notarization decision and native evidence on the systems to be advertised.

## WinGet

Select `winget` instead of `homebrew` in the generator. It requires **both**
native Windows x64 and ARM64 ZIP assets from the same verified release. The
current release policy selects neither; a Linux-only release produces no
WinGet output. The package identifier is `TheInsouciance.Forge`; output is
the version, default locale, and installer YAML under
`manifests/t/TheInsouciance/Forge/MAJOR.MINOR.PATCH/`. The [WinGet
manifest schema](https://learn.microsoft.com/windows/package-manager/package/manifest)
files specify user-scope portable ZIPs, the root-relative `forge.exe` inside
the unchanged ZIP, distinct x64 and ARM64 archive URLs and SHA-256 hashes,
in-place upgrades, and the `insouciance-forge` command alias. The versioned
`forge.exe` remains private when the alias is linked normally.

**Submission remains blocked.** The [WinGet 1.30.320 architecture code](https://github.com/microsoft/winget-cli/blob/v1.30.320/src/AppInstallerCommonCore/Architecture.cpp)
ranks native architecture ahead of emulation by default. The same client's
[portable implementation](https://github.com/microsoft/winget-cli/blob/v1.30.320/src/AppInstallerCLICore/PortableInstaller.cpp)
can remove an existing file at the shared alias destination, or append the
package directory to user PATH if it cannot create the alias symlink. In the
latter case this ZIP exposes `forge.exe`, not just the requested alias.
`ArchiveBinariesDependOnPath: false` avoids requesting this fallback but
cannot prohibit it. The manifest cannot perform a preflight or promise
collision safety in these cases. Do not submit until the supported client
path can fail safely without replacing an unrelated alias or exposing
`forge.exe`. Do not work around this by renaming or repacking the promoted
archive, forcing an overwrite, changing machine policy, or relying on PATH
order. Exact MSVC/SDK redistribution and stock native Windows verification
also remain required. Do not upload Windows candidates to public releases or
Actions artifacts; the [fs_at and clean-image gates](release-candidates.md#materials-and-release-limits)
are unchanged.

Before offering WinGet, test in disposable stock native x64 and ARM64 Windows
systems with the client versions to be supported. Keep the actual candidate
ZIPs and all rehearsal manifests private. Use a private test source for
registry-lifecycle tests of two exact package versions. For a local manifest
rehearsal, the operator may substitute URLs to the same bytes on a private
test server in **copies** of the manifests, and must use a VM already
configured to allow local manifests for installation.
Until Windows is eligible for promotion, a local test can call
`winget_manifests(version, downloads)` from `scripts/package_managers.py`
to render fixtures instead: supply a `Download(https_url, sha256)` for each
`WINGET_TARGETS` target, and write its three returned name/content pairs into
an otherwise empty version directory. Use the official packager's native ZIPs
and adjacent checksums, not a newly packed installer. This tests the renderer
and client only, not production provenance; never submit rehearsal files.
[Validate](https://learn.microsoft.com/windows/package-manager/winget/validate)
the version directory with `winget validate --manifest <dir>`; repeat with
an invalid architecture, bad hash syntax, and malformed YAML to check
rejection. On stock systems, also record `winget --info` and:

1. Install without an architecture override and record the selected URL and
   PE architecture. With a separate Foundry `forge.exe` on PATH, open a new
   shell and compare `Get-Command forge` before and after. Check that
   `insouciance-forge --version` runs and no Forge package directory is on PATH.
2. Try a wrong but well-formed SHA-256, an unsupported architecture, a
   pre-existing or replaced alias in the user Links directory, and an
   environment without usable symlinks. Require refusal without changing
   the prior install, foreign alias, or PATH. Treat the known alias and
   fallback behavior above as failures, not as supported modes.
3. Upgrade to an independently verified higher version. Interrupt a transfer
   and repeat without a hash bypass; the former version must still run
   and a retry must install the newer version. Inspect installed package
   and command resolution after any interruption before retrying.
4. Uninstall by exact package ID. Verify the package and its owned link
   are gone and Foundry and other PATH entries are unchanged.

## Local checks and Actions

`python3 -B scripts/check.py quick` runs the deterministic inventory and
metadata tests, including interrupted staging and malformed archive cases.
They use synthetic archives and mock only external provenance responses
and the future target policy. No new workflow, runners, registry secrets,
permissions, artifact uploads, or required checks are needed. Native
lifecycle rehearsals are separate; the Windows build runners are not
evidence from a clean, stock Windows installation.

For the optional offline WinGet schema test, use a separate Python
environment with PyYAML and jsonschema. Point `FORGE_WINGET_SCHEMA_DIR` to a
directory containing Microsoft's `defaultLocale`, `installer`, and
`version` JSON schemas from [1.12.0](https://github.com/microsoft/winget-cli/tree/v1.30.320/schemas/JSON/manifests/v1.12.0)
and [1.28.0](https://github.com/microsoft/winget-cli/tree/v1.30.320/schemas/JSON/manifests/v1.28.0),
using their original filenames. Then run
`python -B -m unittest discover -s scripts -p test_package_managers.py`. The
test checks all three documents against both schemas and exercises malformed
YAML, architecture names, hashes, and URLs. This does not replace native
`winget validate` or a clean-system installation.

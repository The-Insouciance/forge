# Distribution design

This is the release channel and registry delivery design, not a support policy.
No release channel is published. See [canonical promotion](release-promotion.md)
for the signed inventory, exact Linux musl x64 + ARM64 target set, and the
authorization gates for turning the verified candidate bytes into immutable
release assets without a rebuild. All channels use the archive format and
runtime rules in [release-candidates.md](release-candidates.md). The wider
rehearsal matrix is not a support promise; Intel macOS remains unverified and
Windows archives must not be uploaded publicly.

| Channel | Source and version | Promotion |
| --- | --- | --- |
| Stable | Explicitly published `vMAJOR.MINOR.PATCH` tag | Maintainer promotion of verified archives for that exact commit and version |
| Beta | Versioned `vMAJOR.MINOR.PATCH-beta.N` prerelease | Explicit prerelease promotion and opt-in installs; never overwrite a stable asset |
| Nightly | A validated `main` commit, identified by UTC committer date and full source SHA | Append an immutable prerelease only after the same gates pass; no moving tag or GitHub Latest alias |

No permanent beta or nightly branch is needed. Rust compiler channels are
separate from Forge release channels: release builds use the pinned stable
toolchain and stable features; current Rust beta and nightly can be used to
detect forward-compatibility regressions. Until the [direct installers](installers.md)
support prerelease or nightly selection, opt in by verifying and using the
exact archived executable. OS minimums advertised for any channel require
separate tests on those actual OS versions; the build host and compiler floor
are not enough.

## Implementation order

1. Automate candidate compatibility testing for each proposed OS and
   architecture, including the oldest OS version to be advertised. Run the
   extracted archive on native systems; include Intel macOS only after native
   evidence. Keep Rust beta/nightly compatibility probes separate from builds
   made with the validated stable pin.
2. Establish versioned candidate metadata and provenance tied to the exact
   source, workflow and archive digests. Verify provenance before promotion and
   resolve license and redistribution gaps before publishing affected archives.
3. Use the [direct installers](installers.md) for verified archives, including
   side-by-side Foundry use, upgrade, rollback, and removal.
4. Validate Homebrew and WinGet recipes and their end-to-end install, upgrade
   and uninstall behavior before registry submission.

## Command names and side-by-side installation

[Foundry ships `forge`](https://formulae.brew.sh/formula/foundry). A different
package identifier alone does not prevent a command collision.

| Option | Tradeoff |
| --- | --- |
| Primary `forge` with conflict detection | Preserves the CLI name and documentation. Use an explicit executable path when another `forge` already resolves; never replace it or change PATH priority silently. |
| Direct installers: `insouciance-forge` | Expose only the collision-safe command in a private bin directory; PATH changes are manual and append-only. |
| Package-manager command alias | Expose `insouciance-forge` by default when PATH is shared and the manager cannot reliably avoid shadowing. No machine-specific manual intervention is needed for a nonconflicting install. |

Keep `forge` (or `forge.exe`) in every archive. The direct installers retain
versioned private archives and never add a PATH entry. Before adding an entry
in a future channel, inspect both the destination (including links) and command
resolution (including aliases/functions and other executable directories).
Report the conflicting command without executing it. Prefer an explicit
`insouciance-forge` alias or an absolute path over replacing another package's
entry, elevating just to claim the name, or silently changing PATH precedence.
On update/remove, verify ownership and touch only Forge-owned files and links.

For Homebrew, keep `forge` in the formula's private `libexec` and expose only
`insouciance-forge` in its shared `bin` using the
[formula symlink support](https://docs.brew.sh/Formula-Cookbook). For WinGet,
evaluate a unique package ID and a portable alias `insouciance-forge` from a
ZIP with nested `forge.exe` via the [installer manifest](https://learn.microsoft.com/windows/package-manager/package/manifest).
Test real command resolution, collisions, upgrades and uninstall for each
delivery mechanism before offering it. No registry submission is authorized
by the direct installer work.

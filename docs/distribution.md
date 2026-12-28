# Distribution design

This is a design for future delivery, not an implemented installer, update
channel, or support policy. All channels should promote the same six archive
types described in [release-candidates.md](release-candidates.md); they should
not rename the binary, change the runtime policy, or rebuild different bytes
to promote a candidate.

| Channel | Source and version | Promotion |
| --- | --- | --- |
| Stable | Explicitly published `vMAJOR.MINOR.PATCH` tag | Maintainer promotion of verified archives for that exact commit and version |
| Beta | Versioned `vMAJOR.MINOR.PATCH-beta.N` prerelease | Explicit prerelease promotion and opt-in installs; never overwrite a stable asset |
| Nightly | A validated `main` commit, identified by date and full source SHA | Advance the nightly pointer only after all six native and packaging gates pass for that SHA; leave it on the previous successful build otherwise |

No permanent beta or nightly branch is needed. Rust compiler channels are
separate from Forge release channels: release builds use the pinned stable
toolchain and stable features; current Rust beta and nightly can be used to
detect forward-compatibility regressions. Before implementing promotion,
support prerelease versions in the archive packager, define an immutable
version/SHA-to-archive mapping, and authenticate the metadata, including
checksums. OS minimums advertised for any channel require separate tests on
those actual OS versions; the build host and compiler floor are not enough.

## Command names and side-by-side installation

[Foundry ships `forge`](https://formulae.brew.sh/formula/foundry). A different
package identifier alone does not prevent a command collision.

| Option | Tradeoff |
| --- | --- |
| Primary `forge` with conflict detection | Preserves the CLI name and documentation. Use an explicit executable path when another `forge` already resolves; never replace it or change PATH priority silently. |
| Optional `insouciance-forge` alias | Gives users and scripts a deterministic name alongside Foundry. A second name is opt-in when controlling the install destination; it is not a second binary or a new CLI identity. |
| Package-manager command alias | Expose `insouciance-forge` by default when PATH is shared and the manager cannot reliably avoid shadowing. No machine-specific manual intervention is needed for a nonconflicting install. |

Keep `forge` (or `forge.exe`) in every archive. Future shell and PowerShell
installers should first materialize a versioned private copy. Before adding a
PATH-facing entry, inspect both the destination (including links) and command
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
delivery mechanism before offering it. No installer or registry submission is
part of the runtime portability work.

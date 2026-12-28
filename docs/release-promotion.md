# Canonical release promotion

Promotion copies verified bytes, not build instructions. The only selected
publishing targets are **Linux musl x64 and ARM64**, together. There is no
override for partial sets or extra files. Apple Silicon is a rehearsal target,
not selected for publication; quarantined first launch, notarization policy and
OS floors still need a release decision. Intel macOS is proposed and unverified;
no cross-build or Rosetta result qualifies. Neither Windows architecture is
selected. Do not upload Windows ZIPs to this public repository, including
Actions artifacts, until exact MSVC and Windows SDK redistribution rights have
been established. See [rehearsal limits](release-candidates.md#materials-and-release-limits)
for the existing Mission 005E fs_at record and Windows clean-image gap.
No minimum OS versions are promised by the candidate checks.

## Identity and provenance

| Channel | Committed Cargo version | GitHub release tag | Publication |
| --- | --- | --- | --- |
| Stable | MAJOR.MINOR.PATCH | vMAJOR.MINOR.PATCH | Full release |
| Beta | MAJOR.MINOR.PATCH-beta.N | vMAJOR.MINOR.PATCH-beta.N | Prerelease, never Latest |
| Nightly | Exact committed stable or beta version | nightly-YYYY-MM-DD-FULL_SHA | Prerelease, never Latest |

Use canonical SemVer numbers (no leading zeroes) and update Cargo.toml and
Cargo.lock together on main before producing a new version. For nightly the
date is the UTC date of the Git **committer** timestamp; the full SHA prevents
same-day collisions. The nightly archive name and executable version still
report the committed Cargo version. Nightly archives must be selected through
their full tag and inventory, not by bare Cargo version or GitHub's Latest
alias. All channels use the same pinned stable Rust toolchain and native gates.
No release branches or nightly Rust builds are needed.

A future nightly index can resolve the newest *published, verified nightly*
by source order on protected main, not by creation time or mutable release
titles. Point to its full immutable tag and inventory digest; do not move a
nightly tag or overwrite assets. A failed or unverified main build produces
no new published nightly and does not advance selection. This mission does not
publish or maintain a mutable index.

The manually dispatched candidate workflow builds each target once and checks
its release suite, linkage, archived executable, loaderless execution and
native distribution matrix before upload. The seal job accepts only the
same-attempt outputs and successful **push** CI on the exact main commit. It
does not extract files to disk from those release archives or execute the
binaries. It produces canonical schema-v1 release-inventory.json. Each target
record names its archive and checksum sidecar, both digests, executable digest,
architecture, version, commit, workflow/run/attempt, the native job and required
steps in that attempt, and the paths and hashes of bundled license materials.
The linked native job logs contain OS, kernel and distro image IDs/digests.
The licensing record inventories the shipped material; it is not an SBOM or a
redistribution grant. The exact complete asset set is two archives, two
sidecars, and the inventory itself.

The seal job uses pinned actions/attest to sign all five filename/digest pairs
in one GitHub build provenance statement using GitHub OIDC/Sigstore. Only the
seal job gets id-token: write and attestations: write; native jobs only get
contents: read. The verifier uses the online GitHub attestation API with
GitHub CLI, pins repository, signer path and commit, source commit and exact
main ref, rules out self-hosted signers, and checks the certificate's run
invocation URI against the exact run and attempt. It checks the signed subject
set, independently queries GitHub for required CI/native step conclusions and
current attempts, then matches the bytes, archive metadata and license hashes
to the inventory. No job has contents: write or uses a long-lived signing key.
The trust root is GitHub and the reviewed workflow on protected main, including
its runner/tool inputs; an attestation is not a code audit or evidence of
reproducible binary builds. See GitHub's [artifact attestation guide](https://docs.github.com/en/actions/how-tos/secure-your-work/use-artifact-attestations/use-artifact-attestations)
and the [CLI verification policy](https://cli.github.com/manual/gh_attestation_verify).

The packager sorts files and normalizes timestamps, mode bits, tar uid/gid
and owner names, gzip timestamp and original name, and ZIP entry metadata.
CI packages actual archives as before, and Formatting tests assert identical
tar.gz and ZIP bytes for identical staged files despite different staging
locations, timestamps, permissions and input order. The repeatability guarantee
is for identical staged contents under the same packager/compression toolchain,
not across toolchains, compiler invocations, or different runs (embedded
BUILD-INFO.txt identifies the producing run/attempt).

## Read-only rehearsal

Use a trusted checkout with the current promotion policy, Python 3.11+, and an
up-to-date authenticated GitHub CLI (tested with 2.108.0). Use read access for
verification. Wait for the successful push CI for the intended main commit, note
its run ID and attempt, then dispatch the candidate from that exact main HEAD.
Record the candidate run and check its SHA; if main moved before dispatch, stop
rather than treating the other commit's CI as evidence. The `seal` job checks the
relationship independently. For an older already-produced commit, use its
retained candidate; a new dispatch targets the current main HEAD.

~~~sh
gh workflow run release-candidate.yml --repo github.com/The-Insouciance/forge --ref main \
  -f channel="$channel" -f ci_run="$ci_run" -f ci_attempt="$ci_attempt"

# Bash: substitute the approved input values from the exact workflow runs.
candidate=(--channel "$channel" --source "$source" --run "$run" --attempt "$attempt"
           --ci-run "$ci_run" --ci-attempt "$ci_attempt")
python3 -B scripts/promote_release.py prepare "${candidate[@]}" --assets "$asset_dir"
~~~

Supply a nonexistent output directory under an existing, trusted directory.
Only a fully validated set is moved into place. Retain the printed inventory
SHA-256, target set, source, tag and run URLs together. A tag, draft, repository
setting change, registry submission or published release is not required for
this check. Candidates expire after 14 days; missing or expired artifacts or
evidence, failed or skipped gates, a rerun that supersedes the attempt, or a
partial rerun make the attempt ineligible. If rerunning, rerun **all** jobs;
review any new inventory digest as a new candidate. Do not mix attempts, use
old unsigned archives, or rebuild during promotion.

For a fully local rehearsal, run
python3 -B -m unittest discover -s scripts -p test_release_promotion.py from
a trusted checkout. It uses synthetic archives and simulated GitHub responses
and does not call GitHub or run any payload.

## Future publication: explicit maintainer authorization only

This is the operator procedure, **not authorized by Mission 006F**. Separate
approval is needed to change repository settings or tag rules, push the exact
release tag, create/upload a draft, and publish it. The release authorization
must name the channel, exact tag, full source SHA, candidate run and attempt,
target set and the approved **inventory SHA-256**. Record the release notes
and compatibility/redistribution decision before staging. Use an authorized
publishing session only for the GitHub writes, not for build or validation;
there is no publishing workflow or automatic trigger. Serialize maintainers
and automation for the tag and draft from staging through publication. GitHub
does not lock a draft or atomically compare its assets at publication.

1. An authorized administrator enables
   [immutable releases](https://docs.github.com/en/code-security/concepts/supply-chain-security/immutable-releases)
   and confirms `enabled` is true from
   `gh api --hostname github.com repos/The-Insouciance/forge/immutable-releases`. Protect the tag
   namespace against updates and deletion; never move or reuse a release tag.
   If immutability is unavailable, stop. It only applies on publication.
2. After the read-only rehearsal and exact authorization, create an annotated
   tag for the approved full SHA and push that tag only. Create a **draft**
   using `gh release create "$tag" --draft --verify-tag --notes-file "$notes"`,
   with `--prerelease --latest=false` for beta/nightly. Use
   `--repo github.com/The-Insouciance/forge` explicitly on release commands. Upload the
   five staged files to that draft only (`gh release upload` without `--clobber`).
   Record the draft's numeric REST ID (`gh release view "$tag" --json databaseId`).
3. From the verification session, immediately before publication run the
   check below. Use a maintainer identity that can see drafts and credentials
   with Actions, Contents, Attestations and Administration read access (the
   latter is required by the immutable-settings API).

   ~~~sh
   python3 -B scripts/promote_release.py check-draft "${candidate[@]}" --assets "$asset_dir" \
     --draft "$draft_id" --approved-sha256 "$approved_digest"
   ~~~

   This repeats the provenance and current-attempt checks, compares the
   resolved tag commit, draft ID and prerelease state, and requires exactly
   the five fully uploaded assets with GitHub's reported SHA-256 digests.
   It neither creates nor publishes anything. On success and with explicit
   authorization, publish **that draft ID** without further asset/tag changes:

   ~~~sh
   # Set latest to false for beta/nightly; true only for the intended stable Latest release.
   gh api --hostname github.com --method PATCH "repos/The-Insouciance/forge/releases/$draft_id" \
     -F draft=false -f make_latest="$latest" --jq '{id, tag_name, draft, immutable, html_url}'
   ~~~

4. Confirm `immutable` is true and `draft` is false on the resulting release.
   Verify the signed release and each downloaded asset using
   `gh release verify "$tag"` and `gh release verify-asset "$tag" "$file"`
   (with `--repo github.com/The-Insouciance/forge`). GitHub's release attestation is distinct
   from the build attestation: it authenticates the published tag, commit and
   assets. Consumers can separately check an archive or inventory with
   `gh attestation verify FILE --hostname github.com --repo The-Insouciance/forge`, pinning the
   candidate signer workflow, source ref and commit as in the promotion
   verifier. Do not promote any mutable or unverifiable result to an index.
   See [release asset verification](https://cli.github.com/manual/gh_release_verify-asset).

### Interrupted promotion

Before publication the draft is private and mutable. After an interruption,
query the exact draft ID, confirm it is still a draft and the tag has not
moved, and compare every existing asset's name, state and digest to the approved
inventory before resuming. Upload only missing assets from the **same** verified
directory, never clobber. A bad digest, extra/duplicate asset or incomplete
starter upload requires separately authorized draft repair, not a policy
override. Rerun the full `check-draft`; it refuses a partial set. If the publish
request timed out, read the draft ID before retrying. If already published,
verify it as in step 4; do not replace its tag or assets. A bad published
immutable release is handled with incident response and a new version/tag,
never by rewriting the original bytes.

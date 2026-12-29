"""Generate local Homebrew or WinGet metadata for an immutable stable Forge release."""

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import zipfile

from package_release import PACKAGE
from promote_release import positive_int, validate_source, verify_published
from release_inventory import REPOSITORY, Selection, require, require_digest

HOMEPAGE = f"https://github.com/{REPOSITORY}"
DESCRIPTION = "Inspect a project's declared development requirements"
BREW_LINUX = {"arm": "aarch64-unknown-linux-musl", "intel": "x86_64-unknown-linux-musl"}
BREW_MAC = "aarch64-apple-darwin"
WINGET_TARGETS = {"x64": "x86_64-pc-windows-msvc", "arm64": "aarch64-pc-windows-msvc"}
WINGET_ID = "TheInsouciance.Forge"
WINGET_SCHEMA = "1.12.0"


@dataclass(frozen=True)
class Download:
    url: str
    sha256: str


def formula(version: str, downloads: dict[str, Download]) -> str:
    def source(target: str, indent: str) -> list[str]:
        asset = downloads[target]
        return [f"{indent}url {json.dumps(asset.url)}", f'{indent}sha256 "{asset.sha256}"']

    lines = [
        "class InsoucianceForge < Formula",
        f"  desc {json.dumps(DESCRIPTION)}",
        f'  homepage "{HOMEPAGE}"',
        f'  version "{version}"',
        '  license "Apache-2.0"',
        "",
        "  class AliasAvailable < Requirement",
        "    fatal true",
        "",
        "    satisfy(build_env: false) do",
        f'      command = HOMEBREW_PREFIX/"bin/{PACKAGE}"',
        "      next true unless command.exist? || command.symlink?",
        "",
        f'      linked = HOMEBREW_LINKED_KEGS/"{PACKAGE}"',
        "      next false unless command.symlink? && command.exist? && linked.directory?",
        "",
        f'      command.dirname.join(command.readlink).cleanpath == linked.realpath/"bin/{PACKAGE}"',
        "    end",
        "",
        "    def message",
        f'      "#{{HOMEBREW_PREFIX}}/bin/{PACKAGE} is occupied by another entry."',
        "    end",
        "  end",
        "",
        "  depends_on AliasAvailable => :build",
    ]
    if BREW_MAC in downloads:
        lines += ["", "  on_macos do", "    depends_on arch: :arm64", *source(BREW_MAC, "    "), "  end"]
    else:
        lines += ["", "  depends_on :linux"]
    lines += ["", "  on_linux do"]
    for arch, target in BREW_LINUX.items():
        requirement = "arm64" if arch == "arm" else "x86_64"
        lines += [
            f"    on_{arch} do",
            f"      depends_on arch: :{requirement}",
            *source(target, "      "),
            "    end",
        ]
    lines += ["  end"]

    lines += [
        "",
        '  skip_clean "libexec/forge"',
        "",
        "  def install",
        '    libexec.install "forge"',
        f'    bin.install_symlink libexec/"forge" => "{PACKAGE}"',
        '    prefix.install "LICENSE", "BUILD-INFO.txt", "licenses"',
        "  end",
        "",
        "  test do",
        f'    assert_equal "forge #{{version}}", shell_output("#{{bin}}/{PACKAGE} --version").strip',
        "  end",
        "end",
    ]
    return "\n".join(lines) + "\n"


def winget_manifests(version: str, downloads: dict[str, Download]) -> dict[str, str]:
    def document(schema: str, manifest_type: str, body: str) -> str:
        return (
            f"# yaml-language-server: $schema=https://aka.ms/winget-manifest.{schema}.{WINGET_SCHEMA}.schema.json\n\n"
            f"PackageIdentifier: {WINGET_ID}\n"
            f'PackageVersion: "{version}"\n'
            f"{body}"
            f"ManifestType: {manifest_type}\n"
            f"ManifestVersion: {WINGET_SCHEMA}\n"
        )

    installer = (
        "InstallerType: zip\n"
        "NestedInstallerType: portable\n"
        "NestedInstallerFiles:\n"
        "  - RelativeFilePath: forge.exe\n"
        f"    PortableCommandAlias: {PACKAGE}\n"
        "ArchiveBinariesDependOnPath: false\n"
        "Scope: user\n"
        "UpgradeBehavior: install\n"
        "Installers:\n"
    )
    for arch, target in WINGET_TARGETS.items():
        asset = downloads[target]
        installer += (f"  - Architecture: {arch}\n"
                      f"    InstallerUrl: {json.dumps(asset.url)}\n"
                      f'    InstallerSha256: "{asset.sha256.upper()}"\n')

    locale = (
        "PackageLocale: en-US\n"
        "Publisher: The Insouciance\n"
        f"PublisherUrl: {HOMEPAGE}\n"
        "PackageName: Insouciance Forge\n"
        f"PackageUrl: {HOMEPAGE}\n"
        "License: Apache-2.0\n"
        f"ShortDescription: {DESCRIPTION}\n"
        f"Moniker: {PACKAGE}\n"
    )
    return {
        f"{WINGET_ID}.yaml": document("version", "version", "DefaultLocale: en-US\n"),
        f"{WINGET_ID}.installer.yaml": document("installer", "installer", installer),
        f"{WINGET_ID}.locale.en-US.yaml": document("defaultLocale", "defaultLocale", locale),
    }


def render(manager: str, selection: Selection, inventory: dict) -> dict[Path, str]:
    require(selection.channel == "stable", "only stable releases may feed package managers")
    records = {row["target"]: row for row in inventory["artifacts"]}
    if manager == "homebrew":
        required = set(BREW_LINUX.values())
        optional = {BREW_MAC}
    else:
        require(manager == "winget", "unknown package manager")
        required = set(WINGET_TARGETS.values())
        optional = set()
    missing = required - records.keys()
    require(not missing, f"{manager} targets are not in the verified release: {', '.join(sorted(missing))}")
    downloads = {}
    for target in required | (optional & records.keys()):
        record = records[target]
        name = selection.archive(target)
        require(record["filename"] == name, "unexpected package asset filename")
        require_digest(record["sha256"], 64, "archive SHA-256")
        downloads[target] = Download(f"{HOMEPAGE}/releases/download/{selection.tag}/{name}", record["sha256"])
    if manager == "homebrew":
        return {Path("Formula", f"{PACKAGE}.rb"): formula(selection.version, downloads)}
    path = Path("manifests", WINGET_ID[0].lower(), *WINGET_ID.split("."), selection.version)
    return {path / name: data for name, data in winget_manifests(selection.version, downloads).items()}


def write_metadata(destination: Path, files: dict[Path, str]) -> None:
    require(not destination.exists() and not destination.is_symlink(), "output must not already exist")
    with tempfile.TemporaryDirectory(dir=destination.parent, prefix=".forge-metadata-") as temporary:
        staged = Path(temporary) / "metadata"
        for relative, contents in files.items():
            path = staged / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("x", encoding="utf-8", newline="\n") as output:
                output.write(contents)
        require(not destination.exists() and not destination.is_symlink(), "output must not already exist")
        staged.rename(destination)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("manager", choices=("homebrew", "winget"))
    parser.add_argument("--source", required=True)
    parser.add_argument("--run", type=positive_int, required=True)
    parser.add_argument("--attempt", type=positive_int, required=True)
    parser.add_argument("--ci-run", type=positive_int, required=True)
    parser.add_argument("--ci-attempt", type=positive_int, required=True)
    parser.add_argument("--release", type=positive_int, required=True, help="exact published GitHub release ID")
    parser.add_argument("--approved-sha256", required=True, help="approved inventory SHA-256")
    parser.add_argument("--assets", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()

    version, committed_at = validate_source(args.source)
    selection = Selection("stable", version, args.source, committed_at, args.run,
                          args.attempt, args.ci_run, args.ci_attempt)
    inventory = verify_published(selection, args.assets, args.release, args.approved_sha256)
    write_metadata(args.output, render(args.manager, selection, inventory))
    print(f"Generated {args.manager} metadata for {selection.tag} (inventory SHA-256: {args.approved_sha256}). "
          "Nothing published.")


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, tarfile.TarError, zipfile.BadZipFile,
            subprocess.SubprocessError) as error:
        sys.exit(f"Package metadata generation refused: {error}")

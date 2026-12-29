"""Rehearse Homebrew locally in a disposable copy; never touch the installed prefix."""

import argparse
import hashlib
from itertools import count
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tarfile
import tempfile

from package_managers import BREW_LINUX, BREW_MAC, Download, formula
from package_release import PACKAGE, TARGETS, archive_name, create_archive, sha256, verify_checksum
from release_inventory import require

TAP = "forge-rehearsal/local"
FORMULA = f"{TAP}/{PACKAGE}"


def run(*args, env=None, failure=None) -> str:
    result = subprocess.run(args, env=env, capture_output=True, encoding="utf-8", timeout=180)
    output = result.stdout + result.stderr
    if failure is None:
        require(result.returncode == 0, f"{args}:\n{output}")
    else:
        require(result.returncode != 0 and re.search(failure, output, re.IGNORECASE),
                f"{args}: expected {failure!r}, got {result.returncode}\n{output}")
    return result.stdout.strip()


def executable(path: Path, output: str) -> None:
    path.write_text(f"#!/bin/sh\nprintf '%s\\n' '{output}'\n", encoding="ascii")
    path.chmod(0o755)


def fixture(scratch: Path, version: str, target: str) -> Path:
    stage = scratch / "stage"
    stage.mkdir(exist_ok=True)
    (stage / "licenses").mkdir(exist_ok=True)
    (stage / "licenses/NOTICE").write_text("fixture notice\n", encoding="ascii")
    (stage / "LICENSE").write_text("fixture license\n", encoding="ascii")
    (stage / "BUILD-INFO.txt").write_text(f"Version: {version}\n", encoding="ascii")
    executable(stage / "forge", f"forge {version}")
    archive = scratch / archive_name(version, target)
    create_archive(archive, stage, ["forge", "BUILD-INFO.txt", "LICENSE", "licenses/NOTICE"], windows=False)
    return archive


def rehearse(scratch: Path, installed_brew: str, archive: Path, target: str, version: str) -> None:
    # The brew executable is reached via scratch/bin so Homebrew computes the
    # disposable prefix from that path and the separate repository from its target.
    repo = Path(run(installed_brew, "--repository"))
    sandbox_brew = scratch / "brew"
    run("git", "clone", "--quiet", "--shared", str(repo), str(sandbox_brew))
    for name in ("portable-ruby", "bundle"):
        relative = Path("Library", "Homebrew", "vendor", name)
        if (repo / relative).is_dir():
            shutil.copytree(repo / relative, sandbox_brew / relative, symlinks=True, dirs_exist_ok=True)
    bin_dir = scratch / "bin"
    bin_dir.mkdir()
    brew_path = bin_dir / "brew"
    brew_path.symlink_to(sandbox_brew / "bin" / "brew")
    early = scratch / "first-on-path"
    early.mkdir()
    env = {key: value for key, value in os.environ.items() if not key.startswith("HOMEBREW_")}
    for name in ("home", "cache", "logs", "work", "config"):
        (scratch / name).mkdir()
    env.update(
        HOME=str(scratch / "home"), XDG_CONFIG_HOME=str(scratch / "config"),
        PATH=os.pathsep.join((str(early), str(bin_dir), "/usr/bin", "/bin")),
        HOMEBREW_NO_AUTO_UPDATE="1", HOMEBREW_NO_INSTALL_FROM_API="1",
        HOMEBREW_NO_ANALYTICS="1", HOMEBREW_NO_INSTALL_CLEANUP="1",
        HOMEBREW_CACHE=str(scratch / "cache"), HOMEBREW_LOGS=str(scratch / "logs"),
        HOMEBREW_TEMP=str(scratch / "work"), GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
    )

    def brew(*args, **kwargs):
        return run(str(brew_path), *args, env=env, **kwargs)

    require(Path(brew("--prefix")) == scratch, "Homebrew did not pick up the disposable prefix")
    require(Path(brew("--cellar")) == scratch / "Cellar", "Homebrew did not pick up the disposable Cellar")
    brew("trust", "--tap", TAP)
    tap = sandbox_brew / "Library" / "Taps" / "forge-rehearsal" / "homebrew-local"
    recipe = tap / "Formula" / f"{PACKAGE}.rb"
    recipe.parent.mkdir(parents=True)
    run("git", "init", "--quiet", str(tap), env=env)
    # Homebrew expects a local core tap in no-API mode. This formula has no core dependencies.
    (sandbox_brew / "Library" / "Taps" / "homebrew" / "homebrew-core").mkdir(parents=True)

    # An earlier PATH entry and a separate file in the prefix model Foundry.
    executable(early / "forge", "Foundry first on PATH")
    executable(bin_dir / "forge", "Foundry in shared bin")
    foundry = (bin_dir / "forge").read_bytes()
    alias = bin_dir / PACKAGE

    def check_foundry():
        require(shutil.which("forge", path=env["PATH"]) == str(early / "forge"), "forge PATH precedence changed")
        require((bin_dir / "forge").read_bytes() == foundry, "shared forge was changed")

    all_targets = {*BREW_LINUX.values(), BREW_MAC}
    sequence = count()

    def write_formula(wanted: str, real: Path, *, bad_hash=False, truncated=False, linux_only=False):
        downloads = {}
        fixtures = scratch / f"fixtures-{next(sequence)}"
        fixtures.mkdir()
        for item in sorted(all_targets):
            if item == BREW_MAC and linux_only:
                continue
            file = real if item == target else fixture(fixtures, wanted, item)
            digest = sha256(file)
            if item == target and truncated:
                cut = fixtures / file.name
                cut.write_bytes(file.read_bytes()[:64])
                file = cut
            if item == target and bad_hash:
                digest = "0" * 64
            downloads[item] = Download(file.as_uri(), digest)
        recipe.write_text(formula(wanted, downloads), encoding="ascii")

    if target == BREW_MAC:
        write_formula(version, archive, linux_only=True)
        brew("install", FORMULA, failure=r"requires Linux|requires at least a URL")
        require(not alias.exists(), "unsupported host installed a link")

    write_formula(version, archive, bad_hash=True)
    brew("install", FORMULA, failure=r"SHA256 mismatch|checksum")
    require(not alias.exists(), "checksum failure installed a link")
    check_foundry()

    write_formula(version, archive)
    for arch, linux_target in BREW_LINUX.items():
        source = brew("ruby", "-e", 'require "formulary"; '
                      f'Homebrew::SimulateSystem.with(os: :linux, arch: :{arch}) do; '
                      f'puts Formulary.factory("{FORMULA}").stable.url; end')
        require(source.endswith("/" + archive_name(version, linux_target)),
                f"Homebrew did not select the {arch} Linux asset: {source}")
    executable(alias, "foreign alias")
    marker = alias.read_bytes()
    brew("install", FORMULA, failure=r"occupied by another entry")
    require(alias.is_file() and not alias.is_symlink() and alias.read_bytes() == marker,
            "Homebrew replaced the foreign alias")
    alias.unlink()
    dangling = scratch / "missing"
    alias.symlink_to(dangling)
    brew("install", FORMULA, failure=r"occupied by another entry")
    require(alias.is_symlink() and alias.readlink() == dangling, "Homebrew replaced a dangling alias")
    alias.unlink()

    brew("install", FORMULA)
    brew("test", FORMULA)
    require(run(str(alias), "--version", env=env) == f"forge {version}", "wrong installed binary")
    installed = alias.resolve(strict=True)
    require(installed == scratch / "Cellar" / PACKAGE / version / "libexec" / "forge",
            "unexpected public link destination")
    with tarfile.open(archive, "r:gz") as package, package.extractfile("forge") as binary:
        expected_sha256 = hashlib.file_digest(binary, "sha256").hexdigest()
    require(sha256(installed) == expected_sha256, "Homebrew changed the archived executable")
    require((installed.parents[1] / "LICENSE").is_file() and (installed.parents[1] / "licenses").is_dir(),
            "Homebrew did not retain the archive's license materials")
    check_foundry()

    major, minor, patch = map(int, version.split("."))
    next_version = f"{major}.{minor}.{patch + 1}"
    upgrade = fixture(scratch, next_version, target)
    write_formula(next_version, upgrade, truncated=True)
    brew("upgrade", FORMULA, failure=r"SHA256 mismatch|checksum")
    require(run(str(alias), "--version", env=env) == f"forge {version}", "failed upgrade changed active version")
    check_foundry()

    write_formula(next_version, upgrade)
    original_link = alias.readlink()
    alias.unlink()
    alias.symlink_to(dangling)
    brew("upgrade", FORMULA, failure=r"occupied by another entry")
    require(alias.is_symlink() and alias.readlink() == dangling, "upgrade replaced a dangling alias")
    alias.unlink()
    alias.symlink_to(original_link)
    brew("upgrade", FORMULA)
    require(run(str(alias), "--version", env=env) == f"forge {next_version}", "upgrade did not activate new version")
    check_foundry()
    brew("uninstall", FORMULA)
    require(not alias.exists() and not alias.is_symlink(), "uninstall left the public link")
    check_foundry()
    print(f"Passed Homebrew lifecycle ({brew('--version').splitlines()[0]}, {target}; "
          f"candidate {version}, synthetic upgrade {next_version}).")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", type=Path, required=True, help="trusted native archive and adjacent sidecar")
    parser.add_argument("--scratch-parent", type=Path, default=Path.home(),
                        help="parent for a disposable non-system Homebrew prefix")
    args = parser.parse_args()
    target = TARGETS.get(platform.system(), {}).get(platform.machine().lower())
    require(target in {*BREW_LINUX.values(), BREW_MAC}, "native Intel macOS and other targets are unverified")
    candidate = args.candidate.resolve(strict=True)
    version = candidate.name.removeprefix(f"{PACKAGE}-").removesuffix(f"-{target}.tar.gz")
    require(re.fullmatch(r"(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}", version) and
            candidate.name == archive_name(version, target), "expected a native stable release archive")
    verify_checksum(candidate, candidate.with_name(candidate.name + ".sha256"))
    brew = shutil.which("brew")
    require(brew, "Homebrew is not installed")
    with tempfile.TemporaryDirectory(prefix="forge-homebrew-", dir=args.scratch_parent) as directory:
        rehearse(Path(directory).resolve(), brew, candidate, target, version)


if __name__ == "__main__":
    main()

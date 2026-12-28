"""Run Forge's local and CI development checks from a trusted checkout."""

import argparse
from pathlib import Path
import platform
import shlex
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]


def run(*command: str) -> None:
    print(f"+ {shlex.join(command)}", flush=True)
    result = subprocess.run(command, cwd=ROOT)
    if result.returncode:
        raise SystemExit(result.returncode)


def quick() -> None:
    run("cargo", "fmt", "--all", "--", "--check")
    run(sys.executable, "-B", "-m", "unittest", "discover", "-s", "scripts")


def development(target: str | None) -> None:
    target_args = ("--target", target) if target else ()
    run("cargo", "clippy", "--locked", "--all-targets", "--all-features",
        *target_args, "--", "-D", "warnings")
    run("cargo", "test", "--locked", "--all-features", *target_args)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("quick", "dev", "full", "macos-arm64"))
    parser.add_argument("--target", help="explicit development target (dev only)")
    args = parser.parse_args()
    if args.target is not None and args.mode != "dev":
        parser.error("--target is only valid with dev")
    if args.mode == "macos-arm64" and (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        parser.error("macos-arm64 requires native Apple Silicon Python (not Rosetta)")

    if args.mode != "dev":
        quick()
    if args.mode != "quick":
        target = "aarch64-apple-darwin" if args.mode == "macos-arm64" else args.target
        development(target)
    if args.mode == "full":
        run("cargo", "build", "--locked", "--release")
    if args.mode == "macos-arm64":
        run(sys.executable, "-B", "scripts/package_release.py", "--test")


if __name__ == "__main__":
    try:
        main()
    except OSError as error:
        raise SystemExit(f"Cannot run verification: {error}") from None

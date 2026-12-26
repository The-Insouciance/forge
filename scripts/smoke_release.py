"""Exercise an extracted Forge executable without invoking ecosystem tools."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile


def smoke(binary: Path, version: str) -> None:
    if not binary.is_absolute() or not binary.is_file():
        raise ValueError("extracted executable must be an absolute file path")

    with tempfile.TemporaryDirectory(prefix="forge-release-smoke-") as temporary:
        fixture = Path(temporary)
        (fixture / "Cargo.toml").write_text(
            "[package]\nname = 'fixture'\nversion = '9.0.0'\nrust-version = '1.85'\n",
            encoding="utf-8",
        )
        environment = os.environ.copy()
        environment["PATH"] = ""

        def run(arguments: list[str], expected_status: int = 0) -> str:
            result = subprocess.run(
                [str(binary), *arguments],
                cwd=fixture,
                env=environment,
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                check=False,
                timeout=30,
            )
            if result.returncode != expected_status or result.stderr:
                raise RuntimeError(
                    f"forge {arguments!r}: expected exit {expected_status}, "
                    f"got {result.returncode}; stderr: {result.stderr!r}; "
                    f"stdout: {result.stdout!r}"
                )
            return result.stdout.decode("utf-8")

        def expect(actual: str, expected: str) -> None:
            if actual != expected:
                raise RuntimeError(f"unexpected output: {actual!r}; expected: {expected!r}")

        expect(run(["--version"]), f"forge {version}\n")
        help_text = run(["--help"])
        for text in ("Usage: forge [OPTION]", "inspect", "requirements", "doctor"):
            if text not in help_text:
                raise RuntimeError(f"help output missing {text!r}")
        expect(
            run(["inspect", str(fixture)]),
            "Detected candidate ecosystems:\n  Rust:\n    - Cargo.toml\n"
            "Project requirements have not been evaluated.\n",
        )
        expect(
            run(["requirements", str(fixture)]),
            "Declared requirements:\n  Rust >= 1.85.0\n"
            "    Source: Cargo.toml [package].rust-version\n\n"
            "Local environment has not been evaluated.\n",
        )
        for supplied, status, outcome in (
            ("1.85.0", 0, "meets"),
            ("1.84.0", 3, "falls below"),
        ):
            expect(
                run(["doctor", "--rustc-version", supplied, str(fixture)], status),
                f"User-provided Rust compiler version: {supplied}\n"
                "Declared Rust minimum: 1.85.0\n"
                "Source: Cargo.toml [package].rust-version\n"
                f"Result: the supplied version {outcome} the declared minimum.\n"
                "This check does not establish buildability or full project compatibility.\n",
            )


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: smoke_release.py ABSOLUTE_EXTRACTED_BINARY VERSION")
    smoke(Path(sys.argv[1]), sys.argv[2])
    print("Extracted executable smoke test passed.")

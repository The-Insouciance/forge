"""Version syntax shared by native candidate producers and verifiers."""

import re


NUMBER = r"(?:0|[1-9][0-9]*)"
RELEASE_VERSION = rf"{NUMBER}\.{NUMBER}\.{NUMBER}(?:-beta\.{NUMBER})?"


def release_version(value: str) -> str:
    if not re.fullmatch(RELEASE_VERSION, value):
        raise ValueError("expected MAJOR.MINOR.PATCH or MAJOR.MINOR.PATCH-beta.N")
    return value

#!/bin/sh
# The verifier uses the Python standard library; no user packages are loaded.
set -eu
case $0 in
    */*) script=$0 ;;
    *)
        script=$0
        if [ ! -f "$script" ]; then
            script=$(command -v "$0")
        fi
        ;;
esac
case $script in
    /*) ;;
    *) script=$PWD/$script ;;
esac
directory=$(CDPATH='' cd -P "${script%/*}" && pwd -P)
exec python3 -I "$directory/install-unix.py" "$@"

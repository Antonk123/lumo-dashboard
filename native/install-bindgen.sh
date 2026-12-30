#!/bin/sh
set -eu

lockfile="$(dirname "$0")/Cargo.lock"
version=$(awk -F '"' '
    /^\[\[package\]\]$/ { bindgen = 0 }
    $1 == "name = " { bindgen = ($2 == "wasm-bindgen") }
    bindgen && $1 == "version = " { version = $2; count++ }
    END {
        if (count != 1 || version !~ /^[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.+-]+)?$/)
            exit 1
        print version
    }
' "$lockfile") || {
    printf '%s\n' 'Expected exactly one wasm-bindgen version in native/Cargo.lock.' >&2
    exit 1
}

exec cargo install wasm-bindgen-cli --version "=$version" --locked --bin wasm-bindgen -j 4

#!/usr/bin/env bash
# Rebuild the two exact reference implementations from local Git objects.
set -euo pipefail
cd "$(dirname "$0")/.."
export NODE_IMAGE=${NODE_IMAGE:-lumo:bench-node}
export RUST_IMAGE=${RUST_IMAGE:-lumo:bench-rust}
export NATIVE_IMAGE=${NATIVE_IMAGE:-lumo:bench-native}
export ROUNDS=${ROUNDS:-5}
if [[ ${SKIP_BUILD:-0} != 1 ]]; then
    base=$(mktemp -d)
    trap 'rm -rf "$base"' EXIT
    git archive 5747ba6 | tar -xf - -C "$base"
    docker build --build-arg REVISION=5747ba6 -t "$NODE_IMAGE" "$base"
    docker build --build-arg REVISION=5747ba6 -f "$base/rust/Dockerfile" -t "$RUST_IMAGE" "$base"
    docker build --build-arg REVISION="$(git rev-parse --short HEAD)" -t "$NATIVE_IMAGE" -f native/Dockerfile .
fi
SKIP_BUILD=1 bash rust/compare.sh

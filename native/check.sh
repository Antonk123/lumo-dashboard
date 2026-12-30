#!/usr/bin/env bash
# The API suite needs Linux loopback aliases. The test image has the Node
# reference modules, with no network access at run time.
set -euo pipefail
cd "$(dirname "$0")/.."
image=${NATIVE_IMAGE:-lumo:native-check-$$}
runner="lumo:native-runner-$$"
scratch=$(mktemp -d)
container=
cleanup() {
  if [[ -n $container ]]; then docker rm -fv "$container" >/dev/null; fi
  rm -rf "$scratch"
  docker image rm "$runner" >/dev/null 2>&1 || true
  if [[ -z ${NATIVE_IMAGE:-} ]]; then docker image rm "$image" >/dev/null 2>&1 || true; fi
}
trap cleanup EXIT
if [[ -z ${NATIVE_IMAGE:-} ]]; then
  docker build -f native/Dockerfile --build-arg REVISION="$(git rev-parse --short HEAD)" -t "$image" .
fi
docker build --target test-base -f rust/Dockerfile -t "$runner" .
container=$(docker create "$image")
docker cp "$container:/lumo" "$scratch/lumo"
docker rm -v "$container" >/dev/null
container=
docker run --rm --network none -e LUMO_NATIVE_UI=1 \
  -v "$scratch/lumo:/lumo:ro" -v "$PWD/native/contract.mjs:/app/native/contract.mjs:ro" \
  "$runner" node --test test/*.test.mjs rust/parity.mjs native/contract.mjs

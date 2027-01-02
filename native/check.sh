#!/usr/bin/env bash
# The API suite needs Linux loopback aliases. The driver runs the release
# binary and Chromium without external network access.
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
  docker build --build-arg REVISION="$(git rev-parse --short HEAD)" -t "$image" .
fi
# CI sets NATIVE_UNIT=skip: its `unit` job runs this same stage beside these tests.
if [[ ${NATIVE_UNIT:-run} != skip ]]; then
  docker build --target unit --output type=cacheonly .
fi
# NATIVE_UI=skip runs the API suites only and leaves Chromium out of the driver image.
ui=${NATIVE_UI:-run}
docker build -f test/Dockerfile --target "$([[ $ui == skip ]] && echo api || echo browser)" -t "$runner" .
container=$(docker create "$image")
docker cp "$container:/lumo" "$scratch/lumo"
docker rm -v "$container" >/dev/null
container=
run_tests() {
  docker run --rm --network none --shm-size=512m \
    -v "$scratch/lumo:/lumo:ro" \
    "$runner" "$@"
}
run_tests node --test test/*.test.mjs test/parity.mjs native/contract.mjs
if [[ $ui != skip ]]; then run_tests npm run test:ui; fi

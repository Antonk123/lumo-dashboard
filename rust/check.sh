#!/usr/bin/env bash
# Build the embedded React app once per source revision. Run the same tests
# with the Rust executable in an isolated Linux environment.
set -euo pipefail
cd "$(dirname "$0")/.."
prefix="lumo:rust-test-$$"
images=()
cleanup() {
  if (( ${#images[@]} )); then docker image rm "${images[@]}" >/dev/null; fi
}
trap cleanup EXIT
for target in contract browser; do
  image="$prefix-$target"
  docker build --target "$target" -f rust/Dockerfile -t "$image" .
  images+=("$image")
  docker run --rm --network none --shm-size=512m "$image"
done

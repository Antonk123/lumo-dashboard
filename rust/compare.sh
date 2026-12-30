#!/usr/bin/env bash
# Run from any directory. The load generator and server share only loopback and
# the PID namespace so that we can sample the server separately from the client.
set -euo pipefail
cd "$(dirname "$0")/.."
node_image=${NODE_IMAGE:-lumo:bench-node}
rust_image=${RUST_IMAGE:-lumo:bench-rust}
images=("$node_image" "$rust_image")
if [[ -n ${NATIVE_IMAGE:-} ]]; then images+=("$NATIVE_IMAGE"); fi
if [[ ${SKIP_BUILD:-0} != 1 ]]; then
  docker build --build-arg REVISION="$(git rev-parse --short HEAD)" -f rust/node.Dockerfile -t "$node_image" .
  docker build --build-arg REVISION="$(git rev-parse --short HEAD)" -f rust/Dockerfile -t "$rust_image" .
fi
id=
cleanup() {
  if [[ -n "$id" ]]; then docker rm -fv "$id" >/dev/null; id=; fi
}
trap cleanup EXIT
for image in "${images[@]}"; do
  docker image inspect --format '{{index .RepoTags 0}} {{.Os}}/{{.Architecture}} image_bytes={{.Size}}' "$image"
done
measure() {
  local name=$1 image=$2 data=$3
  id=$(docker run -d --read-only --network none --no-healthcheck \
    -v "$data" "$image")
  for attempt in {1..100}; do
    if docker exec "$id" test -s "$data/setup-code"; then break; fi
    sleep 0.1
  done
  local password
  password=$(openssl rand -hex 24)
  local driver=(docker run --rm -i --read-only \
    --network "container:$id" --pid "container:$id" --no-healthcheck \
    -v "$PWD/rust/bench.mjs:/bench.mjs:ro" "$node_image" node /bench.mjs "$name")
  { printf '%s\n' "$password"; docker exec "$id" cat "$data/setup-code"; } | "${driver[@]}" seed
  # Keep enrollment outside the measured process.
  docker restart -t 1 "$id" >/dev/null
  printf '%s\n' "$password" | "${driver[@]}" measure
  cleanup
}
for ((round=1; round<=${ROUNDS:-3}; round++)); do
  echo "Round $round"
  if [[ -n ${NATIVE_IMAGE:-} ]]; then
    # Cycle the first server and reverse direction every three rounds.
    names=(node rust native)
    for ((slot=0; slot<3; slot++)); do
      index=$(( (round - 1 + ( ((round - 1) / 3) % 2 == 0 ? 1 : 2 ) * slot) % 3 ))
      measure "${names[$index]}" "${images[$index]}" /app/data
    done
    continue
  fi
  if ((round % 2)); then measure node "$node_image" /app/data; fi
  measure rust "$rust_image" /app/data
  if ((round % 2 == 0)); then measure node "$node_image" /app/data; fi
done

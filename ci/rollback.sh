#!/usr/bin/env bash
# Rehearse an image rollback with real writes on one volume: published release, candidate, published
# release again, candidate again. docs/DELIVERY.md states the contract.
set -euo pipefail
: "${LUMO_IMAGE:?}" "${GITHUB_SHA:?}" "${GITHUB_RUN_ID:?}"
# The nightly run tests dev from a run that GitHub starts on main.
revision=${LUMO_REVISION:-$GITHUB_SHA}
export COMPOSE_PROJECT_NAME="${ROLLBACK_PROJECT:-lumorb${GITHUB_RUN_ID}x${GITHUB_RUN_ATTEMPT:?}}"
export LUMO_PORT="${LUMO_PORT:-3187}" LUMO_LABEL='Rollback test'
url="http://127.0.0.1:$LUMO_PORT"
candidate=$LUMO_IMAGE

# Unset, compose.yaml names the published latest. LUMO_PUBLISHED_IMAGE picks another release.
published() {
  if [[ -n ${LUMO_PUBLISHED_IMAGE:-} ]]; then export LUMO_IMAGE=$LUMO_PUBLISHED_IMAGE; else unset LUMO_IMAGE; fi
}
published
if ! docker compose pull --quiet; then
  echo "::warning::Rollback test skipped: the published image cannot be pulled"
  exit 0
fi
old=$(docker image inspect --format '{{index .Config.Labels "org.opencontainers.image.revision"}}' \
  "$(docker compose config --images)")

state=$(mktemp)
backup=$(mktemp)
cleanup() {
  local status=$?
  if ((status)); then docker compose logs --no-color --tail 40 >&2 || true; fi
  docker compose down -v --remove-orphans
  rm -f "$state" "$backup"
}
trap cleanup EXIT

# The revision proves which image is up; the label proves the volume came along.
start() {
  echo "Rollback: starting revision $1 ($2)"
  docker compose up -d --wait --wait-timeout 90 --force-recreate
  node smoke.mjs "$url" "$1" 'Rollback test'
  # A later start must read the label from the volume, not from the environment.
  export LUMO_LABEL='Replacement'
}
phase() { node ci/rollback.mjs "$url" "$1" "$state"; }

start "$old" 'published, fresh volume'
LUMO_SETUP_CODE="$(docker compose exec -T lumo cat /app/data/setup-code)" phase seed
docker compose stop

export LUMO_IMAGE=$candidate
start "$revision" 'candidate'
phase upgraded
docker compose exec -T lumo /lumo backup create > "$backup"
docker compose exec -T lumo /lumo backup verify < "$backup"
docker compose stop

published
start "$old" 'rolled back'
phase rolled-back
docker compose stop

export LUMO_IMAGE=$candidate
start "$revision" 'candidate again'
phase forward
docker compose exec -T lumo /lumo backup verify < "$backup"
echo "Rollback: $old -> $revision -> $old -> $revision kept all data"

#!/usr/bin/env bash
# Upgrade the published release to the candidate image on the same volume, as a user's pull and up do.
set -euo pipefail
: "${LUMO_IMAGE:?}" "${GITHUB_SHA:?}" "${GITHUB_RUN_ID:?}"
# The nightly run tests dev from a run that GitHub starts on main.
revision=${LUMO_REVISION:-$GITHUB_SHA}
export COMPOSE_PROJECT_NAME="lumoup${GITHUB_RUN_ID}x${GITHUB_RUN_ATTEMPT:?}"
export LUMO_PORT="${LUMO_PORT:-3187}" LUMO_LABEL='Upgrade test'
url="http://127.0.0.1:$LUMO_PORT"
candidate=$LUMO_IMAGE
# Unset, compose.yaml names the published latest, which is what a new user starts.
unset LUMO_IMAGE
if ! docker compose pull --quiet; then
  echo "::warning::Upgrade test skipped: the published image cannot be pulled"
  exit 0
fi
trap 'docker compose down -v --remove-orphans' EXIT
docker compose up -d --wait --wait-timeout 90
# Only API calls that the released image has may run before the switch.
LUMO_TEST_PASSWORD="$(node -p 'crypto.randomUUID()')"
LUMO_SETUP_CODE="$(docker compose exec -T lumo cat /app/data/setup-code)"
export LUMO_TEST_PASSWORD LUMO_SETUP_CODE
node ci/first-run.mjs "$url" setup
export LUMO_IMAGE="$candidate"
LUMO_LABEL='Replacement' docker compose up -d --wait --wait-timeout 90
# The candidate revision proves the switch; the old label proves the volume came along.
node smoke.mjs "$url" "$revision" 'Upgrade test'
node ci/first-run.mjs "$url" login

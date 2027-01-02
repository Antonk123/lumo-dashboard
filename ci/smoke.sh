#!/usr/bin/env bash
set -euo pipefail
: "${LUMO_IMAGE:?}" "${GITHUB_SHA:?}" "${GITHUB_RUN_ID:?}"
# The nightly run tests dev from a run that GitHub starts on main.
revision=${LUMO_REVISION:-$GITHUB_SHA}
export COMPOSE_PROJECT_NAME="lumoci${GITHUB_RUN_ID}x${GITHUB_RUN_ATTEMPT:?}"
export LUMO_PORT=3187 LUMO_LABEL="Delivery test"
backup=$(mktemp)
trap 'rm -f "$backup"; docker compose down -v --remove-orphans' EXIT
docker compose up --wait --wait-timeout 90 --no-build
docker compose exec -T lumo /lumo doctor
node smoke.mjs http://127.0.0.1:3187 "$revision" 'Delivery test'
# Enroll through the published port as the README describes and save an app to the dashboard.
# Every later `login` signs in again and requires that app, after replacement and after restore.
LUMO_TEST_PASSWORD="$(node -p 'crypto.randomUUID()')"
LUMO_SETUP_CODE="$(docker compose exec -T lumo cat /app/data/setup-code)"
export LUMO_TEST_PASSWORD LUMO_SETUP_CODE
node ci/first-run.mjs http://127.0.0.1:3187 setup
LUMO_LABEL='Replacement' docker compose up --wait --wait-timeout 90 --force-recreate --no-build
node smoke.mjs http://127.0.0.1:3187 "$revision" 'Delivery test'
node ci/first-run.mjs http://127.0.0.1:3187 login
# Lose the volume, then bring the account and settings back from the backup file alone.
docker compose exec -T lumo /lumo backup create > "$backup"
docker compose exec -T lumo /lumo backup verify < "$backup"
docker compose down -v
LUMO_LABEL='Empty volume' docker compose up --wait --wait-timeout 90 --no-build
node smoke.mjs http://127.0.0.1:3187 "$revision" 'Empty volume'
docker compose exec -T lumo /lumo backup restore < "$backup"
LUMO_LABEL='Empty volume' docker compose up --wait --wait-timeout 90 --force-recreate --no-build
node smoke.mjs http://127.0.0.1:3187 "$revision" 'Delivery test'
node ci/first-run.mjs http://127.0.0.1:3187 login

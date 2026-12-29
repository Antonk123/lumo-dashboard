#!/usr/bin/env bash
set -euo pipefail
: "${LUMO_IMAGE:?}" "${GITHUB_SHA:?}" "${GITHUB_RUN_ID:?}"
export COMPOSE_PROJECT_NAME="lumoci${GITHUB_RUN_ID}x${GITHUB_RUN_ATTEMPT:?}"
export LUMO_PORT=3187 LUMO_LABEL="Delivery test"
trap 'docker compose down -v --remove-orphans' EXIT
docker compose up --wait --wait-timeout 90 --no-build
node smoke.mjs http://127.0.0.1:3187 "$GITHUB_SHA" 'Delivery test'
# Enroll through the published port as the README describes, then sign in again after replacement.
LUMO_TEST_PASSWORD="$(node -p 'crypto.randomUUID()')"
LUMO_SETUP_CODE="$(docker compose exec -T lumo cat /app/data/setup-code)"
export LUMO_TEST_PASSWORD LUMO_SETUP_CODE
node ci/first-run.mjs http://127.0.0.1:3187 setup
LUMO_LABEL='Replacement' docker compose up --wait --wait-timeout 90 --force-recreate --no-build
node smoke.mjs http://127.0.0.1:3187 "$GITHUB_SHA" 'Delivery test'
node ci/first-run.mjs http://127.0.0.1:3187 login

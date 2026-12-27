#!/usr/bin/env bash
set -euo pipefail
: "${LUMO_IMAGE:?}" "${GITHUB_SHA:?}" "${GITHUB_RUN_ID:?}"
export COMPOSE_PROJECT_NAME="lumoci${GITHUB_RUN_ID}x${GITHUB_RUN_ATTEMPT:?}"
export LUMO_PORT=3187 LUMO_LABEL="Delivery test"
trap 'docker compose down -v --remove-orphans' EXIT
docker compose up --wait --wait-timeout 90 --no-build
node smoke.mjs http://127.0.0.1:3187 "$GITHUB_SHA" 'Delivery test'
LUMO_LABEL='Replacement' docker compose up --wait --wait-timeout 90 --force-recreate --no-build
node smoke.mjs http://127.0.0.1:3187 "$GITHUB_SHA" 'Delivery test'

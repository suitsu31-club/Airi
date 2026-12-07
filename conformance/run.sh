#!/usr/bin/env bash
# Runs the OpenID conformance suite's Config OP and Basic OP plans against
# Airi, built from this checkout. README.md says what it needs and how to
# read the results. `--keep` leaves the stack up afterwards.
set -euo pipefail
cd "$(dirname "$0")"

keep=false
[ "${1:-}" = --keep ] && keep=true

export SUITE_TAG=${SUITE_TAG:-release-v5.3.5}
EDGE_SECRET=$(openssl rand -base64 32)
MAILER_SECRET_KEY=$(openssl rand -base64 32)
RUNNER_UID=$(id -u)
RUNNER_GID=$(id -g)
export EDGE_SECRET MAILER_SECRET_KEY RUNNER_UID RUNNER_GID

# The suite's command-line runner, once per tag.
scripts=.suite/$SUITE_TAG/scripts
if [ ! -f "$scripts/run-test-plan.py" ]; then
  mkdir -p "$scripts/certs-keys"
  for file in run-test-plan.py conformance.py test_plan_parser.py; do
    curl -fsSL -o "$scripts/$file" \
      "https://gitlab.com/openid/conformance-suite/-/raw/$SUITE_TAG/scripts/$file"
  done
fi

docker compose down --volumes --remove-orphans
docker compose build app-server dashboard

manage() { docker compose run --rm app-server manage-tool "$@"; }
manage migrate up
manage config seed
manage config set @base/site_metadata '{"web_origin":"https://airi.test:9443"}'
manage config set @connection/application_connection '{"issuer":"https://airi.test:9443"}'
# The suite signs one user in dozens of times from one address.
manage config set @auth/fail_to_ban '{"enabled":false}'
manage iggy provision
manage permissions sync

docker compose up -d app-server dashboard caddy mongodb server nginx

# Wait until a command succeeds, for at most the given seconds.
wait_for() {
  local seconds=$1
  shift
  until "$@" >/dev/null 2>&1; do
    seconds=$((seconds - 2))
    if [ "$seconds" -le 0 ]; then
      echo "error: timed out waiting for: $*" >&2
      docker compose logs --no-color --tail 50 >&2
      exit 1
    fi
    sleep 2
  done
}
wait_for 120 curl -fs http://127.0.0.1:18089/readyz
wait_for 120 curl -fsk --resolve airi.test:9443:127.0.0.1 https://airi.test:9443/sign-in
wait_for 300 curl -fsk https://localhost.emobix.co.uk:8443/api/runner/available

link=$(manage admin create --username conformance --display-name Conformance \
  | grep -o 'https://airi.test:9443/enrol/link/[^[:space:]]*')
(cd ../typescript/e2e && ENROL_LINK="$link" bun run conformance:seed)

mkdir -p results
status=0
docker compose run --rm runner \
  --verbose --export-dir results \
  --expected-failures-file expected-failures.json \
  --expected-skips-file expected-skips.json \
  'oidcc-config-certification-test-plan' config.json \
  'oidcc-basic-certification-test-plan[server_metadata=discovery][client_registration=static_client]' config.json \
  || status=$?

if [ "$status" -ne 0 ]; then
  docker compose logs --no-color > results/compose.log 2>&1
fi
if ! $keep; then
  docker compose down --volumes
fi
exit "$status"

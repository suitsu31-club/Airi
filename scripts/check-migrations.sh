#!/usr/bin/env bash
# Checks migrations/ against a scratch database in compose.test.yaml's
# PostgreSQL: every migration applies from empty, and every .down.sql
# restores the schema its .up.sql changed. Needs sqlx-cli 0.9
# (`cargo install sqlx-cli --version 0.9.0`).
set -euo pipefail
cd "$(dirname "$0")/.."

db=airi_migration_check
url="postgres://airi:airi@127.0.0.1:15432/$db"
pg() { docker compose -f compose.test.yaml exec -T postgres "$@"; }
migrate() { cargo sqlx migrate "$1" --source migrations --database-url "$url" --no-dotenv --target-version "$2"; }
# The schema, without what differs between two dumps of one schema: the
# \restrict token, and the position a re-added column takes.
schema() {
  pg pg_dump --username airi --schema-only --no-owner --no-privileges \
      --exclude-table=_sqlx_migrations "$db" \
    | grep -vE '^\\(un)?restrict ' | sed -e 's/,$//' | sort
}

pg dropdb --username airi --if-exists --force "$db"
pg createdb --username airi "$db"
trap 'pg dropdb --username airi --if-exists --force "$db"' EXIT

previous=0
for up in migrations/*.up.sql; do
  name=$(basename "$up" .up.sql)
  version=$((10#${name%%_*}))
  before=$(schema)
  migrate run "$version"
  migrate revert "$previous"
  after=$(schema)
  if [ "$before" != "$after" ]; then
    echo "error: $name.down.sql does not restore the schema:" >&2
    diff <(echo "$before") <(echo "$after") >&2 || true
    exit 1
  fi
  migrate run "$version"
  previous=$version
done
echo "every migration applies, and every down migration restores the schema"

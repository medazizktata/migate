#!/usr/bin/env bash
# Which engine versions CI tests: one table for every engine, read by ci.yml and scripts/ci-engine.sh.
#   ci-versions.sh image                    the PostgreSQL major the check job tests on: the newest supported one
#                                           installed (empty when none is); the job points migate at it
#   ci-versions.sh engines <event>          the engines with a version left to test, as a JSON array (one job each)
#   ci-versions.sh versions <engine> <event>  that engine's versions to test, oldest first: the oldest and newest on a
#                                           pull request, every one otherwise, less the one the check job tests
# PG_ROOT (default /usr/lib/postgresql) is where the PostgreSQL versions are installed, one folder each.
set -euo pipefail

# Oldest first. PostgreSQL: the majors its project supports (https://www.postgresql.org/support/versioning/; 15 ends
# 11 Nov 2027). MySQL: the images the MySQL tests run on (MIGATE_TEST_MYSQL_IMAGE); the check job runs mysql:8.4.
# docs/product.md and the sandbox guide name the same. A new engine is one line here and one case in ci-engine.sh.
TABLE="
postgres 15 16 17 18 19
mysql 8.0 8.4 latest
"
root=${PG_ROOT:-/usr/lib/postgresql}

all() { awk -v e="$1" '$1 == e { $1 = ""; print }' <<<"$TABLE"; }

image() {
  local v found=""
  for v in $(all postgres); do
    [ -x "$root/$v/bin/postgres" ] && found=$v
  done
  echo "$found"
}

# What the check job already tests, so no engine job repeats it.
checked() {
  case $1 in
  postgres) image ;;
  mysql) echo 8.4 ;;
  esac
}

versions() {
  local engine=$1 event=$2 v
  local -a every want out=()
  read -r -a every <<<"$(all "$engine")"
  [ ${#every[@]} -gt 0 ] || { echo "no engine $engine in the table" >&2; exit 2; }
  if [ "$event" = pull_request ]; then
    want=("${every[0]}" "${every[${#every[@]} - 1]}")
  else
    want=("${every[@]}")
  fi
  local tested
  tested=$(checked "$engine")
  for v in "${want[@]}"; do
    [ "$v" = "$tested" ] || out+=("$v")
  done
  echo "${out[*]}"
}

case "${1:-}" in
image)
  image
  ;;
engines)
  event=${2:?usage: ci-versions.sh engines <event>}
  out=()
  while read -r e _; do
    [ -n "$e" ] && [ -n "$(versions "$e" "$event")" ] && out+=("\"$e\"")
  done <<<"$TABLE"
  printf '[%s]\n' "$(IFS=,; echo "${out[*]}")"
  ;;
versions)
  versions "${2:?usage: ci-versions.sh versions <engine> <event>}" "${3:?usage: ci-versions.sh versions <engine> <event>}"
  ;;
*)
  echo "usage: ci-versions.sh image | engines <event> | versions <engine> <event>" >&2
  exit 2
  ;;
esac

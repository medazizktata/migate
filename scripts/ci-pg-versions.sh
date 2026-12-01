#!/usr/bin/env bash
# Which PostgreSQL versions CI tests, from what this runner has installed.
#   ci-pg-versions.sh image             the major the check job tests on: the newest supported one installed (empty
#                                    when none is); the job points migate at it, which alone would take the newest
#   ci-pg-versions.sh matrix <event>    the versions the PostgreSQL jobs test, as a JSON array: the oldest and newest
#                                    supported on a pull request, every supported one otherwise, less the image's,
#                                    which the check job already tests
# PG_ROOT (default /usr/lib/postgresql) is where the versions are installed, one folder each.
set -euo pipefail

SUPPORTED=(15 16 17 18 19) # keep equal to the versions docs/product.md lists
root=${PG_ROOT:-/usr/lib/postgresql}

image() {
  local v found=""
  for v in "${SUPPORTED[@]}"; do
    [ -x "$root/$v/bin/postgres" ] && found=$v
  done
  echo "$found"
}

case "${1:-}" in
image)
  image
  ;;
matrix)
  event=${2:?usage: ci-pg-versions.sh matrix <event>}
  if [ "$event" = pull_request ]; then
    want=("${SUPPORTED[0]}" "${SUPPORTED[${#SUPPORTED[@]} - 1]}")
  else
    want=("${SUPPORTED[@]}")
  fi
  have=$(image)
  out=()
  for v in "${want[@]}"; do
    [ "$v" = "$have" ] || out+=("$v")
  done
  printf '[%s]\n' "$(IFS=,; echo "${out[*]}")"
  ;;
*)
  echo "usage: ci-pg-versions.sh image | matrix <event>" >&2
  exit 2
  ;;
esac

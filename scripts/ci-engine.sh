#!/usr/bin/env bash
# One engine's CI job: build the tests once, then run that engine's tests on each of its versions in turn
# (scripts/ci-versions.sh). Every version runs even after one fails; the failures are named at the end.
#   ci-engine.sh <engine> <event>      e.g. ci-engine.sh mysql pull_request
# Runs locally too: PG_ROOT points at a folder of PostgreSQL versions (one folder each, with bin/), Docker runs MySQL.
set -euo pipefail

engine=${1:?usage: ci-engine.sh <engine> <event>}
event=${2:?usage: ci-engine.sh <engine> <event>}
here=$(cd "$(dirname "$0")" && pwd)
root=${PG_ROOT:-/usr/lib/postgresql}
read -r -a versions <<<"$(bash "$here/ci-versions.sh" versions "$engine" "$event")"
[ ${#versions[@]} -gt 0 ] || { echo "no $engine version left to test"; exit 0; }

# Per engine: which packages and tests, and how a test run is pointed at one version.
case $engine in
postgres)
  packages=(-p migate-engine-postgres -p migate)
  filter=(--skip mysql_)
  ;;
mysql)
  packages=(-p migate)
  filter=(mysql_)
  ;;
*)
  echo "ci-engine.sh: no case for engine $engine" >&2
  exit 2
  ;;
esac

point() {
  case $engine in
  postgres)
    # GitHub's runner installs it each time; the self-hosted one has it installed once and no sudo (docs/ci-runner.md).
    if [ ! -x "$root/$1/bin/postgres" ]; then
      # Installs only on CI (GitHub sets CI): run locally, a missing version fails instead of touching the machine.
      [ -n "${CI:-}" ] || { echo "::error::PostgreSQL $1 is not installed at $root/$1"; return 1; }
      sudo apt-get update -q
      sudo apt-get install -y -q postgresql-common
      sudo /usr/share/postgresql-common/pgdg/apt.postgresql.org.sh -y
      sudo apt-get install -y -q "postgresql-$1"
    fi
    export MIGATE_PG_BIN="$root/$1/bin"
    ;;
  mysql)
    export MIGATE_TEST_MYSQL_IMAGE="mysql:$1"
    ;;
  esac
}

cargo test "${packages[@]}" --locked --no-run
failed=()
for v in "${versions[@]}"; do
  echo "::group::$engine $v"
  if ! point "$v" || ! cargo test "${packages[@]}" --locked -- "${filter[@]}"; then
    failed+=("$v")
    echo "::error::$engine $v: tests failed"
  fi
  echo "::endgroup::"
done
if [ ${#failed[@]} -gt 0 ]; then
  echo "::error::$engine failed on: ${failed[*]} (passed: the others of ${versions[*]})"
  exit 1
fi
echo "$engine passed on: ${versions[*]}"

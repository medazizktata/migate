#!/usr/bin/env bash
# The sample repository the action's test (.github/workflows/action.yml) runs migate on; runs locally too.
#   action-sample.sh setup <dir>   main with one migration and its ledger, a branch adding a second
#   action-sample.sh edit <dir>    the branch then edits the migration main applied (MG001)
set -euo pipefail
dir=${2:?usage: action-sample.sh setup|edit <dir>}
case ${1:-} in
setup)
  mkdir "$dir" && cd "$dir"
  git init -q -b main
  git config user.name sample && git config user.email sample@example.invalid
  printf 'migrator = "wrangler-d1"\nbase = "main"\n' > migate.toml
  mkdir migrations
  echo "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL);" > migrations/0001_init.sql
  git add -A && git commit -q -m base
  migate ledger record --all
  git add -A && git commit -q -m "production ran 0001"
  git checkout -q -b change
  echo "ALTER TABLE users ADD COLUMN nickname TEXT;" > migrations/0002_nickname.sql
  git add -A && git commit -q -m change
  ;;
edit)
  cd "$dir"
  echo "CREATE INDEX users_email ON users (email);" >> migrations/0001_init.sql
  git commit -q -am "edit an applied migration"
  ;;
*)
  echo "usage: action-sample.sh setup|edit <dir>" >&2
  exit 2
  ;;
esac

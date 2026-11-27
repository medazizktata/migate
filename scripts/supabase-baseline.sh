#!/bin/bash
# Regenerates crates/migrators/migrators/supabase-baseline.sql: what a Supabase project's database has before its own
# migrations (roles, auth, storage, extensions schema, realtime publication), without Docker. Supabase's own SQL at the
# versions Supabase CLI pins (its Dockerfile) runs on a throwaway local Postgres, which is then dumped.
# usage: scripts/supabase-baseline.sh <PostgreSQL bin folder, the oldest major to support>
# Needs curl, tar, python3 and network access; writes only the output file and a temporary folder.
set -euo pipefail
CLI=v2.121.0
POSTGRES_REV=cf90815413819eb057a9916c1598692c160ebeb4 # supabase/postgres 17.11.0.004 (PostgreSQL License)
GOTRUE_REV=4eee58f296d9698a1c2c0ae14d7a0b379c7622d3     # supabase/auth v2.197.0 (MIT)
STORAGE_REV=a3a588586b937a24d1a5a4f2a0197cca78990469  # supabase/storage v1.82.1 (Apache-2.0)
PGBIN=$1
OUT=${OUT:-$(cd "$(dirname "$0")/.." && pwd)/crates/migrators/migrators/supabase-baseline.sql}
W=$(mktemp -d "${TMPDIR:-/tmp}/supabase-baseline.XXXXXX")
echo "working in $W (left for inspection)"
for r in postgres:$POSTGRES_REV auth:$GOTRUE_REV storage:$STORAGE_REV; do
  mkdir -p "$W/${r%%:*}"
  curl -fsSL "https://codeload.github.com/supabase/${r%%:*}/tar.gz/${r#*:}" | tar -xz -C "$W/${r%%:*}" --strip-components=1
done

PORT=$((20000 + RANDOM % 20000))
"$PGBIN/initdb" -U supabase_admin -A trust --no-sync -E UTF8 --no-locale -D "$W/data" > "$W/initdb.log"
"$PGBIN/pg_ctl" -D "$W/data" -o "-p $PORT -k $W -c listen_addresses=''" -l "$W/server.log" -w start > /dev/null
trap '"$PGBIN/pg_ctl" -D "$W/data" -m fast -w stop > /dev/null' EXIT
q() { local user=$1; shift; "$PGBIN/psql" -X -q -h "$W" -p "$PORT" -U "$user" -d postgres "$@"; }
# A statement that fails is logged, as the image's own scripts skip what a plain server lacks (pgbouncer, pgsodium).
run() { local user=$1 f=$2; shift 2; q "$user" -v ON_ERROR_STOP=0 "$@" -f "$f" 2>&1 | { grep -E 'ERROR|FATAL' || true; } | sed "s|^|$(basename "$f"): |" >> "$W/errors.log"; }
: > "$W/errors.log"

# As the image's migrate.sh: postgres, then its init scripts as postgres and its migrations as supabase_admin.
q supabase_admin -c "create role postgres superuser login" -c "alter database postgres owner to postgres"
for f in "$W"/postgres/migrations/db/init-scripts/*.sql; do run postgres "$f"; done
for f in "$W"/postgres/migrations/db/migrations/*.sql; do run supabase_admin "$f"; done
# The auth service's migrations, its namespace filled in, each in a transaction as its own admin role.
for f in "$W"/auth/migrations/*.up.sql; do
  sed -E 's/\{\{ ?index \.Options "Namespace" ?\}\}/auth/g' "$f" > "$W/auth.sql"
  PGOPTIONS='-c search_path=auth' run supabase_auth_admin "$W/auth.sql" -1
done
# The storage service's, by number; the CLI's image already has the API roles, so storage does not install them.
for f in $(printf '%s\n' "$W"/storage/migrations/tenant/*.sql | awk -F/ '{n=$NF; sub(/-.*/, "", n); print n+0, $0}' | sort -n | cut -d' ' -f2); do
  t=-1; grep -q 'postgres-migrations disable-transaction' "$f" && t=
  PGOPTIONS='-c search_path=storage,public -c storage.install_roles=false' run supabase_storage_admin "$f" $t
done
grep -v -E 'ERROR:  schema "pgbouncer" does not exist$' "$W/errors.log" > "$W/unexpected.log" || true
if [ -s "$W/unexpected.log" ]; then cat "$W/unexpected.log"; echo "unexpected errors above: see $W"; exit 1; fi

"$PGBIN/pg_dumpall" -h "$W" -p "$PORT" -U supabase_admin --roles-only --no-role-passwords > "$W/roles.sql"
"$PGBIN/pg_dump" -h "$W" -p "$PORT" -U supabase_admin -d postgres --schema-only --no-comments -N supabase_migrations > "$W/schema.sql"
python3 -I - "$W/roles.sql" "$W/schema.sql" "$OUT" "$("$PGBIN/postgres" --version)" "$CLI" "$POSTGRES_REV" "$GOTRUE_REV" "$STORAGE_REV" <<'PY'
import re, sys
roles, schema, out, server, cli, pg, auth, storage = sys.argv[1:]
body = []
created = {}
for line in open(roles):
    line = line.rstrip('\n')
    m = re.match(r'CREATE ROLE (\w+);$', line)
    if m:
        created.setdefault(m.group(1), [])
        continue
    m = re.match(r'ALTER ROLE (\w+) WITH (.*);$', line)
    if m:
        created[m.group(1)].append(m.group(2))
        continue
    m = re.match(r'ALTER ROLE (\w+) SET (\w+) TO (.*);$', line)
    if m and m.group(2) != 'session_preload_libraries':  # supautils and safeupdate ship only with Supabase's image
        body.append('ALTER ROLE %s SET %s TO %s;' % m.groups())
        continue
    m = re.match(r'GRANT (\w+) TO (\w+)( WITH ADMIN OPTION)?', line)
    if m and not m.group(1).startswith('pg_'):  # pg_* predefined roles differ between majors
        body.append('GRANT %s TO %s%s;' % (m.group(1), m.group(2), m.group(3) or ''))
make = []
for name, attrs in created.items():
    if name in ('postgres', 'supabase_admin'):
        continue  # the sandbox's own superuser is postgres; it keeps every attribute it has
    make.append("  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '%s') THEN CREATE ROLE %s WITH %s; END IF;"
                % (name, name, ' '.join(attrs)))
make.append("  IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'supabase_admin') THEN CREATE ROLE supabase_admin WITH SUPERUSER NOLOGIN; END IF;")
sql = open(schema).read()
sql = re.sub(r'^SET transaction_timeout = 0;\n', '', sql, flags=re.M)  # a PostgreSQL 17 setting
sql = re.sub(r'^--\n-- PostgreSQL database dump( complete)?\n--\n', '', sql, flags=re.M)
sql = re.sub(r'^\\(un)?restrict \S+\n', '', sql, flags=re.M)  # pg_dump 17.6+ guard lines are psql meta-commands
head = f"""-- Supabase's platform schema: what a project's database has before its own migrations. Generated by
-- scripts/supabase-baseline.sh with {server}; do not edit. Sources, at the versions Supabase CLI {cli} pins:
--   supabase/postgres {pg} (init scripts and migrations), PostgreSQL License:
--     Copyright (c) 2020, Supabase. Permission to use, copy, modify, and distribute this software and its
--     documentation for any purpose, without fee, and without a written agreement is hereby granted, provided that
--     the above copyright notice and this paragraph and the following two paragraphs appear in all copies.
--     IN NO EVENT SHALL SUPABASE BE LIABLE TO ANY PARTY FOR DIRECT, INDIRECT, SPECIAL, INCIDENTAL, OR CONSEQUENTIAL
--     DAMAGES, INCLUDING LOST PROFITS, ARISING OUT OF THE USE OF THIS SOFTWARE AND ITS DOCUMENTATION, EVEN IF
--     SUPABASE HAS BEEN ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
--     SUPABASE SPECIFICALLY DISCLAIMS ANY WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF
--     MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE. THE SOFTWARE PROVIDED HEREUNDER IS ON AN "AS IS" BASIS,
--     AND SUPABASE HAS NO OBLIGATIONS TO PROVIDE MAINTENANCE, SUPPORT, UPDATES, ENHANCEMENTS, OR MODIFICATIONS.
--   supabase/auth {auth} (migrations), MIT License:
--     Copyright (c) 2021-2025 Supabase <support@supabase.com>. Permission is hereby granted, free of charge, to any
--     person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the
--     Software without restriction, including without limitation the rights to use, copy, modify, merge, publish,
--     distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
--     furnished to do so, subject to the following conditions: The above copyright notice and this permission
--     notice shall be included in all copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED
--     "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
--     MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
--     COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT
--     OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
--     SOFTWARE.
--   supabase/storage {storage} (tenant migrations), Apache License 2.0, as migate's own LICENSE.
-- Roles are created only when missing and existing ones are never altered: the sandbox's superuser is postgres.

DO $$
BEGIN
""" + '\n'.join(make) + "\nEND $$;\n\n" + '\n'.join(body) + '\n\n'
open(out, 'w').write(head + sql)
PY
echo "wrote $OUT ($(wc -l < "$OUT") lines)"

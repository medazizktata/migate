#!/usr/bin/env bash
# The README's recording: a change that drops a column the running version still reads, caught before it merges.
# Record again after a change to what migate prints:
#   TMPDIR=/tmp asciinema rec --headless --window-size 150x22 -c "bash docs/demo/demo.sh" --overwrite /tmp/demo.cast
#   agg --font-size 14 /tmp/demo.cast docs/demo/demo.gif
set -euo pipefail
command -v migate >/dev/null || { echo "demo.sh: migate is not on PATH" >&2; exit 1; }
dir=$(mktemp -d)
cd "$dir"
git init -q -b main
git config user.name demo && git config user.email demo@example.invalid
cat > migate.toml <<'EOF'
migrator = "wrangler-d1"
base = "main"
[sandbox]
migrate = "python3 apply.py"
env = { DB = "{db}" }
seed = "python3 seed.py"
test = "python3 app_test.py"
EOF
cat > apply.py <<'EOF'
import glob, os, sqlite3
db = sqlite3.connect(os.environ["DB"])
db.execute("CREATE TABLE IF NOT EXISTS d1_migrations (name TEXT PRIMARY KEY)")
for path in sorted(glob.glob("migrations/*.sql")):
    name = os.path.basename(path)
    if not db.execute("SELECT 1 FROM d1_migrations WHERE name = ?", (name,)).fetchone():
        db.executescript(open(path).read())
        db.execute("INSERT INTO d1_migrations VALUES (?)", (name,))
db.commit()
EOF
cat > app.py <<'EOF'
def upgrade(db, email):
    db.execute("UPDATE users SET plan = 'pro' WHERE email = ?", (email,))
    db.commit()
EOF
cat > app_test.py <<'EOF'
import os, sqlite3
import app
db = sqlite3.connect(os.environ["DB"])
db.execute("INSERT INTO users (email) VALUES ('ada@example.com')")
app.upgrade(db, "ada@example.com")
EOF
cat > seed.py <<'EOF'
import os, sqlite3
db = sqlite3.connect(os.environ["DB"])
db.execute("INSERT INTO users (email) VALUES ('grace@example.com')")
db.commit()
EOF
mkdir migrations
echo "CREATE TABLE users (id INTEGER PRIMARY KEY, email TEXT NOT NULL, plan TEXT);" > migrations/0001_users.sql
git add -A && git commit -q -m "users"
migate ledger record --all >/dev/null
git add -A && git commit -q -m "production ran 0001"
git checkout -q -b drop-plan
echo "ALTER TABLE users DROP COLUMN plan;" > migrations/0002_drop_plan.sql
git add -A && git commit -q -m "drop plan"

say() {
  printf '\033[1;32m$\033[0m '
  local i
  for ((i = 0; i < ${#1}; i++)); do
    printf '%s' "${1:i:1}"
    sleep 0.03
  done
  printf '\n'
  sleep 0.4
}
sleep 0.5
say "cat migrations/0002_drop_plan.sql"
cat migrations/0002_drop_plan.sql
sleep 1.2
say "migate check"
migate check 2>/dev/null || true
sleep 3

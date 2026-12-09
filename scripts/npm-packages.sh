#!/usr/bin/env bash
# The npm packages for a release, written to <out>: `migate` (npm/migate, a launcher) and one package per platform
# holding that platform's binary from the release archive, so npm ships the bytes Homebrew and the Action do.
#   npm-packages.sh v0.2.0 <out>             archives downloaded from the GitHub release, checksums verified
#   npm-packages.sh v0.2.0 <out> <dir>       archives (and their .sha256) already in <dir>
# Then, per package directory: npm publish --provenance --access public (the platform packages first).
set -euo pipefail
tag=${1:?usage: npm-packages.sh <tag> <out> [archives]}
out=${2:?usage: npm-packages.sh <tag> <out> [archives]}
archives=${3:-}
version=${tag#v}
here=$(cd "$(dirname "$0")/.." && pwd)
base="https://github.com/medazizktata/migate/releases/download/$tag"
mkdir -p "$out"
if [ -z "$archives" ]; then
  archives="$out/archives"
  mkdir -p "$archives"
fi

package() {
  local target=$1 npm=$2 os=$3 cpu=$4
  local name="migate-$tag-$target"
  if [ ! -f "$archives/$name.tar.gz" ]; then
    curl -fsSL --retry 3 -o "$archives/$name.tar.gz" "$base/$name.tar.gz"
    curl -fsSL --retry 3 -o "$archives/$name.tar.gz.sha256" "$base/$name.tar.gz.sha256"
  fi
  (cd "$archives" && shasum -a 256 -c "$name.tar.gz.sha256" >/dev/null)
  local dir="$out/$npm"
  mkdir -p "$dir/bin"
  tar -xzf "$archives/$name.tar.gz" -C "$archives"
  cp "$archives/$name/migate" "$dir/bin/migate"
  cp "$here/LICENSE" "$dir/"
  cat > "$dir/package.json" <<EOF
{
  "name": "$npm",
  "version": "$version",
  "description": "The migate binary for $os $cpu (installed by the migate package)",
  "license": "Apache-2.0",
  "repository": { "type": "git", "url": "git+https://github.com/medazizktata/migate.git" },
  "os": ["$os"],
  "cpu": ["$cpu"],
  "files": ["bin/migate"]
}
EOF
}

package aarch64-apple-darwin migate-darwin-arm64 darwin arm64
package x86_64-apple-darwin migate-darwin-x64 darwin x64
package aarch64-unknown-linux-musl migate-linux-arm64 linux arm64
package x86_64-unknown-linux-musl migate-linux-x64 linux x64

dir="$out/migate"
mkdir -p "$dir/bin"
cp "$here/npm/migate/bin/migate.js" "$dir/bin/migate.js"
cp "$here/LICENSE" "$here/README.md" "$dir/"
cat > "$dir/package.json" <<EOF
{
  "name": "@medazizktata/migate",
  "version": "$version",
  "description": "Offline release gate for database migrations: catch the migration that would break production",
  "license": "Apache-2.0",
  "homepage": "https://github.com/medazizktata/migate",
  "repository": { "type": "git", "url": "git+https://github.com/medazizktata/migate.git" },
  "keywords": ["migrations", "database", "postgresql", "mysql", "sqlite", "ci", "drizzle", "prisma"],
  "bin": { "migate": "bin/migate.js" },
  "files": ["bin/migate.js"],
  "engines": { "node": ">=18" },
  "optionalDependencies": {
    "migate-darwin-arm64": "$version",
    "migate-darwin-x64": "$version",
    "migate-linux-arm64": "$version",
    "migate-linux-x64": "$version"
  }
}
EOF
echo "npm packages for $tag in $out: @medazizktata/migate (in migate/), migate-darwin-arm64, migate-darwin-x64, migate-linux-arm64, migate-linux-x64"

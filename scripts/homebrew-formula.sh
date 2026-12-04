#!/usr/bin/env bash
# The Homebrew formula for a release, printed: macOS (Apple silicon, Intel) and Linux (arm64, x86_64), each with the
# checksum its release published. It goes to the tap, medazizktata/homebrew-migate, as Formula/migate.rb.
#   homebrew-formula.sh v0.2.0           checksums from the GitHub release
#   homebrew-formula.sh v0.2.0 <dir>     checksums from a folder holding the release's *.sha256 files
set -euo pipefail
tag=${1:?usage: homebrew-formula.sh <tag> [dir]}
dir=${2:-}
base="https://github.com/medazizktata/migate/releases/download/$tag"

sha() {
  local file="migate-$tag-$1.tar.gz.sha256" line
  if [ -n "$dir" ]; then
    line=$(cat "$dir/$file")
  else
    line=$(curl -fsSL --retry 3 "$base/$file")
  fi
  line=${line%% *}
  [[ $line =~ ^[0-9a-f]{64}$ ]] || { echo "no checksum in $file" >&2; exit 1; }
  echo "$line"
}

# Every checksum first: a missing one stops here, before any of the formula is printed (plain variables: macOS's
# own bash is 3.2, without associative arrays).
mac_arm=$(sha aarch64-apple-darwin)
mac_intel=$(sha x86_64-apple-darwin)
linux_arm=$(sha aarch64-unknown-linux-musl)
linux_intel=$(sha x86_64-unknown-linux-musl)

asset() {
  printf '      url "%s/migate-%s-%s.tar.gz"\n      sha256 "%s"\n' "$base" "$tag" "$1" "$2"
}

cat <<EOF
class Migate < Formula
  desc "Offline release gate for database migrations"
  homepage "https://github.com/medazizktata/migate"
  version "${tag#v}"
  license "Apache-2.0"

  on_macos do
    on_arm do
$(asset aarch64-apple-darwin "$mac_arm")
    end
    on_intel do
$(asset x86_64-apple-darwin "$mac_intel")
    end
  end

  on_linux do
    on_arm do
$(asset aarch64-unknown-linux-musl "$linux_arm")
    end
    on_intel do
$(asset x86_64-unknown-linux-musl "$linux_intel")
    end
  end

  def install
    bin.install "migate"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/migate --version")
  end
end
EOF

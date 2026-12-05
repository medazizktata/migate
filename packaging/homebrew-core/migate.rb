class Migate < Formula
  desc "Offline release gate for database migrations"
  homepage "https://github.com/medazizktata/migate"
  url "https://github.com/medazizktata/migate/archive/refs/tags/v0.2.0.tar.gz"
  sha256 "524f2e112abd596f8dc8d5e2024a3b031059c1453616a5a49228c93d848c0e30"
  license "Apache-2.0"
  head "https://github.com/medazizktata/migate.git", branch: "main"

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args(path: "crates/cli")
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/migate --version")

    # A migration production already ran, edited afterwards: migate refuses it (MG001, exit 2).
    git = ["git", "-c", "user.name=test", "-c", "user.email=test@example.invalid"]
    system "git", "init", "-q", "-b", "main"
    (testpath/"migate.toml").write "migrator = \"wrangler-d1\"\nbase = \"main\"\n"
    (testpath/"migrations").mkpath
    (testpath/"migrations/0001_init.sql").write "CREATE TABLE users (id INTEGER PRIMARY KEY);\n"
    system(*git, "add", "-A")
    system(*git, "commit", "-q", "-m", "base")
    system bin/"migate", "ledger", "record", "--all"
    system(*git, "add", "-A")
    system(*git, "commit", "-q", "-m", "production ran 0001")
    system(*git, "checkout", "-q", "-b", "change")
    (testpath/"migrations/0001_init.sql").append_lines "CREATE INDEX users_id ON users (id);"
    system(*git, "commit", "-q", "-am", "edit an applied migration")
    assert_match "MG001", shell_output("#{bin}/migate check 2>&1", 2)
  end
end

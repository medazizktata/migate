//! The text readers on arbitrary input: no panic and no hang, whatever a migration file holds. A seeded generator
//! (no fuzzing dependency) builds inputs from the characters these readers treat specially, multibyte ones included,
//! so a byte index used as a character index, or an unterminated construct, shows up here first.

use migate_core::hash::{Lang, digests};
use migate_core::{contract, emptied, transaction};

/// xorshift64*: enough spread for building inputs, the same sequence on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

const PIECES: &[&str] = &[
    "--",
    "/*",
    "*/",
    "'",
    "''",
    "\"",
    "`",
    "[",
    "]",
    "$$",
    "$a$",
    "$1",
    "E'",
    "e'",
    "\\",
    "\\'",
    "(",
    ")",
    ";",
    ",",
    "\n",
    " ",
    "\t",
    "#",
    "//",
    "<<~SQL",
    "\"\"\"",
    "'''",
    "DELETE",
    "FROM",
    "WHERE",
    "TRUNCATE",
    "WITH",
    "BEGIN",
    "END",
    "COMMIT",
    "CREATE",
    "TABLE",
    "TRIGGER",
    "DO",
    "EXPLAIN",
    "ANALYZE",
    "AS",
    "users",
    "\"Users\"",
    "public.",
    "migate: contract",
    "drop-column",
    "é",
    "\u{a0}",
    "\u{feff}",
    "日本",
    "😀",
    "1_000",
    "x",
];

fn input(rng: &mut Rng) -> String {
    (0..rng.below(40))
        .map(|_| PIECES[rng.below(PIECES.len())])
        .collect()
}

#[test]
fn the_text_readers_return_on_any_input() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..30_000 {
        let text = input(&mut rng);
        for lang in [
            Lang::Sql,
            Lang::CLike,
            Lang::Hash,
            Lang::Python,
            Lang::Unknown,
        ] {
            let d = digests(text.as_bytes(), lang);
            assert_eq!(
                d,
                digests(text.as_bytes(), lang),
                "not deterministic: {text:?}"
            );
        }
        let _ = emptied::emptied_tables(&text);
        let _ = emptied::objects(&text);
        let _ = emptied::overwritten(&text);
        let _ = emptied::dropped_by_name(&text);
        let _ = emptied::sets_time_zone(&text);
        let _ = transaction::ended(&text);
        let _ = transaction::left_open(&text);
        let _ = contract::parse("m.sql", &text);
    }
}

#[test]
fn deep_nesting_returns() {
    // An audit found 50,000 nested parentheses overflowing a reader's stack.
    let deep = format!("SELECT {}1{};", "(".repeat(50_000), ")".repeat(50_000));
    let _ = emptied::emptied_tables(&deep);
    let _ = emptied::objects(&deep);
    let _ = digests(deep.as_bytes(), Lang::Sql);
}

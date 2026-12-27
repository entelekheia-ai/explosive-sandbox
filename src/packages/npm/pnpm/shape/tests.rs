// SPDX-License-Identifier: Apache-2.0
//! What is a key to one reader of YAML and a text to another.

use super::*;

/// The keys of `text` and what is at each, a line for one; `None` when it is not read.
fn keys(text: &str) -> Option<Vec<String>> {
    let mut all = Vec::new();
    let mut each = |path: &[&str], value: Value| all.push(format!("{} {value:?}", path.join("/")));
    read(text, &mut each)?;
    Some(all)
}

#[test]
fn each_key_is_told_by_those_above_it() {
    let text = "a: '1.0'\n\nb:\n\n  '@s/c@1':\n    d: {e: [x, 'y}'], f: \">=1\"}\n    g: |-\n      b:\n\n       deep\n      # no\n    h: x:y z\n\n\
        i:\n  - j\n  - k: 1\n    l:\n      - - m\n        - 'n: o'\n      - |\n        p: q\n  - \"r\\\"s\"\nt: {}\nu: 'it''s'\nw:\nv: >+2\n    z: 1\n";
    let want = [
        "a Word(\"1.0\")",
        "b Open",
        "b/@s/c@1 Open",
        "b/@s/c@1/d Inline(\"{e: [x, 'y}'], f: \\\">=1\\\"}\")",
        "b/@s/c@1/g Text",
        "b/@s/c@1/h Word(\"x:y z\")",
        "i Open",
        "i/-/k Word(\"1\")",
        "i/-/l Open",
        "t Inline(\"{}\")",
        "u Text",
        "w Open",
        "v Text",
    ];
    assert_eq!(keys(text).unwrap(), want);
    assert_eq!(keys("").unwrap().len(), 0);
}

/// Class: a line that is read as a key here and is none to pnpm, or the other way round.
#[test]
fn what_could_be_read_in_two_ways_is_not_read() {
    for bad in [
        // Keys twice.
        "a: 1\na: 2\n",
        "a:\n  b: 1\n  'b': 2\n",
        "a:\n  b: 1\nc: 1\n\"a\": 2\n",
        // Another depth than two more, or below what has a value.
        "a:\n    b: 1\n",
        "a:\n b: 1\n",
        "a:\n  b:\n    c: 1\n   d: 1\n",
        "a: 1\n  b: 1\n",
        "a: {}\n  b: 1\n",
        "a: 'x'\n  b: 1\n",
        "a:\n  b: 1\n    c: 1\n",
        " a: 1\n",
        // After a block that ends between its lines and its key.
        "a:\n  b: |\n      x\n   c: 1\n",
        "a:\n  b: |3\n    c: 1\n",
        "a:\n  b: |\n        \n     x\n",
        // Blanks, ends of a line and marks that count for some.
        "a:\tb\n",
        "\ta: 1\n",
        "a: 1\r\n",
        "a: 1\rb: 2\n",
        "a: 1\u{85}b: 2\n",
        "\u{feff}a: 1\n",
        "a: 1 \n",
        "a:  1\n",
        "a:\n  \n",
        "a :1\n",
        // More than one document, comments, and what stands for something else.
        "---\na: 1\n",
        "a: 1\n---\n",
        "a: 1\n--- \nb: 1\n",
        "a: 1\n...\n",
        "%YAML 1.2\n",
        "# x\n",
        "a: 1 # x\n",
        "a: # x\n",
        "a: &x 1\n",
        "a: *x\n",
        "a: !!str 1\n",
        "&x a: 1\n",
        "*x : 1\n",
        "!x a: 1\n",
        "<<: {a: 1}\n",
        "? a\n",
        "? a: 1\n",
        ": a\n",
        "{a: 1}\n",
        "a\n",
        "a: b: 1\n",
        "a: b:\n",
        "a: @x\n",
        "a: `x`\n",
        "<<<<<<< a: 1\n",
        "=======\n",
        // Quotes that go on, or are followed by more.
        "a: \"x\n",
        "a: \"x\n  b: 1\"\n",
        "a: \"x\\\n",
        "a: 'x''\n",
        "a: 'x\nb: 1'\n",
        "a: 'x' y\n",
        "'a: 1\n",
        "'a'b: 1\n",
        "'a''b': 1\n",
        "\"a\\x62\": 1\n",
        "\"a\":1\n",
        // Maps and lists that go on, or end twice.
        "a: {b: 1\n",
        "a: {b: 1,\n",
        "a: [1\nb: 2]\n",
        "a: {b: 1}}\n",
        "a: {b: 1]\n",
        "a: {b: 1} c\n",
        "a: {b: '}\n",
        "a: {b: it's}\n",
        "a: {b: 1 #}\n",
        "a: {b: &x 1}\n",
        "a: {b: *x}\n",
        "a: {<<: {b: 1}}\n",
        "a: {b: 1: 2}\n",
        "a: {'b' c: 1}\n",
        "a: {b: {c: 1} d: 1}\n",
        "a: [,b]\n",
        // Heads of a block that say more.
        "a: |x\n",
        "a: |0\n",
        "a: |12\n",
        "a: |-+\n",
        "a: | # x\n",
        "a: >- x\n",
        // Lists where a map is, and at another depth.
        "- a\n",
        "a:\n- b\n",
        "a:\n  - b\n  c: 1\n",
        "a:\n  b: 1\n  - c\n",
        "a:\n  -\n",
        "a:\n  -b: 1\n",
        "a:\n  -  b: 1\n",
        "a:\n  - b: 1\n    b: 2\n",
        "a:\n  - b\n    c: 1\n",
    ] {
        assert_eq!(keys(bad), None, "{bad:?}");
    }
}

/// Class: the words of an author read as keys. A block has every line that is deeper than its own key, and no other.
#[test]
fn the_lines_of_a_block_of_text_are_no_keys() {
    for head in ["|", ">", "|-", ">-", "|+", ">+", "|2", "|2-", ">-2"] {
        let text = format!("a:\n  b: {head}\n\n    a:\n      c: 1\n     d: 1\n        \n  e: 1\n");
        let want = ["a Open", "a/b Text", "a/e Word(\"1\")"];
        assert_eq!(keys(&text).unwrap(), want, "{head}");
    }
    let want = ["b Text", "e Word(\"1\")"];
    assert_eq!(keys("b: |1\n     x\n a: 1\n\ne: 1").unwrap(), want);
    // One with no line.
    assert_eq!(keys("b: |-\ne: 1").unwrap(), want);
}

/// Class: a line that costs the host many times its size.
#[test]
fn a_text_with_more_than_64_levels_is_not_read() {
    let of = |text: String| read(&text, &mut |_, _| ()).is_some();
    // The outermost map is one, and the list and what is in it are the others.
    for (deep, want) in [(63, true), (64, false), (1 << 20, false)] {
        assert_eq!(
            of(format!("a:\n  {}x\n", "- ".repeat(deep))),
            want,
            "{deep}"
        );
    }
    let maps = |deep: usize| -> String {
        let line = |n| format!("{}a:\n", "  ".repeat(n));
        (0..deep).map(line).collect()
    };
    for (deep, want) in [(64, true), (65, false)] {
        assert_eq!(of(maps(deep)), want, "{deep}");
        assert_eq!(
            of(format!("a: {}{}\n", "[".repeat(deep), "]".repeat(deep))),
            want,
            "{deep}"
        );
    }
}

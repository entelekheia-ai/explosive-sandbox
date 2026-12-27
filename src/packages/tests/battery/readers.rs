// SPDX-License-Identifier: Apache-2.0
//! What each file that a project, a cache or a host can write costs who reads it. A key is read once and copied once, and a line costs what it is long, whatever
//! came before it.

use std::time::{Duration, Instant};

use super::super::cargos::INDEX;
use super::super::left_out::peak_of;
use super::super::swifts::{HOST, SWIFTS, place_of};
use super::*;
use crate::packages::swift::tests::config;

/// Where the folder is that [`one_project_is_read`] is to read.
const READ: &str = "EXPLOSIVE_SANDBOX_TEST_READ";
/// What a run over any of these may take beside what an empty one does, in a debug build that shares the machine with the other tests.
const MOST: u64 = 64 << 20;
const LONGEST: Duration = Duration::from_secs(10);
const LARGE: usize = 2 << 20;

/// Run by the tests below in a process of its own, and nothing by itself. The folder has a project, and what each cache has; or what a host answered.
#[test]
fn one_project_is_read() {
    let Some(at) = std::env::var_os(READ) else {
        return;
    };
    let at = Path::new(&at);
    let package = |name: &str| named(name, "1.0.0");
    if let Ok(answer) = std::fs::read_to_string(at.join("index")) {
        let host = CARGOS.adapter().host().unwrap();
        host.word(&package("zebra"), &answer);
        return;
    }
    if let Ok(answer) = std::fs::read_to_string(at.join("references")) {
        let host = SWIFTS.adapter().host().unwrap();
        host.word(&package("swift.example/zebra"), &answer);
        return;
    }
    let all = [&Npms as &dyn Tool, &CARGOS, &SWIFTS];
    let all = all.map(|one| (one.adapter(), vec![Some(at.join(one.name()))]));
    let none = BTreeMap::new();
    let stage = Held::create(&at.join("w"), "r", Some(&at.join("p")), &none, None).unwrap();
    stage.hash(&Managers::new(all), &|| false);
}

fn costs_little(what: &str, at: &Path) {
    let started = Instant::now();
    let peak = peak_of("battery::readers::one_project_is_read", READ, at);
    let took = started.elapsed();
    assert!(peak < MOST, "{what}: {} MiB", peak >> 20);
    assert!(took < LONGEST, "{what}: {took:?}");
}

/// JSON of `most` bytes or a few less: one long key, one before very many short ones, very many alone, and lists in lists. Each is what is in a map.
fn json(most: usize) -> [(&'static str, String); 5] {
    let short = |room: usize| -> String {
        let all = (0..room / 14).map(|n| format!("\"k{n:07}\":1"));
        all.collect::<Vec<_>>().join(",")
    };
    let half = most / 2 - 64;
    [
        ("a long key", format!("\"{}\":1", "k".repeat(most - 64))),
        (
            "a long key with escapes",
            format!("\"{}\":1", "\\u006b".repeat(most / 6 - 64)),
        ),
        ("a long key and many short ones", {
            format!("\"{}\":1,{}", "k".repeat(half), short(half))
        }),
        ("many short keys", short(most - 64)),
        ("lists in lists", {
            format!(
                "\"k\":{}{}",
                "[".repeat(most / 2 - 64),
                "]".repeat(most / 2 - 64)
            )
        }),
    ]
}

/// The same in the form in which cargo writes TOML, and git its settings: `before` each key.
fn lines(most: usize, before: &str, value: &str) -> [(&'static str, String); 4] {
    let line = |key: &str| format!("{before}{key} = {value}\n");
    let short = |room: usize| -> String {
        let one = line("k0000000").len();
        (0..room / one).map(|n| line(&format!("k{n:07}"))).collect()
    };
    let half = most / 2 - 64;
    [
        ("a long key", line(&"k".repeat(most - 64))),
        ("a long key and many short ones", {
            line(&"k".repeat(half)) + &short(half)
        }),
        ("many short keys", short(most)),
        (
            "tables in tables",
            format!("[{}k]\n", "k.".repeat(most / 2 - 64)),
        ),
    ]
}

/// A project with a good package of `tool`, whose file at `path` below the rig has in turn each of `texts`.
fn each_costs_little(tool: &'static dyn Tool, path: &str, texts: Vec<(&str, String)>) {
    let (world, _) = clean(tool, &[tool]);
    // Cargo's list is looked in for a crate that neither its folder nor its manifest names.
    let other = format!("{}/other", tool.top());
    if path.contains("/other/") {
        world.write(&format!("{other}/Cargo.toml"), &Body::File("x".into()));
        world.write(
            &format!("{other}/.cargo-checksum.json"),
            &Body::File("x".into()),
        );
    }
    let file = world.rig.at(path);
    assert!(file.exists(), "{path}");
    for (what, text) in texts {
        std::fs::write(&file, text).unwrap();
        costs_little(&format!("{path}: {what}"), &world.rig.at(""));
    }
}

fn within(
    texts: impl IntoIterator<Item = (&'static str, String)>,
    of: &str,
) -> Vec<(&'static str, String)> {
    let texts = texts.into_iter();
    texts
        .map(|(what, text)| (what, of.replace("...", &text)))
        .collect()
}

#[test]
fn a_hostile_cargo_lock_costs_little() {
    let head = "version = 4\n\n[[package]]\nname = \"zebra\"\nversion = \"1.0.0\"\n...";
    let mut all = within(lines(LARGE, "", "\"x\""), head);
    all.extend(within(
        lines(LARGE, "", "\"x\""),
        "version = 4\n\n[metadata]\n...",
    ));
    let entries = |n: usize| format!("[[package]]\nname = \"a{n}\"\nversion = \"1.0.0\"\n\n");
    let entries: String = (0..LARGE / 48).map(entries).collect();
    all.push(("many entries", format!("version = 4\n\n{entries}")));
    each_costs_little(&CARGOS, "p/Cargo.lock", all);
}

#[test]
fn a_hostile_list_of_cargos_costs_little() {
    let mut all = within(json(LARGE), "{...}");
    all.extend(within(json(LARGE), "{\"files\":{...},\"package\":\"x\"}"));
    each_costs_little(
        &CARGOS,
        &format!("p/{}/other/.cargo-checksum.json", CARGOS.top()),
        all,
    );
}

#[test]
fn a_hostile_manifest_of_cargos_costs_little() {
    let most = (1 << 20) - 256;
    let all = within(lines(most, "", "\"x\""), "[package]\nname = \"zebra\"\n...");
    each_costs_little(
        &CARGOS,
        &format!("p/{}/zebra/Cargo.toml", CARGOS.top()),
        all,
    );
}

/// As the host answers, and as cargo keeps it.
#[test]
fn a_hostile_line_of_the_index_costs_little() {
    let line = r#"{"name":"zebra","vers":"1.0.0","cksum":"x",...}"#;
    let mut all = within(json(LARGE), line);
    let many = format!("{}\n", line.replace(",...", "")).repeat(LARGE / 48);
    all.push(("many lines", many));
    for (what, text) in &all {
        let rig = Rig::bare();
        std::fs::write(rig.at("index"), text).unwrap();
        costs_little(&format!("the index, {what}"), &rig.at(""));
    }
    let kept = |(what, text): (&'static str, String)| {
        let lines = text.lines().map(|line| format!("1.0.0\0{line}\0"));
        (
            what,
            format!("\u{3}\u{2}\0\0\0etag: x\0{}", lines.collect::<String>()),
        )
    };
    let all = all.into_iter().map(kept).collect();
    each_costs_little(&INDEXED, &format!("cargo/{INDEX}/ze/br/zebra"), all);
}

#[test]
fn a_hostile_package_resolved_costs_little() {
    let mut all = within(json(LARGE), r#"{"pins":[],...,"version":2}"#);
    all.extend(within(json(LARGE), r#"{"pins":[{...}],"version":2}"#));
    let empty = r#"{"identity":"","kind":"","location":"","state":{}},"#;
    let many = empty.repeat(LARGE / empty.len());
    let many = many.trim_end_matches(',');
    all.push(("many pins", format!(r#"{{"pins":[{many}],"version":2}}"#)));
    each_costs_little(&SWIFTS, "p/Package.resolved", all);
}

#[test]
fn a_hostile_workspace_state_costs_little() {
    let mut all = within(json(LARGE), "{...}");
    let of = r#"{"object":{"artifacts":[],"dependencies":[],"prebuilts":[],...},"version":7}"#;
    all.extend(within(json(LARGE), of));
    let one =
        crate::packages::swift::tests::state(&[("https://swift.example/zebra", "x")], "1.0.0");
    let one: Value = serde_json::from_str(&one).unwrap();
    let one = format!("{},", one["object"]["dependencies"][0]);
    let many = one.repeat(LARGE / one.len());
    all.push(("many packages", {
        let many = many.trim_end_matches(',');
        format!(
            r#"{{"object":{{"artifacts":[],"dependencies":[{many}],"prebuilts":[]}},"version":7}}"#
        )
    }));
    let (world, _) = clean(&SWIFTS, &[&SWIFTS]);
    let file = world.at(".build/workspace-state.json");
    for (what, text) in all {
        std::fs::write(&file, text).unwrap();
        costs_little(&format!("the state, {what}"), &world.rig.at(""));
    }
}

#[test]
fn hostile_references_cost_little() {
    let line = |text: String| format!("{:04x}{text}", text.len() + 4);
    let of = |name: String, more: &str| line(format!("{} {name}{more}\n", "1".repeat(40)));
    let head =
        line("# service=git-upload-pack\n".to_owned()) + "0000" + &of("HEAD".to_owned(), "\0x");
    // A line can be no longer than its four digits say.
    let long = || of(format!("refs/tags/1.0.0{}", "k".repeat(65_000)), "");
    let many = |room: usize, name: &dyn Fn(usize) -> String| -> String {
        let one = of(name(0), "").len();
        (0..room / one).map(|n| of(name(n), "")).collect()
    };
    for (what, text) in [
        ("long names", long().repeat(LARGE / 65_000)),
        ("a long name and many short ones", {
            long() + &many(LARGE, &|n| format!("refs/tags/{n:07}"))
        }),
        (
            "many of a tag",
            many(LARGE, &|n| format!("refs/tags/1.0.0-{n:07}")),
        ),
        (
            "marks on marks",
            of(format!("refs/tags/1.0.0{}", "^{}".repeat(20_000)), ""),
        ),
    ] {
        let rig = Rig::bare();
        std::fs::write(rig.at("references"), format!("{head}{text}0000")).unwrap();
        costs_little(&format!("the references, {what}"), &rig.at(""));
    }
}

/// Past the bound of its bytes, and just within it.
#[test]
fn hostile_settings_of_a_repository_cost_little() {
    let path = format!("swift/{}/config", place_of("zebra"));
    let mut all = lines(LARGE, "\t", "x").to_vec();
    all.extend(lines((16 << 10) - 64, "\t", "x"));
    each_costs_little(&SWIFTS, &path, all);
}

/// Thousands of clones, each with a pin and a repository in the cache that is SwiftPM's by its settings, and has no such commit.
#[test]
fn thousands_of_packages_cost_little() {
    let world = World::new(&[&SWIFTS]);
    let one = release(&SWIFTS, named("zebra", "1.0.0"), "1");
    let commit = SWIFTS.hash(&SWIFTS.pack(&one));
    let names: Vec<_> = (0..3000)
        .map(|n| named(&format!("zebra{n}"), "1.0.0"))
        .collect();
    let folders: Vec<_> = names
        .iter()
        .map(|p| format!(".build/checkouts/{}", p.name))
        .collect();
    for folder in &folders {
        world.write(&format!("{folder}/Package.swift"), &Body::File("x".into()));
    }
    for one in &names {
        let at = format!("{}/config", place_of(&one.name));
        let config = config(&format!("{HOST}{}", one.name));
        put(&world.rig, "swift", &at, config.as_bytes());
    }
    let all = folders.iter().zip(&names);
    let all: Vec<_> = all.map(|(at, p)| (&at[..], p, commit.clone())).collect();
    world.write("Package.resolved", &Body::File(SWIFTS.locked(&all)));
    costs_little("thousands of packages", &world.rig.at(""));
}

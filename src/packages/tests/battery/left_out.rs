// SPDX-License-Identifier: Apache-2.0
//! A project as SwiftPM leaves it, the whole way: what a build does not need is not in the run, and the answer says so.

use super::super::left_out::AsksCommits;
use super::*;

const AT: &str = "checkouts/zebra";
/// What is said of a path that stays though a lockfile names its package.
const OTHER: &str = "the project is too large or too slow to look through, or something there is not as its package manager leaves it";

/// A project with the good `zebra`, its `.git` and the `repositories` beside `checkouts`.
fn as_left() -> (World, AsksCommits) {
    let (world, at) = clean(&COMMITS, &[&Npms, &COMMITS]);
    assert_eq!(at, AT);
    git(&world.at(AT), &["init", "-q"]);
    git(&world.at(AT), &["config", "core.fsmonitor", "touch /x"]);
    world.write("repositories/zebra-1/config", &Body::File("x".into()));
    (world, AsksCommits::new())
}

/// Fails unless the first sentence starts with `first`, and `count` were left out by every place that says so.
fn tells(world: &World, told: &Told, first: &str, count: u64) {
    let summary = told.report["summary"].as_str().unwrap();
    assert!(summary.starts_with(first), "{summary}");
    let kept = world.rig.at("data/journal/verifications.jsonl");
    let kept = std::fs::read_to_string(kept).unwrap();
    let kept: Value = serde_json::from_str(kept.lines().last().unwrap()).unwrap();
    assert_eq!(kept["summary"], summary);
    assert_eq!(
        told.status["recent"][0].get("clipped"),
        None,
        "{}",
        told.status
    );
    let (record, report) = (
        &told.line["data"]["packages"]["commits"]["unneeded"],
        &told.report["unneeded"],
    );
    let want = match count {
        0 => Value::Null,
        n => json!(n),
    };
    assert_eq!((record, report), (&want, &want), "{summary}");
}

/// Class: something hidden from who reads the answer.
#[test]
fn a_project_as_it_is_left_is_verified_and_the_answer_says_what_is_not_there() {
    let (world, _asks) = as_left();
    for offline in [true, false] {
        let told = world.run(&[], offline);
        told.check("as it is left", &COMMITS, Want::Clean(1));
        tells(
            &world,
            &told,
            "verified, 2 paths a build does not need left out, packages: 1 commits git-commit, ",
            2,
        );
    }
    assert!(world.at(AT).join(".git/config").exists());
    std::fs::remove_dir_all(world.at("repositories")).unwrap();
    let one = world.run(&[], true);
    tells(
        &world,
        &one,
        "verified, 1 path a build does not need left out, packages: ",
        1,
    );

    // What the user's own mask takes out at such a place is as much not there.
    world.write("repositories/x", &Body::File("x".into()));
    // And what another mask does is not counted with it.
    world.write("src/repositories/junk", &Body::File("x".into()));
    let told = world.run(&["checkouts/*/.git", "**/repositories"], true);
    tells(
        &world,
        &told,
        "verified, 2 paths a build does not need left out, ",
        2,
    );

    world.remove("src/repositories/junk");
    std::fs::remove_dir(world.at("src/repositories")).unwrap();
    world.write("more", &Body::File("x".into()));
    let told = world.run(&[], true);
    told.check("a file more", &COMMITS, Want::CleanBeside(1, 1));
    tells(
        &world,
        &told,
        "unconfirmed, 2 paths a build does not need left out: nothing differs, and 1 path is ",
        2,
    );
    world.write(&format!("{AT}/lib/okapi"), &Body::File("2".into()));
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "differs");
    tells(
        &world,
        &told,
        "differs, 2 paths a build does not need left out: ",
        2,
    );
}

/// Class: an answer of npm's or cargo's that is another than before.
#[test]
fn a_project_of_another_manager_is_answered_as_before() {
    for tool in [&Npms as &'static dyn Tool, &CARGOS] {
        let (world, _) = clean(tool, &tools());
        let before = world.run(&[], true);
        let _asks = AsksCommits::new();
        let now = world.run(&[], true);
        let bare = |mut told: Told| {
            told.report["run"] = Value::Null;
            (
                told.report.to_string(),
                told.line["data"]["packages"].to_string(),
            )
        };
        let (before, now) = (bare(before), bare(now));
        assert_eq!(before, now);
        assert!(!now.0.contains("unneeded") && !now.0.contains("left out"));
        assert!(!now.1.contains("unneeded"));
    }
}

/// Class: a run called the commit's with a file of the commit hidden from it.
#[test]
fn a_file_that_the_commit_tracks_there_is_one_that_differs() {
    let (world, _asks) = as_left();
    world.track("repositories/zebra-1/config");
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "differs", "{}", told.report);
    assert_eq!(
        told.report["missing"]["paths"],
        json!(["repositories/zebra-1/config"])
    );
    tells(
        &world,
        &told,
        "differs, 2 paths a build does not need left out: 1 tracked file was missing.",
        2,
    );

    // git takes no path with a `.git` in it. A commit can be made by hand to have one, and what is above it is then a folder that differs.
    let (world, _asks) = as_left();
    let p = world.rig.at("p");
    std::fs::remove_dir_all(world.at("repositories")).unwrap();
    std::fs::remove_dir_all(world.at(AT).join(".git")).unwrap();
    world.track(AT);
    world.write(&format!("{AT}/.git/config"), &Body::File("x".into()));
    let hash = git(&p, &["hash-object", "-w", &format!("{AT}/.git/config")]);
    let mut one = format!("100644 blob {hash}\tconfig");
    for (name, up) in [
        (".git", "HEAD:checkouts/zebra"),
        ("zebra", "HEAD:checkouts"),
        ("checkouts", "HEAD:"),
    ] {
        let tree = made(&world, &one);
        let others = git(&p, &["ls-tree", up]);
        let others = others
            .lines()
            .filter(|line| !line.ends_with(&format!("\t{name}")));
        let others = others.collect::<Vec<_>>().join("\n");
        one = format!("{others}\n040000 tree {tree}\t{name}");
    }
    let commit = git(
        &p,
        &["commit-tree", "-p", "HEAD", "-m", "x", &made(&world, &one)],
    );
    git(&p, &["update-ref", "HEAD", &commit]);
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "differs", "{}", told.report);
    assert_eq!(told.report["folders"]["paths"], json!([AT]));
    let first = "differs, 1 path a build does not need left out: 1 folder differs.";
    tells(&world, &told, first, 1);
}

/// The tree with these entries, as `git ls-tree` writes them.
fn made(world: &World, entries: &str) -> String {
    let from = world.rig.at("tree");
    std::fs::write(&from, format!("{}\n", entries.trim())).unwrap();
    let script = format!("git mktree < '{}'", from.display());
    let made = std::process::Command::new("sh")
        .current_dir(world.rig.at("p"))
        .args(["-c", &script])
        .output();
    String::from_utf8(made.unwrap().stdout)
        .unwrap()
        .trim()
        .to_owned()
}

/// Class: a setting of git's in a folder that nothing says is a clone, gone untold.
#[test]
fn the_git_folder_of_what_is_no_package_stays_and_is_told() {
    let (world, _asks) = as_left();
    world.write("checkouts/quagga/x", &Body::File("x".into()));
    world.write("checkouts/quagga/.git/config", &Body::File("x".into()));
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "unconfirmed", "{}", told.report);
    let sets = told.line["sets"].to_string();
    assert!(sets.contains("#checkouts/quagga/.git;kind=dir"), "{sets}");
    // One glob takes those of all clones, so that of the good one stays with it.
    assert!(sets.contains(&format!("#{AT}/.git;kind=dir")), "{sets}");
    let first = format!(
        "unconfirmed, 1 path a build does not need left out, 2 paths a build does not need were not left out, since no lockfile names the package in a form that is read here for 1, and {OTHER}: nothing differs, "
    );
    tells(&world, &told, &first, 1);
}

/// Class: a file of the spec let through, since it is where something was taken out.
#[test]
fn a_file_written_there_afterwards_is_a_file_more() {
    for path in [format!("{AT}/.git/config"), "repositories/x".to_owned()] {
        let (world, _asks) = as_left();
        let id = world.start_with(&[], "", &[(&path, "x")]);
        let told = world.ask(&id, "", None, None);
        told.check(&path, &COMMITS, Want::CleanBeside(1, 1));
        let first = format!(
            "unconfirmed, 2 paths a build does not need left out, 1 path a build does not need was not left out, since {OTHER}: "
        );
        tells(&world, &told, &first, 2);
        // The project's own is not what the run had.
        assert!(!told.line["sets"].to_string().contains("zebra-1"));
    }
}

/// Class: a path left out untold, since the lockfile that it was left out by is another in the run, or not there.
#[test]
fn what_was_left_out_is_told_whatever_the_lockfile_of_the_run_is() {
    let (world, _asks) = as_left();
    let id = world.start_with(&[], "", &[("resolved", "{}")]);
    let told = world.ask(&id, "", None, None);
    tells(
        &world,
        &told,
        "differs, 2 paths a build does not need left out: ",
        2,
    );
    let told = world.run(&["resolved"], true);
    tells(
        &world,
        &told,
        "differs, 2 paths a build does not need left out: ",
        2,
    );
}

/// Class: a count that is dropped with a manager that has no package left. The user's own mask takes out the folder of them.
#[test]
fn what_was_left_out_is_told_where_no_package_is_left() {
    let (world, _asks) = as_left();
    let told = world.run(&["checkouts"], true);
    let first = "verified, 1 path a build does not need left out: every file is the commit's. ";
    tells(&world, &told, first, 1);
}

/// Class: a fault looked for in the project, where what a build does not need was in the run for a bound of ours; and a folder of another kind told as that.
#[test]
fn what_was_not_left_out_is_told_with_what_is_known_of_why() {
    let (world, asks) = as_left();
    drop(asks);
    let told = world.run(&[], true);
    told.check("not looked at", &COMMITS, Want::CleanBeside(1, 2));
    let first = format!(
        "unconfirmed, 2 paths a build does not need were not left out, since {OTHER}: nothing differs, and 2 paths are "
    );
    tells(&world, &told, &first, 0);
    // An altered package was compared with what the lockfile names.
    world.write(&format!("{AT}/lib/okapi"), &Body::File("2".into()));
    let told = world.run(&[], true);
    let first =
        format!("differs, 2 paths a build does not need were not left out, since {OTHER}: ");
    tells(&world, &told, &first, 0);
    world.write(&format!("{AT}/lib/okapi"), &Body::File("1".into()));
    world.write("checkouts/quagga/.git/config", &Body::File("x".into()));
    let told = world.run(&[], true);
    let first = format!(
        "unconfirmed, 3 paths a build does not need were not left out, since no lockfile names the package in a form that is read here for 1, and {OTHER}: "
    );
    tells(&world, &told, &first, 0);
    // None of a lockfile that is not there.
    world.write("resolved", &Body::File("{}".into()));
    let told = world.run(&[], true);
    let first = "differs, 3 paths a build does not need were not left out, since no lockfile names the package in a form that is read here: ";
    tells(&world, &told, first, 0);

    // Beside no package there is no such folder, whatever it is called.
    let world = World::new(&[&Npms, &COMMITS]);
    world.write("src/repositories/x", &Body::File("x".into()));
    world.write("src/checkouts/x.swift", &Body::File("x".into()));
    let told = world.run(&[], true);
    let summary = told.report["summary"].as_str().unwrap();
    assert!(
        summary.starts_with("unconfirmed: nothing differs, "),
        "{summary}"
    );
}

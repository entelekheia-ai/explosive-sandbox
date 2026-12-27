// SPDX-License-Identifier: Apache-2.0
//! A project as SwiftPM leaves it, the whole way: what a build does not need is not in the run, and the answer says so.

use super::super::left_out::AsksCommits;
use super::*;

const AT: &str = "checkouts/zebra";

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
    assert!(!sets.contains(&format!("#{AT}/.git")), "{sets}");
    tells(
        &world,
        &told,
        "unconfirmed, 2 paths a build does not need left out: ",
        2,
    );
}

/// Class: a file of the spec let through, since it is where something was taken out.
#[test]
fn a_file_written_there_afterwards_is_a_file_more() {
    for path in [format!("{AT}/.git/config"), "repositories/x".to_owned()] {
        let (world, _asks) = as_left();
        let id = world.start_with(&[], "", &[(&path, "x")]);
        let told = world.ask(&id, "", None, None);
        told.check(&path, &COMMITS, Want::CleanBeside(1, 1));
        tells(
            &world,
            &told,
            "unconfirmed, 2 paths a build does not need left out: ",
            2,
        );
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

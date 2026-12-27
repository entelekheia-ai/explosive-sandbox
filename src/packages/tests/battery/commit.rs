// SPDX-License-Identifier: Apache-2.0
//! Packages that are folders of commits, the whole way: what their lockfile and their host say, and what nothing vouches for.

use std::sync::Mutex;

use super::super::commits::{Commits, said};
use super::*;
use crate::signed::Network;

const AT: &str = "checkouts/zebra";
const ONES: &str = "1111111111111111111111111111111111111111";
const WHOSE: &str = "every file is the commit's or of one of these packages. ";

/// Asks about a run of `world`, whose host answers with `text`. Nothing is ever fetched of it.
fn over(world: &World, text: &str) -> Told {
    let ask = |urls: &[Url]| {
        urls.iter()
            .map(|_| Answer::Text(text.to_owned()))
            .collect::<Vec<_>>()
    };
    let network = Network {
        ask: &ask,
        fetch: &|url| panic!("fetched {}", url.as_str()),
    };
    world.run_over(&[], Some(network))
}

fn summary(told: &Told) -> &str {
    told.report["summary"].as_str().unwrap()
}

fn starts(told: &Told, first: &str) {
    assert!(summary(told).starts_with(first), "{}", summary(told));
}

/// A project with the good `zebra`, and its commit.
fn good(tool: &'static Commits) -> (World, String) {
    let (world, at) = clean(tool, &[&Npms, tool]);
    assert_eq!(at, AT);
    let one = release(tool, named("zebra", "1.0.0"), "1");
    let commit = tool.hash(&tool.pack(&one));
    (world, commit)
}

/// The words of a lockfile that names commits, with nobody asked and with nobody to ask.
#[test]
fn a_package_that_the_lockfile_has_the_commit_of_is_told_as_that() {
    let (world, _) = good(&COMMITS);
    for offline in [true, false] {
        let told = world.run(&[], offline);
        told.check("nobody may be asked", &COMMITS, Want::Clean(1));
        starts(
            &told,
            &format!(
                "verified, packages: 1 commits git-commit, no host may be asked about them: {WHOSE}"
            ),
        );
    }
    let (world, _) = good(&OPEN_COMMITS);
    let told = world.run(&[], true);
    starts(
        &told,
        &format!("verified, packages: 1 commits git-commit, their hosts not asked: {WHOSE}"),
    );
    let says = " The hosts of commits packages were not asked, as `--offline` says.";
    assert!(summary(&told).contains(says), "{}", summary(&told));
    let silent = Network {
        ask: &|urls| urls.iter().map(|_| Answer::Unreachable).collect(),
        fetch: &|_| panic!("fetched"),
    };
    let told = world.run_over(&[], Some(silent));
    told.check("no answer", &COMMITS, Want::Clean(1));
    starts(
        &told,
        &format!("verified, packages: 1 commits git-commit, their hosts gave no answer: {WHOSE}"),
    );
}

/// The commit of the version's tag, asked now, is a step, and any other speaks against the package.
#[test]
fn a_package_is_held_against_the_commit_that_its_host_names_now() {
    let (world, commit) = good(&OPEN_COMMITS);
    let asked = Mutex::new(Vec::new());
    let ask = |urls: &[Url]| {
        let mut all = asked.lock().unwrap();
        all.extend(urls.iter().map(|url| url.as_str().to_owned()));
        vec![Answer::Text(said(&[
            ("HEAD", ONES),
            ("refs/tags/1.0.0", &commit),
        ]))]
    };
    let told = world.run_over(
        &[],
        Some(Network {
            ask: &ask,
            fetch: &|_| panic!("fetched"),
        }),
    );
    told.check("its commit", &OPEN_COMMITS, Want::Clean(1));
    let own = "https://git.example/zebra/info/refs?service=git-upload-pack";
    assert_eq!(*asked.lock().unwrap(), [own]);
    starts(
        &told,
        &format!("verified, packages: 1 commits published: {WHOSE}"),
    );
    let says = " commits packages that are what their hosts have: 1.";
    assert!(summary(&told).contains(says), "{}", summary(&told));

    // An annotated tag is an object of its own, and what it is of comes after it.
    let tag = said(&[("refs/tags/1.0.0", ONES), ("refs/tags/1.0.0^{}", &commit)]);
    over(&world, &tag).check("an annotated tag", &OPEN_COMMITS, Want::Clean(1));

    // No such tag, or one that is there twice.
    for text in [
        said(&[("refs/tags/1.0.1", &commit)]),
        said(&[("refs/tags/1.0.0", &commit), ("refs/tags/1.0.0", ONES)]),
        String::new(),
    ] {
        let told = over(&world, &text);
        assert_eq!(told.report["result"], "unconfirmed");
        assert_eq!(told.report["vouched"], json!({"commits": {"none": 1}}));
        let says = " Without proof: 1 of which the host names no commit.";
        assert!(summary(&told).contains(says), "{}", summary(&told));
    }

    // One that is not in the cache: the package is as the one that the cache has under the tag, which is another.
    let differs = |told: &Told| {
        assert_eq!(told.report["result"], "differs", "{}", told.report);
        assert_eq!(
            told.report["vouched"],
            json!({"commits": {"contradicted": 1}})
        );
        starts(
            told,
            "differs: 1 commits package is not the one its host has. ",
        );
    };
    let moved = said(&[("refs/tags/1.0.0", ONES)]);
    let told = over(&world, &moved);
    differs(&told);
    let says = " Not as published already in commits's cache: 1.";
    assert!(summary(&told).contains(says), "{}", summary(&told));
    // Of a tag that the cache does not have nothing is known.
    let cache = world.rig.at("commits").join(repository("zebra"));
    std::fs::remove_file(cache.join("refs/tags/1.0.0")).unwrap();
    let told = over(&world, &moved);
    assert_eq!(told.report["result"], "unconfirmed");
    assert_eq!(told.report["vouched"], json!({"commits": {"none": 1}}));
    let unproven = &told.report["signatures"]["commits"]["unproven"];
    assert_eq!(unproven, &json!({"no-archive": 1}));
    let says = " Without proof: 1 whose published commit could not be had.";
    assert!(summary(&told).contains(says), "{}", summary(&told));
    // One that is there.
    let evil = release(&OPEN_COMMITS, named("zebra", "1.0.0"), "2");
    let now = world.publish(&OPEN_COMMITS, &evil.package, &OPEN_COMMITS.pack(&evil));
    differs(&over(&world, &said(&[("refs/tags/1.0.0", &now)])));
}

/// Class: a setting of git's beside a package, which can start a program, untold or told as a change of the package.
#[test]
fn the_git_folder_of_a_clone_is_no_part_of_the_package_and_is_told() {
    for tool in [&COMMITS, &OPEN_COMMITS] {
        let (world, _) = good(tool);
        git(&world.at(AT), &["init", "-q"]);
        git(&world.at(AT), &["config", "core.fsmonitor", "touch /x"]);
        for offline in [true, false] {
            let told = world.run(&[], offline);
            told.check("a clone's .git", tool, Want::CleanBeside(1, 1));
            let sets = told.line["sets"].to_string();
            assert!(sets.contains(&format!("#{AT}/.git;kind=dir")), "{sets}");
        }
        // Without it, as a mask takes it out, all is known.
        world
            .run(&["checkouts/*/.git"], true)
            .check("masked", tool, Want::Clean(1));
        // A file of that name leads elsewhere.
        std::fs::remove_dir_all(world.at(AT).join(".git")).unwrap();
        world.write(&format!("{AT}/.git"), &Body::File("gitdir: /x\n".into()));
        world
            .run(&[], true)
            .check("a file", tool, Want::CleanBeside(1, 1));
        // One further in is no clone's: it is a file more in the package.
        world.remove(&format!("{AT}/.git"));
        world.write(&format!("{AT}/lib/.git/config"), &Body::File("x".into()));
        world
            .run(&[], true)
            .check("further in", tool, Want::Altered);
    }
}

/// A project with a `zebra` whose commit has a submodule, and that commit.
fn with_submodule(tool: &'static Commits) -> (World, String) {
    let world = World::new(&[&Npms, tool]);
    let made = world.rig.at("made");
    std::fs::create_dir(&made).unwrap();
    git(&made, &["init", "-q", "-b", "main"]);
    let good = release(tool, named("zebra", "1.0.0"), "1");
    std::fs::write(
        made.join("Package.swift"),
        Tool::manifest(tool, &good.package),
    )
    .unwrap();
    git(&made, &["add", "-A"]);
    git(&made, &["commit", "-qm", "x"]);
    git(&made, &["clone", "-q", ".", "../other"]);
    git(&made, &["submodule", "add", "-q", "../other", "deps/sub"]);
    git(&made, &["commit", "-qm", "x"]);
    git(&made, &["tag", "1.0.0"]);
    let commit = git(&made, &["rev-parse", "HEAD"]);
    let cache = world.rig.at("commits").join(repository("zebra"));
    std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
    git(
        &made,
        &["clone", "-q", "--bare", ".", cache.to_str().unwrap()],
    );
    for file in ["Package.swift", ".gitmodules"] {
        let text = std::fs::read_to_string(made.join(file)).unwrap();
        world.write(&format!("{AT}/{file}"), &Body::File(text));
    }
    world.write(&format!("{AT}/deps/sub/x"), &Body::File("any".into()));
    world.lock(tool, tool.lock(), &[(AT, &good.package, commit.clone())]);
    (world, commit)
}

/// Class: the files of a submodule, which no commit at hand has, taken for good by the commit that names it, or for an alteration of it.
#[test]
fn a_package_with_a_submodule_has_no_step_and_the_reason_is_told() {
    for tool in [&COMMITS, &OPEN_COMMITS] {
        let (world, commit) = with_submodule(tool);
        let is_told = |told: &Told, what: &str| {
            told.check(what, tool, Want::Unproven(1));
            let says = " Without proof: 1 with a submodule, whose files its commit does not name. ";
            assert!(summary(told).contains(says), "{what}: {}", summary(told));
            let signatures = &told.report["signatures"]["commits"];
            assert_eq!(signatures["unproven"], json!({"submodule": 1}), "{what}");
            assert_eq!(signatures["unprovenPaths"]["paths"], json!([AT]), "{what}");
            assert!(!summary(told).contains("cache has them"), "{what}");
        };
        is_told(&world.run(&[], true), "offline");
        let own = said(&[("refs/tags/1.0.0", &commit)]);
        is_told(&over(&world, &own), "its commit, asked now");
        // As git leaves the folder of a submodule that nobody filled.
        world.remove(&format!("{AT}/deps/sub/x"));
        is_told(&world.run(&[], true), "empty");
        world.write(&format!("{AT}/more"), &Body::File("1".into()));
        for offline in [true, false] {
            let told = world.run(&[], offline);
            told.check("a file more", tool, Want::Altered);
            let list = &told.line["data"]["packages"]["commits"]["alteredList"];
            assert_eq!(list[0]["differences"].as_array().unwrap().len(), 1);
            assert_eq!(list[0]["differences"][0]["path"], "more");
        }
    }
}

/// Class: a package called another than its host's for a commit that nobody can compare it with, and one that is another's untold for a submodule. The tag in
/// the cache is of the commit before, which has none; by that one the package is right.
#[test]
fn a_host_that_names_a_commit_with_a_submodule_speaks_only_by_the_other_files() {
    let (sub, own) = (format!("{AT}/deps/sub/x"), format!("{AT}/own"));
    // What the commit before and the package have beside what both commits have, and the answer.
    for (what, had, want) in [
        // git left the folder of the submodule empty, or filled it with what was there before.
        ("the same", None, Want::Unproven(1)),
        (
            "files in the place of the submodule",
            Some(&sub),
            Want::Unproven(1),
        ),
        ("another file", Some(&own), Want::Contradicted),
    ] {
        let (world, commit) = with_submodule(&OPEN_COMMITS);
        let cache = world.rig.at("commits").join(repository("zebra"));
        let made = world.rig.at("made");
        git(&made, &["rm", "-qf", "deps/sub"]);
        std::fs::remove_dir_all(world.at(&format!("{AT}/deps"))).unwrap();
        if let Some(path) = had {
            let at = made.join(path.strip_prefix(&format!("{AT}/")).unwrap());
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, "any").unwrap();
            world.write(path, &Body::File("any".into()));
        }
        // git takes the submodule out of it too.
        let modules = std::fs::read_to_string(world.at(&format!("{AT}/.gitmodules"))).unwrap();
        std::fs::write(made.join(".gitmodules"), modules).unwrap();
        git(&made, &["add", "-A"]);
        git(&made, &["commit", "-qm", "x"]);
        let before = git(&made, &["rev-parse", "HEAD"]);
        let to = cache.to_str().unwrap();
        git(&made, &["push", "-q", to, "HEAD:refs/heads/main"]);
        git(&cache, &["update-ref", "refs/tags/1.0.0", &before]);
        let zebra = named("zebra", "1.0.0");
        world.lock(&OPEN_COMMITS, "resolved", &[(AT, &zebra, before.clone())]);
        let own = over(&world, &said(&[("refs/tags/1.0.0", &before)]));
        own.check(what, &OPEN_COMMITS, Want::Clean(1));
        let told = over(&world, &said(&[("refs/tags/1.0.0", &commit)]));
        let (result, step) = match want {
            Want::Contradicted => ("differs", "contradicted"),
            _ => ("unconfirmed", "none"),
        };
        assert_eq!(told.report["result"], result, "{what}\n{}", told.report);
        assert_eq!(
            told.report["vouched"],
            json!({"commits": {step: 1}}),
            "{what}"
        );
    }
}

/// Class: a package that is not what it was published as, untold since it is where nothing was compared: in the submodule of another.
#[test]
fn an_altered_package_in_a_submodule_is_told() {
    for tool in [&COMMITS, &OPEN_COMMITS] {
        for order in [[&Npms as &'static dyn Tool, tool], [tool, &Npms]] {
            let (mut world, _) = with_submodule(tool);
            let caches =
                |one: &&'static dyn Tool| (one.adapter(), vec![Some(world.rig.at(one.name()))]);
            world.managers = Managers::new(order.iter().map(caches).collect::<Vec<_>>());
            let one = release(&Npms, named("quagga", "1.0.0"), "1");
            let at = format!("{AT}/deps/sub/node_modules/quagga");
            let hash = world.publish(&Npms, &one.package, &Npms.pack(&one));
            world.lock(&Npms, Npms.lock(), &[(&at, &one.package, hash)]);
            world.install(&Npms, &at, &one);
            // As good as it is, it is in the package of the other.
            let told = world.run(&[], true);
            assert_eq!(told.report["vouched"], json!({"commits": {"none": 1}}));
            world.write(&format!("{at}/lib/okapi"), &Body::File("2".into()));
            let told = world.run(&[], true);
            assert_eq!(told.report["result"], "differs", "{}", told.report);
            assert_eq!(told.report["vouched"]["npm"], json!({"contradicted": 1}));
        }
    }
}

/// Class: a package counted twice, or told as one that nobody can tell of, though its host speaks against it: what was said with leave for another folder.
#[test]
fn a_package_with_a_submodule_that_is_another_than_its_hosts_is_counted_once() {
    let (world, commit) = with_submodule(&OPEN_COMMITS);
    let made = world.rig.at("made");
    let before = git(&made, &["rev-parse", "HEAD~1"]);
    // The commit before, which has no submodule, in a folder of its own.
    let zebra = named("zebra", "1.0.0");
    let text = Tool::manifest(&OPEN_COMMITS, &zebra);
    world.write("checkouts/quagga/Package.swift", &Body::File(text));
    let all = [
        (AT, &zebra, commit),
        ("checkouts/quagga", &zebra, before.clone()),
    ];
    let mut lock: Value = serde_json::from_str(&OPEN_COMMITS.locked(&all)).unwrap();
    lock["pins"][0]["new"] = json!(true);
    world.write("resolved", &Body::File(lock.to_string()));
    world.track("resolved");
    let told = over(&world, &said(&[("refs/tags/1.0.0", &before)]));
    let vouched = json!({"commits": {"published": 1, "contradicted": 1}});
    assert_eq!(told.report["vouched"], vouched, "{}", told.report);
    let told = world.run(&[], true);
    let vouched = json!({"commits": {"git-commit": 1, "none": 1}});
    assert_eq!(told.report["vouched"], vouched, "{}", told.report);
}

/// Class: a repository that cannot be read taken for one that is against the package, or for it.
#[test]
fn a_package_whose_repository_cannot_be_read_has_no_step() {
    type Spoil = fn(&Path);
    let all: [(&str, Spoil); 4] = [
        ("broken", |at| {
            for file in std::fs::read_dir(at.join("objects/pack")).unwrap() {
                let file = file.unwrap().path();
                std::fs::remove_file(&file).unwrap();
                std::fs::write(&file, "broken").unwrap();
            }
        }),
        ("a link in the place of a pack", |at| {
            for file in std::fs::read_dir(at.join("objects/pack")).unwrap() {
                let file = file.unwrap().path();
                let away = at.join(file.file_name().unwrap());
                std::fs::rename(&file, &away).unwrap();
                symlink(away, file).unwrap();
            }
        }),
        ("alternates", |at| {
            std::fs::rename(at.join("objects"), at.join("away")).unwrap();
            std::fs::create_dir_all(at.join("objects/info")).unwrap();
            let store = at.join("away");
            std::fs::write(at.join("objects/info/alternates"), store.to_str().unwrap()).unwrap();
        }),
        ("SHA-256", |at| {
            std::fs::remove_dir_all(at).unwrap();
            std::fs::create_dir(at).unwrap();
            git(at, &["init", "-q", "--bare", "--object-format=sha256"]);
        }),
    ];
    for (what, spoil) in all {
        let (world, _) = good(&PACKED_COMMITS);
        spoil(&world.rig.at("commits").join(repository("zebra")));
        for offline in [true, false] {
            let told = world.run(&[], offline);
            told.check(what, &PACKED_COMMITS, Want::Unproven(1));
        }
    }
}

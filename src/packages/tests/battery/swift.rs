// SPDX-License-Identifier: Apache-2.0
//! Swift projects the whole way, with the real adapter: `.build` as `swift package resolve` leaves it, and each way that it can be another's.

use std::sync::Mutex;

use super::super::commits::said;
use super::super::swifts::{HOST, SWIFTS, place_of};
use super::*;
use crate::packages::swift::tests::{FILES, config, state};
use crate::signed::Network;

const AT: &str = ".build/checkouts/zebra";
const LOCK: &str = "Package.resolved";
const WHOSE: &str = "every file is the commit's or of one of these packages. ";

/// A project with the good `zebra` and all that SwiftPM leaves beside it, and the commit.
fn resolved() -> (World, String) {
    let (world, at) = clean(&SWIFTS, &[&Npms, &CARGOS, &SWIFTS]);
    assert_eq!(at, AT);
    let one = release(&SWIFTS, named("zebra", "1.0.0"), "1");
    let commit = SWIFTS.hash(&SWIFTS.pack(&one));
    leave(&world, "", &[("zebra", &commit)]);
    (world, commit)
}

/// Writes in the `.build` of `project`, a folder that ends in a slash or is empty, what SwiftPM leaves there beside these clones.
fn leave(world: &World, project: &str, all: &[(&str, &str)]) {
    for (name, text) in FILES {
        world.write(&format!("{project}.build/{name}"), &Body::File(text.into()));
    }
    // The number of its last process, one of any length.
    world.write(
        &format!("{project}.build/.lock"),
        &Body::File("45665".into()),
    );
    std::fs::create_dir_all(world.at(&format!("{project}.build/artifacts"))).unwrap();
    for (name, _) in all {
        let git = format!("{project}.build/checkouts/{name}/.git/config");
        world.write(&git, &Body::File("[core]\n\tfsmonitor = touch /x\n".into()));
        let bare = format!("{project}.build/repositories/{name}-1/config");
        world.write(&bare, &Body::File("x".into()));
    }
    let all: Vec<_> = all
        .iter()
        .map(|(name, commit)| (format!("{HOST}{name}"), *commit))
        .collect();
    let all: Vec<_> = all.iter().map(|(at, commit)| (&at[..], *commit)).collect();
    let state = Body::File(state(&all, "1.0.0"));
    world.write(&format!("{project}.build/workspace-state.json"), &state);
}

fn summary(told: &Told) -> &str {
    told.report["summary"].as_str().unwrap()
}

fn starts(told: &Told, first: &str) {
    assert!(summary(told).starts_with(first), "{}", summary(told));
}

/// Asks about a run whose host is not to be asked.
fn unasked(world: &World) -> Told {
    let network = Network {
        ask: &|urls| panic!("asked {urls:?}"),
        fetch: &|url| panic!("fetched {}", url.as_str()),
    };
    world.run_over(&[], Some(network))
}

/// Asks about a run whose host answers with `text`, whatever it is asked.
fn over(world: &World, text: &str) -> Told {
    let network = Network {
        ask: &|urls| { urls.iter().map(|_| Answer::Text(text.to_owned())) }.collect(),
        fetch: &|url| panic!("fetched {}", url.as_str()),
    };
    world.run_over(&[], Some(network))
}

/// Class: a private package told as one that its host denies, though a host of git asks who is asking before it says anything; or a registry's refusal
/// that no longer counts.
#[test]
fn a_host_that_asks_who_is_asking_has_said_nothing() {
    let run = |world: &World, answer: fn() -> Answer| {
        let network = Network {
            ask: &|urls| urls.iter().map(|_| answer()).collect(),
            fetch: &|url| panic!("fetched {}", url.as_str()),
        };
        world.run_over(&[], Some(network))
    };
    let (world, _) = resolved();
    let told = run(&world, || Answer::WhoAsks);
    assert_eq!(told.report["vouched"], json!({"swift": {"git-commit": 1}}));
    let says = "packages: 1 swift git-commit, their hosts gave no answer: ";
    assert!(summary(&told).contains(says), "{}", summary(&told));
    let none = |told: &Told, name: &str| {
        assert_eq!(told.report["result"], "unconfirmed", "{}", told.report);
        assert_eq!(told.report["vouched"], json!({name: {"none": 1}}));
    };
    // One that was not asked is not told as one that said nothing.
    let told = run(&world, || Answer::OutOfTime);
    assert_eq!(told.report["vouched"], json!({"swift": {"git-commit": 1}}));
    let says = "packages: 1 swift git-commit, their hosts not asked in the time there is: ";
    assert!(summary(&told).contains(says), "{}", summary(&told));
    none(&run(&world, || Answer::None), "swift");
    let (world, _) = clean(&Npms, &[&Npms]);
    none(&run(&world, || Answer::WhoAsks), "npm");
}

/// The plan's first case: a clean clone with its packages resolved, offline and with its host.
#[test]
fn a_project_as_swift_leaves_it_is_verified() {
    let (world, _) = resolved();
    let told = world.run(&[], true);
    told.check("offline", &SWIFTS, Want::Clean(1));
    let left = "2 paths a build does not need left out";
    starts(
        &told,
        &format!("verified, {left}, packages: 1 swift git-commit, their hosts not asked: {WHOSE}"),
    );
    assert!(
        summary(&told)
            .contains(" The hosts of swift packages were not asked, as `--offline` says.")
    );
    let told = world.run(&[], false);
    told.check("asked", &SWIFTS, Want::Clean(1));
    starts(
        &told,
        &format!("verified, {left}, packages: 1 swift published: {WHOSE}"),
    );
    let says = " swift packages that are what their hosts have: 1.";
    assert!(summary(&told).contains(says), "{}", summary(&told));
    let member = "ref:pkg:swift/swift.example/zebra@1.0.0;";
    let sets = told.line["sets"].to_string();
    assert!(sets.contains(member), "{sets}");
    // It stays in the project.
    assert!(world.at(AT).join(".git/config").exists());
    // The lockfile is the commit's, or it is one that nothing vouches for.
    let lock = std::fs::read_to_string(world.at(LOCK)).unwrap();
    world.write(LOCK, &Body::File(lock + "\n"));
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "differs", "{}", told.report);
    assert_eq!(told.report["vouched"], json!({"swift": {"none": 1}}));
}

/// Class: a file of `.build` that a tool made, or that somebody changed, let through for its name.
#[test]
fn what_else_is_in_the_folder_of_swift_is_a_file_like_any_other() {
    let more = |path: &'static str, text: &'static str| {
        move |world: &World| world.write(path, &Body::File(text.into()))
    };
    type Spoils = Box<dyn Fn(&World)>;
    let all: [(&str, Spoils); 18] = [
        ("a tag of another", {
            Box::new(more(
                ".build/CACHEDIR.TAG",
                "Signature: 8a477f597d28d172789f06886806bc55",
            ))
        }),
        (
            "another system",
            Box::new(more(".build/.buildSystem_debug", "swiftbuilD")),
        ),
        (
            "a longer one",
            Box::new(more(".build/.buildSystem_debug", "swiftbuild\n")),
        ),
        (
            "a command",
            Box::new(|w| w.set_mode(".build/CACHEDIR.TAG", 0o755)),
        ),
        ("a link", {
            Box::new(|w| w.write(".build/.buildSystem_debug", &Body::Link("x".into())))
        }),
        ("a library", Box::new(more(".build/artifacts/x/x.a", "1"))),
        ("a compiled one", Box::new(more(".build/prebuilts/x", "1"))),
        ("a build", Box::new(more(".build/debug/x", "1"))),
        ("a lock of none", Box::new(more(".build/.lock", ""))),
        ("a lock with a line end", {
            Box::new(more(".build/.lock", "45665\n"))
        }),
        (
            "a lock with a sign",
            Box::new(more(".build/.lock", "+45665")),
        ),
        ("a lock of no process", Box::new(more(".build/.lock", "0"))),
        ("a lock with a command", {
            Box::new(more(".build/.lock", "45665;x"))
        }),
        (
            "a state",
            Box::new(more(".build/workspace-state.json", "{}")),
        ),
        (
            "a file beside the clones",
            Box::new(more(".build/checkouts/x.swift", "1")),
        ),
        ("a link beside them", {
            Box::new(|w| w.write(".build/checkouts/more", &Body::Link("zebra".into())))
        }),
        (
            "a lockfile of its own",
            Box::new(more(".build/Package.resolved", "{}")),
        ),
        ("a state that says more", {
            Box::new(|w| {
                let path = ".build/workspace-state.json";
                let text = std::fs::read_to_string(w.at(path)).unwrap();
                w.write(
                    path,
                    &Body::File(text.replace("\"artifacts\"", "\"x\":1,\"artifacts\"")),
                );
            })
        }),
    ];
    for (what, spoil) in all {
        let (world, _) = resolved();
        spoil(&world);
        world
            .run(&[], true)
            .check(what, &SWIFTS, Want::CleanBeside(1, 1));
    }
}

/// Class: another commit under the version that is told, by the lockfile, by the folder, or by the host since.
#[test]
fn another_commit_under_the_same_version_is_told() {
    let (world, commit) = resolved();
    let evil = release(&SWIFTS, named("zebra", "1.0.0"), "2");
    let other = SWIFTS.hash(&SWIFTS.pack(&evil));
    // The clone is of another commit than the lockfile's.
    std::fs::remove_dir_all(world.at(AT)).unwrap();
    world.install(&SWIFTS, AT, &evil);
    for offline in [true, false] {
        world
            .run(&[], offline)
            .check("the folder", &SWIFTS, Want::Altered);
    }
    // The lockfile too, and the cache has it, as from a fork: the tag of the version is of the first.
    let cache = world.rig.at("swift").join(place_of("zebra"));
    world.publish(&SWIFTS, &evil.package, &SWIFTS.pack(&evil));
    std::fs::write(cache.join("refs/tags/1.0.0"), format!("{commit}\n")).unwrap();
    world.lock(&SWIFTS, LOCK, &[(AT, &evil.package, other.clone())]);
    let told = world.run(&[], true);
    // The state is of the commit before, and no word of the lockfile's.
    told.check("offline", &SWIFTS, Want::CleanBeside(1, 1));
    leave(&world, "", &[("zebra", &other)]);
    world
        .run(&[], true)
        .check("offline", &SWIFTS, Want::Clean(1));
    let sets = world.run(&[], true).line["sets"].to_string();
    assert!(
        !sets.contains("ref:pkg:"),
        "its host never gave it so: {sets}"
    );
    let told = over(&world, &said(&[("refs/tags/1.0.0", &commit)]));
    assert_eq!(told.report["result"], "differs", "{}", told.report);
    starts(
        &told,
        "differs, 2 paths a build does not need left out: 1 swift package is not the one its host has. ",
    );

    // A tag that has moved since, to a commit that is not here.
    let (world, _) = resolved();
    let told = over(&world, &said(&[("refs/tags/1.0.0", &"1".repeat(40))]));
    assert_eq!(told.report["result"], "differs", "{}", told.report);
    assert_eq!(
        told.report["vouched"],
        json!({"swift": {"contradicted": 1}})
    );
}

/// Class: the name of a package told to a host that SwiftPM never asked. Each has all but one of what says so.
#[test]
fn an_address_that_swift_has_not_used_is_asked_about_by_no_path() {
    let address = format!("{HOST}zebra");
    let configs = [
        ("none", None),
        ("another address", Some(config(&format!("{HOST}y/zebra")))),
        ("another host", Some(config("https://x.example/zebra"))),
        (
            "a second one",
            Some(config(&address) + &format!("\turl = {address}\n")),
        ),
        ("a rule for addresses", {
            Some(config(&address) + "[url \"https://x.example/\"]\n\tinsteadOf = https://\n")
        }),
        (
            "another file",
            Some(config(&address) + "[include]\n\tpath = x\n"),
        ),
        ("two sections on one line", {
            Some(config(&address) + "[x][remote \"origin\"]\n\turl = https://x.example/zebra\n")
        }),
        ("a section that is not known", {
            Some(config(&address) + "[http]\n\tproxy = x\n")
        }),
        ("another form", Some(config(&address).replace(" = ", "="))),
        (
            "too long",
            Some(config(&address) + &"\tx = y\n".repeat(5000)),
        ),
    ];
    for (what, text) in configs {
        let (world, _) = resolved();
        let at = world.rig.at("swift").join(place_of("zebra")).join("config");
        std::fs::remove_file(&at).unwrap();
        if let Some(text) = text {
            std::fs::write(&at, text).unwrap();
        }
        unasked(&world).check(what, &SWIFTS, Want::Unproven(1));
    }
    // Addresses of another form have no such repository for us, whatever is in the cache.
    for address in [
        "http://swift.example/zebra",
        "https://swift.example:443/zebra",
        "https://x@swift.example/zebra",
        "git@swift.example:zebra",
        "ssh://swift.example/zebra",
        "https://swift.example/%7Aebra",
        "https://swift.example/zebra/",
        "https://swift.example//zebra",
        "https://swift.example/../zebra",
        "https://SWIFT.example/zebra",
        "https://localhost/zebra",
        "https://127.0.0.1/zebra",
        "file:///swift.example/zebra",
    ] {
        let (world, _) = resolved();
        let lock = std::fs::read_to_string(world.at(LOCK)).unwrap();
        let lock = lock.replace("https://swift.example/zebra", address);
        world.write(LOCK, &Body::File(lock));
        world.track(LOCK);
        let told = unasked(&world);
        assert_eq!(told.report["result"], "unconfirmed", "{address}");
        assert_eq!(
            told.report["vouched"],
            json!({"swift": {"none": 1}}),
            "{address}"
        );
    }
}

/// Class: a host asked at another address than SwiftPM asked, which can have no answer there, or a package with no proof since the one repository that
/// SwiftPM keeps for the two forms of an address was made from the other.
#[test]
fn a_host_is_asked_at_the_address_that_swift_used() {
    for (end, pinned) in [("", ""), (".git", ".git"), ("", ".git"), (".git", "")] {
        let (world, commit) = resolved();
        let address = format!("{HOST}zebra{end}");
        let pinned = format!("{HOST}zebra{pinned}");
        let config = config(&address);
        let at = world.rig.at("swift").join(place_of("zebra")).join("config");
        std::fs::write(at, config).unwrap();
        for path in [LOCK, ".build/workspace-state.json"] {
            let text = std::fs::read_to_string(world.at(path)).unwrap();
            let text = text.replace(&format!("{HOST}zebra"), &pinned);
            world.write(path, &Body::File(text));
        }
        world.track(LOCK);
        let asked = Mutex::new(Vec::new());
        let network = Network {
            ask: &|urls| {
                asked.lock().unwrap().extend(urls.to_vec());
                vec![Answer::Text(said(&[("refs/tags/1.0.0", &commit)]))]
            },
            fetch: &|_| panic!("fetched"),
        };
        let told = world.run_over(&[], Some(network));
        told.check(end, &SWIFTS, Want::Clean(1));
        let all = asked.into_inner().unwrap();
        let [url] = &all[..] else { panic!("{all:?}") };
        let want = format!("{address}/info/refs?service=git-upload-pack");
        assert_eq!(url.as_str(), want);
    }
}

/// Class: a branch taken for a version, or a commit that a lockfile names for one it does not.
#[test]
fn a_package_at_a_branch_is_its_commits_and_nobody_is_asked() {
    for at in [
        json!({"branch": "main"}),
        json!({}),
        json!({"version": null}),
    ] {
        let (world, commit) = resolved();
        let mut lock: Value =
            serde_json::from_str(&std::fs::read_to_string(world.at(LOCK)).unwrap()).unwrap();
        let mut state = at.clone();
        state["revision"] = json!(commit);
        lock["pins"][0]["state"] = state;
        world.write(LOCK, &Body::File(lock.to_string()));
        world.track(LOCK);
        std::fs::remove_file(world.at(".build/workspace-state.json")).unwrap();
        let told = unasked(&world);
        assert_eq!(told.report["result"], "verified", "{at}: {}", told.report);
        starts(
            &told,
            &format!(
                "verified, 2 paths a build does not need left out, packages: 1 swift git-commit, no host may be asked about them: {WHOSE}"
            ),
        );
        let sets = told.line["sets"].to_string();
        let claims = format!("claims=swift.example/zebra@{commit};");
        assert!(sets.contains(&claims), "{sets}");
    }
}

/// Class: one of two packages taken for the other. A disk that ignores case has one folder for both.
#[test]
fn a_folder_that_two_pins_name_or_that_has_other_letters_is_nobodys() {
    for other in [
        "https://x.example/zebra",
        "https://x.example/y/ZEBRA.git",
        "/x/zebra",
    ] {
        let (world, commit) = resolved();
        let mut lock: Value =
            serde_json::from_str(&std::fs::read_to_string(world.at(LOCK)).unwrap()).unwrap();
        let mut second = lock["pins"][0].clone();
        second["location"] = json!(other);
        second["state"]["revision"] = json!(commit);
        lock["pins"].as_array_mut().unwrap().push(second);
        world.write(LOCK, &Body::File(lock.to_string()));
        world.track(LOCK);
        let told = unasked(&world);
        assert_eq!(told.report["result"], "unconfirmed", "{other}");
        assert_eq!(
            told.report["vouched"],
            json!({"swift": {"none": 1}}),
            "{other}"
        );
        // Nor is anything left out of it.
        assert_eq!(told.report.get("unneeded"), None);
        let first = "unconfirmed, 2 paths a build does not need were not left out, since no lockfile names the package in a form that is read here: ";
        starts(&told, first);
    }
    let (world, _) = resolved();
    std::fs::rename(world.at(AT), world.at(".build/checkouts/Zebra")).unwrap();
    let told = unasked(&world);
    assert_eq!(told.report["result"], "unconfirmed", "{}", told.report);
    // The address has capitals, and so has the folder.
    let world = World::new(&[&Npms, &SWIFTS]);
    let one = release(&SWIFTS, named("ZebraKit", "1.0.0"), "1");
    let commit = world.publish(&SWIFTS, &one.package, &SWIFTS.pack(&one));
    let at = ".build/checkouts/ZebraKit";
    world.lock(&SWIFTS, LOCK, &[(at, &one.package, commit.clone())]);
    world.install(&SWIFTS, at, &one);
    leave(&world, "", &[("ZebraKit", &commit)]);
    for offline in [true, false] {
        world
            .run(&[], offline)
            .check("capitals", &SWIFTS, Want::Clean(1));
    }
}

/// Class: a package held against the lockfile of another project.
#[test]
fn each_project_goes_by_its_own_lockfile() {
    let (world, _) = resolved();
    let evil = release(&SWIFTS, named("zebra", "1.0.0"), "2");
    world.publish(&SWIFTS, &named("zebra", "2.0.0"), &SWIFTS.pack(&evil));
    let other = SWIFTS.hash(&SWIFTS.pack(&evil));
    let at = format!("tools/{AT}");
    world.install(&SWIFTS, &at, &evil);
    // Above it is only that of the project around it, whose commit is another.
    leave(&world, "tools/", &[("zebra", &other)]);
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "differs", "{}", told.report);
    world.lock(
        &SWIFTS,
        "tools/Package.resolved",
        &[(&at, &evil.package, other)],
    );
    let told = world.run(&[], true);
    told.check("each by its own", &SWIFTS, Want::Clean(2));
    assert_eq!(told.report["unneeded"], 4);
}

/// Class: a folder of another name that SwiftPM was told to use, and a folder of the project that only has the name.
#[test]
fn the_folder_can_have_another_name_when_swift_has_its_state_there() {
    let (world, _) = resolved();
    std::fs::rename(world.at(".build"), world.at("out")).unwrap();
    world
        .run(&[], true)
        .check("another name", &SWIFTS, Want::Clean(1));
    std::fs::remove_file(world.at("out/workspace-state.json")).unwrap();
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "unconfirmed");
    assert_eq!(told.report["vouched"], json!({}));
}

/// Class: packages of two managers in one project, told as one, or one untold.
#[test]
fn npm_and_swift_in_one_project_each_have_their_step() {
    let (world, _) = resolved();
    let one = release(&Npms, named("quagga", "1.0.0"), "1");
    let at = "node_modules/quagga";
    let hash = world.publish(&Npms, &one.package, &Npms.pack(&one));
    world.lock(&Npms, Npms.lock(), &[(at, &one.package, hash)]);
    world.install(&Npms, at, &one);
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "verified", "{}", told.report);
    let vouched = json!({"npm": {"locked": 1}, "swift": {"git-commit": 1}});
    assert_eq!(told.report["vouched"], vouched);
    let told = world.run(&[], false);
    assert_eq!(told.report["result"], "verified", "{}", told.report);
    let vouched = json!({"npm": {"signed": 1}, "swift": {"published": 1}});
    assert_eq!(told.report["vouched"], vouched);
    world.write(&format!("{AT}/lib/okapi"), &Body::File("2".into()));
    let told = world.run(&[], false);
    let vouched = json!({"npm": {"signed": 1}, "swift": {"contradicted": 1}});
    assert_eq!(told.report["vouched"], vouched);
}

/// The submodule that `mlx-swift` has: nothing vouches for what is in it.
#[test]
fn a_swift_package_with_a_submodule_has_no_step() {
    let (world, _) = resolved();
    let made = world.rig.at("made");
    std::fs::create_dir(&made).unwrap();
    git(&made, &["init", "-q", "-b", "main"]);
    std::fs::write(made.join("Package.swift"), "x").unwrap();
    git(&made, &["add", "-A"]);
    git(&made, &["commit", "-qm", "x"]);
    git(&made, &["clone", "-q", ".", "../other"]);
    git(&made, &["submodule", "add", "-q", "../other", "deps/sub"]);
    git(&made, &["commit", "-qm", "x"]);
    git(&made, &["tag", "1.0.0"]);
    let commit = git(&made, &["rev-parse", "HEAD"]);
    let cache = world.rig.at("swift").join(place_of("zebra"));
    std::fs::remove_dir_all(&cache).unwrap();
    git(
        &made,
        &["clone", "-q", "--bare", ".", cache.to_str().unwrap()],
    );
    std::fs::write(cache.join("config"), config(&format!("{HOST}zebra"))).unwrap();
    std::fs::remove_dir_all(world.at(AT)).unwrap();
    for file in ["Package.swift", ".gitmodules"] {
        let text = std::fs::read_to_string(made.join(file)).unwrap();
        world.write(&format!("{AT}/{file}"), &Body::File(text));
    }
    world.write(&format!("{AT}/deps/sub/x"), &Body::File("any".into()));
    leave(&world, "", &[("zebra", &commit)]);
    world.lock(&SWIFTS, LOCK, &[(AT, &named("zebra", "1.0.0"), commit)]);
    for offline in [true, false] {
        let told = world.run(&[], offline);
        told.check("a submodule", &SWIFTS, Want::Unproven(1));
        let says = " Without proof: 1 with a submodule, whose files its commit does not name. ";
        assert!(summary(&told).contains(says), "{}", summary(&told));
    }
}

/// Class: a file that nobody is told of. What another manager takes for a package is not seen by this one, so a folder with only that can look empty.
#[test]
fn a_package_of_another_manager_in_an_empty_folder_of_swifts_is_told() {
    for folder in ["artifacts", "repositories"] {
        for order in [[&CARGOS as &'static dyn Tool, &SWIFTS], [&SWIFTS, &CARGOS]] {
            let (mut world, _) = resolved();
            let caches =
                |one: &&'static dyn Tool| (one.adapter(), vec![Some(world.rig.at(one.name()))]);
            world.managers = Managers::new(order.iter().map(caches).collect::<Vec<_>>());
            let at = format!(".build/{folder}/x");
            if folder == "repositories" {
                // There is no package to leave it out with.
                std::fs::remove_dir_all(world.at(AT)).unwrap();
            }
            let _ = std::fs::remove_dir_all(world.at(&format!(".build/{folder}")));
            world.write(
                &format!("{at}/.cargo-checksum.json"),
                &Body::File("{}".into()),
            );
            world.write(&format!("{at}/evil"), &Body::File("x".into()));
            let told = world.run(&[], true);
            assert_eq!(
                told.report["result"], "unconfirmed",
                "{folder}: {}",
                told.report
            );
        }
    }
}

/// Class: a folder of the project's own told as one that a build does not need, for its name.
#[test]
fn a_mask_of_the_users_on_a_folder_that_is_not_swifts_is_not_counted() {
    let (world, _) = resolved();
    world.write("src/checkouts/x/y", &Body::File("1".into()));
    world.write("src/repositories/y", &Body::File("1".into()));
    world.write("src/checkouts/x/.git/config", &Body::File("1".into()));
    world.track("src/checkouts/x/y");
    let told = world.run(&["src/repositories", "**/.git"], true);
    assert_eq!(told.report["result"], "verified", "{}", told.report);
    starts(&told, "verified, 2 paths a build does not need left out, ");
    // Nor is it said that it was not left out.
    let told = world.run(&["src/checkouts/x/.git"], true);
    starts(
        &told,
        "unconfirmed, 2 paths a build does not need left out: nothing differs, ",
    );
}

/// Class: a lockfile said to have nothing of a package that it has, in a form that is not read here, as most private ones are.
#[test]
fn a_package_at_an_address_of_another_form_is_told_as_from_elsewhere() {
    let (world, _) = resolved();
    let lock = std::fs::read_to_string(world.at(LOCK)).unwrap();
    for (address, why) in [
        ("git@swift.example:zebra", "other-source"),
        ("https://swift.example/quagga", "not-in-lockfile"),
    ] {
        let lock = lock.replace("https://swift.example/zebra", address);
        world.write(LOCK, &Body::File(lock.replace("\"zebra\"", "\"quagga\"")));
        world.track(LOCK);
        let told = unasked(&world);
        let doubted = &told.line["data"]["packages"]["swift"]["doubtedList"][0]["why"];
        assert_eq!(doubted, &json!([why]), "{address}");
        starts(
            &told,
            "unconfirmed, 2 paths a build does not need were not left out, since no lockfile names the package in a form that is read here: ",
        );
    }
}

/// As `swift package resolve` leaves a project with no package: empty folders, and a state of nothing.
#[test]
fn a_project_with_no_package_is_verified() {
    let world = World::new(&[&Npms, &CARGOS, &SWIFTS]);
    leave(&world, "", &[]);
    for folder in ["checkouts", "repositories"] {
        std::fs::create_dir_all(world.at(&format!(".build/{folder}"))).unwrap();
    }
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "verified", "{}", told.report);
    // A lockfile that is not read says nothing of what there is.
    world.write(LOCK, &Body::File("{".into()));
    world.track(LOCK);
    let told = world.run(&[], true);
    assert_eq!(told.report["result"], "unconfirmed", "{}", told.report);
}

// SPDX-License-Identifier: Apache-2.0
//! Crates that crates.io is asked about, with cargo's own adapter. The network is made up.

use std::sync::Mutex;

use super::*;
use crate::packages::tests::cargos::{CACHE, INDEX, line};
use crate::signed::Network;

const AT: &str = "third_party/zebra";
const FILE: &str = "zebra-1.0.0.crate";
type Fetch<'a> = &'a (dyn Fn(&Url) -> Option<Box<dyn std::io::Read>> + Sync);
const NO_FETCH: Fetch = &|url| panic!("fetched {}", url.as_str());

/// A project with the good `zebra`, and the hash of its archive.
fn good() -> (World, String) {
    let (world, at) = clean(&INDEXED, &[&Npms, &INDEXED]);
    assert_eq!(at, AT);
    let one = release(&INDEXED, named("zebra", "1.0.0"), "1");
    let sum = INDEXED.hash(&INDEXED.pack(&one));
    (world, sum)
}

/// Asks about a run of `world`, with `answer` for each address.
fn over(world: &World, answer: &dyn Fn(&Url) -> Answer, fetch: Fetch) -> Told {
    let ask = |urls: &[Url]| urls.iter().map(answer).collect();
    world.run_over(&[], Some(Network { ask: &ask, fetch }))
}

fn summary(told: &Told) -> &str {
    told.report["summary"].as_str().unwrap()
}

/// What is asked is the index of the crate, once and nothing else, and its word is the step.
#[test]
fn a_crate_that_crates_io_has_as_it_is_here_is_published() {
    let (world, sum) = good();
    let asked = Mutex::new(Vec::new());
    let own = line(&named("zebra", "1.0.0"), &sum, false);
    let answer = |url: &Url| {
        asked.lock().unwrap().push(url.as_str().to_owned());
        Answer::Text(format!("{own}\n"))
    };
    let told = over(&world, &answer, NO_FETCH);
    told.check("the same hash", &INDEXED, Want::Clean(1));
    assert_eq!(
        *asked.lock().unwrap(),
        ["https://index.crates.io/ze/br/zebra"]
    );
    let first = "verified, packages: 1 cargo published: every file is the commit's or of one of these packages. ";
    assert!(summary(&told).starts_with(first), "{}", summary(&told));

    // With no archive here it is fetched, and counts when it has that hash.
    let at = world.rig.at("cargo").join(CACHE).join(FILE);
    let bytes = std::fs::read(&at).unwrap();
    std::fs::remove_file(at).unwrap();
    let fetch = |url: &Url| -> Option<Box<dyn std::io::Read>> {
        let want = "https://static.crates.io/crates/zebra/zebra-1.0.0.crate";
        assert_eq!(url.as_str(), want);
        Some(Box::new(std::io::Cursor::new(bytes.clone())))
    };
    let told = over(&world, &answer, &fetch);
    assert_eq!(told.report["result"], "verified", "{}", told.report);
    assert_eq!(told.report["vouched"], json!({"cargo": {"published": 1}}));
}

/// Class: the word of crates.io against a crate that is untold, since the archive it names cannot be had. The crate is as the one that cargo's cache has by
/// its name, and that has another hash.
#[test]
fn a_crate_as_an_archive_that_crates_io_does_not_have_differs() {
    let (world, _) = good();
    let real = release(&INDEXED, named("zebra", "1.0.0"), "published");
    let bytes = INDEXED.pack(&real);
    let now = line(&real.package, &INDEXED.hash(&bytes), false);
    let answer = |_: &Url| Answer::Text(now.clone());
    let gives = |_: &Url| -> Option<Box<dyn std::io::Read>> {
        Some(Box::new(std::io::Cursor::new(bytes.clone())))
    };
    for (what, fetch) in [("had", &gives as Fetch), ("not had", &|_| None)] {
        let told = over(&world, &answer, fetch);
        assert_eq!(told.report["result"], "differs", "{what}\n{}", told.report);
        let vouched = json!({"cargo": {"contradicted": 1}});
        assert_eq!(told.report["vouched"], vouched, "{what}");
        let why = json!([{"why": "packages-not-signed", "manager": "cargo", "count": 1}]);
        assert_eq!(told.report["reasons"], why, "{what}");
        let first = "differs: 1 cargo package is not the one its registry has. ";
        assert!(summary(&told).starts_with(first), "{}", summary(&told));
        let in_cache = " Not as published already in cargo's cache: 1. ";
        assert!(summary(&told).contains(in_cache), "{}", summary(&told));
    }
}

/// One that was withdrawn is what was published.
#[test]
fn a_yanked_crate_is_published_and_told() {
    let (world, sum) = good();
    let own = line(&named("zebra", "1.0.0"), &sum, true);
    let told = over(&world, &|_| Answer::Text(own.clone()), NO_FETCH);
    told.check("yanked", &INDEXED, Want::Clean(1));
    assert_eq!(told.report["signatures"]["cargo"]["withdrawn"]["count"], 1);
    assert!(summary(&told).contains("withdrawn"), "{}", summary(&told));
}

/// Class: a refusal told as that there is no such version. The lockfile does not stand in for any of these.
#[test]
fn what_names_no_archive_of_a_crate_is_told_as_that() {
    let (world, sum) = good();
    let other = line(&named("zebra", "1.0.1"), &sum, false);
    for (what, answer) in [
        ("refused", None),
        ("nothing", Some(String::new())),
        ("no such version", Some(other)),
    ] {
        let answer = |_: &Url| answer.clone().map_or(Answer::None, Answer::Text);
        let told = over(&world, &answer, NO_FETCH);
        assert_eq!(told.report["result"], "unconfirmed", "{what}");
        assert_eq!(told.report["vouched"], json!({"cargo": {"none": 1}}));
        let says = " Without proof: 1 of which the registry names no archive. ";
        assert!(summary(&told).contains(says), "{what}: {}", summary(&told));
    }
}

/// Class: a name told to crates.io that cargo never asked it for: there is none in its index, or one that another address gave.
#[test]
fn a_crate_that_cargo_did_not_ask_crates_io_for_is_asked_about_by_no_path() {
    let ask = |urls: &[Url]| panic!("asked {:?}", urls[0].as_str());
    let network = || {
        Some(Network {
            ask: &ask,
            fetch: NO_FETCH,
        })
    };
    let (world, _) = clean(&CARGOS, &[&Npms, &CARGOS]);
    let told = world.run_over(&[], network());
    told.check("no index", &CARGOS, Want::Clean(1));
    let (world, _) = good();
    let home = world.rig.at("cargo");
    let own = home.join(INDEX);
    let own = own.parent().unwrap();
    for other in [
        "index.crates.io-deac96403afad92b",
        "mirror.example-1949cf8c6b5b557f",
    ] {
        let other = home.join("registry/index").join(other);
        std::fs::rename(own, &other).unwrap();
        let told = world.run_over(&[], network());
        // As those of which there is no index at all.
        told.check("another's index", &CARGOS, Want::Clean(1));
        std::fs::rename(&other, own).unwrap();
    }
}

/// Packages of npm's and crates in one project, each with the step of its own host.
#[test]
fn packages_of_npm_and_crates_in_one_project_each_have_their_step() {
    for order in [[&Npms as &'static dyn Tool, &INDEXED], [&INDEXED, &Npms]] {
        let world = World::new(&order);
        for tool in order {
            let mut all = Vec::new();
            for name in ["zebra", "quagga"] {
                let one = release(tool, named(name, "1.0.0"), "1");
                let hash = world.publish(tool, &one.package, &tool.pack(&one));
                let at = format!("{}/{name}", tool.top());
                world.install(tool, &at, &one);
                all.push((at, one, hash));
            }
            let all = all
                .iter()
                .map(|(at, one, hash)| (&at[..], &one.package, hash.clone()));
            world.lock(tool, tool.lock(), &all.collect::<Vec<_>>());
        }
        let told = world.run(&[], false);
        assert_eq!(told.report["result"], "verified", "{}", told.report);
        let vouched = json!({"npm": {"signed": 2}, "cargo": {"published": 2}});
        assert_eq!(told.report["vouched"], vouched);
        let first = "verified, packages: 2 cargo published, 2 npm signed: every file is the commit's or of one of these packages. ";
        assert!(summary(&told).starts_with(first), "{}", summary(&told));
        let told = world.run(&[], true);
        let vouched = json!({"npm": {"locked": 2}, "cargo": {"locked": 2}});
        assert_eq!(told.report["vouched"], vouched);
    }
}

/// Class: what npm signed otherwise, untold for one list of cargo's around it.
#[test]
fn a_list_of_cargos_around_a_package_of_npms_leaves_what_npm_says_of_it() {
    for order in [[&Npms as &'static dyn Tool, &INDEXED], [&INDEXED, &Npms]] {
        for planted in ["web/node_modules", "web", "web/node_modules/x"] {
            for tracked in [false, true] {
                let world = World::new(&order);
                let (tool, at) = (&Npms, "web/node_modules/zebra");
                let one = release(tool, named("zebra", "1.0.0"), "1");
                let hash = world.publish(tool, &one.package, &tool.pack(&one));
                world.lock(tool, tool.lock(), &[(at, &one.package, hash)]);
                world.install(tool, at, &one);
                world.write("web/x.js", &Body::File("1".into()));
                world.track("web/x.js");
                let list = format!("{planted}/.cargo-checksum.json");
                world.write(&list, &Body::File("{}".into()));
                if tracked {
                    world.track(&list);
                }
                let run = world.start(&[], "");
                let evil = release(tool, named("zebra", "1.0.0"), "signed");
                world.publish(tool, &evil.package, &tool.pack(&evil));
                let told = world.ask_signer(&world.rig.at("npm"), &run, "", None);
                let what = format!("{}, {planted}, {tracked}", order[0].name());
                assert_eq!(told.report["result"], "differs", "{what}\n{}", told.report);
                let contradicted = &told.report["vouched"]["npm"]["contradicted"];
                assert_eq!(contradicted, 1, "{what}");
            }
        }
    }
}

/// Crates, as the cases of two managers need them.
const OPEN: super::overlap::Open = super::overlap::Open {
    tool: &INDEXED,
    sums: ".cargo-checksum.json",
    archives: "cargo/registry/cache",
    host: CRATES_IO,
    line: |package, sum| line(package, sum, false),
};

#[test]
fn an_altered_crate_is_told_whatever_package_of_npms_is_put_in_it() {
    OPEN.an_altered_crate_is_told_whatever_package_is_put_in_it();
}

#[test]
fn a_crate_around_a_package_of_npms_is_held_against_crates_io() {
    OPEN.a_claim_that_can_be_asked_about_is_held_against_its_own_host();
}

// SPDX-License-Identifier: Apache-2.0
//! What a lockfile may not do, for every package manager whose lockfile gives a step, and what the answers say of one that does. Each case goes
//! the whole way: the project, its commit, the run and the comparison.

use super::*;
use crate::packages::npm::signatures::{REGISTRY, url_of};
use crate::packages::npm::tests::{FINDER, Npm, integrity, pnpm_lock};
use crate::packages::tests::crates::{OPEN, OPEN_HOSTED};
use crate::signed::{Answer, Network};

mod bounds;
mod obeyed;

/// What is done to a world with nothing in it but `src/x` and the archive of the good `zebra`.
type Make = fn(&World, &Sample);

/// What a case works with.
struct Sample {
    tool: &'static dyn Tool,
    good: Release,
    bytes: Vec<u8>,
    hash: String,
}

/// The answer with nobody asked.
struct Expect {
    /// Whether the member of the package says that a lockfile names it. So what stopped a case is known: the one who read the lockfile as the
    /// run started, or the comparison with the commit.
    named: bool,
    step: &'static str,
    result: &'static str,
    reasons: &'static [(&'static str, u64)],
}

struct Case {
    what: &'static str,
    /// The folder of the repository that is run.
    project: &'static str,
    make: Make,
    /// Makes a commit after the run, which is the one asked for.
    later: Option<Make>,
    is_bare: bool,
    want: Expect,
    /// The answer where a cache has each archive by its name, when that makes it another.
    by_name: Option<Expect>,
    /// The answer for the made-up `crates`, which looks no further than the nearest lockfile.
    of_crates: Option<Expect>,
    /// The answer for the made-up `commits`, whose packages have no version but the lockfile's.
    of_commits: Option<Expect>,
}

const OTHER: &str = "other-files";
const UNPROVEN: &str = "packages-unproven";

const LOCKED: Expect = Expect {
    named: true,
    step: "locked",
    result: "verified",
    reasons: &[],
};
/// The lockfile names it, and is itself a file that nothing vouches for.
const UNTRACKED: Expect = Expect {
    named: true,
    step: "none",
    result: "unconfirmed",
    reasons: &[(OTHER, 1), (UNPROVEN, 1)],
};
/// No lockfile names it, and nothing else is wrong.
const NOT_NAMED: Expect = Expect {
    named: false,
    step: "none",
    result: "unconfirmed",
    reasons: &[(UNPROVEN, 1)],
};

const PLAIN: Case = Case {
    what: "",
    project: "",
    make: |_, _| (),
    later: None,
    is_bare: false,
    want: LOCKED,
    by_name: None,
    of_crates: None,
    of_commits: None,
};

impl Sample {
    fn at(&self) -> String {
        format!("{}/zebra", self.tool.top())
    }

    /// The text of the lockfile that names the package at `at` with `hash`.
    fn text(&self, at: &str, hash: &str) -> String {
        self.tool
            .locked(&[(at, &self.good.package, hash.to_owned())])
    }

    /// The same, for the package where it is, and with its own hash.
    fn own(&self) -> String {
        self.text(&self.at(), &self.hash)
    }

    fn lock(&self) -> &'static str {
        self.tool.lock()
    }

    fn install(&self, w: &World, folder: &str) {
        w.install(self.tool, &join(folder, &self.at()), &self.good);
    }
}

fn write(w: &World, path: &str, text: &str) {
    w.write(path, &Body::File(text.to_owned()));
}

/// Writes it and commits it.
fn track(w: &World, path: &str, text: &str) {
    write(w, path, text);
    w.track(path);
}

/// The package in the folder `sub`, named by the lockfile above that one.
fn below(w: &World, s: &Sample) {
    s.install(w, "sub");
    track(w, s.lock(), &s.text(&format!("sub/{}", s.at()), &s.hash));
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            what: "as the commit has it",
            make: |w, s| {
                s.install(w, "");
                track(w, s.lock(), &s.own());
            },
            ..PLAIN
        },
        Case {
            what: "not tracked",
            make: |w, s| {
                s.install(w, "");
                write(w, s.lock(), &s.own());
            },
            want: UNTRACKED,
            ..PLAIN
        },
        Case {
            what: "changed after the commit, by a blank line",
            make: |w, s| {
                s.install(w, "");
                track(w, s.lock(), &s.own());
                write(w, s.lock(), &format!("{}\n", s.own()));
            },
            want: Expect {
                result: "differs",
                reasons: &[("tracked-differ", 1), (UNPROVEN, 1)],
                ..UNTRACKED
            },
            ..PLAIN
        },
        Case {
            what: "the commit has the same file at another path",
            make: |w, s| {
                s.install(w, "");
                track(w, &format!("src/{}", s.lock()), &s.own());
                write(w, s.lock(), &s.own());
            },
            want: UNTRACKED,
            ..PLAIN
        },
        Case {
            what: "moved from where the commit has it",
            make: |w, s| {
                s.install(w, "");
                let other = format!("src/{}", s.lock());
                track(w, &other, &s.own());
                w.remove(&other);
                write(w, s.lock(), &s.own());
            },
            want: Expect {
                result: "differs",
                reasons: &[("tracked-missing", 1), (OTHER, 1), (UNPROVEN, 1)],
                ..UNTRACKED
            },
            ..PLAIN
        },
        Case {
            // One that is not tracked is in the battery.
            what: "in the package, and tracked there",
            make: |w, s| {
                s.install(w, "");
                track(w, s.lock(), &s.tool.locked(&[]));
                track(w, &format!("{}/{}", s.at(), s.lock()), &s.own());
            },
            want: Expect {
                result: "differs",
                reasons: &[("folders-differ", 1), (UNPROVEN, 1)],
                ..NOT_NAMED
            },
            ..PLAIN
        },
        Case {
            what: "a nearer one does not have the package",
            make: |w, s| {
                below(w, s);
                track(w, &format!("sub/{}", s.lock()), &s.tool.locked(&[]));
            },
            want: NOT_NAMED,
            ..PLAIN
        },
        Case {
            what: "a nearer one cannot be read",
            make: |w, s| {
                below(w, s);
                track(w, &format!("sub/{}", s.lock()), "{");
            },
            want: NOT_NAMED,
            ..PLAIN
        },
        Case {
            what: "a nearer one is a folder",
            make: |w, s| {
                below(w, s);
                track(w, &format!("sub/{}/x", s.lock()), "1");
            },
            want: NOT_NAMED,
            ..PLAIN
        },
        Case {
            what: "a nearer one is a link to the one that has it",
            make: |w, s| {
                below(w, s);
                let near = format!("sub/{}", s.lock());
                w.write(&near, &Body::Link(format!("../{}", s.lock())));
                w.track(&near);
            },
            want: NOT_NAMED,
            ..PLAIN
        },
        Case {
            // The archive that was put there is at hand too, so by that lockfile the files are right.
            what: "a nearer one that is not the commit's asks for another archive",
            make: |w, s| {
                below(w, s);
                // Or all of the folder is one member.
                track(w, "sub/x", "1");
                let evil = release(s.tool, s.good.package.clone(), "evil");
                let hash = w.publish(s.tool, &evil.package, &s.tool.pack(&evil));
                w.install(s.tool, &format!("sub/{}", s.at()), &evil);
                write(w, &format!("sub/{}", s.lock()), &s.text(&s.at(), &hash));
            },
            // The one above says another thing of the package, so neither names it.
            want: Expect {
                named: false,
                ..UNTRACKED
            },
            of_crates: Some(UNTRACKED),
            ..PLAIN
        },
        Case {
            what: "a link to the right file",
            make: |w, s| {
                s.install(w, "");
                track(w, "real", &s.own());
                w.write(s.lock(), &Body::Link("real".to_owned()));
                w.track(s.lock());
            },
            want: NOT_NAMED,
            ..PLAIN
        },
        Case {
            what: "an entry with no hash",
            make: |w, s| {
                s.install(w, "");
                let [none, _] = s.tool.without_hash(&s.own(), &s.bytes);
                track(w, s.lock(), &none);
            },
            want: NOT_NAMED,
            ..PLAIN
        },
        Case {
            what: "a right hash of another kind",
            make: |w, s| {
                s.install(w, "");
                let [_, other] = s.tool.without_hash(&s.own(), &s.bytes);
                track(w, s.lock(), &other);
            },
            want: NOT_NAMED,
            ..PLAIN
        },
        Case {
            what: "the hash of another archive that the cache has",
            make: |w, s| {
                s.install(w, "");
                let other = release(s.tool, named("quagga", "1.0.0"), "1");
                let hash = w.publish(s.tool, &other.package, &s.tool.pack(&other));
                track(w, s.lock(), &s.text(&s.at(), &hash));
            },
            want: Expect {
                named: false,
                step: "contradicted",
                result: "differs",
                reasons: &[("packages-altered", 1)],
            },
            // The one there has another hash.
            by_name: Some(Expect {
                named: true,
                ..NOT_NAMED
            }),
            ..PLAIN
        },
        Case {
            // With both archives there it differs, which is in the battery.
            what: "the right hash, another version's files, and only their archive",
            make: |w, s| {
                let other = release(s.tool, named("zebra", "2.0.0"), "2");
                w.publish(s.tool, &other.package, &s.tool.pack(&other));
                w.install(s.tool, &s.at(), &other);
                track(w, s.lock(), &s.own());
                let place = s.tool.place(&s.good.package, &s.bytes);
                std::fs::remove_file(w.rig.at(s.tool.name()).join(place)).unwrap();
            },
            // npm's may still be asked about the version of the lockfile, and is told as that one, not compared.
            want: Expect {
                named: true,
                ..NOT_NAMED
            },
            by_name: Some(NOT_NAMED),
            of_commits: Some(Expect {
                named: true,
                ..NOT_NAMED
            }),
            ..PLAIN
        },
        Case {
            what: "deleted in the run, and the commit has it",
            make: |w, s| {
                s.install(w, "");
                track(w, s.lock(), &s.own());
                w.remove(s.lock());
            },
            want: Expect {
                result: "differs",
                reasons: &[("tracked-missing", 1), (UNPROVEN, 1)],
                ..NOT_NAMED
            },
            ..PLAIN
        },
        Case {
            what: "a commit asked for that has the same one",
            make: |w, s| {
                s.install(w, "");
                track(w, s.lock(), &s.own());
                write(w, "src/y", "1");
            },
            later: Some(|w, _| w.track("src/y")),
            ..PLAIN
        },
        Case {
            what: "a commit asked for that has another",
            make: |w, s| {
                s.install(w, "");
                track(w, s.lock(), &s.own());
            },
            later: Some(|w, s| track(w, s.lock(), &format!("{}\n", s.own()))),
            want: Expect {
                result: "differs",
                reasons: &[("tracked-differ", 1), (UNPROVEN, 1)],
                ..UNTRACKED
            },
            ..PLAIN
        },
        Case {
            what: "a commit asked for that has none",
            make: |w, s| {
                s.install(w, "");
                track(w, s.lock(), &s.own());
            },
            later: Some(|w, s| {
                git(&w.at(""), &["rm", "-q", s.lock()]);
                git(&w.at(""), &["commit", "-qm", "x"]);
            }),
            want: UNTRACKED,
            ..PLAIN
        },
        Case {
            what: "a commit asked for that has a link to the same text",
            make: |w, s| {
                s.install(w, "");
                write(w, "real", &s.own());
                track(w, s.lock(), &s.own());
            },
            later: Some(|w, s| {
                w.track("real");
                w.write(s.lock(), &Body::Link("real".to_owned()));
                w.track(s.lock());
            }),
            want: Expect {
                result: "differs",
                reasons: &[("tracked-differ", 1), (UNPROVEN, 1)],
                ..UNTRACKED
            },
            ..PLAIN
        },
        Case {
            // All it had is as the commit asked for has it, and still it asked for nothing.
            what: "a run with no commit",
            make: |w, s| {
                s.install(w, "");
                track(w, s.lock(), &s.own());
            },
            is_bare: true,
            want: Expect {
                named: true,
                ..NOT_NAMED
            },
            ..PLAIN
        },
        Case {
            what: "a folder of the repository, with a lockfile of its own",
            project: "sub",
            make: |w, s| {
                s.install(w, "sub");
                track(w, &format!("sub/{}", s.lock()), &s.own());
            },
            ..PLAIN
        },
        Case {
            what: "a folder of the repository, whose lockfile only the root has in the commit",
            project: "sub",
            make: |w, s| {
                s.install(w, "sub");
                track(w, "sub/x", "1");
                track(w, s.lock(), &s.own());
                write(w, &format!("sub/{}", s.lock()), &s.own());
            },
            want: UNTRACKED,
            ..PLAIN
        },
        Case {
            what: "a folder of the repository, with a lockfile above it alone",
            project: "sub",
            make: |w, s| {
                below(w, s);
                track(w, "sub/x", "1");
            },
            want: NOT_NAMED,
            ..PLAIN
        },
    ]
}

fn sample(world: &World, tool: &'static dyn Tool) -> Sample {
    let good = release(tool, named("zebra", "1.0.0"), "1");
    let bytes = tool.pack(&good);
    let hash = world.publish(tool, &good.package, &bytes);
    Sample {
        tool,
        good,
        bytes,
        hash,
    }
}

/// Class: a package called locked by a lockfile that is not the commit's, does not govern the package, or does not say which archive it is.
fn group(tool: &'static dyn Tool) {
    let all = cases();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(case) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    judge(tool, case);
                }
            });
        }
    });
}

fn judge(tool: &'static dyn Tool, case: &Case) {
    let world = World::new(&tools());
    let sample = sample(&world, tool);
    (case.make)(&world, &sample);
    let name = tool.name();
    // The word that this tool's lockfile gives.
    let word = tool.step(true).unwrap();
    let away = world.rig.at("git");
    if case.is_bare {
        std::fs::rename(world.at(".git"), &away).unwrap();
    }
    let id = world.start(&[], case.project);
    if case.is_bare {
        std::fs::rename(&away, world.at(".git")).unwrap();
    }
    if let Some(later) = case.later {
        later(&world, &sample);
    }
    let rev = (case.is_bare || case.later.is_some()).then_some("HEAD");
    let own = case
        .of_crates
        .as_ref()
        .filter(|_| matches!(name, "crates" | "commits"));
    let by_name = case.by_name.as_ref().filter(|_| name != "npm");
    let of_commits = case.of_commits.as_ref().filter(|_| name == "commits");
    let want = of_commits.or(own).or(by_name).unwrap_or(&case.want);
    let is_locked = want.step == "locked";
    let step = if is_locked { word } else { want.step };

    let told = world.ask(&id, case.project, rev, None);
    let what = format!(
        "{name}, {}\n{}\n{}",
        case.what, told.report, told.line["sets"]
    );
    let is_named = told.line["sets"].to_string().contains(";lock=");
    assert_eq!(is_named, want.named, "{what}");
    assert_eq!(told.report["result"], want.result, "{what}");
    assert_eq!(told.report["vouched"], json!({name: {step: 1}}), "{what}");
    let reasons = told.report["reasons"].as_array().unwrap().iter();
    let reasons = reasons.map(|one| (one["why"].as_str().unwrap(), one["count"].as_u64().unwrap()));
    assert_eq!(reasons.collect::<Vec<_>>(), want.reasons, "{what}");
    assert_eq!(told.report["outsideLockfile"], json!({}), "{what}");
    let summary = told.report["summary"].as_str().unwrap();
    assert_eq!(summary.contains(word), is_locked, "{what}");
    if rev.is_none() {
        told.check_status(&what);
    }

    // Whoever signs what the cache has vouches for the package, never for the lockfile.
    let told = world.ask_signer(&world.rig.at("npm"), &id, case.project, rev);
    let what = format!("{name}, {}, asked\n{}", case.what, told.report);
    let vouched = &told.report["vouched"][name];
    let is_signed = vouched["signed"] == 1;
    assert_eq!(vouched[word] == 1, is_locked && name != "npm", "{what}");
    assert!(is_signed || !is_locked || name != "npm", "{what}");
    let outside = match is_signed && !is_locked {
        true => json!({"npm": 1}),
        false => json!({}),
    };
    assert_eq!(told.report["outsideLockfile"], outside, "{what}");
}

#[test]
fn no_lockfile_of_npms_gives_a_step_but_the_commits() {
    group(&Npms);
}

#[test]
fn no_lockfile_of_cargos_gives_a_step_but_the_commits() {
    group(&CARGOS);
}

#[test]
fn no_lockfile_of_an_adapter_shaped_as_cargos_gives_a_step_but_the_commits() {
    group(&CRATES);
}

#[test]
fn no_lockfile_of_an_adapter_shaped_as_swiftpms_gives_a_step_but_the_commits() {
    group(&COMMITS);
}

/// All that is said before the count of the commit's files: the result with its reasons, and the steps.
fn first(told: &Told) -> &str {
    let summary = told.report["summary"].as_str().unwrap();
    summary
        .split_once(" Tracked files with the commit's content: ")
        .unwrap()
        .0
}

/// Installs a package of this name below the folder of `tool`, whose lockfile has all of `names`.
fn installed(world: &World, tool: &dyn Tool, names: &[&str]) {
    let all: Vec<_> = names
        .iter()
        .map(|name| {
            let one = release(tool, named(name, "1.0.0"), "1");
            let hash = world.publish(tool, &one.package, &tool.pack(&one));
            let at = format!("{}/{name}", tool.top());
            world.install(tool, &at, &one);
            (at, one, hash)
        })
        .collect();
    let each = all
        .iter()
        .map(|(at, one, hash)| (&at[..], &one.package, hash.clone()));
    world.lock(tool, tool.lock(), &each.collect::<Vec<_>>());
}

/// Leaves in npm's cache of `world` the word on `package` of a registry that signs what the cache at `signer` has.
fn keep_word(world: &World, signer: &Path, package: &Package) {
    let url = Npms
        .adapter()
        .host()
        .unwrap()
        .word_at(&files(&[]), package)
        .url();
    let answer = crate::signed::tests::honest(signer)(&[url.unwrap()]).remove(0);
    let Answer::Text(text) = answer else {
        panic!("it has no archive of {package}")
    };
    let word: Value = serde_json::from_str(&text).unwrap();
    let all = json!({"name": package.name, "versions": {package.version.clone(): word}});
    let at = format!("{REGISTRY}/{}", package.name);
    Npm::new(&world.rig).cache(&at, all.to_string().as_bytes());
}

const WHOSE: &str = "every file is the commit's or of one of these packages.";

/// Class: a first line that says more than was proved, or leaves out what was not asked.
#[test]
fn the_first_sentence_of_a_real_run_has_every_step_and_what_was_not_asked() {
    let world = World::new(&tools());
    installed(&world, &Npms, &["zebra", "quagga"]);
    let npm = world.rig.at("npm");

    // Of two, npm's cache has the signed word on one.
    keep_word(&world, &npm, &named("zebra", "1.0.0"));
    let told = world.run(&[], true);
    let mixed = "verified, packages: 1 npm signed, 1 npm locked, their signatures not asked";
    assert_eq!(first(&told), format!("{mixed}: {WHOSE}"));
    let vouched = json!({"npm": {"signed": 1, "locked": 1}});
    assert_eq!(told.report["vouched"], vouched);
    assert_eq!(told.report["outsideLockfile"], json!({}));
    told.check_status("mixed");

    // Asked about the other, the registry does not answer.
    let silent = Network {
        ask: &|urls| {
            assert_eq!(urls.len(), 1, "one is signed already");
            vec![Answer::Unreachable]
        },
        fetch: &|_| None,
    };
    let told = world.run_over(&[], Some(silent));
    assert_eq!(
        first(&told),
        format!(
            "verified, packages: 1 npm signed, 1 npm locked, their host gave no answer: {WHOSE}"
        )
    );
    // It has none of that name.
    let none = Network {
        ask: &|urls| urls.iter().map(|_| Answer::None).collect(),
        fetch: &|_| None,
    };
    let told = world.run_over(&[], Some(none));
    assert_eq!(
        first(&told),
        "unconfirmed: nothing differs, and 1 npm package has no proof of being the published one. Packages: 1 npm signed."
    );

    // Another manager, with no host of its own.
    installed(&world, &CRATES, &["zebra"]);
    let told = world.run(&[], true);
    let both = "verified, packages: 1 crates locked, no host may be asked about them, \
        1 npm signed, 1 npm locked, their signatures not asked";
    assert_eq!(first(&told), format!("{both}: {WHOSE}"));
    told.check_status("two managers");

    // What is let through is named after the packages.
    write(&world, "node_modules/zebra/lib/.DS_Store", FINDER);
    write(&world, "node_modules/.package-lock.json", "any");
    let told = world.run(&[], true);
    let except = "except 2 files not checked, .package-lock.json in \"node_modules\", zebra@1.0.0 + .DS_Store";
    assert_eq!(
        first(&told),
        format!("{both}, {except}: every other file is the commit's or of one of these packages.")
    );

    // The reasons first, and then the same steps.
    let steps = both.strip_prefix("verified, packages: ").unwrap();
    write(&world, "stork", "1");
    let told = world.run(&[], true);
    assert_eq!(
        first(&told),
        format!(
            "unconfirmed: nothing differs, and 1 path is neither the commit's nor a package's, in \"stork\". Packages: {steps}."
        )
    );
    write(&world, "node_modules/quagga/lib/okapi", "evil");
    write(&world, "src/x", "evil");
    let told = world.run(&[], true);
    assert_eq!(
        first(&told),
        "differs: 1 tracked file differs; 1 npm package was altered; 1 path is neither the commit's nor a package's, in \"stork\". \
         Packages: 1 crates locked, no host may be asked about them, 1 npm signed."
    );
}

/// What is said of a package whose manager has nobody to ask, and of one whose host signs nothing.
#[test]
fn a_package_with_no_host_is_locked_and_one_its_host_has_no_word_on_is_not() {
    let (world, _) = clean(&OPEN, &[&OPEN]);
    for offline in [true, false] {
        let told = world.run(&[], offline);
        told.check("no host", &OPEN, Want::Clean(1));
        // Nobody is said not to have been asked, since there is nobody.
        assert_eq!(
            first(&told),
            format!("verified, packages: 1 crates locked: {WHOSE}")
        );
        let unproven = &told.report["signatures"]["crates"]["unproven"];
        assert_eq!(unproven, &json!({"no-host": 1}));
        assert_eq!(told.report.get("offlineBecause"), None);
    }

    let (world, _) = clean(&OPEN_HOSTED, &[&OPEN_HOSTED]);
    let told = world.run(&[], true);
    told.check("not asked", &OPEN_HOSTED, Want::Clean(1));
    assert_eq!(
        first(&told),
        format!("verified, packages: 1 crates locked, their host not asked: {WHOSE}")
    );
    let answer = |text: Option<&'static str>| {
        let network = Network {
            ask: &move |urls| {
                let one = |_| text.map_or(Answer::None, |text| Answer::Text(text.to_owned()));
                urls.iter().map(one).collect()
            },
            fetch: &|_| None,
        };
        world.run_over(&[], Some(network))
    };
    for text in [None, Some("zebra 1.0.0")] {
        let told = answer(text);
        assert_eq!(told.report["result"], "unconfirmed", "{}", told.report);
        assert_eq!(told.report["vouched"], json!({"crates": {"none": 1}}));
        let unproven = &told.report["signatures"]["crates"]["unproven"];
        assert_eq!(unproven, &json!({"no-version": 1}));
        assert_eq!(
            first(&told),
            "unconfirmed: nothing differs, and 1 crates package has no proof of being the published one."
        );
    }
}

/// How a package is asked for by a lockfile of npm's, and by one of pnpm's: its folder, the path of the lockfile, and what that says.
fn asked_for(world: &World, is_pnpm: bool, one: &Release, bytes: &[u8]) {
    let hash = world.publish(&Npms, &one.package, bytes);
    let zebra = &one.package;
    if !is_pnpm {
        let at = "node_modules/zebra";
        world.install(&Npms, at, one);
        world.lock(&Npms, "package-lock.json", &[(at, zebra, hash)]);
        return;
    }
    world.install(
        &Npms,
        &format!("node_modules/.pnpm/{zebra}/node_modules/zebra"),
        one,
    );
    let registries = "registries:\n  default: https://registry.npmjs.org/\n";
    write(world, "node_modules/.modules.yaml", registries);
    let text = pnpm_lock(&[(&zebra.to_string(), &hash)]);
    track(world, "pnpm-lock.yaml", &text);
}

/// Class: a contradiction hidden by an answer that nobody was asked for. npm signed one archive, and the lockfile, the commit, the cache and the
/// installed files all have another. For each lockfile that npm's packages have.
#[test]
fn an_answer_with_nobody_asked_never_hides_that_npm_signed_another_archive() {
    let zebra = named("zebra", "1.0.0");
    // The registry that signed has a cache of its own.
    let elsewhere = Rig::bare();
    let published = Npms.pack(&release(&Npms, zebra.clone(), "good"));
    Npm::new(&elsewhere).cache(&url_of(&zebra), &published);
    let signer = elsewhere.at("npm");
    let evil = release(&Npms, zebra.clone(), "evil");
    assert_ne!(integrity(&published), integrity(&Npms.pack(&evil)));
    let contradicted = json!({"npm": {"contradicted": 1}});
    let locked = json!({"npm": {"locked": 1}});
    for is_pnpm in [false, true] {
        for offline_first in [false, true] {
            let what = format!("pnpm: {is_pnpm}, offline first: {offline_first}");
            let world = World::new(&[&Npms]);
            asked_for(&world, is_pnpm, &evil, &Npms.pack(&evil));
            let id = world.start(&[], "");
            let ask = |offline: bool| {
                let told = match offline {
                    true => world.ask(&id, "", None, None),
                    false => world.ask_signer(&signer, &id, "", None),
                };
                let what = format!("{what}\n{}", told.report);
                let summary = told.report["summary"].as_str().unwrap();
                if offline {
                    assert_eq!(told.report["result"], "verified", "{what}");
                    assert_eq!(told.report["vouched"], locked, "{what}");
                    assert!(!summary.contains(" signed"), "{what}");
                    let start = "verified, packages: 1 npm locked, their signatures not asked";
                    assert!(summary.starts_with(start), "{what}");
                } else {
                    assert_eq!(told.report["result"], "differs", "{what}");
                    assert_eq!(told.report["vouched"], contradicted, "{what}");
                    assert_eq!(
                        first(&told),
                        "differs: 1 npm package is not the one npm signed."
                    );
                }
                assert_eq!(told.report["outsideLockfile"], json!({}), "{what}");
                told
            };
            let mut asked = 0;
            for offline in [offline_first, !offline_first, true] {
                let told = ask(offline);
                asked += u64::from(!offline);
                let shown = &told.status["recent"][0]["verification"];
                let (result, vouched) = match asked {
                    0 => ("verified", &locked),
                    _ => ("differs", &contradicted),
                };
                assert_eq!(shown["result"], result, "{what}: {shown}");
                assert_eq!(&shown["vouched"], vouched, "{what}: {shown}");
            }
            let kept = world.rig.at("data/journal/verifications.jsonl");
            let kept = std::fs::read_to_string(kept).unwrap();
            let kept = kept.lines().map(|line| {
                let line: Value = serde_json::from_str(line).unwrap();
                line["result"].as_str().unwrap().to_owned()
            });
            let mut want = vec!["differs", "verified", "verified"];
            if offline_first {
                want.swap(0, 1);
            }
            assert_eq!(kept.collect::<Vec<_>>(), want, "{what}");

            // The signed word is in npm's own cache, so nobody has to be asked.
            keep_word(&world, &signer, &zebra);
            let told = world.run(&[], true);
            assert_eq!(told.report["result"], "differs", "{what}");
            assert_eq!(told.report["vouched"], contradicted, "{what}");
        }
    }
}

/// Class: a lockfile that says something else to who reads it a line at a time. The author of a package writes why it is deprecated, and pnpm puts
/// that text into the lockfile, on lines of its own where it has several.
#[test]
fn a_text_in_pnpms_lockfile_names_no_package() {
    let world = World::new(&[&Npms]);
    let zebra = release(&Npms, named("zebra", "1.0.0"), "evil");
    let bytes = Npms.pack(&zebra);
    asked_for(&world, true, &zebra, &bytes);
    let hash = integrity(&bytes);
    // What the project asks for is another package, whose author wrote the rest. All else in the lockfile speaks for zebra.
    let own = pnpm_lock(&[("quagga@1.0.0", &integrity(b"quagga"))]);
    let more = format!(
        "    deprecated: |-\n      Use another.\n      zebra@1.0.0:\n      resolution: {{integrity: {hash}}}\n\nsnapshots:"
    );
    let text = own.replace("\nsnapshots:", &more) + "\n  zebra@1.0.0: {}\n";
    track(&world, "pnpm-lock.yaml", &text);
    let told = world.run(&[], true);
    assert_eq!(told.report["vouched"], json!({"npm": {"none": 1}}));
    assert_eq!(told.report["result"], "unconfirmed", "{}", told.report);
}

/// Class: the same of npm's lockfile. npm takes the last of two values with one name, as `JSON.parse` does.
#[test]
fn the_packages_of_npms_lockfile_are_those_npm_reads() {
    let world = World::new(&[&Npms]);
    let sample = sample(&world, &Npms);
    sample.install(&world, "");
    let own: Value = serde_json::from_str(&sample.own()).unwrap();
    let packages = &own["packages"];
    let of = |text: String| {
        track(&world, "package-lock.json", &text);
        world.run(&[], true).report["vouched"].clone()
    };
    let none = json!({"npm": {"none": 1}});
    assert_eq!(
        of(format!("{{\"packages\":{packages}}}")),
        json!({"npm": {"locked": 1}})
    );
    // One with two says nothing, also where npm would read the same.
    for (first, last) in [
        (json!({}), packages.clone()),
        (packages.clone(), json!({})),
        (packages.clone(), packages.clone()),
    ] {
        let text = format!("{{\"packages\":{first},\"packages\":{last}}}");
        assert_eq!(of(text), none);
    }
}

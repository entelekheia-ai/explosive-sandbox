// SPDX-License-Identifier: Apache-2.0
//! Class: a lockfile that governs packages and that a bound leaves unread, told as one that names nothing. What it says against them is then not known, and
//! with all of it in the commit the run would be `verified`. The project writes the files that take up the bound.

use super::obeyed::{kept, pnpms};
use super::*;
use crate::state::{Incomplete, VerifyResult};
use crate::verify::has_run_commit;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Who {
    Npm,
    Pnpm,
    Cargo,
}

use Who::*;

/// More than is read of all the lockfiles of a manager.
const TOO_LARGE: usize = (32 << 20) + 1;

impl Who {
    fn tool(self) -> &'static dyn Tool {
        match self {
            Npm | Pnpm => &Npms,
            Cargo => &CARGOS,
        }
    }

    fn lock(self) -> &'static str {
        match self {
            Npm => "package-lock.json",
            Pnpm => "pnpm-lock.yaml",
            Cargo => "Cargo.lock",
        }
    }

    /// A project in `folder` with a good `zebra` that its lockfile names, and the path of that one.
    fn project(self, folder: &str) -> (World, String) {
        let world = World::new(&[&Npms, &CARGOS]);
        let s = sample(&world, self.tool());
        let at = match self {
            Npm => "node_modules/zebra",
            Pnpm => "node_modules/.pnpm/zebra@1.0.0/node_modules/zebra",
            Cargo => "vendor/zebra",
        };
        let text = match self {
            Pnpm => {
                kept(&world, &s, folder, "zebra@1.0.0");
                pnpms(&s, &s.hash)
            }
            _ => {
                world.install(s.tool, &join(folder, at), &s.good);
                s.text(at, &s.hash)
            }
        };
        write(&world, &join(folder, self.lock()), &text);
        (world, join(folder, at))
    }

    /// Writes a lockfile that names nothing in `folder`, of `size` bytes at least.
    fn empty(self, world: &World, folder: &str, size: usize) {
        let (text, fill) = match self {
            Npm => ("{\"packages\":{}}", " "),
            Pnpm => ("lockfileVersion: '9.0'\n", "\n"),
            Cargo => ("version = 4\n", "\n"),
        };
        let text = format!("{text}{}", fill.repeat(size));
        write(world, &join(folder, self.lock()), &text);
    }

    /// The same, with a package that it governs.
    fn decoy(self, world: &World, folder: &str, size: usize) {
        self.empty(world, folder, size);
        let path = match self {
            Npm | Pnpm => "node_modules/x/package.json",
            Cargo => "v/x/.cargo-checksum.json",
        };
        write(world, &join(folder, path), "{}");
    }
}

type Fill = fn(&World, Who);

/// The run goes on, and nothing is said of what it started from.
#[test]
fn a_lockfile_left_unread_above_packages_leaves_a_run_no_answer() {
    let cases: [(&str, Fill); 4] = [
        ("one more, that takes all the bytes", |w, who| {
            who.decoy(w, "aa", (32 << 20) - 64);
        }),
        ("64 more", |w, who| {
            (0..64).for_each(|n| who.decoy(w, &format!("a{n:03}"), 0));
        }),
        ("too large by itself", |w, who| {
            let path = join("rust/in", who.lock());
            let text = std::fs::read_to_string(w.at(&path)).unwrap();
            let fill = if who == Npm { " " } else { "\n" };
            write(w, &path, &format!("{text}{}", fill.repeat(TOO_LARGE)));
        }),
        ("an outer one", |w, who| who.empty(w, "", TOO_LARGE)),
    ];
    let mut answered = Vec::new();
    for who in [Npm, Pnpm, Cargo] {
        for (what, fill) in cases {
            let what = format!("{who:?}, {what}");
            let (world, at) = who.project("rust/in");
            write(&world, &format!("{at}/lib/okapi"), "evil");
            fill(&world, who);
            world.track(".");
            let (none, p, work) = (BTreeMap::new(), world.at(""), world.rig.at("w"));
            let stage = Held::create_masked(&work, "r", Some(&p), &none, None, &[]).unwrap();
            // The bound is the count of what is read, and a slow machine would reach that of the time first: `OutOfTime`.
            let hour = std::time::Duration::from_secs(3600);
            let gap = stage.hash_within(&world.managers, &|| false, hour).gap;
            if gap != Some(Incomplete::TooMany) {
                answered.push(format!("{what}: {gap:?}"));
                continue;
            }
            assert!(stage.members(("folder", "x"), &|| false).is_none());
            let id = record(&world.rig, stage.provenance().unwrap());
            let data = world.rig.at("data");
            let with = With {
                managers: &world.managers,
                network: Err(Offline::Requested),
                stop: &|| false,
            };
            let compared = verify(&data, &id, &p, None, with);
            let why = format!("{:?}", compared.0.as_ref().unwrap_err());
            let says = "no list of files was kept for the run: ";
            assert!(
                why.contains(says) && why.contains("not read whole"),
                "{why}"
            );
            // What a declaration would rest on: the kept answer, that has to be `verified`, and the commit of the run.
            let kept = compared.1.unwrap();
            assert_eq!(kept.result, VerifyResult::None, "{what}");
            let entry = crate::journal::find(&data, &id).unwrap().unwrap();
            assert!(has_run_commit(&entry, &p).is_err(), "{what}");
            let status = crate::status::read(&data, 1).unwrap();
            let status = serde_json::to_value(status).unwrap();
            let shown = &status["recent"][0];
            assert_eq!(shown["verification"]["result"], "none", "{what}\n{shown}");
            let run = &shown["envelope"]["data"];
            assert_eq!(run["files"]["incomplete"], "too-many", "{what}\n{shown}");
            assert_eq!(run.get("packages"), None, "{what}");
            assert_eq!(run["verdict"]["verdict"], "ok", "{what}");
        }
    }
    assert!(answered.is_empty(), "{answered:#?}");
}

/// A repository has lockfiles among its examples, more than are read, and the largest first: they govern no package.
#[test]
fn lockfiles_that_govern_no_package_take_nothing_from_the_one_that_does() {
    for who in [Npm, Pnpm, Cargo] {
        let (world, at) = who.project("zz/deep");
        for n in 0..200 {
            let size = if n == 0 { TOO_LARGE } else { 0 };
            who.empty(&world, &format!("a/f{n:03}"), size);
        }
        // Or the packages are one path that is not the commit's.
        write(&world, "zz/deep/x", "1");
        let lock = join("zz/deep", who.lock());
        for path in ["a", "zz/deep/x", &lock] {
            world.track(path);
        }
        let told = world.run(&[], true);
        assert_eq!(
            told.report["result"], "verified",
            "{who:?}\n{}",
            told.report
        );
        let vouched = json!({who.tool().name(): {"locked": 1}});
        assert_eq!(told.report["vouched"], vouched, "{who:?}");
        write(&world, &format!("{at}/lib/okapi"), "evil");
        world.track(".");
        let told = world.run(&[], true);
        assert_eq!(told.report["result"], "differs", "{who:?}\n{}", told.report);
    }
}

/// Class: an altered package that is not told since the lockfile has its name in other letters. A disk that ignores case has the two for one, and the tool
/// opens it.
#[test]
fn a_lockfile_with_its_name_in_other_letters_is_still_what_a_package_is_compared_by() {
    let mut untold = Vec::new();
    for (who, other) in [
        (Npm, "Package-Lock.json"),
        (Pnpm, "PNPM-lock.yaml"),
        (Cargo, "cargo.lock"),
    ] {
        let (world, at) = who.project("in");
        let from = world.at("in").join(who.lock());
        std::fs::rename(&from, world.at("renamed")).unwrap();
        std::fs::rename(world.at("renamed"), world.at("in").join(other)).unwrap();
        write(&world, "in/x", "1");
        world.track("in/x");
        world.track(&format!("in/{other}"));
        let told = world.run(&[], true);
        let step = &told.report["vouched"][who.tool().name()];
        // What npm's and pnpm's adapter takes for no word of theirs stays so.
        let want = if who == Cargo { "locked" } else { "none" };
        if step != &json!({want: 1}) {
            untold.push(format!("{who:?}: {step}"));
        }
        let sets = told.line["sets"].to_string();
        assert!(who != Cargo || !step["locked"].is_u64() || sets.contains(";lock=in/cargo.lock"));
        write(&world, &format!("{at}/lib/okapi"), "evil");
        world.track(".");
        let told = world.run(&[], true);
        if told.report["result"] != "differs" {
            untold.push(format!("{who:?}: {}", told.report["summary"]));
        }
    }
    assert!(untold.is_empty(), "{untold:#?}");
}

/// Class: a name told to npm on the word of a lockfile that no tool goes by. Its name in other letters makes it one to compare by, and no more.
#[test]
fn a_lockfile_with_its_name_in_other_letters_gives_nobody_leave_to_ask() {
    for (name, is_asked) in [("package-lock.json", true), ("Package-Lock.json", false)] {
        for nearer in [false, true] {
            let world = World::new(&[&Npms]);
            let at = "web/node_modules/zebra";
            let one = release(&Npms, named("zebra", "1.0.0"), "1");
            let hash = Npms.hash(&Npms.pack(&one));
            write(&world, name, &Npms.locked(&[(at, &one.package, hash)]));
            if nearer {
                write(&world, "web/package-lock.json", &Npms.locked(&[]));
            }
            write(&world, "web/x.js", "1");
            world.track(".");
            world.install(&Npms, at, &one);
            let asked = std::sync::Mutex::new(0);
            let ask = |urls: &[crate::packages::address::Url]| {
                *asked.lock().unwrap() += urls.len();
                urls.iter().map(|_| crate::signed::Answer::None).collect()
            };
            let network = crate::signed::Network {
                ask: &ask,
                fetch: &|_| None,
            };
            let told = world.run_over(&[], Some(network));
            assert_ne!(told.report["result"], "verified", "{name} {nearer}");
            let want = usize::from(is_asked && !nearer);
            assert_eq!(*asked.lock().unwrap(), want, "{name} {nearer}");
        }
    }
}

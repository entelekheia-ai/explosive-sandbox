// SPDX-License-Identifier: Apache-2.0
//! What of a project is left out of its stage: exactly the folders that are meant, and nothing at all wherever something is not sure.

use std::os::unix::fs::{PermissionsExt, symlink};

use serde_json::json;

use super::commits::COMMITS;
use super::*;
use crate::packages::left_out::{ALSO, BOUNDS, Bounds, found};

/// Has [`left_out`] ask the adapter shaped as SwiftPM's too, for the stages this thread makes until it is dropped.
pub(crate) struct AsksCommits(());

impl AsksCommits {
    pub(crate) fn new() -> AsksCommits {
        ALSO.set(Some(&COMMITS));
        AsksCommits(())
    }
}

impl Drop for AsksCommits {
    fn drop(&mut self) {
        ALSO.set(None);
    }
}

/// A lockfile that has these folders of `checkouts` as packages.
pub(crate) fn pins(names: &[&str]) -> String {
    let pin = |name: &&str| {
        json!({
            "identity": "x", "version": "1.0.0", "revision": "1".repeat(40),
            "location": format!("https://git.example/{name}"),
        })
    };
    json!({"pins": names.iter().map(pin).collect::<Vec<_>>()}).to_string()
}

/// The paths that are left out of the project of `rig`, within `bounds`; `None` when nothing is for a doubt about the whole of it.
fn within(rig: &Rig, bounds: Bounds) -> Option<Vec<String>> {
    let masks = found(
        &crate::dirs::open_dir(&rig.at("p")).unwrap(),
        &[&NPM, &COMMITS],
        bounds,
    )?;
    Some(folders_of(masks))
}

fn folders_of(masks: Vec<Mask>) -> Vec<String> {
    let mut all: Vec<_> = masks.into_iter().flat_map(|mask| mask.folders).collect();
    all.sort_unstable();
    all
}

fn paths(rig: &Rig) -> Vec<String> {
    within(rig, BOUNDS).expect("it is read whole")
}

/// A project with two clones as SwiftPM leaves them, `a` and `b`, in the folder `at`, which ends in a slash or is empty.
fn project(at: &str) -> Rig {
    let rig = Rig::bare();
    let lock = pins(&["a", "b"]);
    let files = [
        ("resolved", &lock[..]),
        ("checkouts/a/x", "1"),
        ("checkouts/a/.git/config", "1"),
        ("checkouts/a/lib/.git/config", "1"),
        ("checkouts/b/x", "1"),
        ("checkouts/b/.git/config", "1"),
        ("repositories/a-1/config", "1"),
        ("src/x", "1"),
    ];
    for (path, text) in files {
        rig.write(&[(&format!("{at}{path}"), text)]);
    }
    rig
}

const ALL: [&str; 3] = ["checkouts/a/.git", "checkouts/b/.git", "repositories"];

/// Class: a path more than what is not needed.
#[test]
fn only_the_exact_folders_that_go_with_a_package_are_left_out() {
    assert_eq!(paths(&project("")), ALL);
    let deeper = ALL.map(|path| format!("in/there/{path}"));
    assert_eq!(paths(&project("in/there/")), deeper);

    // One glob takes the `.git` of every clone, so with one that the lockfile does not have, or has with no commit, none goes.
    let half = pins(&["a", "b"]).replacen(&"1".repeat(40), "main", 1);
    for (lock, left, without_a) in [
        (pins(&["b"]), &ALL[2..], &ALL[1..]),
        (half, &ALL[2..], &ALL[1..]),
        (pins(&["c"]), &[], &[]),
        (pins(&[]), &[], &[]),
    ] {
        let rig = project("");
        rig.write(&[("resolved", &lock)]);
        assert_eq!(paths(&rig), left, "{lock}");
        std::fs::remove_dir_all(rig.at("p/checkouts/a/.git")).unwrap();
        assert_eq!(paths(&rig), without_a, "{lock}");
    }
}

/// Class: something that nobody looked at gone with what is not needed, since one glob takes it too. Then the glob takes nothing.
#[test]
fn what_a_glob_takes_that_is_not_meant_keeps_all_of_it() {
    let pipe = |rig: &Rig, path: &str| {
        let path = rig.at("p").join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let made = std::process::Command::new("mkfifo").arg(path).status();
        assert!(made.unwrap().success());
    };
    for (what, path) in [
        ("a clone that nothing names", "checkouts/more/.git/config"),
        ("one with a hidden name", "checkouts/.more/.git/config"),
        ("one with other letters", "checkouts/more/.GIT/config"),
        ("a file", "checkouts/more/.git"),
        ("one in one", "checkouts/.git/.git/config"),
    ] {
        let rig = project("");
        rig.write(&[(path, "1")]);
        assert_eq!(paths(&rig), ALL[2..], "{what}");
    }
    let rig = project("");
    pipe(&rig, "checkouts/more/.git");
    assert_eq!(paths(&rig), ALL[2..], "a pipe");
    let rig = project("");
    symlink("x", rig.at("p/checkouts/.git")).unwrap();
    std::fs::create_dir(rig.at("p/checkouts/more")).unwrap();
    symlink("x", rig.at("p/checkouts/more/.git")).unwrap();
    assert_eq!(paths(&rig), ALL[2..], "a link");
    // What the glob does not take changes nothing.
    let rig = project("");
    rig.write(&[
        ("checkouts/more/x", "1"),
        ("checkouts/.git/config", "1"),
        ("checkouts/more/lib/.git/config", "1"),
        ("more/checkouts/a/.git/config", "1"),
    ]);
    pipe(&rig, "checkouts/more/git");
    assert_eq!(paths(&rig), ALL);
}

/// Class: something left out of a project that has nothing of the kind, or a run with no project.
#[test]
fn nothing_is_left_out_of_a_project_with_nothing_of_the_kind() {
    let _asks = AsksCommits::new();
    assert!(left_out(None).is_empty());
    let rig = Rig::new(&[
        ("node_modules/a/package.json", "{}"),
        ("node_modules/a/.git/config", "1"),
        ("vendor/b/.git/config", "1"),
        ("repositories/x", "1"),
        ("resolved", &pins(&["a", "b"])),
    ]);
    assert_eq!(
        left_out(Some(&crate::dirs::open_dir(&rig.at("p")).unwrap())),
        []
    );
    assert_eq!(paths(&Rig::bare()), [""; 0]);
}

/// Class: a rule of a package manager that no project of the others is to feel. No adapter that is there now names anything.
#[test]
fn an_adapter_names_nothing_unless_it_says_so() {
    let rig = project("");
    assert_eq!(
        left_out(Some(&crate::dirs::open_dir(&rig.at("p")).unwrap())),
        []
    );
    let _asks = AsksCommits::new();
    assert_eq!(
        left_out(Some(&crate::dirs::open_dir(&rig.at("p")).unwrap())).len(),
        2
    );
}

/// Class: the word of an adapter taken as it is. What it names is looked at again: a folder that is there, at a place that it has for one.
#[test]
fn what_an_adapter_names_is_looked_at_again() {
    let rig = Rig::new(&[("top/a/x", "1"), ("top/file", "1"), ("src/x", "1")]);
    let made: &'static Made = Box::leak(Box::new(Made {
        unneeded: vec![
            "top/a", "top/a/", "top/file", "top/none", "top", "src", "", ".git", "../p", "/",
        ],
        ..Made::new("made", &["top"], &[])
    }));
    let left = found(
        &crate::dirs::open_dir(&rig.at("p")).unwrap(),
        &[made],
        BOUNDS,
    );
    assert_eq!(folders_of(left.unwrap()), ["top/a"]);
}

/// Class: a link followed out of the project, or taken for the folder it is in the place of.
#[test]
fn a_link_in_a_place_is_neither_followed_nor_left_out() {
    let away = |rig: &Rig, path: &str| {
        let _ = std::fs::create_dir(rig.at("away"));
        let to = rig.at("away").join(path.replace('/', "-"));
        std::fs::rename(rig.at("p").join(path), &to).unwrap();
        symlink(to, rig.at("p").join(path)).unwrap();
    };
    for (path, left) in [
        ("checkouts", &[][..]),
        ("checkouts/a", &ALL[1..]),
        ("checkouts/a/.git", &ALL[2..]),
        ("repositories", &ALL[..2]),
        ("resolved", &[]),
    ] {
        let rig = project("");
        away(&rig, path);
        assert_eq!(paths(&rig), left, "{path}");
    }
    // A file is no folder either.
    let rig = project("");
    std::fs::remove_dir_all(rig.at("p/checkouts/a/.git")).unwrap();
    std::fs::remove_dir_all(rig.at("p/repositories")).unwrap();
    rig.write(&[("checkouts/a/.git", "gitdir: /x\n"), ("repositories", "x")]);
    assert_eq!(paths(&rig), [""; 0]);
}

/// Class: a name that is read as a pattern, and takes another folder with it or not its own.
#[test]
fn a_name_that_reads_as_a_pattern_is_that_name_alone() {
    let _asks = AsksCommits::new();
    let names = ["a[bc]", "a*", "a?", "[!x]", "a]", "**"];
    let rig = Rig::bare();
    let others = ["ab", "abc", "a", "ax", "y"];
    for (names, clone) in [(&names[..], "c"), (&others, "none")] {
        for name in names {
            // The name of a clone can read as a pattern too.
            rig.write(&[
                (&format!("{name}/resolved"), &pins(&["c", name])),
                (&format!("{name}/checkouts/{clone}/x"), "1"),
                (&format!("{name}/checkouts/{clone}/.git/config"), "1"),
                (&format!("{name}/repositories/x"), "1"),
            ]);
        }
    }
    for name in names {
        rig.write(&[(&format!("{name}/checkouts/{name}/.git/config"), "1")]);
    }
    let none = BTreeMap::new();
    let stage = Held::create_masked(&rig.at("w"), "r", Some(&rig.at("p")), &none, None, &[]);
    let stage = stage.unwrap();
    let has = |path: String| stage.dir().join(path).exists();
    for name in names {
        assert!(!has(format!("{name}/checkouts/c/.git")), "{name}");
        assert!(!has(format!("{name}/checkouts/{name}/.git")), "{name}");
        assert!(!has(format!("{name}/repositories")), "{name}");
        assert!(has(format!("{name}/checkouts/c/x")), "{name}");
    }
    for name in others {
        assert!(has(format!("{name}/checkouts/none/.git")), "{name}");
        assert!(has(format!("{name}/repositories")), "{name}");
    }
}

/// Class: a lockfile that is not read whole and as it is, taken for one that names a package; and one that holds up the run.
#[test]
fn a_lockfile_that_does_not_read_leaves_everything_there() {
    let good = pins(&["a", "b"]);
    let large = format!("{good}{}", " ".repeat(1 << 20));
    for text in ["", "{", "[]", &large, &good[1..]] {
        let rig = project("");
        rig.write(&[("resolved", text)]);
        assert_eq!(paths(&rig), [""; 0], "{}", &text[..text.len().min(20)]);
    }
    let rig = project("");
    let lock = rig.at("p/resolved");
    std::fs::write(&lock, [good.as_bytes(), b"\xff"].concat()).unwrap();
    assert_eq!(paths(&rig), [""; 0], "no text");
    std::fs::write(&lock, &good).unwrap();
    std::fs::set_permissions(&lock, PermissionsExt::from_mode(0o0)).unwrap();
    assert_eq!(paths(&rig), [""; 0], "not to be read");
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(paths(&rig), [""; 0], "none");
    let made = std::process::Command::new("mkfifo").arg(&lock).status();
    assert!(made.unwrap().success());
    assert_eq!(paths(&rig), [""; 0], "a pipe, which nobody writes to");
    // One place in doubt says nothing of another.
    let rig = project("one/");
    rig.write(&[
        ("two/resolved", &pins(&["c"])),
        ("two/checkouts/c/.git/config", "1"),
        ("one/resolved", "{"),
    ]);
    assert_eq!(paths(&rig), ["two/checkouts/c/.git"]);
}

/// Class: an answer over a part of a project, and one that depends on how large the project is without saying so.
#[test]
fn past_a_bound_nothing_is_left_out() {
    let rig = project("");
    // What the project is, to the last one of each: 21 entries, and two globs to hold against them.
    let mut entries = 0;
    let mut bytes = 0;
    let mut folders = vec![rig.at("p")];
    while let Some(folder) = folders.pop() {
        for one in std::fs::read_dir(folder).unwrap() {
            let one = one.unwrap();
            entries += 1;
            bytes += one
                .path()
                .strip_prefix(rig.at("p"))
                .unwrap()
                .as_os_str()
                .len();
            if one.file_type().unwrap().is_dir() {
                folders.push(one.path());
            }
        }
    }
    // The lockfile is read once for each clone.
    let read = 2 * pins(&["a", "b"]).len() as u64;
    let exact = Bounds {
        entries,
        paths: bytes,
        read,
        work: 2 * bytes,
        ..BOUNDS
    };
    assert_eq!(within(&rig, exact).unwrap(), ALL);
    for (what, less) in [
        (
            "entries",
            Bounds {
                entries: entries - 1,
                ..exact
            },
        ),
        (
            "paths",
            Bounds {
                paths: bytes - 1,
                ..exact
            },
        ),
        (
            "work",
            Bounds {
                work: 2 * bytes - 1,
                ..exact
            },
        ),
        (
            "time",
            Bounds {
                time: Duration::ZERO,
                ..exact
            },
        ),
    ] {
        assert_eq!(within(&rig, less), None, "{what}");
    }
    // No room for the lockfile at all, and room for the first of its two readings, by which one clone alone would be named.
    for less in [read / 2 - 1, read / 2, read - 1] {
        let less = Bounds {
            read: less,
            ..exact
        };
        assert_eq!(within(&rig, less), None, "{read}");
    }
}

/// Class: time and memory without a bound, since each of very many folders is asked about before a bound is looked at.
#[test]
fn past_a_bound_no_more_folders_are_asked_about() {
    const TOPS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
    let rig = Rig::bare();
    for top in TOPS {
        rig.write(&[(&format!("{top}/a/x"), "1")]);
    }
    let asked = |slow: Duration, bounds: Bounds| {
        let made: &'static Made = Box::leak(Box::new(Made {
            unneeded: vec![
                "0/a", "1/a", "2/a", "3/a", "4/a", "5/a", "6/a", "7/a", "8/a", "9/a",
            ],
            slow,
            ..Made::new("made", &TOPS, &[])
        }));
        let left = found(
            &crate::dirs::open_dir(&rig.at("p")).unwrap(),
            &[made],
            bounds,
        );
        (
            left.map(|all| all.len()),
            made.asked.load(Ordering::Relaxed),
        )
    };
    assert_eq!(asked(Duration::ZERO, BOUNDS), (Some(10), 10));
    // Each folder is answered with ten, and the project has 90 bytes of paths.
    let few = Bounds {
        work: 2 * 10 * 90,
        ..BOUNDS
    };
    assert_eq!(asked(Duration::ZERO, few), (None, 3));
    let short = Bounds {
        time: Duration::from_millis(500),
        ..BOUNDS
    };
    assert_eq!(asked(Duration::from_millis(600), short), (None, 1));
}

/// Where the project is that [`the_look_at_one_project`] is to look at.
const LOOK_AT: &str = "EXPLOSIVE_SANDBOX_TEST_LOOK_AT";

/// Run by the test below in a process of its own, and nothing by itself.
#[test]
fn the_look_at_one_project() {
    if let Some(at) = std::env::var_os(LOOK_AT) {
        let adapters: [&dyn Adapter; 3] = [&NPM, &super::cargo::CARGO, &COMMITS];
        found(
            &crate::dirs::open_dir(Path::new(&at)).unwrap(),
            &adapters,
            BOUNDS,
        );
    }
}

/// The most memory and the time of the processor that the test `name` of the tests of packages takes in a process of its own, with `at` in the variable `variable`.
pub(super) fn cost_of(name: &str, variable: &str, at: &Path) -> (u64, Duration) {
    let out = std::process::Command::new("/usr/bin/time")
        .arg("-l")
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", &format!("packages::tests::{name}")])
        .env(variable, at)
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}: {out:?}", at.display());
    assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
    let said = String::from_utf8(out.stderr).unwrap();
    let peak = said.lines().find_map(|line| {
        let line = line.trim().strip_suffix("peak memory footprint")?;
        line.trim().parse().ok()
    });
    // The time of the processor: what else the machine does is no cost of this.
    let of = |name: &str| -> Option<f64> {
        let words: Vec<&str> = said.lines().next()?.split_whitespace().collect();
        words[..words.iter().position(|word| *word == name)?]
            .last()?
            .parse()
            .ok()
    };
    let took = of("user").zip(of("sys")).map(|(user, sys)| user + sys);
    let took = Duration::from_secs_f64(took.expect("the system says it"));
    (peak.expect("the system says it"), took)
}

/// Class: a small project that takes the memory of the host. A lockfile of 1 MiB can have 150,000 values that are no pins, and what holds each as it is
/// takes 400 times its bytes.
#[test]
fn the_look_at_a_hostile_project_takes_little_memory() {
    const MOST: u64 = 64 << 20;
    let folders = |rig: &Rig, count: usize, path: &dyn Fn(usize) -> String| {
        for n in 0..count {
            std::fs::create_dir_all(rig.at("p").join(path(n))).unwrap();
        }
    };
    let values = |one: &str| {
        let count = ((1 << 20) - 20) / (one.len() + 1);
        format!("{{\"pins\":[{}]}}", vec![one; count].join(","))
    };
    let long: Vec<String> = (0..2500).map(|n| format!("{n:0255}")).collect();
    let long: Vec<&str> = long.iter().map(String::as_str).collect();
    let one_place = |n: usize| format!("checkouts/{n}/.git");
    for (what, lock, count, path) in [
        (
            "small values",
            values(r#"{"":0}"#),
            3,
            &one_place as &dyn Fn(usize) -> String,
        ),
        ("empty values", values("{}"), 3, &one_place),
        ("long names", pins(&long), 3, &one_place),
        ("many folders", pins(&["none"]), 20_000, &|n| {
            format!("checkouts/{n}")
        }),
        ("many checkouts", pins(&["none"]), 1000, &|n| {
            format!("{n}/checkouts")
        }),
    ] {
        let rig = Rig::bare();
        assert!(lock.len() <= 1 << 20, "{what}");
        rig.write(&[("resolved", &lock)]);
        folders(&rig, count, path);
        let (peak, _) = cost_of("left_out::the_look_at_one_project", LOOK_AT, &rig.at("p"));
        assert!(peak < MOST, "{what}: {} MiB", peak >> 20);
    }
}

/// Class: a run refused for what is left out. With no mask of the user's a project can have a folder deeper than masks are applied, and with one path to leave out
/// it would be refused.
#[test]
fn a_project_that_cannot_be_walked_whole_is_run_as_it_is() {
    let _asks = AsksCommits::new();
    let none = BTreeMap::new();
    let create = |rig: &Rig| Held::create(&rig.at("w"), "r", Some(&rig.at("p")), &none, None);
    for (depth, is_left) in [(64, false), (65, true)] {
        for top in ["d", ".git/refs"] {
            let rig = project("");
            let below = depth - top.split('/').count();
            let deep = rig.at("p").join(top).join(vec!["d"; below].join("/"));
            std::fs::create_dir_all(deep).unwrap();
            let stage = create(&rig).expect("it is not refused");
            let is_there = stage.dir().join("checkouts/a/.git").exists();
            assert_eq!(is_there, is_left, "{depth} in {top}");
        }
    }
    let rig = project("");
    let shut = rig.at("p/shut");
    std::fs::create_dir(&shut).unwrap();
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o0)).unwrap();
    assert_eq!(within(&rig, BOUNDS), None);
    ALSO.set(None);
    let before = create(&rig).map(drop).map_err(|refusal| refusal.key);
    ALSO.set(Some(&COMMITS));
    let now = create(&rig).map(drop).map_err(|refusal| refusal.key);
    std::fs::set_permissions(&shut, PermissionsExt::from_mode(0o755)).unwrap();
    assert_eq!(before, now);
}

/// Class: the same, by a folder or a flag that what is left out cannot be taken out of the copy through.
#[test]
fn a_project_with_folders_that_are_shut_is_run_too() {
    let none = BTreeMap::new();
    let create = |rig: &Rig| {
        let stage = Held::create(&rig.at("w"), "r", Some(&rig.at("p")), &none, None);
        stage.map(|stage| [ALL[0], ALL[2]].map(|path| stage.dir().join(path).exists()))
    };
    let run = |program: &str, arg: &str, path: &Path| {
        let done = std::process::Command::new(program)
            .arg(arg)
            .args(
                ["everyone deny delete,delete_child"]
                    .iter()
                    .filter(|_| arg.ends_with('a')),
            )
            .arg(path)
            .status();
        assert!(done.unwrap().success());
    };
    // How each is shut, and which of the first clone's `.git` and `repositories` stays for it: from a folder that is shut nothing is taken out, and what is
    // itself shut is.
    for (path, [shut, open], stays) in [
        (
            "p/checkouts/a",
            [("chmod", "555"), ("chmod", "755")],
            [true, false],
        ),
        (
            "p/checkouts",
            [("chmod", "555"), ("chmod", "755")],
            [false, false],
        ),
        ("p", [("chmod", "555"), ("chmod", "755")], [false, true]),
        (
            "p/checkouts/a/.git",
            [("chflags", "uchg"), ("chflags", "nouchg")],
            [false, false],
        ),
        (
            "p/checkouts/a",
            [("chflags", "uchg"), ("chflags", "nouchg")],
            [true, false],
        ),
        (
            "p",
            [("chflags", "uappnd"), ("chflags", "nouappnd")],
            [false, true],
        ),
        (
            "p/repositories/a-1/config",
            [("chflags", "uchg"), ("chflags", "nouchg")],
            [false, false],
        ),
        (
            "p/checkouts/a",
            [("chmod", "+a"), ("chmod", "-a")],
            [false, false],
        ),
        (
            "p/checkouts/a/.git",
            [("chmod", "+a"), ("chmod", "-a")],
            [false, false],
        ),
    ] {
        let rig = project("");
        run(shut.0, shut.1, &rig.at(path));
        let before = create(&rig).map_err(|refusal| refusal.reason);
        let asks = AsksCommits::new();
        let now = create(&rig).map_err(|refusal| refusal.reason);
        drop(asks);
        run(open.0, open.1, &rig.at(path));
        assert_eq!((before, now), (Ok([true; 2]), Ok(stays)), "{path} {shut:?}");
    }
}

/// Class: a file of a package taken out of it, since the package has folders with these names of its own: it would be told as altered.
#[test]
fn what_is_in_a_package_is_that_packages() {
    let lock = pins(&["c"]);
    let own = |at: &str| {
        [
            (format!("{at}/resolved"), lock.clone()),
            (format!("{at}/checkouts/c/.git/config"), "1".to_owned()),
            (format!("{at}/repositories/x"), "1".to_owned()),
        ]
    };
    let rig = project("");
    let all = [own("checkouts/a"), own("node_modules/n"), own("beside")];
    for (path, text) in all.iter().flatten() {
        rig.write(&[(path, text)]);
    }
    let beside = ["beside/checkouts/c/.git", "beside/repositories"];
    assert_eq!(paths(&rig), [&beside[..], &ALL].concat());
}

/// Class: a path that a mask takes out by another's name. Masks are matched without regard to the case of ASCII letters, and a disk can tell `.git` from `.GIT`: one
/// of the two was not looked at.
#[test]
fn a_path_that_another_can_be_taken_for_is_not_left_out() {
    let entries = |paths: &[&str]| -> Entries {
        let entry = |path: &&str| {
            let stat = crate::stage::tree::Stat::NONE;
            let kind = Kind::Dir;
            ((*path).to_owned(), crate::stage::tree::Entry { kind, stat })
        };
        paths.iter().map(entry).collect()
    };
    let mask = Mask {
        above: "in".to_owned(),
        below: "checkouts/*/.git",
        folders: ["in/checkouts/a/.git", "in/checkouts/\u{e9}/.git"]
            .map(str::to_owned)
            .into(),
    };
    let own = ["in/checkouts/a/.git", "in/checkouts/\u{e9}/.git"];
    let is_exact = |paths: &[&str], shut: &[&str]| {
        let shut = shut.iter().map(|path| (*path).to_owned()).collect();
        mask.is_exact(&entries(paths), &shut)
    };
    assert!(is_exact(&own, &[]));
    assert!(is_exact(&own, &["in/checkouts/b", "in/checkouts/a/.git"]));
    for other in [
        "in/checkouts/a/.GIT",
        "in/checkouts/A/.git",
        "in/Checkouts/a/.git",
        "IN/checkouts/a/.git",
        "in/checkouts/\u{c9}/.git",
    ] {
        assert!(!is_exact(&[&own[..], &[other]].concat(), &[]), "{other}");
    }
    for other in [
        "in/checkouts/a/b/.git",
        "in/checkouts/.git",
        "\u{131}n/checkouts/a/.git",
        "in/in/checkouts/a/.git",
        "checkouts/a/.git",
    ] {
        assert!(is_exact(&[&own[..], &[other]].concat(), &[]), "{other}");
    }
    // One that is meant and stays, and one that cannot be taken out.
    assert!(!is_exact(&own[..1], &[]));
    assert!(!is_exact(&[own[0], "in/checkouts/b/.git"], &[]), "as many");
    assert!(!is_exact(&own, &["in/checkouts/a"]));
}

/// Class: time that grows with the square of what masks removed: a policy with `**/.git` can remove one of every folder.
#[test]
fn what_masks_removed_is_counted_in_little_time() {
    let count = 100_000;
    let entries = Entries::new();
    let masked: Vec<_> = (0..count)
        .map(|n| format!("{n:06}/checkouts/x/.git"))
        .collect();
    let stage = Stage {
        entries: &entries,
        ids: &HashMap::new(),
        masked: &masked,
        tolerated: &HashSet::new(),
        open: &|_| None,
        target: &|_| None,
    };
    let managers = Managers::new([(&COMMITS as &dyn Adapter, Vec::new())]);
    let start = Instant::now();
    let found = inspect(&stage, &managers, &|| false, &|| false).unwrap();
    assert_eq!(found[0].left_out, 0);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
}

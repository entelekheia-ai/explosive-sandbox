// SPDX-License-Identifier: Apache-2.0
//! What a stage's files hash to, when they are read again, and what a run is said to have changed.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::atomic::Ordering;
use std::time::SystemTime;

use super::*;

/// A project and the directory its stages are in.
struct Rig {
    _temp: tempfile::TempDir,
    root: PathBuf,
}

const NEVER: &dyn Fn() -> bool = &|| false;

impl Rig {
    fn new(files: &[(&str, &str)]) -> Rig {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let rig = Rig { _temp: temp, root };
        std::fs::create_dir(rig.project()).unwrap();
        for (path, content) in files {
            rig.write(path, content);
        }
        rig
    }

    fn project(&self) -> PathBuf {
        self.root.join("p")
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.project().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn stage(&self, inline: &[(&str, &str)]) -> Stage {
        let inline = inline
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        let project = self.project();
        Stage::create(&self.root.join("w"), "r", Some(&project), &inline, None).unwrap()
    }

    fn hash<'a>(&self, stage: &'a Stage) -> (&'a Contents, usize) {
        let before = reads();
        (
            stage.hash(&crate::packages::npm::tests::managers(None, None), NEVER),
            reads() - before,
        )
    }

    /// The root folder's hash in a stage of its own, and how many files were read for it.
    fn root_hash(&self) -> (String, usize) {
        let stage = self.stage(&[]);
        let (contents, read) = self.hash(&stage);
        assert_eq!(contents.gap, None);
        (hex(&contents.ids[""]), read)
    }
}

fn changes(stage: &Stage) -> FilesChanged {
    stage.provenance().unwrap().changed.unwrap()
}

fn content(bytes: &[u8]) -> Option<String> {
    let id = tree::object("blob", bytes).unwrap();
    Some(format!("swh:1:cnt:{}", hex(&id)))
}

fn reads() -> usize {
    tree::READS.with(|r| r.load(Ordering::Relaxed))
}

fn set_mtime(path: &Path, secs: u64) {
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(at).unwrap();
}

/// The hashes are what `git add` and `git write-tree` gave for the same files.
#[test]
fn files_links_and_folders_hash_as_gits_objects() {
    let rig = Rig::new(&[
        ("a/x", "hello\n"),
        ("a-b", "x"),
        ("a.sh", "#!/bin/sh\n"),
        ("deep/er/é", "y"),
    ]);
    let p = rig.project();
    std::fs::set_permissions(p.join("a.sh"), PermissionsExt::from_mode(0o755)).unwrap();
    symlink("a/x", p.join("link")).unwrap();
    // The project's own repository is hashed apart, and one below it is not its own.
    rig.write(".git/HEAD", "x");
    let stage = rig.stage(&[]);
    let (contents, _) = rig.hash(&stage);
    let id = |path: &str| hex(&contents.ids[path]);
    for (path, want) in [
        ("", "50cf8454121205831a5ce81f0f26a0cd7160526b"),
        ("a", "e31a96220fbfbe7601ecc086a36b96dc27a8867e"),
        ("deep", "2e0c2f0473db6a107dfb968f235a3a49ce1dc846"),
        ("a.sh", "1a2485251c33a70432394c93fb89330ef214bfc9"),
        ("link", "7e2844aca56489e5ed1111b5e32d999e7d4ad8b4"),
        ("a/x", "ce013625030ba8dba906f756967f9e9ca394464a"),
    ] {
        assert_eq!(id(path), want, "{path:?}");
    }
    assert!(contents.ids.contains_key(".git"));
    assert_eq!((contents.files, contents.gap), (5, None));
    let nested = Rig::new(&[("sub/.git/HEAD", "x")]);
    let other = Rig::new(&[("sub/.git/HEAD", "y")]);
    assert_ne!(nested.root_hash().0, other.root_hash().0);
}

/// Class: a file taken for the one it was, by what can be set back or does not move.
#[test]
fn every_file_is_read_at_every_run_and_only_once_when_the_run_leaves_it() {
    let rig = Rig::new(&[("a", "1"), ("d/v", "1.0.1"), (".git/index", "4")]);
    let stage = rig.stage(&[]);
    let (first, read) = rig.hash(&stage);
    assert_eq!(read, 3);
    let first = first.ids[""];
    let before = reads();
    assert_eq!(stage.changed_files(1024), (vec![], false));
    assert_eq!(
        changes(&stage),
        FilesChanged {
            files: Some(vec![]),
            ..Default::default()
        }
    );
    assert_eq!(reads(), before);
    drop(stage);
    // Another content of the same size and date, through a mapping that is still there.
    let path = rig.project().join("d/v");
    set_mtime(&path, 1_000_000_000);
    let file = File::options().read(true).write(true).open(&path).unwrap();
    let flags = libc::PROT_READ | libc::PROT_WRITE;
    // SAFETY: a shared mapping of a five-byte file this test alone writes, unmapped at its end.
    unsafe {
        let at = libc::mmap(
            std::ptr::null_mut(),
            5,
            flags,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        );
        assert_ne!(at, libc::MAP_FAILED);
        let mut seen = vec![hex(&first)];
        for last in *b"234" {
            at.cast::<u8>().add(4).write(last);
            let (root, read) = rig.root_hash();
            assert_eq!(read, 3);
            assert!(!seen.contains(&root));
            seen.push(root);
        }
        libc::munmap(at, 5);
    }
}

/// Class: a tree of which a part was not read, given a hash all the same.
#[test]
fn a_part_that_was_not_read_leaves_no_hash_above_it() {
    let rig = Rig::new(&[("a", "1"), ("d/b", "2")]);
    let stage = rig.stage(&[]);
    let late = stage.hash_now(
        &crate::packages::npm::tests::managers(None, None),
        NEVER,
        Duration::ZERO,
    );
    assert_eq!(late.gap, Some(Gap::OutOfTime));
    assert!(!late.ids.contains_key(""));
    drop(stage);

    // The clone of a project with a file its owner cannot read is refused, so it is shut in the stage.
    let shut = |path: &str| {
        let stage = rig.stage(&[]);
        std::fs::set_permissions(stage.dir().join(path), PermissionsExt::from_mode(0o000)).unwrap();
        stage.hash_now(
            &crate::packages::npm::tests::managers(None, None),
            NEVER,
            tree::BUDGET,
        )
    };
    rig.write("d/c", "new");
    let unread = shut("d/c");
    assert_eq!(unread.gap, Some(Gap::Unreadable));
    assert!(!unread.ids.contains_key("") && !unread.ids.contains_key("d"));
    // What cannot be read of the repository is no part of the project.
    rig.write(".git/shut", "x");
    let project = shut(".git/shut");
    assert_eq!(project.gap, None);
    assert!(project.ids.contains_key("") && !project.ids.contains_key(".git"));
}

/// Class: a change the run hides from a comparison of names, sizes and dates.
#[test]
fn a_runs_changes_are_told_by_content_mode_and_target() {
    use ChangeKind::{Created, Deleted, Modified};
    let rig = Rig::new(&[
        ("gone", "1"),
        ("mapped", "aaaa"),
        ("mode", "2"),
        ("same", "3"),
        ("touched", "4"),
        ("turned", "5"),
    ]);
    symlink("same", rig.project().join("link")).unwrap();
    let stage = rig.stage(&[]);
    rig.hash(&stage);
    let dir = stage.dir();
    std::fs::remove_file(dir.join("gone")).unwrap();
    std::fs::write(dir.join("made"), "new").unwrap();
    std::fs::set_permissions(dir.join("mode"), PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("touched"), "4").unwrap();
    std::fs::remove_file(dir.join("link")).unwrap();
    symlink("mode", dir.join("link")).unwrap();
    std::fs::remove_file(dir.join("turned")).unwrap();
    symlink("same", dir.join("turned")).unwrap();
    let file = File::options()
        .read(true)
        .write(true)
        .open(dir.join("mapped"))
        .unwrap();
    // SAFETY: a shared mapping of a four-byte file this test alone writes, unmapped after one write in it.
    unsafe {
        let flags = libc::PROT_READ | libc::PROT_WRITE;
        let at = libc::mmap(
            std::ptr::null_mut(),
            4,
            flags,
            libc::MAP_SHARED,
            file.as_raw_fd(),
            0,
        );
        assert_ne!(at, libc::MAP_FAILED);
        at.cast::<u8>().write(b'b');
        libc::munmap(at, 4);
    }
    drop(file);

    let (listed, cut) = stage.changed_files(1024);
    let paths: Vec<_> = listed.iter().map(|c| c.path.as_str()).collect();
    assert_eq!((paths, cut), (vec!["made", "mapped", "turned"], false));
    let changes = changes(&stage);
    let files = changes.files.unwrap();
    let got: Vec<_> = files.iter().map(|c| (c.path.as_str(), c.kind)).collect();
    assert_eq!(
        got,
        [
            ("gone", Deleted),
            ("link", Modified),
            ("made", Created),
            ("mapped", Modified),
            ("mode", Modified),
            ("turned", Modified),
        ]
    );
    assert_eq!(
        (changes.created, changes.modified, changes.deleted),
        (1, 4, 1)
    );
    assert_eq!((changes.cut, changes.incomplete), (false, None));
    assert_eq!(files[0].state, None);
    assert_eq!(files[1].state, content(b"mode"));
    assert_eq!(files[3].state, content(b"baaa"));
    assert_eq!(
        (&files[2].state, files[2].size),
        (&content(b"new"), Some(3))
    );
}

/// Class: a changed file that cannot be read again, taken for the one it was. Without its hash it counts as modified.
#[test]
fn a_changed_file_that_cannot_be_hashed_is_modified() {
    let rig = Rig::new(&[("a", "1"), ("b", "2")]);
    let stage = rig.stage(&[]);
    rig.hash(&stage);
    let dir = stage.dir();
    std::fs::write(dir.join("a"), "changed").unwrap();
    std::fs::set_permissions(dir.join("a"), PermissionsExt::from_mode(0o000)).unwrap();

    let (listed, _) = stage.changed_files(1024);
    let paths: Vec<_> = listed.iter().map(|c| c.path.as_str()).collect();
    assert_eq!(paths, ["a"]);
    let changes = changes(&stage);
    let files = changes.files.unwrap();
    let got: Vec<_> = files
        .iter()
        .map(|c| (c.path.as_str(), c.kind, &c.state))
        .collect();
    assert_eq!(got, [("a", ChangeKind::Modified, &None)]);
    assert_eq!(
        (changes.created, changes.modified, changes.deleted),
        (0, 1, 0)
    );
    assert_eq!(changes.incomplete, Some(Gap::Unreadable));
}

/// Class: a list the workload makes as long as it likes.
#[test]
fn the_changes_are_all_counted_and_listed_up_to_a_bound() {
    let rig = Rig::new(&[]);
    let stage = rig.stage(&[]);
    rig.hash(&stage);
    for n in 0..600 {
        std::fs::write(stage.dir().join(format!("{n:03}")), "x").unwrap();
    }
    stage.changed_files(10);
    let changes = changes(&stage);
    let files = changes.files.unwrap();
    assert_eq!((changes.created, changes.cut), (600, true));
    let bytes: usize = files.iter().map(|c| json_len(&c.path) + CHANGE_BYTES).sum();
    assert!(files.len() > 400 && bytes <= MAX_CHANGES);
}

/// Class: what the workload leaves keeps the host from seeing something, and nothing says so.
#[test]
fn whatever_was_not_seen_after_a_run_is_said() {
    let left = |make: &dyn Fn(&Path)| {
        let rig = Rig::new(&[("a", "1")]);
        let stage = rig.stage(&[]);
        rig.hash(&stage);
        make(stage.dir());
        let (_, cut) = stage.changed_files(1 << 20);
        let changes = changes(&stage);
        (cut, changes.incomplete, changes.deleted)
    };
    let pipe = |dir: &Path| {
        let made = std::process::Command::new("mkfifo")
            .arg(dir.join("0"))
            .status();
        assert!(made.unwrap().success());
    };
    let deep = |dir: &Path| {
        let mut at = dir.join("deep");
        for _ in 0..MAX_DEPTH + 2 {
            at.push("d");
        }
        std::fs::create_dir_all(&at).unwrap();
    };
    assert_eq!(left(&|_| ()), (false, None, 0));
    // A pipe has no content to miss, and hides nothing else.
    assert_eq!(left(&pipe), (false, Some(Gap::Unreadable), 0));
    assert_eq!(left(&deep), (true, Some(Gap::TooDeep), 0));
    let both = left(&|dir| {
        pipe(dir);
        deep(dir);
    });
    assert_eq!((both.0, both.1.is_some()), (true, true));
    let shut = left(&|dir| {
        std::fs::create_dir(dir.join("shut")).unwrap();
        std::fs::write(dir.join("shut/f"), "x").unwrap();
        std::fs::set_permissions(dir.join("shut"), PermissionsExt::from_mode(0o000)).unwrap();
    });
    assert_eq!(shut, (true, Some(Gap::Unreadable), 0));

    let rig = Rig::new(&[]);
    let stage = rig.stage(&[]);
    rig.hash(&stage);
    stage.unsettle();
    stage.changed_files(1024);
    assert_eq!(changes(&stage).incomplete, Some(Gap::Unreadable));
}

/// Class: a listing as large as the project or the workload makes it.
#[test]
fn a_walk_stops_at_its_bounds_and_says_so() {
    let rig = Rig::new(&[("a", "1"), ("b", "2"), ("c", "3")]);
    let root = crate::dirs::open_dir(&rig.project()).unwrap();
    for (left, seen, gap) in [
        ((3, 3), 3, None),
        ((2, 3), 2, Some(Gap::TooMany)),
        ((3, 2), 2, Some(Gap::TooMany)),
    ] {
        let mut visited = 0;
        let gaps = tree::walk_within(&root, left, &mut |_, _, _, _| visited += 1);
        assert_eq!(
            (visited, gaps.any(), gaps.blind),
            (seen, gap, gap.is_some())
        );
    }
}

/// Class: a part of the project whose size keeps the host from seeing another part.
#[test]
fn a_large_repository_takes_nothing_from_the_projects_listing() {
    let rig = Rig::new(&[
        (".git/a", "1"),
        (".git/b", "1"),
        (".git/c", "1"),
        ("a", "1"),
        ("z", "1"),
    ]);
    let root = crate::dirs::open_dir(&rig.project()).unwrap();
    let mut seen = Vec::new();
    let gaps = tree::walk_within(&root, (2, 100), &mut |_, _, rel, _| {
        seen.push(rel.to_owned())
    });
    seen.sort();
    assert_eq!((seen.len(), gaps.project), (4, None));
    assert_eq!(
        (&seen[2..], gaps.git),
        (&["a".to_owned(), "z".to_owned()][..], Some(Gap::TooMany))
    );
    // And too large a project says so of itself, whatever its repository.
    let gaps = tree::walk_within(&root, (1, 100), &mut |_, _, _, _| ());
    assert_eq!(gaps.project, Some(Gap::TooMany));
}

/// Class: the packages of one manager, or what is said of them, that leave no room for those of another. `verify` goes by the links.
#[test]
fn the_lists_of_a_manager_leave_room_for_the_links_of_the_others() {
    use crate::state::{PackageDoubt, PackageDoubted, PackageLinked};
    let rig = Rig::new(&[("node_modules/a/package.json", "{}")]);
    let stage = rig.stage(&[]);
    let one = rig.hash(&stage).0.packages[0].packages["node_modules/a"].clone();
    let links = |count: usize| {
        let link = |n| PackageLinked {
            path: format!("node_modules/{n:06}"),
            target: "../w".to_owned(),
        };
        (0..count).map(link).collect::<Vec<_>>()
    };
    let with = |manager, doubted: usize, linked: usize| {
        let mut found = packages::Found::default();
        found.manager = manager;
        found.linked = links(linked);
        for n in 0..doubted {
            let path = format!("d/{n:06}");
            let mut one = one.clone();
            one.doubted = Some(PackageDoubted {
                path: path.clone(),
                claims: None,
                lockfile: None,
                why: vec![PackageDoubt::NoName],
            });
            found.packages.insert(path, one);
        }
        found
    };
    let said = |found: &[packages::Found]| serde_json::to_value(packages_found(found)).unwrap();
    let count = |said: &serde_json::Value, list: &str| said[list].as_array().unwrap().len();
    let size = |said: &serde_json::Value| {
        let lists = ["alteredList", "doubtedList", "looseList", "linkedList"];
        let lists = lists.map(|list| said[list].to_string().len());
        lists.iter().sum::<usize>()
    };
    // The first has too much of either, and the other is whole.
    for (doubted, linked) in [(5000, 0), (0, 5000), (5000, 5000)] {
        for flip in [false, true] {
            let mut found = vec![with("a", doubted, linked), with("b", 1, 100)];
            if flip {
                found.reverse();
            }
            let all = said(&found);
            let (a, b) = (&all["a"], &all["b"]);
            assert_eq!(count(b, "linkedList"), 100, "{doubted} {linked} {flip}");
            assert_eq!(a["cut"], true);
            assert!(size(a) + size(b) <= MAX_PACKAGES + 16);
            assert!(size(a) + size(b) > MAX_PACKAGES - 512);
        }
    }
    // Alone, a list goes before the next: what is altered, what is doubted, the links, and what is loose.
    let alone = &said(&[with("a", 5000, 100)])["a"];
    assert_eq!(count(alone, "linkedList"), 0);
    // And it is exactly what one budget taken in that order gives, whichever list runs into the end of it.
    for (doubted, linked, loose) in [(900, 100, 9), (700, 5000, 9), (10, 1140, 900), (1, 2, 3)] {
        let mut one = with("a", doubted, linked);
        // Of many sizes, so that a short one still fits after a long one that does not.
        for (n, link) in one.linked.iter_mut().enumerate() {
            link.target = "../w".repeat(1 + n * 7 % 11);
        }
        for (n, one) in one.packages.values_mut().enumerate() {
            let doubted = one.doubted.as_mut().unwrap();
            doubted.claims = Some("c".repeat(n * 5 % 13));
        }
        one.loose = (0..loose).map(|n| "l".repeat(n * 3 % 17)).collect();
        let mut left = MAX_PACKAGES;
        let all = one.packages.values().map(|p| p.doubted.clone().unwrap());
        let (all, cut) = packages::fit(all.collect(), &mut left);
        let (links, cut_links) = packages::fit(one.linked.clone(), &mut left);
        let (loose, cut_last) = packages::fit(one.loose.clone(), &mut left);
        let found = packages_found(&[one]).unwrap().remove("a").unwrap();
        assert_eq!(found.doubted_list, Some(all));
        assert_eq!(found.linked_list, Some(links));
        assert_eq!(found.loose_list, Some(loose));
        assert_eq!(found.cut, cut || cut_links || cut_last);
    }
    // Who has nothing is not there.
    assert_eq!(said(&[with("a", 0, 0)]), serde_json::Value::Null);
    let only = said(&[with("a", 0, 0), with("b", 0, 1)]);
    assert_eq!(only.as_object().unwrap().len(), 1);
}

const TEST_FILE: (&str, &str) = (".explosive-sandbox/tests/a.sh", "t");

fn inline(files: &[(&str, &str)]) -> BTreeMap<String, String> {
    let each = files.iter();
    each.map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// A stage of `rig`'s project with a test file and `masks`.
fn with_test(rig: &Rig, masks: &[&str]) -> Result<Stage, Refusal> {
    let masks: Vec<_> = masks.iter().map(|m| (*m).to_owned()).collect();
    let project = rig.project();
    let files = inline(&[TEST_FILE]);
    Stage::create_masked(
        &rig.root.join("w"),
        "t",
        Some(&project),
        &files,
        None,
        &masks,
    )
}

fn assert_in_the_way(stage: Result<Stage, Refusal>, named: &str, what: &str) {
    let reason = stage.map(drop).expect_err(what).reason;
    assert!(
        reason.contains("in the way") && reason.contains(named),
        "{what}: {reason}"
    );
}

/// Makes something at a path.
type Make<'a> = &'a dyn Fn(&Path);

/// Whatever a project has at the place of the test files refuses the run, since what is there could not be told from what
/// the stage writes.
#[test]
fn a_project_with_anything_where_the_tests_go_is_refused() {
    let place = ".explosive-sandbox/tests";
    let link = |path: &Path| symlink("/nowhere", path).unwrap();
    let pipe = |path: &Path| {
        let made = std::process::Command::new("mkfifo").arg(path).status();
        assert!(made.unwrap().success());
    };
    let folder = |path: &Path| std::fs::create_dir(path).unwrap();
    let file = |path: &Path| std::fs::write(path, "x").unwrap();
    let cases: [(&str, Make, &str); 9] = [
        (place, &folder, place),
        (place, &file, place),
        (place, &link, place),
        (place, &pipe, place),
        (".explosive-sandbox/Tests", &folder, "Tests"),
        (".explosive-sandbox/te\u{17f}ts", &folder, "te\u{17f}ts"),
        (".explosive-sandbox/te\u{fb06}s", &folder, "te\u{fb06}s"),
        (".Explosive-Sandbox", &folder, ".Explosive-Sandbox"),
        (
            ".explo\u{17f}ive-sandbox",
            &folder,
            ".explo\u{17f}ive-sandbox",
        ),
    ];
    for (path, make, named) in cases {
        let rig = Rig::new(&[("src", "1")]);
        let at = rig.project().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        make(&at);
        assert_in_the_way(with_test(&rig, &[]), named, path);
    }
    // The folder above the place, as anything that is no folder.
    for make in [&file as &dyn Fn(&Path), &link, &pipe] {
        let rig = Rig::new(&[("src", "1")]);
        make(&rig.project().join(".explosive-sandbox"));
        assert_in_the_way(with_test(&rig, &[]), ".explosive-sandbox", "no folder");
    }
}

/// A mask takes the folder out of the stage, and the project still has it.
#[test]
fn a_masked_place_is_refused_all_the_same() {
    for masks in [
        &[".explosive-sandbox/tests"][..],
        &[".explosive-sandbox"],
        &["**/tests"],
    ] {
        let rig = Rig::new(&[(".explosive-sandbox/tests/theirs", "1")]);
        assert_in_the_way(with_test(&rig, masks), "tests", masks[0]);
    }
}

/// What a project has beside the place, and at the place with no test file in the spec, is its own.
#[test]
fn a_project_is_taken_when_the_place_is_free_or_not_asked_for() {
    for theirs in [
        ".explosive-sandbox/journal/x",
        ".explosive-sandbox/tests-2/x",
        "src/x",
    ] {
        let rig = Rig::new(&[(theirs, "1")]);
        let stage = with_test(&rig, &[]).unwrap();
        let (contents, _) = rig.hash(&stage);
        let tests: Vec<_> = contents.tests.iter().collect();
        assert_eq!(tests, [TEST_FILE.0], "{theirs}");
    }
    let rig = Rig::new(&[(".explosive-sandbox/tests/theirs", "1")]);
    let stage = rig.stage(&[("x", "1")]);
    let (contents, _) = rig.hash(&stage);
    assert!(contents.tests.is_empty());
    assert_eq!(stage.provenance().unwrap().files.test_files, 0);
}

/// A test file is counted as one, is let through for nothing and is no package of the project.
#[test]
fn test_files_are_apart_from_the_packages_and_the_tolerated_files() {
    let rig = Rig::new(&[(".DS_Store", "\0\0\0\x01Bud1"), ("a", "1")]);
    let manifest = r#"{"name":"x","version":"1.0.0"}"#;
    let below = [
        (".explosive-sandbox/tests/.DS_Store", "\0\0\0\x01Bud1"),
        (
            ".explosive-sandbox/tests/node_modules/x/package.json",
            manifest,
        ),
        (
            ".explosive-sandbox/tests-2/node_modules/y/package.json",
            manifest,
        ),
    ];
    let stage = rig.stage(&below);
    let (contents, _) = rig.hash(&stage);
    let mut tests: Vec<_> = contents.tests.iter().map(String::as_str).collect();
    tests.sort_unstable();
    // A file of the spec beside the place is a file like any other.
    assert_eq!(tests, [below[0].0, below[1].0]);
    let tolerated: Vec<_> = contents.tolerated.iter().map(String::as_str).collect();
    assert_eq!(tolerated, [".DS_Store"]);
    let packages: Vec<_> = contents
        .packages
        .iter()
        .flat_map(|found| found.packages.keys().map(String::as_str))
        .collect();
    assert_eq!(packages, [".explosive-sandbox/tests-2/node_modules/y"]);
    let files = stage.provenance().unwrap().files;
    assert_eq!((files.count, files.test_files), (5, 2));
}

/// A run with no project has its test files too.
#[test]
fn a_run_with_no_project_has_its_test_files() {
    let rig = Rig::new(&[]);
    let files = inline(&[TEST_FILE]);
    let stage = Stage::create(&rig.root.join("w"), "n", None, &files, None).unwrap();
    let (contents, _) = rig.hash(&stage);
    assert_eq!(contents.tests.len(), 1);
}

/// The disk image's copy leaves pipes and masked paths out, so the project is looked at too.
#[cfg(feature = "integration")]
#[test]
fn a_disk_image_is_filled_with_test_files_only_when_the_project_has_nothing_there() {
    let _serial = hard_disk_tests::serial();
    let on_image = |rig: &Rig, run: &str, masks: &[&str]| {
        let masks: Vec<_> = masks.iter().map(|m| (*m).to_owned()).collect();
        let project = rig.project();
        Stage::create_masked_on_image(
            &rig.root.join("w"),
            run,
            Some(&project),
            &inline(&[TEST_FILE]),
            None,
            &masks,
            16,
        )
    };
    let rig = Rig::new(&[("a", "1")]);
    std::fs::create_dir(rig.project().join(".explosive-sandbox")).unwrap();
    let made = std::process::Command::new("mkfifo")
        .arg(rig.project().join(".explosive-sandbox/tests"))
        .status();
    assert!(made.unwrap().success());
    assert_in_the_way(on_image(&rig, "pipe", &[]), "tests", "a pipe");
    std::fs::remove_file(rig.project().join(".explosive-sandbox/tests")).unwrap();
    rig.write(".explosive-sandbox/tests/theirs", "1");
    let masked = on_image(&rig, "masked", &[".explosive-sandbox/tests"]);
    assert_in_the_way(masked, "tests", "masked");
    std::fs::remove_dir_all(rig.project().join(".explosive-sandbox/tests")).unwrap();
    let stage = on_image(&rig, "free", &[]).unwrap();
    let (contents, _) = rig.hash(&stage);
    assert_eq!(contents.tests.len(), 1);
}

/// Every path of the project of `rig` with its kind, its mode, when it was last written and what it has.
fn everything(rig: &Rig) -> BTreeMap<PathBuf, (u32, i128, Vec<u8>)> {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let mut all = BTreeMap::new();
    let mut folders = vec![rig.project()];
    while let Some(folder) = folders.pop() {
        for one in std::fs::read_dir(folder).unwrap() {
            let path = one.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            let content = match meta.file_type() {
                kind if kind.is_dir() => {
                    folders.push(path.clone());
                    Vec::new()
                }
                kind if kind.is_symlink() => {
                    let target = std::fs::read_link(&path).unwrap();
                    target.as_os_str().as_bytes().to_vec()
                }
                _ => std::fs::read(&path).unwrap(),
            };
            let written = i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec());
            all.insert(path, (meta.mode(), written, content));
        }
    }
    all
}

/// A project with a clone whose `.git` has a file that cannot be written, a command and a link.
fn as_a_tool_leaves_it() -> Rig {
    use crate::packages::tests::left_out::pins;
    let rig = Rig::new(&[
        ("resolved", &pins(&["a"])),
        ("checkouts/a/x", "1"),
        ("checkouts/a/.git/objects/x", "1"),
        ("checkouts/a/.git/hooks/x", "1"),
        ("repositories/a/x", "1"),
        ("src/x", "1"),
    ]);
    let set = |path: &str, mode| {
        let path = rig.project().join(path);
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
    };
    set("checkouts/a/.git/objects/x", 0o444);
    set("checkouts/a/.git/objects", 0o555);
    set("checkouts/a/.git/hooks/x", 0o755);
    symlink("../a/x", rig.project().join("repositories/link")).unwrap();
    rig
}

const LEFT_OUT: [&str; 2] = ["checkouts/a/.git", "repositories"];

/// Class: a project that is written to as its stage is made.
#[test]
fn what_is_left_out_of_a_stage_stays_in_the_project_as_it_is() {
    let _asks = crate::packages::tests::left_out::AsksCommits::new();
    let rig = as_a_tool_leaves_it();
    let before = everything(&rig);
    let mut stage = rig.stage(&[]);
    stage.masked.sort();
    assert_eq!(stage.masked, LEFT_OUT);
    assert!(LEFT_OUT.iter().all(|path| !stage.dir().join(path).exists()));
    assert!(stage.dir().join("checkouts/a/x").exists());
    assert_eq!(everything(&rig), before);
    drop(stage);
    assert_eq!(everything(&rig), before);

    // The copy that a disk image gets, into a folder in the place of its volume.
    let to = rig.root.join("copy");
    std::fs::create_dir(&to).unwrap();
    let masks = packages::left_out(Some(&crate::dirs::open_dir(&rig.project()).unwrap()));
    let (from, into) = (
        crate::dirs::open_dir(&rig.project()).unwrap(),
        crate::dirs::open_dir(&to).unwrap(),
    );
    let mut masked = Vec::new();
    copy_tree(&from, &into, "", &masks, 0, &mut masked).unwrap();
    masked.sort();
    assert_eq!(masked, LEFT_OUT);
    assert!(LEFT_OUT.iter().all(|path| !to.join(path).exists()));
    assert!(to.join("checkouts/a/x").exists());
    assert_eq!(everything(&rig), before);
}

/// Class: a glob that takes in a stage what it was not seen to take as the project was looked at.
#[test]
fn a_stage_takes_by_a_mask_what_it_was_seen_to_take() {
    assert_eq!(packages::OWN_MASK_OPTIONS, MASK_OPTIONS);
    let rig = Rig::new(&[]);
    for path in [
        "In/checkouts/a/.git/x",
        "In/checkouts/a/lib/.git/x",
        "In/checkouts/a/git/x",
        "In/checkouts/.b/.GIT/x",
        "In/checkouts/a[1]\n*/.git",
        "In/checkouts/\u{e9}/.Git/x",
        "In/checkouts/.git/.git/x",
        "In/repositories/repositories/x",
        "In/more/repositories/x",
        "checkouts/a/.git/x",
        "I[n]/checkouts/a/.git/x",
        "I[n]/Repositories",
        "\u{c9}/checkouts/a/.git/x",
    ] {
        rig.write(path, "1");
    }
    symlink("x", rig.project().join("In/checkouts/a/b")).unwrap();
    std::fs::create_dir(rig.project().join("In/checkouts/c")).unwrap();
    symlink("x", rig.project().join("In/checkouts/c/.git")).unwrap();
    let (entries, _) = tree::list(&crate::dirs::open_dir(&rig.project()).unwrap());
    let mut taken = 0;
    for above in ["in", "In", "I[n]", "", "\u{e9}", "\u{c9}", "In/checkouts"] {
        for below in ["checkouts/*/.git", "repositories", "*/.git", ".git", "*"] {
            let mask = packages::Mask {
                above: above.to_owned(),
                below,
                folders: Vec::new(),
            };
            let glob = mask.pattern().unwrap().as_str().to_owned();
            let seen: Vec<_> = mask.takes(&entries).map(|(path, _)| path).collect();
            let (work, project) = (rig.root.join("w"), rig.project());
            let none = BTreeMap::new();
            let masks = std::slice::from_ref(&glob);
            let stage = Stage::create_masked(&work, "m", Some(&project), &none, None, masks);
            let mut stage = stage.unwrap();
            stage.masked.sort();
            assert_eq!(stage.masked, seen, "{glob}");
            taken += seen.len();
        }
    }
    assert!(taken > 20, "{taken}");
}

/// The same on a real image.
#[cfg(feature = "integration")]
#[test]
fn what_is_left_out_of_a_disk_image_stays_in_the_project_as_it_is() {
    let _serial = hard_disk_tests::serial();
    let _asks = crate::packages::tests::left_out::AsksCommits::new();
    let rig = as_a_tool_leaves_it();
    let before = everything(&rig);
    let (work, project) = (rig.root.join("w"), rig.project());
    let none = BTreeMap::new();
    let stage = Stage::create_masked_on_image(&work, "r", Some(&project), &none, None, &[], 16);
    let mut stage = stage.unwrap();
    stage.masked.sort();
    assert_eq!(stage.masked, LEFT_OUT);
    assert!(LEFT_OUT.iter().all(|path| !stage.dir().join(path).exists()));
    assert!(stage.dir().join("checkouts/a/x").exists());
    drop(stage);
    assert_eq!(everything(&rig), before);
}

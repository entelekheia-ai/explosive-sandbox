// SPDX-License-Identifier: Apache-2.0
//! What a stage's files hash to, when they are read again, and what a run is said to have changed.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::atomic::Ordering;

use super::*;

/// A project and the directories its stages and its cache are in.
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

    fn hash<'a>(&self, stage: &'a Stage, secure: bool) -> (&'a Contents, usize) {
        let before = reads();
        let contents = stage.hash(&Reading {
            project: Some(&self.project()),
            cache: &self.root.join("cache"),
            secure,
            cancelled: NEVER,
        });
        (contents, reads() - before)
    }

    /// The root folder's hash in a stage of its own, and how many files were read for it.
    fn root_hash(&self) -> (String, usize) {
        let stage = self.stage(&[]);
        let (contents, read) = self.hash(&stage, false);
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

/// Until what was just written can be cached: its `ctime` must be a second older than the copy.
fn settle() {
    std::thread::sleep(Duration::from_millis(1100));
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
    let (contents, _) = rig.hash(&stage, false);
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

/// Class: an unchanged file read again, or a changed one that is not.
#[test]
fn only_what_changed_since_the_last_run_is_read() {
    let rig = Rig::new(&[("a", "1"), ("d/b", "2"), ("d/c", "3"), (".git/index", "4")]);
    settle();
    let (first, read) = rig.root_hash();
    assert_eq!(read, 4);
    let stage = rig.stage(&[]);
    let (contents, read) = rig.hash(&stage, false);
    assert_eq!((hex(&contents.ids[""]), read), (first.clone(), 0));
    // Nor is anything read to say that the run changed nothing.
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

    rig.write("d/b", "5");
    settle();
    let (second, read) = rig.root_hash();
    assert_eq!(read, 1);
    assert_ne!(first, second);

    // Another content of the same size, with the date it had: what an installer that fixes dates writes.
    let path = rig.project().join("d/c");
    set_mtime(&path, 1_000_000_000);
    settle();
    let (third, read) = rig.root_hash();
    assert_eq!((third, read), (second.clone(), 1));
    std::fs::write(&path, "9").unwrap();
    set_mtime(&path, 1_000_000_000);
    settle();
    let (fourth, read) = rig.root_hash();
    assert_eq!(read, 1);
    assert_ne!(second, fourth);
}

/// Class: a hash kept for bytes that may not be the original's.
#[test]
fn a_hash_is_kept_only_for_a_settled_copy_of_the_original() {
    // Written within the second before the copy began.
    let rig = Rig::new(&[("a", "1")]);
    settle();
    rig.write("b", "2");
    assert_eq!((rig.root_hash().1, rig.root_hash().1), (2, 1));
    settle();
    assert_eq!((rig.root_hash().1, rig.root_hash().1), (1, 0));
    // Written in the stage in the place of the original, with its size.
    let stage = rig.stage(&[("a", "x")]);
    let (contents, read) = rig.hash(&stage, false);
    assert_eq!(read, 1);
    assert_eq!(contents.ids["a"], tree::object("blob", b"x").unwrap());
    drop(stage);
    let stage = rig.stage(&[]);
    let (contents, read) = rig.hash(&stage, false);
    assert_eq!(read, 0);
    assert_eq!(contents.ids["a"], tree::object("blob", b"1").unwrap());
    // Changed between the copy and the hashing: the stage has the old bytes, the original a new time.
    drop(stage);
    let stage = rig.stage(&[]);
    rig.write("b", "3");
    let (contents, _) = rig.hash(&stage, false);
    assert_eq!(contents.ids["b"], tree::object("blob", b"2").unwrap());
    drop(stage);
    settle();
    let stage = rig.stage(&[]);
    let (contents, read) = rig.hash(&stage, false);
    assert_eq!(contents.ids["b"], tree::object("blob", b"3").unwrap());
    assert_eq!(read, 1);
}

#[test]
fn a_secure_run_writes_no_cache() {
    let rig = Rig::new(&[("a", "1")]);
    settle();
    let stage = rig.stage(&[]);
    assert_eq!(rig.hash(&stage, true).1, 1);
    assert!(!rig.root.join("cache").exists());
}

/// Class: a tree of which a part was not read, given a hash all the same.
#[test]
fn a_part_that_was_not_read_leaves_no_hash_above_it() {
    let rig = Rig::new(&[("a", "1"), ("d/b", "2")]);
    settle();
    let hash = |stage: &Stage, budget, cancelled| {
        let reading = Reading {
            project: Some(&rig.project()),
            cache: &rig.root.join("cache"),
            secure: false,
            cancelled,
        };
        stage.hash_now(&reading, budget)
    };
    let stage = rig.stage(&[]);
    let late = hash(&stage, Duration::ZERO, NEVER);
    assert_eq!(late.gap, Some(Gap::OutOfTime));
    assert!(!late.ids.contains_key(""));
    drop(stage);

    // The clone of a project with a file its owner cannot read is refused, so it is shut in the stage.
    let shut = |path: &str| {
        let stage = rig.stage(&[]);
        std::fs::set_permissions(stage.dir().join(path), PermissionsExt::from_mode(0o000)).unwrap();
        hash(&stage, tree::BUDGET, NEVER)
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
    rig.hash(&stage, false);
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

/// Class: a list the workload makes as long as it likes.
#[test]
fn the_changes_are_all_counted_and_listed_up_to_a_bound() {
    let rig = Rig::new(&[]);
    let stage = rig.stage(&[]);
    rig.hash(&stage, false);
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
        rig.hash(&stage, false);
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
    rig.hash(&stage, false);
    stage.unsettle();
    stage.changed_files(1024);
    assert_eq!(changes(&stage).incomplete, Some(Gap::Unreadable));
}

/// Class: a listing as large as the project or the workload makes it.
#[test]
fn a_walk_stops_at_its_bounds_and_says_so() {
    let rig = Rig::new(&[("a", "1"), ("b", "2"), ("c", "3")]);
    let root = open_dir(&rig.project()).unwrap();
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
    let root = open_dir(&rig.project()).unwrap();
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

// SPDX-License-Identifier: Apache-2.0
//! The members of stages made from real repositories, hostile ones included.

use std::collections::BTreeMap;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use super::*;
use crate::packages::npm::tests::{Npm, managers};
use crate::stage::Stage;
use crate::state::Packages;

pub(crate) struct Rig {
    _temp: tempfile::TempDir,
    root: PathBuf,
}

impl Rig {
    /// A repository `p` with one commit of `files`.
    pub(crate) fn new(files: &[(&str, &str)]) -> Rig {
        let rig = Rig::bare();
        git(&rig.at("p"), &["init", "-q", "-b", "main"]);
        rig.write(files);
        rig.commit();
        rig
    }

    /// A repository `p` with one commit of `src/x`, which holds `1`: what [`Rig::new`] makes of that file, as a folder of its own, cloned
    /// from one made once for all the tests of the process. Panics when the clone fails, as on a volume that is not APFS.
    pub(crate) fn of_one_file() -> Rig {
        use std::os::unix::ffi::OsStrExt;
        // Kept for the whole process and never deleted: a static is not dropped.
        static MADE: std::sync::OnceLock<Rig> = std::sync::OnceLock::new();
        let made = MADE.get_or_init(|| Rig::new(&[("src/x", "1")]));
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        let c = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        let (from, to) = (c(&made.at("p")), c(&root.join("p")));
        // SAFETY: two paths that end in a NUL. A clone of a folder takes what is in it too.
        let cloned = unsafe { libc::clonefile(from.as_ptr(), to.as_ptr(), 0) };
        assert_eq!(cloned, 0, "{}", std::io::Error::last_os_error());
        Rig { _temp: temp, root }
    }

    /// A folder `p` that is no repository.
    pub(crate) fn bare() -> Rig {
        let temp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(temp.path()).unwrap();
        std::fs::create_dir(root.join("p")).unwrap();
        Rig { _temp: temp, root }
    }

    pub(crate) fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    pub(crate) fn write(&self, files: &[(&str, &str)]) {
        for (path, content) in files {
            let path = self.at("p").join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
    }

    pub(crate) fn commit(&self) {
        git(&self.at("p"), &["add", "-A", "-f"]);
        git(&self.at("p"), &["commit", "-q", "--allow-empty", "-m", "x"]);
    }

    pub(crate) fn head(&self) -> String {
        format!(
            "ref:folder:x;state=git:{}",
            git(&self.at("p"), &["rev-parse", "HEAD"])
        )
    }

    fn members(&self) -> Members {
        self.members_of(&self.at("p"), &[])
    }

    pub(crate) fn members_of(&self, project: &Path, masks: &[&str]) -> Members {
        self.composed(project, masks).0
    }

    /// The members of a stage of `project`, and what is said of its packages.
    pub(crate) fn composed(&self, project: &Path, masks: &[&str]) -> (Members, Option<Packages>) {
        let (members, provenance) = self.staged(Some(project), &[], masks, None);
        (members, provenance.packages)
    }

    /// The members of a stage of `project` with the files of a spec `inline`, and what is said of it.
    pub(crate) fn staged(
        &self,
        project: Option<&Path>,
        inline: &[(&str, &str)],
        masks: &[&str],
        cwd: Option<&str>,
    ) -> (Members, crate::state::Provenance) {
        let masks: Vec<_> = masks.iter().map(|m| (*m).to_owned()).collect();
        let inline = inline
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect::<BTreeMap<_, _>>();
        let work = self.at("w");
        let stage = Stage::create_masked(&work, "r", project, &inline, cwd, &masks).unwrap();
        stage.hash(
            &managers(Some(&self.at("npm")), Some(&self.at("pnpm"))),
            &|| false,
        );
        let members = stage.members(("folder", "x"), &|| false).unwrap();
        assert_eq!(members.root, ref_id::digest(&members.list).unwrap());
        (members.clone(), stage.provenance().unwrap())
    }

    /// The hash the member of the package at `path` has.
    pub(crate) fn package(&self, path: &str) -> Id {
        let end = format!("#{path};");
        let (members, _) = self.composed(&self.at("p"), &[]);
        let member = members.list.iter().find(|m| m.contains(&end)).unwrap();
        let hash = member.split("swh:1:dir:").nth(1).unwrap();
        crate::repo::id_of(&hash[..40]).unwrap()
    }

    /// The members after the commit, which must be the first.
    fn differences(&self) -> Vec<String> {
        let mut members = self.members();
        assert_eq!(members.no_commit, None);
        assert_eq!(members.list.remove(0), self.head());
        members.list
    }
}

/// Runs git with none of the machine's configuration, and gives what it printed.
pub(crate) fn git(at: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(at)
        .args(["-c", "user.name=x", "-c", "user.email=x@example.com"])
        .args(["-c", "protocol.file.allow=always"])
        // No maintenance in the background, which would write in .git while a look at the project lists it.
        .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn cnt(content: &str) -> String {
    let id = crate::stage::tree::object("blob", content.as_bytes()).unwrap();
    format!("ref:folder:x;state=swh:1:cnt:{}", hex(&id))
}

#[test]
fn a_clean_checkout_is_its_commit_and_each_difference_a_member() {
    let rig = Rig::new(&[
        ("src/a.rs", "a"),
        ("src/b.rs", "b"),
        ("src/deep/c.rs", "c"),
        ("run", "r"),
        ("gone/x", "1"),
        (".env", "s"),
        ("été;kind=link", "n"),
    ]);
    symlink("src", rig.at("p/link")).unwrap();
    rig.commit();
    assert_eq!(rig.differences(), Vec::<String>::new());

    rig.write(&[
        ("src/a.rs", "A"),
        ("src/new.rs", "n"),
        ("notes/one", "1"),
        ("notes/two", "2"),
    ]);
    std::fs::remove_dir_all(rig.at("p/gone")).unwrap();
    std::fs::set_permissions(rig.at("p/run"), PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::remove_file(rig.at("p/link")).unwrap();
    symlink("run", rig.at("p/link")).unwrap();
    let mut members = rig.members_of(&rig.at("p"), &[".env"]);
    assert_eq!(members.list.remove(0), rig.head());
    let notes = members
        .list
        .iter()
        .find(|m| m.contains("notes"))
        .unwrap()
        .clone();
    assert!(
        notes.starts_with("ref:folder:x;state=swh:1:dir:") && notes.ends_with("#notes;kind=dir")
    );
    let mut want = vec![
        format!("{}#src/a.rs", cnt("A")),
        format!("{}#src/new.rs", cnt("n")),
        format!("{}#run;kind=exec", cnt("r")),
        format!("{}#link;kind=link", cnt("run")),
        "ref:folder:x;state=none#.env;kind=absent".to_owned(),
        "ref:folder:x;state=none#gone;kind=absent".to_owned(),
        notes.clone(),
    ];
    want.sort();
    assert_eq!(members.list, want);

    // A folder committed later as it was has the hash its member had.
    rig.commit();
    let tree = git(&rig.at("p"), &["rev-parse", "HEAD:notes"]);
    assert!(
        notes.contains(&format!("swh:1:dir:{tree}#")),
        "{notes} {tree}"
    );
}

/// Objects as git keeps them once it has packed them: as deltas of each other, in packs, with the branch in
/// `packed-refs`.
#[test]
fn a_packed_repository_reads_as_a_loose_one() {
    let rig = Rig::bare();
    git(&rig.at("p"), &["init", "-q", "-b", "main"]);
    let names: Vec<String> = (0..400).map(|n| format!("d/file-{n}")).collect();
    let files: Vec<_> = names.iter().map(|n| (n.as_str(), "x")).collect();
    rig.write(&files);
    rig.commit();
    for name in &names[..5] {
        rig.write(&[(name, "y")]);
        rig.commit();
    }
    let loose = rig.members();
    git(&rig.at("p"), &["gc", "-q", "--aggressive", "--prune=now"]);
    let head = git(&rig.at("p"), &["rev-parse", "HEAD:d"]);
    let kinds = git(
        &rig.at("p"),
        &[
            "cat-file",
            "--batch-all-objects",
            "--batch-check=%(objectname) %(deltabase)",
        ],
    );
    let deltas = kinds
        .lines()
        .filter(|l| !l.ends_with(&"0".repeat(40)))
        .count();
    assert!(deltas > 0 && kinds.contains(&head));
    assert!(!rig.at("p/.git/refs/heads/main").exists());
    let commits: Vec<_> = (0..6)
        .map(|back| git(&rig.at("p"), &["rev-parse", &format!("HEAD~{back}")]))
        .collect();
    // Each commit is asked for, so the trees that are deltas are read.
    for (back, commit) in commits.iter().enumerate() {
        git(&rig.at("p"), &["update-ref", "--no-deref", "HEAD", commit]);
        git(&rig.at("p"), &["pack-refs", "--all"]);
        let members = rig.members();
        assert_eq!(members.no_commit, None, "{back}");
        assert_eq!(members.list.len(), 1 + back.min(5), "{back}");
    }
    assert_eq!(loose.list.len(), 1);
}

/// The ends of `members`, from the path on, with how each is frozen.
fn ends(members: &[String]) -> Vec<String> {
    let mut ends: Vec<_> = members
        .iter()
        .filter(|m| !m.contains(";state=git:") && !m.ends_with("#package-lock.json"))
        .map(|m| {
            let (subject, rest) = m.split_once(";state=").unwrap();
            let at = rest.find(['#', ';']).unwrap();
            let (kind, path) = (&rest[..at.min(9)], &rest[at..]);
            format!("{} {kind} {path}", subject.trim_start_matches("ref:"))
        })
        .collect();
    ends.sort();
    ends
}

/// Class: a package that reads as the published one and is not. The three standings, each in a form of its own.
#[test]
fn only_a_package_as_published_has_the_registrys_name() {
    let rig = Rig::new(&[(".gitignore", "node_modules\n"), ("a", "1")]);
    let npm = Npm::new(&rig);
    let files = |name: &str| vec![("index.js".to_owned(), format!("// {name}"))];
    let packages = [
        ("node_modules/@s/good", "@s/good", true),
        ("node_modules/bad", "bad", true),
        ("node_modules/bad/node_modules/inner", "inner", true),
        ("node_modules/far", "far", false),
    ];
    for (folder, name, cached) in packages {
        npm.install(folder, name, "1.0.0", &files(name), cached);
    }
    npm.write_lock();
    let clean = ends(&rig.members().list);
    let pkg = |name: &str, at: &str| {
        format!(
            "pkg:npm/{name}@1.0.0 swh:1:dir ;corpus=node_modules/{at}/package.json;lock=package-lock.json"
        )
    };
    let far = "folder:x swh:1:dir #node_modules/far;kind=claimed;manager=npm;claims=far@1.0.0;lock=package-lock.json";
    let good = [
        pkg("%40s/good", "@s/good"),
        pkg("inner", "bad/node_modules/inner"),
    ];
    assert_eq!(
        clean,
        [
            far.to_owned(),
            good[0].clone(),
            pkg("bad", "bad"),
            good[1].clone()
        ]
    );

    let hash = |members: &Members, end: &str| {
        let member = members.list.iter().find(|m| m.ends_with(end)).unwrap();
        member.split_once("swh:1:dir:").unwrap().1[..40].to_owned()
    };
    let before = rig.members();
    rig.write(&[("node_modules/bad/index.js", "edited")]);
    let after = rig.members();
    let bad = "folder:x swh:1:dir #node_modules/bad;kind=altered;manager=npm;claims=bad@1.0.0";
    assert_eq!(
        ends(&after.list),
        [
            bad.to_owned(),
            far.to_owned(),
            good[0].clone(),
            good[1].clone()
        ]
    );
    // What is installed in a package is no part of its hash, and has a member of its own.
    let inner = "corpus=node_modules/bad/node_modules/inner/package.json;lock=package-lock.json";
    assert_eq!(hash(&before, inner), hash(&after, inner));
    let of_bad = "corpus=node_modules/bad/package.json;lock=package-lock.json";
    let bad_before = hash(&before, of_bad);
    rig.write(&[
        ("node_modules/bad/index.js", "// bad"),
        ("node_modules/bad/node_modules/loose.js", "x"),
    ]);
    let again = rig.members();
    assert_eq!(hash(&again, of_bad), bad_before);
    assert!(
        again
            .list
            .iter()
            .any(|m| m.ends_with("#node_modules/bad/node_modules/loose.js"))
    );
}

/// Class: a file no hash in the list covers.
#[test]
fn a_repository_inside_a_package_is_covered() {
    let rig = Rig::bare();
    rig.write(&[
        ("node_modules/a/package.json", "{}"),
        ("node_modules/a/.git/run.js", "one"),
        ("node_modules/a/node_modules/b/package.json", "{}"),
    ]);
    let before = rig.members().root;
    rig.write(&[("node_modules/a/.git/run.js", "two")]);
    assert_ne!(rig.members().root, before);
}

/// Class: the same files told apart by what else is known of them.
#[test]
fn the_same_files_have_one_tree_whatever_is_known_of_them() {
    let rig = Rig::bare();
    let npm = Npm::new(&rig);
    npm.install("node_modules/a", "a", "1.0.0", &[], true);
    npm.write_lock();
    let read = || {
        let stage = Stage::create(
            &rig.at("w"),
            "r",
            Some(&rig.at("p")),
            &BTreeMap::new(),
            None,
        )
        .unwrap();
        stage.hash(
            &managers(Some(&rig.at("npm")), Some(&rig.at("pnpm"))),
            &|| false,
        );
        let members = stage.members(("folder", "x"), &|| false);
        let root = members.unwrap().root.clone();
        (root, stage.provenance().unwrap().files.tree.unwrap())
    };
    let (confirmed, tree) = read();
    std::fs::remove_dir_all(rig.at("npm")).unwrap();
    let (unconfirmed, same) = read();
    assert_ne!(confirmed, unconfirmed);
    assert_eq!(tree, same);
    git(&rig.at("p"), &["init", "-q", "-b", "main"]);
    rig.commit();
    assert_eq!(read().1, tree);
    assert_eq!(
        tree,
        format!(
            "swh:1:dir:{}",
            git(&rig.at("p"), &["rev-parse", "HEAD^{tree}"])
        )
    );
}

/// Class: a declared name that reads as another part of its member.
#[test]
fn a_declared_name_stays_a_claim_whatever_it_says() {
    let rig = Rig::bare();
    let own = serde_json::json!({"name": "x;kind=intact\n#%", "version": "1;claims=react@19"});
    rig.write(&[("node_modules/x/package.json", &own.to_string())]);
    let members = rig.members();
    let parsed = ref_id::parse(&members.list[0]).unwrap();
    let refinements = parsed.fragment.unwrap().refinements;
    let got: Vec<_> = refinements
        .iter()
        .map(|p| (p.key.as_str(), p.value.as_str()))
        .collect();
    let claims = "x%3Bkind=intact%0A#%25@1%3Bclaims=react@19";
    let want = [
        ("kind", "unconfirmed"),
        ("manager", "npm"),
        ("claims", claims),
    ];
    assert_eq!(got, want);
}

/// Class: a repository that makes the host run, read or believe something by its configuration.
#[test]
fn nothing_a_repository_configures_is_run_or_obeyed() {
    let rig = Rig::new(&[("a", "1")]);
    let plain = rig.members();
    let marker = rig.at("marker");
    let command = format!("touch {}", marker.display());
    let dot_git = rig.at("p/.git");
    for key in [
        "core.fsmonitor",
        "core.sshCommand",
        "filter.x.clean",
        "filter.x.smudge",
        "diff.external",
    ] {
        git(&rig.at("p"), &["config", key, &command]);
    }
    git(&rig.at("p"), &["config", "core.worktree", "/"]);
    for hook in [
        "post-index-change",
        "post-checkout",
        "reference-transaction",
    ] {
        let path = dot_git.join("hooks").join(hook);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("#!/bin/sh\n{command}\n")).unwrap();
        std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
    }
    std::fs::create_dir_all(dot_git.join("info")).unwrap();
    std::fs::write(dot_git.join("info/attributes"), "* filter=x\n").unwrap();
    std::fs::write(dot_git.join("objects/info/alternates"), "/nowhere\n").unwrap();
    assert_eq!(rig.members(), plain);
    assert!(!marker.exists());
}

/// Class: a repository that serves something else under the name of a commit.
#[test]
fn an_object_that_is_not_what_its_name_says_gives_no_commit() {
    let rig = Rig::new(&[("a", "1")]);
    let known = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    rig.write(&[("a", "2")]);
    rig.commit();
    let object = |id: &str| rig.at("p/.git/objects").join(&id[..2]).join(&id[2..]);
    let other = git(&rig.at("p"), &["rev-parse", "HEAD"]);
    // The commit `known`, whose object now holds the commit of the changed file.
    let bytes = std::fs::read(object(&other)).unwrap();
    std::fs::remove_file(object(&known)).unwrap();
    std::fs::write(object(&known), bytes).unwrap();
    std::fs::write(rig.at("p/.git/HEAD"), format!("{known}\n")).unwrap();
    let members = rig.members();
    assert_eq!(members.no_commit, Some(NoCommit::Unreadable));
    assert_eq!(members.list, [format!("{}#a", cnt("2"))]);
}

/// Class: a repository that makes the host wait.
#[test]
fn pipes_and_loops_in_a_repository_end_with_no_commit() {
    let fifo = |path: &Path| {
        let _ = std::fs::remove_file(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let status = Command::new("mkfifo").arg(path).status().unwrap();
        assert!(status.success());
    };
    let started = Instant::now();
    // The clone has no pipe in it, so each is put after the stage is made, where the original is read.
    let read = |spoil: &dyn Fn(&Path)| {
        let rig = Rig::new(&[("a", "1")]);
        spoil(&rig.at("p/.git"));
        let repo = Repo::of(&rig.at("p"), crate::repo::BUDGET).unwrap();
        repo.head().and_then(|head| repo.tree_of(head))
    };
    let head_object = |git_dir: &Path| {
        let id = git(git_dir.parent().unwrap(), &["rev-parse", "HEAD"]);
        git_dir.join("objects").join(&id[..2]).join(&id[2..])
    };
    assert!(read(&|_| ()).is_ok());
    assert_eq!(
        read(&|g| fifo(&g.join("HEAD"))),
        Err(NoCommit::NoSuchCommit)
    );
    assert_eq!(read(&|g| fifo(&head_object(g))), Err(NoCommit::Unreadable));
    let packed = |g: &Path| {
        fifo(&g.join("objects/pack/pack-1.idx"));
        std::fs::remove_file(head_object(g)).unwrap();
    };
    assert_eq!(read(&packed), Err(NoCommit::Unreadable));
    assert_eq!(
        read(&|g| {
            git(g.parent().unwrap(), &["gc", "-q"]);
            for file in std::fs::read_dir(g.join("objects/pack")).unwrap().flatten() {
                if file.path().extension().is_some_and(|e| e == "pack") {
                    fifo(&file.path());
                }
            }
        }),
        Err(NoCommit::Unreadable)
    );
    // A reference that names itself, and one that leaves its folder.
    for head in [
        "ref: refs/heads/main",
        "ref: refs/../../secret",
        "ref: HEAD",
        "",
        "zz",
    ] {
        let spoil = |g: &Path| {
            std::fs::write(g.join("HEAD"), head).unwrap();
            std::fs::write(g.join("refs/heads/main"), "ref: refs/heads/main\n").unwrap();
        };
        assert_eq!(read(&spoil), Err(NoCommit::NoSuchCommit), "{head}");
    }
    assert!(started.elapsed() < Duration::from_secs(20));
}

#[test]
fn worktrees_submodules_subfolders_and_nested_repositories() {
    let rig = Rig::new(&[("a", "1"), ("sub/b", "2")]);
    // A linked worktree on a branch of its own.
    git(
        &rig.at("p"),
        &["worktree", "add", "-q", "-b", "side", "../side"],
    );
    std::fs::write(rig.at("side/a"), "3").unwrap();
    git(&rig.at("side"), &["commit", "-q", "-am", "side"]);
    let side = rig.members_of(&rig.at("side"), &[]);
    let at_side = git(&rig.at("side"), &["rev-parse", "HEAD"]);
    assert_eq!(side.list, [format!("ref:folder:x;state=git:{at_side}")]);
    // A project that is a folder of its repository.
    let below = rig.members_of(&rig.at("p/sub"), &[]);
    assert_eq!(below.list, [format!("{}#sub;kind=base", rig.head())]);
    std::fs::create_dir(rig.at("p/other")).unwrap();
    let untracked = rig.members_of(&rig.at("p/other"), &[]);
    assert_eq!(
        (untracked.list.len(), untracked.no_commit),
        (0, Some(NoCommit::NoSuchCommit))
    );
    std::fs::remove_dir(rig.at("p/other")).unwrap();
    // A submodule is a folder of its own, checked out or not, and so is a repository nobody declared.
    let inner = Rig::new(&[("i", "1")]);
    git(
        &rig.at("p"),
        &[
            "submodule",
            "--quiet",
            "add",
            inner.at("p").to_str().unwrap(),
            "mod",
        ],
    );
    rig.commit();
    let nested = rig.at("p/nested");
    git(
        &rig.at("p"),
        &["clone", "-q", inner.at("p").to_str().unwrap(), "nested"],
    );
    let ends: Vec<_> = rig
        .differences()
        .iter()
        .map(|m| m.rsplit_once('#').unwrap().1.to_owned())
        .collect();
    assert_eq!(ends.len(), 2);
    assert!(
        ends.contains(&"mod;kind=dir".to_owned()) && ends.contains(&"nested;kind=dir".to_owned())
    );
    std::fs::remove_dir_all(nested).unwrap();
}

#[test]
fn without_a_repository_the_root_folders_entries_are_the_members() {
    let rig = Rig::bare();
    rig.write(&[("a", "1"), ("d/b", "2"), ("d/e/c", "3")]);
    let members = rig.members();
    assert_eq!(members.no_commit, Some(NoCommit::NoRepository));
    assert_eq!(members.list.len(), 2);
    assert!(members.list[0].contains("#a") || members.list[1].contains("#a"));
    git(&rig.at("p"), &["init", "-q"]);
    assert_eq!(rig.members().no_commit, Some(NoCommit::NoSuchCommit));
    assert_eq!(
        rig.members().root,
        members.root,
        "`.git` is not in the root"
    );
}

/// Class: a list as long as the project makes it.
#[test]
fn the_members_have_a_bound_and_folders_stand_for_the_rest() {
    let rig = Rig::new(&[("d/e/one", "1"), ("d/f/one", "1"), ("top", "1")]);
    let many = |folder: &str| {
        for n in 0..8000 {
            std::fs::write(rig.at("p").join(folder).join(format!("{n:04}")), "x").unwrap();
        }
    };
    many("d/e");
    let bytes = |members: &Members| members.list.iter().map(|m| json_len(m) + 1).sum::<usize>();
    let coarse = rig.members();
    assert!(coarse.coarse && coarse.no_commit.is_none());
    assert_eq!(coarse.list.len(), 2, "{:?}", coarse.list);
    assert!(coarse.list[1].ends_with("#d/e;kind=dir"));
    many("");
    let root = rig.members();
    assert!(root.coarse && bytes(&root) <= MAX_BYTES);
    assert_eq!(root.list.len(), 1);
    assert!(root.list[0].starts_with("ref:folder:x;state=swh:1:dir:"));
    assert_ne!(root.root, coarse.root);
}

/// Class: a project that makes the host work on its list as long as it likes.
#[test]
fn a_list_that_is_late_is_none() {
    let rig = Rig::bare();
    rig.write(&[("a", "1")]);
    let project = rig.at("p");
    let stage = Stage::create(&rig.at("w"), "r", Some(&project), &BTreeMap::new(), None).unwrap();
    let contents = stage.hash(&managers(None, None), &|| false);
    let compose = |late: &dyn Fn() -> bool| {
        let none = Err(NoCommit::NoRepository);
        super::compose(("folder", "x"), stage.entries(), contents, none, late)
    };
    assert!(compose(&|| false).is_ok());
    assert_eq!(compose(&|| true), Err(Incomplete::OutOfTime));
}

/// Class: the same files with two roots, by how fast the machine was.
#[test]
fn a_repository_that_is_too_slow_gives_no_list() {
    let rig = Rig::new(&[("a", "1")]);
    let project = rig.at("p");
    let stage = Stage::create(&rig.at("w"), "r", Some(&project), &BTreeMap::new(), None).unwrap();
    let contents = stage.hash(&managers(None, None), &|| false);
    let slow = Repo::of(&project, Duration::ZERO);
    let entries = stage.entries();
    let got = super::compose(("folder", "x"), entries, contents, slow, &|| false);
    assert_eq!(got, Err(Incomplete::OutOfTime));
}

/// The time a stage took to make and to hash is not taken from its composition's.
#[test]
fn a_stage_that_was_slow_to_hash_still_has_its_members() {
    let rig = Rig::new(&[("a", "1")]);
    let project = rig.at("p");
    let stage = Stage::create(&rig.at("w"), "r", Some(&project), &BTreeMap::new(), None).unwrap();
    stage.hash(&managers(None, None), &|| false);
    std::thread::sleep(crate::stage::COMPOSING + Duration::from_millis(200));
    let members = stage.members(("folder", "x"), &|| false);
    assert_eq!(members.unwrap().list, [rig.head()]);
}

/// Class: a repository left out of the root under a name that is not its own. A volume that ignores case finds `.GIT` as
/// the repository; only `.git` is left out, so what is in `.GIT` is in a member.
#[test]
fn a_repository_by_another_case_is_covered() {
    let rig = Rig::new(&[("a", "1")]);
    std::fs::rename(rig.at("p/.git"), rig.at("p/moved")).unwrap();
    std::fs::rename(rig.at("p/moved"), rig.at("p/.GIT")).unwrap();
    let before = rig.members();
    assert!(
        before.list.iter().any(|m| m.ends_with("#.GIT;kind=dir")),
        "{before:?}"
    );
    std::fs::write(rig.at("p/.GIT/hidden"), "x").unwrap();
    assert_ne!(rig.members().root, before.root);
}

/// Class: a repository that sends the reader elsewhere on the disk.
#[test]
fn a_link_inside_a_repository_is_not_followed() {
    for part in ["objects", "refs", "refs/heads"] {
        let (rig, other) = (Rig::new(&[("a", "1")]), Rig::new(&[("a", "2")]));
        let path = rig.at("p/.git").join(part);
        std::fs::remove_dir_all(&path).unwrap();
        symlink(other.at("p/.git").join(part), &path).unwrap();
        assert!(rig.members().no_commit.is_some(), "{part}");
    }
}

/// The reader gives what git does, for every commit and tree of a repository with merges, tags and packs.
#[test]
fn commits_and_trees_read_as_git_reads_them() {
    let rig = Rig::new(&[("a", "1"), ("d/é", "2"), ("d/e/f", "3")]);
    let p = rig.at("p");
    let run = |args: &[&str]| git(&p, args);
    symlink("a", p.join("l")).unwrap();
    for n in 0..20 {
        run(&["checkout", "-q", "-b", &format!("b{n}"), "main"]);
        rig.write(&[(&format!("d/n{n}"), "x")]);
        rig.commit();
        run(&["checkout", "-q", "main"]);
        run(&["merge", "-q", "--no-ff", "-m", "m", &format!("b{n}")]);
    }
    let check = || {
        let repo = Repo::of(&p, crate::repo::BUDGET * 10).unwrap();
        let mut read = 0;
        for line in run(&["rev-list", "--all", "--format=%T", "--no-commit-header"]).lines() {
            read += 1;
            for tree in run(&["ls-tree", "-r", "-d", "--object-only", line])
                .lines()
                .chain([line])
            {
                let ours: Vec<String> = repo
                    .tree(crate::repo::id_of(tree).unwrap())
                    .unwrap()
                    .iter()
                    .map(|e| {
                        format!(
                            "{:?} {} {}",
                            e.mode,
                            hex(&e.id),
                            String::from_utf8_lossy(&e.name)
                        )
                    })
                    .collect();
                let git: Vec<String> = run(&["ls-tree", "-z", tree])
                    .split_terminator('\0')
                    .map(|line| {
                        let (kind, name) = line.split_once('\t').unwrap();
                        let mut kind = kind.split(' ');
                        let mode = match kind.next().unwrap() {
                            "040000" => Mode::Dir,
                            "120000" => Mode::Link,
                            mode => Mode::File {
                                exec: mode == "100755",
                            },
                        };
                        format!("{mode:?} {} {name}", kind.nth(1).unwrap())
                    })
                    .collect();
                assert_eq!(ours, git);
            }
        }
        for name in run(&["rev-list", "--all"]).lines().chain(["b3", "main"]) {
            let id = repo.resolve(name).unwrap();
            assert_eq!(hex(&id), run(&["rev-parse", &format!("{name}^{{commit}}")]));
            let tree = run(&["rev-parse", &format!("{name}^{{tree}}")]);
            assert_eq!(hex(&repo.tree_of(id).unwrap()), tree);
        }
        read
    };
    assert_eq!(check(), 41);
    run(&["gc", "-q", "--aggressive", "--prune=now"]);
    assert_eq!(check(), 41);
}

/// Class: a file's name that reads as another member.
#[test]
fn every_path_gives_a_member_of_its_own_that_reads_back() {
    let parts: [&[u8]; 16] = [
        b"a",
        b";",
        b"%",
        b"\n",
        b"\r",
        b"#",
        b"=",
        b"3B",
        b"kind=link",
        b" ",
        b"\xff",
        b"\xc3",
        "é".as_bytes(),
        "\u{2028}".as_bytes(),
        "\u{85}".as_bytes(),
        b"/",
    ];
    let id = [7; 20];
    let mut seen = HashMap::new();
    let (entries, contents) = Default::default();
    let tree = Tree::new(&entries, &contents);
    for a in parts {
        for b in parts {
            for c in parts {
                let path = [a, b, c].concat();
                let what = What::File { id, exec: false };
                let member = tree.member(("folder", "x"), &(path.clone(), what));
                let member = member.unwrap();
                let fragment = ref_id::parse(&member).unwrap().fragment.unwrap();
                assert!(fragment.refinements.is_empty(), "{member}");
                assert_eq!(decode(&fragment.path).as_deref(), Some(&path[..]));
                if let Some(other) = seen.insert(member, path.clone()) {
                    assert_eq!(other, path);
                }
            }
        }
    }
}

/// Class: the path of a lockfile that ends the word it is in, or reads as another. What the scheme does not take in the name of a package is
/// written as a folder's.
#[test]
fn the_path_of_a_lockfile_comes_back_as_it_is() {
    for (folder, is_named) in [
        ("plain", true),
        ("with a space", true),
        ("\u{e9}t\u{e9} \u{2028}", true),
        ("%", false),
        ("100%3B", false),
        ("a;lock=b", false),
        ("a#b", false),
        ("a\nb", false),
        ("a;b/%3B/\u{85}", false),
    ] {
        let rig = Rig::new(&[("x", "1")]);
        let npm = Npm::new(&rig);
        npm.install("node_modules/a", "a", "1.0.0", &[], true);
        npm.write_lock();
        let to = rig.at("p").join(folder);
        std::fs::create_dir_all(&to).unwrap();
        for name in ["node_modules", "package-lock.json"] {
            std::fs::rename(rig.at("p").join(name), to.join(name)).unwrap();
        }
        // Or all of the folder is one member.
        git(&to, &["add", "package-lock.json"]);
        git(&to, &["commit", "-qm", "lock"]);
        let members = rig.differences();
        let own: Vec<_> = members.iter().filter(|m| m.contains("lock=")).collect();
        let [own] = own[..] else {
            panic!("{members:?}")
        };
        assert_eq!(own.starts_with("ref:pkg:npm/a@1.0.0;"), is_named, "{own}");
        let parsed = ref_id::parse(own).unwrap();
        let found = match &parsed.fragment {
            Some(fragment) => {
                assert!(own.contains(";kind=intact;manager=npm;"), "{own}");
                fragment.refinements.last().unwrap()
            }
            None => parsed.qualifiers.last().unwrap(),
        };
        let path = format!("{folder}/package-lock.json");
        assert_eq!(found.key, "lock");
        assert_eq!(decode(&found.value).as_deref(), Some(path.as_bytes()));
    }
}

/// Each member says the lockfile that names the package, whatever else is known of it, and an altered one says none. One that nobody may be asked about says
/// besides when that lockfile has it at its host's address.
#[test]
fn a_member_has_the_lockfile_that_names_the_package() {
    let rig = Rig::new(&[("x", "1")]);
    let npm = Npm::new(&rig);
    let evil = [("index.js".to_owned(), "x".to_owned())];
    npm.install("node_modules/a", "a", "1.0.0", &evil, true);
    npm.write_lock();
    let member = || {
        let members = rig.differences();
        let own = members.iter().find(|m| m.contains("node_modules/a"));
        let own = own.unwrap().split_once("swh:1:dir:").unwrap();
        format!("{}{}", own.0, &own.1[40..])
    };
    let folder = |kind: &str, end: &str| {
        format!("ref:folder:x;state=#node_modules/a;kind={kind};manager=npm;claims=a@1.0.0{end}")
    };
    let lock = ";lock=package-lock.json";
    let pkg = format!("ref:pkg:npm/a@1.0.0;state=;corpus=node_modules/a/package.json{lock}");
    assert_eq!(member(), pkg);
    // npm's index says that the registry gave it another.
    let url = "https://registry.npmjs.org/a/-/a-1.0.0.tgz";
    npm.cache(url, b"another");
    assert_eq!(member(), folder("intact", lock));
    // The project sends npm elsewhere, so nothing says that the public registry was asked for it.
    rig.write(&[(".npmrc", "registry=https://x\n")]);
    let at_host = &format!("{lock};address=host");
    assert_eq!(member(), folder("unasked", at_host));
    rig.write(&[("node_modules/a/index.js", "y")]);
    assert_eq!(member(), folder("altered", ""));
    std::fs::remove_dir_all(rig.at("npm")).unwrap();
    assert_eq!(member(), folder("unconfirmed", at_host));
    std::fs::remove_file(rig.at("p/.npmrc")).unwrap();
    assert_eq!(member(), folder("claimed", lock));
    // The lockfile names another version.
    let own = r#"{"name":"a","version":"2.0.0"}"#;
    rig.write(&[
        ("node_modules/a/package.json", own),
        (".npmrc", "registry=https://x\n"),
    ]);
    let other = folder("unconfirmed", "").replace("a@1.0.0", "a@2.0.0");
    assert_eq!(member(), other);
}

/// The `kind` of each member by its path, for those that have a path.
fn kinds(members: &[String]) -> Vec<(String, String)> {
    let each = members.iter().filter_map(|member| {
        let (_, fragment) = member.split_once('#')?;
        let (path, rest) = fragment.split_once(';').unwrap_or((fragment, ""));
        let kind = rest.split(';').find_map(|r| r.strip_prefix("kind="));
        Some((path.to_owned(), kind.unwrap_or("").to_owned()))
    });
    let mut each: Vec<_> = each.collect();
    each.sort();
    each
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    all.iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect()
}

const TEST_FILE: (&str, &str) = (".explosive-sandbox/tests/a", "t");

#[test]
fn each_test_file_has_a_member_of_its_own_kind() {
    let rig = Rig::new(&[("src/a", "1")]);
    let manifest = r#"{"name":"x","version":"1.0.0"}"#;
    let inline = [
        TEST_FILE,
        (".explosive-sandbox/tests/.DS_Store", "\0\0\0\x01Bud1"),
        (
            ".explosive-sandbox/tests/node_modules/x/package.json",
            manifest,
        ),
        (".explosive-sandbox/notes", "n"),
        ("Sources/x.swift", "s"),
    ];
    let project = rig.at("p");
    let (members, provenance) = rig.staged(Some(&project), &inline, &[], None);
    assert_eq!(
        kinds(&members.list),
        pairs(&[
            (".explosive-sandbox/notes", ""),
            (".explosive-sandbox/tests/.DS_Store", "test"),
            (".explosive-sandbox/tests/a", "test"),
            (
                ".explosive-sandbox/tests/node_modules/x/package.json",
                "test"
            ),
            ("Sources", "dir"),
        ])
    );
    assert!(provenance.packages.is_none());
    assert_eq!(provenance.files.test_files, 3);
}

/// What the project has beside the place, uncommitted, keeps the member it has with no test file.
#[test]
fn what_is_beside_the_place_keeps_its_member() {
    let rig = Rig::new(&[("a", "1")]);
    rig.write(&[(".explosive-sandbox/journal/x", "1")]);
    let project = rig.at("p");
    let (alone, _) = rig.staged(Some(&project), &[], &[], None);
    assert_eq!(kinds(&alone.list), pairs(&[(".explosive-sandbox", "dir")]));
    let (members, _) = rig.staged(Some(&project), &[TEST_FILE], &[], None);
    assert_eq!(
        kinds(&members.list),
        pairs(&[
            (".explosive-sandbox/journal", "dir"),
            (".explosive-sandbox/tests/a", "test"),
        ])
    );
}

/// An empty folder that `cwd` makes at the place is a folder like any other.
#[test]
fn an_empty_folder_beside_the_test_files_has_its_member() {
    let rig = Rig::new(&[("a", "1")]);
    let project = rig.at("p");
    let cwd = Some(".explosive-sandbox/tests/empty");
    let (members, _) = rig.staged(Some(&project), &[TEST_FILE], &[], cwd);
    assert_eq!(
        kinds(&members.list),
        pairs(&[
            (".explosive-sandbox/tests/a", "test"),
            (".explosive-sandbox/tests/empty", "dir"),
        ])
    );
}

/// A test file is never the commit's, though the commit tracks its path with that content and the project has it deleted:
/// the hashes of the folders above are then the commit's.
#[test]
fn a_test_file_is_never_taken_for_a_tracked_one() {
    let rig = Rig::new(&[("a", "1"), TEST_FILE]);
    std::fs::remove_dir_all(rig.at("p/.explosive-sandbox")).unwrap();
    let project = rig.at("p");
    let (members, _) = rig.staged(Some(&project), &[TEST_FILE], &[], None);
    assert_eq!(
        kinds(&members.list),
        pairs(&[(".explosive-sandbox/tests/a", "test")])
    );
}

#[test]
fn test_files_have_their_members_without_a_commit_and_in_a_folder_of_a_repository() {
    let rig = Rig::new(&[("sub/a", "1")]);
    let (members, _) = rig.staged(Some(&rig.at("p/sub")), &[TEST_FILE], &[], None);
    assert_eq!(
        kinds(&members.list)
            .iter()
            .filter(|(_, kind)| kind == "test")
            .count(),
        1,
        "{:?}",
        members.list
    );
    let (members, _) = rig.staged(None, &[TEST_FILE], &[], None);
    assert_eq!(
        kinds(&members.list),
        pairs(&[(".explosive-sandbox/tests/a", "test")])
    );
}

/// Class: what the journal says of a run comes from another folder than the one that was copied, which has its path by then.
#[test]
fn a_commit_is_read_of_the_folder_that_was_copied() {
    // The project is the repository, a folder of it, or a linked worktree of it.
    for (place, project) in [
        ("p", "p"),
        ("p", "p/sub"),
        ("tree", "tree"),
        ("tree", "tree/sub"),
    ] {
        let rig = Rig::new(&[("f", "1"), ("sub/f", "1")]);
        git(&rig.at("p"), &["worktree", "add", "-q", "../tree"]);
        let stage = |name: &str| {
            let stage = Stage::create(
                &rig.at(name),
                "r",
                Some(&rig.at(project)),
                &BTreeMap::new(),
                None,
            );
            let stage = stage.unwrap();
            stage.hash(&managers(None, None), &|| false);
            stage
        };
        let of = |stage: &Stage| {
            let members = stage.members(("folder", "x"), &|| false);
            members.unwrap().clone()
        };
        let head = rig.head();
        assert!(of(&stage("w1")).list[0].starts_with(&head), "{project}");

        // Another repository has the path once the copy is made. It has the same files, in a commit of its own.
        let copied = stage("w2");
        std::fs::rename(rig.at(place), rig.at("aside")).unwrap();
        std::fs::create_dir_all(rig.at(project)).unwrap();
        let other = rig.at(place);
        git(&other, &["init", "-q", "-b", "main"]);
        for file in ["f", "sub/f"] {
            std::fs::create_dir_all(other.join(file).parent().unwrap()).unwrap();
            std::fs::write(other.join(file), "1").unwrap();
        }
        git(&other, &["add", "-A"]);
        git(&other, &["commit", "-q", "-m", "another"]);
        let found = of(&copied);
        assert_eq!(found.no_commit, Some(NoCommit::Unreadable), "{project}");
    }
}

/// The repository of a linked worktree is elsewhere, and is held to be the same one too.
#[test]
fn a_commit_is_read_of_the_repository_that_a_worktree_had() {
    let rig = Rig::new(&[("f", "1")]);
    git(&rig.at("p"), &["worktree", "add", "-q", "../tree"]);
    let project = rig.at("tree");
    let stage = |name: &str| {
        let none = BTreeMap::new();
        let stage = Stage::create(&rig.at(name), "r", Some(&project), &none, None).unwrap();
        stage.hash(&managers(None, None), &|| false);
        stage
    };
    let of = |stage: &Stage| stage.members(("folder", "x"), &|| false).unwrap().clone();
    assert_eq!(of(&stage("w1")).no_commit, None);

    let copied = stage("w2");
    std::fs::rename(rig.at("p"), rig.at("aside")).unwrap();
    git(&rig.root, &["init", "-q", "-b", "main", "p"]);
    rig.write(&[("f", "1")]);
    git(&rig.at("p"), &["add", "-A"]);
    git(&rig.at("p"), &["commit", "-q", "-m", "another"]);
    // It knows the worktree, as the one before did.
    std::fs::create_dir_all(rig.at("p/.git/worktrees")).unwrap();
    let ours = "p/.git/worktrees/tree";
    let theirs = rig.at("aside/.git/worktrees/tree");
    std::fs::create_dir(rig.at(ours)).unwrap();
    for file in ["gitdir", "commondir"] {
        std::fs::copy(theirs.join(file), rig.at(ours).join(file)).unwrap();
    }
    std::fs::write(rig.at(ours).join("HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_eq!(of(&stage("w3")).no_commit, None);
    assert_eq!(of(&copied).no_commit, Some(NoCommit::Unreadable));
}

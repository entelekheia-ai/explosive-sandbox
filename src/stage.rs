// SPDX-License-Identifier: Apache-2.0
//! The run directory: an APFS clone of the project plus the inline files, a snapshot taken before the
//! run, the changed files read after it, and its way into the trash ([`trash`]), or its removal, when the stage is dropped.
//!
//! The workload controls the run directory's contents while it runs, and this process works outside
//! the sandbox. So every host operation here goes through a directory descriptor opened with
//! `O_NOFOLLOW | O_DIRECTORY`, and every child through `openat`/`fstatat` that follows no symlink: a
//! link or a rename the workload planted can never make the host read, write or delete a path outside
//! the run. Every host read of what the workload left is bounded by the output cap.
//!
//! Layout: `<work_root>/<run_id>/` holds `project/` (the clone, the only tree diffed), `home/` and
//! `tmp/` (what `HOME` and `TMPDIR` point at). A `hard` disk run keeps `project/` inside a disk image
//! mounted at `disk/` instead ([`image`]).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use crate::compose::{self, Members};
use crate::dirs::{list_names, own};
pub(crate) use crate::dirs::{names_in, open_dir};
use crate::packages::compare::Compared;
use crate::packages::{self, Managers};
use crate::policy::Refusal;
use crate::repo::{self, NoCommit, Repo, hex};
use crate::spec::{TESTS, folded, is_test};
use crate::state::{
    ChangeKind, FileChange, FilesChanged, FilesRead, Packages, PackagesFound, Provenance,
};
use crate::verdict::ChangedFile;

pub(crate) mod image;
pub(crate) mod trash;
pub(crate) mod tree;

use tree::{Entry, Gap, Gaps, Id, Kind};

/// The directory in a run directory that says that its stage was kept ([`Stage::keep`]). The guest of a container sees
/// nothing of the run directory but `project/`, so it cannot make one.
const KEPT: &CStr = c"kept";

/// Whether the run `name` under `work_root` left its stage on purpose ([`Stage::keep`]) and is done with it, although
/// its host may still run.
pub(crate) fn was_kept(work_root: &Path, name: &str) -> bool {
    open_dir(&work_root.join(name)).is_ok_and(|run| stat_at(&run, KEPT).is_some())
}

/// `clonefileat` flag: a final symlink is cloned as a link, never followed (`<sys/clonefile.h>`).
const CLONE_NOFOLLOW: u32 = 0x0001;
/// Directories nested deeper than this are not walked: each level holds one descriptor.
const MAX_DEPTH: usize = 64;

/// One run's directory.
#[derive(Debug)]
pub struct Stage {
    root: PathBuf,
    dir: PathBuf,
    work_fd: OwnedFd,
    root_fd: OwnedFd,
    run_id: CString,
    /// What the stage held before the run.
    before: tree::Entries,
    /// What of it could not be listed.
    unlisted: Gaps,
    /// When the stage began to be made.
    begun: Instant,
    /// How long it took.
    built: Duration,
    /// The paths a mask removed.
    masked: Vec<String>,
    /// Whether test files were written below [`TESTS`], where neither the project nor the stage had anything before.
    tests: bool,
    read: OnceLock<Contents>,
    members: OnceLock<Result<Members, Gap>>,
    changes: OnceLock<FilesChanged>,
    /// Set when a process of the run may still be writing.
    unsettled: OnceLock<()>,
    /// Set when the VM that holds the stage may still run.
    kept: OnceLock<()>,
    /// Where it goes when it is dropped, in place of being deleted then.
    trash: OnceLock<PathBuf>,
    /// The directories from the run directory down to `project/`: one on the clone path, two (the
    /// mount point, then `project`) on the image path.
    project_path: Vec<CString>,
    /// The attached image of a `hard` disk run; detached before the run directory is emptied.
    image: Option<image::DiskImage>,
}

/// The hashes of what a stage held before its run.
#[derive(Debug, Default)]
pub(crate) struct Contents {
    /// The installed packages of each manager, as they compare with what was published, and what stands beside them.
    pub packages: Vec<packages::Found>,
    /// The files that are let through wherever they are ([`packages::is_tolerated`]).
    pub tolerated: HashSet<String>,
    /// The test files, by path: what the stage wrote below [`TESTS`](explosive_sandbox_core::spec::TESTS).
    pub tests: HashSet<String>,
    /// By path, of every file, symlink and folder that has one. The root's, under the empty path, does not
    /// cover the project's own `.git`.
    pub ids: HashMap<String, Id>,
    /// Why the project was not read whole.
    pub gap: Option<Gap>,
    /// The files and symlinks of the project, its `.git` left out, and their bytes.
    pub files: u64,
    pub bytes: u64,
    /// How long the hashing took.
    pub took: Duration,
}

/// How long composing the members of a stage may take.
const COMPOSING: Duration = Duration::from_secs(5);
/// The most bytes the lists of [`Packages`] have together as JSON.
const MAX_PACKAGES: usize = 64 * 1024;
/// The most bytes [`FilesChanged::files`] has as JSON.
const MAX_CHANGES: usize = 64 * 1024;
/// What a change takes there beside its path.
const CHANGE_BYTES: usize = 128;

/// The changes of a run as they are found.
struct Changes {
    found: FilesChanged,
    files: Vec<FileChange>,
    left: usize,
}

impl Changes {
    fn new() -> Changes {
        Changes {
            found: FilesChanged::default(),
            files: Vec::new(),
            left: MAX_CHANGES,
        }
    }

    fn add(&mut self, change: FileChange) {
        match change.kind {
            ChangeKind::Created => self.found.created += 1,
            ChangeKind::Modified => self.found.modified += 1,
            ChangeKind::Deleted => self.found.deleted += 1,
        }
        match self.left.checked_sub(json_len(&change.path) + CHANGE_BYTES) {
            Some(rest) => {
                self.left = rest;
                self.files.push(change);
            }
            None => self.found.cut = true,
        }
    }

    fn done(mut self) -> FilesChanged {
        self.files.sort_by(|a, b| a.path.cmp(&b.path));
        self.found.files = Some(self.files);
        self.found
    }
}

/// What the journal says of the packages of each manager that has any, by its name; `None` when there is none.
///
/// The lists of all share [`MAX_PACKAGES`]. `verify` goes by the links, so the other lists of a manager can take the room of its own links
/// and not that of another's: each has as many as it would have alone, as far as the links of all fit, in equal parts.
fn packages_found(found: &[packages::Found]) -> Option<Packages> {
    let is_any = |one: &&packages::Found| {
        !(one.packages.is_empty() && one.loose.is_empty() && one.linked.is_empty())
            || one.left_out > 0
    };
    let mut all: Vec<_> = found
        .iter()
        .filter(is_any)
        .map(|one| (one, counted(one)))
        .collect();
    let altered = |one: &packages::Found| -> Vec<_> {
        let each = one.packages.values();
        each.filter_map(|p| p.altered.clone()).collect()
    };
    let doubted = |one: &packages::Found| -> Vec<_> {
        let each = one.packages.values();
        each.filter_map(|p| p.doubted.clone()).collect()
    };
    // The links of each as it would have them alone, and the bytes they take.
    let mut links: Vec<_> = all
        .iter_mut()
        .map(|(one, said)| {
            let mut left = MAX_PACKAGES;
            packages::fit(altered(one), &mut left);
            packages::fit(doubted(one), &mut left);
            let before = left;
            let links = kept(one.linked.clone(), &mut left, said);
            (before - left, links, said)
        })
        .collect();
    // Who needs least first, so that what it leaves goes to the others.
    links.sort_by_key(|(size, ..)| *size);
    let mut left = MAX_PACKAGES;
    let mut waiting = links.len();
    for (_, links, said) in links {
        let mut part = left / waiting;
        left -= part;
        said.linked_list = kept(links.unwrap_or_default(), &mut part, said);
        left += part;
        waiting -= 1;
    }
    for (one, said) in &mut all {
        said.altered_list = kept(altered(one), &mut left, said);
    }
    for (one, said) in &mut all {
        said.doubted_list = kept(doubted(one), &mut left, said);
    }
    for (one, said) in &mut all {
        said.loose_list = kept(one.loose.clone(), &mut left, said);
    }
    let all = all.into_iter();
    let all: Packages = all
        .map(|(one, said)| (one.manager.to_owned(), said))
        .collect();
    Some(all).filter(|all| !all.is_empty())
}

/// The counts of `one`, with no list.
fn counted(one: &packages::Found) -> PackagesFound {
    let all = || one.packages.values();
    let count = |is| all().filter(|p| p.standing.is() == is).count() as u64;
    PackagesFound {
        intact: count(Compared::Intact),
        altered: count(Compared::Altered),
        unconfirmed: count(Compared::Unconfirmed) + count(Compared::Claimed),
        doubted: all().filter(|p| p.doubted.is_some()).count() as u64,
        loose: one.loose.len() as u64,
        linked: one.linked.len() as u64,
        settings: one.settings.iter().map(|word| (*word).to_owned()).collect(),
        unneeded: one.left_out,
        ..Default::default()
    }
}

/// [`packages::fit`] for a list of `said`, which says when any was cut.
fn kept<T: serde::Serialize>(
    items: Vec<T>,
    left: &mut usize,
    said: &mut PackagesFound,
) -> Option<Vec<T>> {
    let (kept, cut) = packages::fit(items, left);
    said.cut |= cut;
    Some(kept)
}

/// The bytes `text` takes as JSON, its quotes included.
pub(crate) fn json_len(text: &str) -> usize {
    serde_json::to_string(text).map_or(usize::MAX, |json| json.len())
}

/// The SWHID of the content whose hash is `id`.
pub(crate) fn swhid(kind: Kind, id: &Id) -> String {
    let name = if kind == Kind::Dir { "dir" } else { "cnt" };
    format!("swh:1:{name}:{}", hex(id))
}

impl Stage {
    /// [`Stage::create_masked`] with no masks.
    #[cfg(test)]
    pub fn create(
        work_root: &Path,
        run_id: &str,
        project: Option<&Path>,
        files: &BTreeMap<String, String>,
        cwd: Option<&str>,
    ) -> Result<Stage, Refusal> {
        let project = project.map(|project| project.canonicalize().expect("a test's project"));
        Stage::create_masked(work_root, run_id, project.as_deref(), files, cwd, &[])
    }

    /// Creates `<work_root>/<run_id>/` with `project/`, `home/` and `tmp/` inside; clones `project`
    /// into `project/` (an empty directory when `None`), removes from the clone every file, symlink or
    /// directory whose path relative to the project root matches one of `masks` (the policy's globs;
    /// see [`mask_matcher`]), then writes `files` there and makes sure `cwd` exists as a real directory
    /// inside it. A masked path is therefore absent from
    /// the run and never appears in `changed_files`; a matching inline file is the caller's own and is
    /// written. Matching ignores case, because the project's volume may.
    ///
    /// Refuses, never falling back to a copy, when the project cannot be cloned — a project on another
    /// volume than `work_root` is refused naming the volume. Refuses an inline file or `cwd` that
    /// passes through a symlink or lands on a non-regular file (a FIFO never blocks the call), a mask
    /// that is not a valid glob, a masked path that could not be removed, a test file (a key of
    /// `files` below [`TESTS`]) when the project or the stage has anything at that place under any
    /// spelling the disk can take for it, and a clone nested deeper
    /// than the walk goes (an unwalked directory could hide a masked file). A refused stage removes
    /// its directory.
    pub fn create_masked(
        work_root: &Path,
        run_id: &str,
        project: Option<&Path>,
        files: &BTreeMap<String, String>,
        cwd: Option<&str>,
        masks: &[String],
    ) -> Result<Stage, Refusal> {
        let mut masks = mask_matcher(masks)?;
        masks.extend(packages::left_out(project));
        let mut stage = Stage::open_run(work_root, run_id, &["project"])?;
        stage.fill(project, files, cwd, &masks)?;
        stage.built = stage.begun.elapsed();
        Ok(stage)
    }

    /// Creates `<work_root>/<run_id>/` and opens it; from here on dropping the half-built stage
    /// removes it. `project_path` is where `project/` will be, below the run directory.
    fn open_run(work_root: &Path, run_id: &str, project_path: &[&str]) -> Result<Stage, Refusal> {
        let begun = Instant::now();
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(work_root)
            .map_err(|e| io_refusal("create the work root", work_root, &e))?;
        if run_id.is_empty() || run_id == "." || run_id == ".." || run_id.contains('/') {
            return Err(Refusal::unkeyed(format!("run id {run_id:?} is not a name")));
        }
        let id = CString::new(run_id)
            .map_err(|_| Refusal::unkeyed(format!("run id {run_id:?} contains a NUL")))?;
        let root = work_root.join(run_id);
        let work_fd =
            open_dir(work_root).map_err(|e| io_refusal("open the work root", work_root, &e))?;
        mkdir_at(&work_fd, &id).map_err(|e| io_refusal("create the run directory", &root, &e))?;
        let root_fd = step_dir(&work_fd, &id, false)
            .map_err(|e| io_refusal("open the run directory", &root, &e))?;
        let mut dir = root.clone();
        dir.extend(project_path);
        Ok(Stage {
            dir,
            root,
            work_fd,
            root_fd,
            run_id: id,
            before: tree::Entries::new(),
            unlisted: Gaps::default(),
            begun,
            built: Duration::ZERO,
            masked: Vec::new(),
            tests: false,
            read: OnceLock::new(),
            members: OnceLock::new(),
            changes: OnceLock::new(),
            unsettled: OnceLock::new(),
            kept: OnceLock::new(),
            trash: OnceLock::new(),
            project_path: project_path
                .iter()
                .map(|c| CString::new(*c).expect("a literal without NUL"))
                .collect(),
            image: None,
        })
    }

    /// [`Stage::create_masked`] on a disk image, for a run whose disk ceiling is `hard`: creates
    /// `<work_root>/<run_id>/` with `home/` and `tmp/`, a sparse APFS image of `disk_mib` there
    /// ([`image::IMAGE_FILE`]) attached at [`image::MOUNT_DIR`], and `project/` inside the mounted
    /// volume, which [`Stage::dir`] returns. `project` is copied into it, not cloned (a clone cannot
    /// cross volumes): directories, regular files with their permission bits, and symlinks as links,
    /// never followed; any other file type is skipped and never opened; a path matching one of
    /// `masks` is never written to the image. `files` and `cwd` are written as `create_masked` writes
    /// them, and `changed_files` reads the mounted copy.
    ///
    /// Refuses as `create_masked` does, and refuses keyed `diskMiB` a project that does not fit in the
    /// image. Dropping the stage detaches the image before it removes the directory; a refused stage
    /// leaves no image attached and no directory.
    #[allow(clippy::too_many_arguments)]
    pub fn create_masked_on_image(
        work_root: &Path,
        run_id: &str,
        project: Option<&Path>,
        files: &BTreeMap<String, String>,
        cwd: Option<&str>,
        masks: &[String],
        disk_mib: u64,
    ) -> Result<Stage, Refusal> {
        let mut masks = mask_matcher(masks)?;
        masks.extend(packages::left_out(project));
        let mut stage = Stage::open_run(work_root, run_id, &[image::MOUNT_DIR, "project"])?;
        stage.fill_on_image(project, files, cwd, &masks, disk_mib)?;
        stage.built = stage.begun.elapsed();
        Ok(stage)
    }

    fn fill_on_image(
        &mut self,
        project: Option<&Path>,
        files: &BTreeMap<String, String>,
        cwd: Option<&str>,
        masks: &[glob::Pattern],
        disk_mib: u64,
    ) -> Result<(), Refusal> {
        let name = |s: &str| CString::new(s).expect("a literal without NUL");
        for sub in ["home", "tmp", image::MOUNT_DIR] {
            mkdir_at(&self.root_fd, &name(sub))
                .map_err(|e| io_refusal("create a run subdirectory", &self.root.join(sub), &e))?;
        }
        self.image = Some(image::DiskImage::create_attached(
            &self.root.join(image::IMAGE_FILE),
            &self.root.join(image::MOUNT_DIR),
            disk_mib,
        )?);
        let mount = step_dir(&self.root_fd, &name(image::MOUNT_DIR), false).map_err(|e| {
            io_refusal(
                "open the mount point",
                &self.root.join(image::MOUNT_DIR),
                &e,
            )
        })?;
        // A volume that is not there would take the project onto the host's own disk, unbounded.
        if fstat_dev(&mount) == fstat_dev(&self.root_fd) {
            return Err(Refusal::unkeyed(format!(
                "the disk image is not mounted at {}",
                self.root.join(image::MOUNT_DIR).display()
            )));
        }
        let full = |r: Refusal| {
            if r.reason.contains("No space left on device")
                || r.reason.contains("Disc quota exceeded")
            {
                Refusal::keyed(
                    "diskMiB",
                    format!(
                        "the project and inline files do not fit in the {disk_mib} MiB disk image (diskMiB): {}",
                        r.reason
                    ),
                )
            } else {
                r
            }
        };
        mkdir_at(&mount, &name("project"))
            .map_err(|e| full(io_refusal("create the project directory", &self.dir, &e)))?;
        if let Some(p) = project {
            let src_fd = open_project(p)?;
            let dst = step_dir(&mount, &name("project"), false)
                .map_err(|e| symlink_refusal("project", &e))?;
            copy_tree(&src_fd, &dst, "", masks, 0, &mut self.masked).map_err(full)?;
        }
        let project_fd = self
            .project_fd()
            .map_err(|e| symlink_refusal("project", &e))?;
        apply_masks(&project_fd, "", masks, 0, &mut self.masked)?;
        self.claim_tests(&project_fd, project, files)?;
        for (rel, content) in files {
            write_nofollow(&project_fd, rel, content.as_bytes()).map_err(full)?;
        }
        if let Some(cwd) = cwd {
            make_dirs_nofollow(&project_fd, cwd).map_err(full)?;
        }
        (self.before, self.unlisted) = tree::list(&project_fd);
        Ok(())
    }

    fn fill(
        &mut self,
        project: Option<&Path>,
        files: &BTreeMap<String, String>,
        cwd: Option<&str>,
        masks: &[glob::Pattern],
    ) -> Result<(), Refusal> {
        let name = |s: &str| CString::new(s).expect("a literal without NUL");
        match project {
            Some(p) => self.clone_project(p)?,
            None => mkdir_at(&self.root_fd, &name("project"))
                .map_err(|e| io_refusal("create the project directory", &self.dir, &e))?,
        }
        for sub in ["home", "tmp"] {
            mkdir_at(&self.root_fd, &name(sub))
                .map_err(|e| io_refusal("create a run subdirectory", &self.root.join(sub), &e))?;
        }
        let project_fd = self
            .project_fd()
            .map_err(|e| symlink_refusal("project", &e))?;
        apply_masks(&project_fd, "", masks, 0, &mut self.masked)?;
        self.claim_tests(&project_fd, project, files)?;
        for (rel, content) in files {
            write_nofollow(&project_fd, rel, content.as_bytes())?;
        }
        if let Some(cwd) = cwd {
            make_dirs_nofollow(&project_fd, cwd)?;
        }
        (self.before, self.unlisted) = tree::list(&project_fd);
        Ok(())
    }

    /// When `files` has a test file, takes the place of the test files for them, before any file is written: refuses
    /// when the stage at `stage`, or `project` itself, has anything there.
    fn claim_tests(
        &mut self,
        stage: &OwnedFd,
        project: Option<&Path>,
        files: &BTreeMap<String, String>,
    ) -> Result<(), Refusal> {
        if !files.keys().any(|key| is_test(key)) {
            return Ok(());
        }
        check_place_free(stage)?;
        // The project too: a mask, and the copy to a disk image, leave things out of the stage.
        if let Some(project) = project {
            let src_fd = open_project(project)?;
            check_place_free(&src_fd)?;
        }
        self.tests = true;
        Ok(())
    }

    fn project_fd(&self) -> std::io::Result<OwnedFd> {
        descend(&self.root_fd, &self.project_path, false)
    }

    #[cfg(test)]
    pub(crate) fn entries(&self) -> &tree::Entries {
        &self.before
    }

    /// How long the stage took to make, its hashing not counted.
    pub(crate) fn built(&self) -> Duration {
        self.built
    }

    /// Reads and hashes what the stage holds, once, before its run: a second call gives what the first read. Nothing is
    /// kept for another run, since a program that has a file mapped can change it and leave no trace in what the system
    /// says of it. Gives up after [`tree::BUDGET`] or when cancelled.
    pub(crate) fn hash(&self, managers: &Managers, cancelled: &dyn Fn() -> bool) -> &Contents {
        self.read
            .get_or_init(|| self.hash_now(managers, cancelled, tree::BUDGET))
    }

    fn hash_now(
        &self,
        managers: &Managers,
        cancelled: &dyn Fn() -> bool,
        budget: Duration,
    ) -> Contents {
        let started = Instant::now();
        let mut gaps = self.unlisted;
        let mut packages = Vec::new();
        let tests: HashSet<String> = self
            .before
            .iter()
            .filter(|(path, e)| self.tests && matches!(e.kind, Kind::File { .. }) && is_test(path))
            .map(|(path, _)| path.clone())
            .collect();
        let late = || started.elapsed() >= budget || cancelled();
        let tolerated: HashSet<String> = self
            .before
            .iter()
            .filter(|(path, _)| !tests.contains(*path))
            .filter(|(path, e)| {
                // Past the budget the hashing below gives up at once, and says so.
                let first = || (!late()).then(|| self.first_bytes(path)).flatten();
                packages::is_tolerated(path, e.kind, first)
            })
            .map(|(path, _)| path.clone())
            .collect();
        let mut ids = HashMap::new();
        match self.project_fd() {
            Err(_) => gaps.add("", Gap::Unreadable),
            Ok(root) => {
                let hashes = tree::hash(&root, &self.before, started + budget, cancelled);
                gaps = gaps.or(hashes.gaps);
                ids = hashes.ids;
            }
        }
        // Each folder's hash stands for all that is in it, so none is given over a part.
        if gaps.any().is_none() {
            ids.extend(tree::trees(&self.before, &ids));
        } else if gaps.project.is_none() {
            let mut project = self.before.clone();
            project.retain(|path, _| !tree::in_git(path));
            ids.extend(tree::trees(&project, &ids));
        }
        if gaps.project.is_none() {
            // The test files are not the project's: no package is looked for among them.
            let beside = self.tests.then(|| {
                let mut entries = self.before.clone();
                entries.retain(|path, _| path != TESTS && !is_test(path));
                entries
            });
            let stage = packages::Stage {
                entries: beside.as_ref().unwrap_or(&self.before),
                ids: &ids,
                masked: &self.masked,
                tolerated: &tolerated,
                open: &|path| self.open(path),
                target: &|path| self.target(path),
            };
            match packages::inspect(&stage, managers, &|| started.elapsed() >= budget, cancelled) {
                Ok(found) => packages = found,
                Err(gap) => gaps.add("", gap),
            }
        }
        let (mut files, mut bytes) = (0, 0);
        for (path, entry) in &self.before {
            if entry.kind != Kind::Dir && !tree::in_git(path) {
                files += 1;
                bytes += entry.stat.size;
            }
        }
        Contents {
            packages,
            tolerated,
            tests,
            gap: gaps.project,
            files,
            bytes,
            ids,
            took: started.elapsed(),
        }
    }

    /// The members that fix what the run starts from, composed once, for a run whose identifier has the type and
    /// locator `subject`. `None` when [`Stage::hash`] was not called or did not read `project/` whole, and when they
    /// could not be composed in [`COMPOSING`] or before `cancelled()`. Called before the run: the project's
    /// repository and the stage's manifests are read.
    pub(crate) fn members(
        &self,
        subject: (&str, &str),
        project: Option<&Path>,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<&Members> {
        let deadline = Instant::now() + COMPOSING;
        let late = || Instant::now() >= deadline || cancelled();
        let compose = || {
            let contents = self.read.get().ok_or(Gap::Unreadable)?;
            if let Some(gap) = contents.gap {
                return Err(gap);
            }
            let repo = project.map_or(Err(NoCommit::NoRepository), |p| Repo::of(p, repo::BUDGET));
            compose::compose(subject, &self.before, contents, repo, &late)
        };
        // The repository is hostile and others' code reads it: a panic there must not lose the run.
        let guarded = || {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(compose))
                .unwrap_or(Err(Gap::Unreadable))
        };
        self.members.get_or_init(guarded).as_ref().ok()
    }

    /// What the journal says of the content the run started from and left; `None` when [`Stage::hash`] was not called.
    pub(crate) fn provenance(&self) -> Option<Provenance> {
        let contents = self.read.get()?;
        let composed = self.members.get();
        let members = composed.and_then(|m| m.as_ref().ok());
        let missed = composed.map_or(Some(Gap::Unreadable), |m| m.as_ref().err().copied());
        let git = self.before.get(tree::GIT).zip(contents.ids.get(tree::GIT));
        Some(Provenance {
            stage_ms: millis(self.built),
            files: FilesRead {
                count: contents.files,
                bytes: contents.bytes,
                hash_ms: millis(contents.took),
                tree: contents.ids.get("").map(|id| swhid(Kind::Dir, id)),
                git: git.map(|(entry, id)| swhid(entry.kind, id)),
                root: None,
                test_files: contents.tests.len() as u64,
                no_commit: members.and_then(|m| m.no_commit),
                coarse: members.is_some_and(|m| m.coarse),
                incomplete: contents.gap.or(missed),
            },
            members: members.map(|m| m.list.clone()),
            packages: packages_found(&contents.packages),
            changed: self.changes.get().cloned(),
            container_signed_by_apple: None,
            image: None,
            filled: None,
            spec_hash: None,
            folder: None,
        })
    }

    /// Opens the regular file at `path` in `project/`, following no link.
    fn open(&self, path: &str) -> Option<File> {
        let parts = components(path).ok()?;
        let (name, dirs) = parts.split_last()?;
        let dir = descend(&self.project_fd().ok()?, dirs, false).ok()?;
        open_regular(&dir, name)
    }

    /// The first bytes of the file at `path` in `project/`, as many as [`packages::is_tolerated`] looks at.
    fn first_bytes(&self, path: &str) -> Option<Vec<u8>> {
        let parts = components(path).ok()?;
        let (name, dirs) = parts.split_last()?;
        let dir = descend(&self.project_fd().ok()?, dirs, false).ok()?;
        Some(read_at(&dir, name, packages::MAX_MAGIC as u64)?.0)
    }

    /// The target's text of the link at `path` in `project/`; `None` when it is no link or no text.
    fn target(&self, path: &str) -> Option<String> {
        let parts = components(path).ok()?;
        let (name, dirs) = parts.split_last()?;
        let dir = descend(&self.project_fd().ok()?, dirs, false).ok()?;
        String::from_utf8(tree::target(&dir, name)?).ok()
    }

    /// Whether `project/` lives on an attached disk image ([`Stage::create_masked_on_image`]): the
    /// only stage a backend may run with `enforced.disk: hard`.
    pub fn on_image(&self) -> bool {
        self.image.is_some()
    }

    /// The run directory, holding `project/`, `home/` and `tmp/`.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The clone of the project (or an empty directory): where inline files land, the command's
    /// default working directory, and the only tree `changed_files` reports.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The directory `HOME` points at for the run.
    pub fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    /// The directory `TMPDIR` points at for the run.
    pub fn tmp(&self) -> PathBuf {
        self.root.join("tmp")
    }

    /// The working directory for the command: the clone joined with `cwd`.
    pub fn cwd(&self, cwd: Option<&str>) -> PathBuf {
        match cwd {
            Some(c) => self.dir.join(c),
            None => self.dir.clone(),
        }
    }

    /// Says that a process of the run was left alive, so that no comparison after it is whole.
    pub(crate) fn unsettle(&self) {
        let _ = self.unsettled.set(());
    }

    /// Has the drop of this stage leave everything in place, its image attached, because a VM may still work in it, for a
    /// later run to remove ([`was_kept`]). No comparison after it is whole either.
    pub(crate) fn keep(&self) {
        self.unsettle();
        let _ = self.kept.set(());
    }

    /// Has the drop of this stage move it into `trash`, a directory of the same volume, for [`trash::start_emptying`] to have deleted later. The drop still
    /// deletes it itself when it cannot be moved or a process of the run may be alive.
    pub(crate) fn leave_to(&self, trash: PathBuf) {
        let _ = self.trash.set(trash);
    }

    /// Whether another volume is mounted in the run directory.
    fn has_mount(&self) -> bool {
        let mount = CString::new(image::MOUNT_DIR).expect("a literal without NUL");
        let mount = step_dir(&self.root_fd, &mount, false);
        mount.is_ok_and(|mount| fstat_dev(&mount) != fstat_dev(&self.root_fd))
    }

    /// The files created or modified in the clone since the snapshot, sorted by path. Every path's
    /// bytes and every file's content count against `cap`; the list stops at the first path that does
    /// not fit. Returns the list and whether anything was cut (a path, content, a tree that could not be walked
    /// whole, or a clone the workload replaced). Records what [`Stage::provenance`] says of the changes too, for the first call.
    ///
    /// A file whose inode, size, `mtime` and `ctime` are what they were is not read. Another is hashed when
    /// [`Stage::hash`] gave the hash it had, for [`tree::BUDGET_AFTER`] in all, and counts as modified without that.
    pub fn changed_files(&self, cap: u64) -> (Vec<ChangedFile>, bool) {
        let mut changes = Changes::new();
        let out = self.compare(cap, &mut changes);
        let _ = self.changes.set(changes.done());
        out
    }

    fn compare(&self, cap: u64, changes: &mut Changes) -> (Vec<ChangedFile>, bool) {
        let Ok(project_fd) = self.project_fd() else {
            changes.found.incomplete = Some(Gap::Unreadable);
            return (Vec::new(), true);
        };
        let deadline = Instant::now() + tree::BUDGET_AFTER;
        let late = || Instant::now() >= deadline;
        let none = HashMap::new();
        let ids = self.read.get().map_or(&none, |read| &read.ids);
        let mut gone: HashSet<&str> = self
            .before
            .iter()
            .filter(|(_, e)| e.kind != Kind::Dir)
            .map(|(path, _)| path.as_str())
            .collect();
        let mut out = Vec::new();
        let mut left = cap;
        let (mut cut, mut full) = (false, false);
        let gaps = tree::walk(&project_fd, &mut |parent, name, rel, entry| {
            if entry.kind == Kind::Dir {
                return;
            }
            let before = self.before.get(rel).filter(|b| b.kind != Kind::Dir);
            // Past where the listing before the run stopped, a file may have been there all along.
            if before.is_none() && self.unlisted.of(rel) == Some(Gap::TooMany) {
                cut = true;
                return;
            }
            gone.remove(rel);
            if before == Some(&entry) {
                return;
            }
            let id = match entry.kind {
                Kind::Link => tree::hash_link(parent, name),
                _ => tree::hash_file(parent, name, &late),
            };
            if let Err(gap) = id {
                changes.found.incomplete.get_or_insert(gap);
            }
            let id = id.ok();
            let same_bytes = id.is_some() && ids.get(rel) == id.as_ref();
            let Entry { kind, stat } = entry;
            if !same_bytes || before.map(|b| b.kind) != Some(kind) {
                let change = FileChange {
                    path: rel.to_owned(),
                    kind: match before {
                        Some(_) => ChangeKind::Modified,
                        None => ChangeKind::Created,
                    },
                    state: id.map(|id| swhid(kind, &id)),
                    size: Some(stat.size),
                };
                changes.add(change);
            }
            // The caller's list has contents, so a new mode or a link's new target is not in it.
            let same_text = match (before.map(|b| b.kind), kind) {
                (Some(Kind::Link), Kind::Link) => true,
                (Some(Kind::File { .. }), Kind::File { .. }) => same_bytes,
                _ => false,
            };
            if same_text || full {
                return;
            }
            let cost = rel.len() as u64;
            if cost > left {
                (cut, full) = (true, true);
                return;
            }
            left -= cost;
            let mut changed = ChangedFile {
                path: rel.to_owned(),
                content: None,
                truncated: false,
                bytes: Some(stat.size),
            };
            if kind != Kind::Link
                && let Some((bytes, over)) = read_at(parent, name, left)
            {
                left -= bytes.len() as u64;
                changed.content = String::from_utf8(bytes).ok();
                changed.truncated = over;
                cut |= over;
            }
            out.push(changed);
        });
        changes.found.incomplete = changes
            .found
            .incomplete
            .or(gaps.any())
            .or(self.unlisted.any());
        if self.unsettled.get().is_some() {
            changes.found.incomplete.get_or_insert(Gap::Unreadable);
        }
        // What could not be walked is not known to be gone.
        if !gaps.blind {
            let mut gone: Vec<_> = gone.into_iter().collect();
            gone.sort_unstable();
            for path in gone {
                let change = FileChange {
                    path: path.to_owned(),
                    kind: ChangeKind::Deleted,
                    state: None,
                    size: None,
                };
                changes.add(change);
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        (out, cut || gaps.blind)
    }

    fn clone_project(&self, project: &Path) -> Result<(), Refusal> {
        // clonefileat(2) into the run directory this process just created and opened: on APFS the copy is instant and shares blocks, the original is
        // only read, and no path the workload could touch is resolved. What is cloned is the folder that is open, whatever has its name by then.
        let src = open_project(project)?;
        // SAFETY: valid C strings and open descriptors; the call only reads the source.
        let r = unsafe {
            libc::clonefileat(
                src.as_raw_fd(),
                c".".as_ptr(),
                self.root_fd.as_raw_fd(),
                c"project".as_ptr(),
                CLONE_NOFOLLOW,
            )
        };
        if r == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() == Some(libc::EXDEV) {
            return Err(Refusal::unkeyed(format!(
                "project {} is on another volume than the run directory {}: a clone cannot cross volumes, so the project is refused, not copied",
                project.display(),
                self.root.display()
            )));
        }
        Err(Refusal::unkeyed(format!(
            "cloning {} failed: {e}",
            project.display()
        )))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if self.kept.get().is_some() {
            // Its own drop would detach it.
            std::mem::forget(self.image.take());
            let _ = mkdir_at(&self.root_fd, KEPT);
            return;
        }
        // The image goes first: emptying the run directory would otherwise descend into the mounted
        // volume, and the rmdir of its mount point would fail with EBUSY.
        let is_detached = match self.image.take() {
            Some(image) => {
                drop(image);
                !self.has_mount()
            }
            None => true,
        };
        // A volume that did not let go is looked for by the place it was mounted at.
        if is_detached
            && self.unsettled.get().is_none()
            && let Some(trash) = self.trash.get()
            && trash::take(trash, &self.work_fd, &self.run_id, &self.root_fd)
        {
            return;
        }
        // Removal goes through the descriptors opened at creation, so a run directory the workload
        // renamed away and replaced by a link is emptied where it really is and the link is left.
        let _ = empty_fd(&self.root_fd);
        // SAFETY: valid descriptor and C string; failure (a replaced entry) leaves it in place.
        unsafe {
            libc::unlinkat(
                self.work_fd.as_raw_fd(),
                self.run_id.as_ptr(),
                libc::AT_REMOVEDIR,
            );
        }
    }
}

pub(crate) fn millis(of: Duration) -> u64 {
    u64::try_from(of.as_millis()).unwrap_or(u64::MAX)
}

/// Opens the project's folder at `project`, the canonical path that the policy was held against. A link anywhere in it is refused, and never followed: the path was
/// resolved before the run waited, so it leads elsewhere by now.
fn open_project(project: &Path) -> Result<OwnedFd, Refusal> {
    let path = CString::new(project.as_os_str().as_encoded_bytes())
        .map_err(|_| Refusal::unkeyed("the project path contains a NUL".to_owned()))?;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY | libc::O_CLOEXEC;
    // SAFETY: a valid C string; the returned descriptor is owned here alone.
    let fd = unsafe { libc::open(path.as_ptr(), flags) };
    if fd >= 0 {
        // SAFETY: `open` just returned it.
        return Ok(unsafe { OwnedFd::from_raw_fd(fd) });
    }
    let e = std::io::Error::last_os_error();
    Err(match e.raw_os_error() {
        Some(libc::ELOOP) => Refusal::keyed(
            "projectPaths",
            format!(
                "project {} leads to another folder than when it was checked",
                project.display()
            ),
        ),
        Some(libc::ENOTDIR) => {
            Refusal::unkeyed(format!("project {} is not a directory", project.display()))
        }
        _ => io_refusal("open the project", project, &e),
    })
}

/// Refuses when the project folder `root` has anything at [`TESTS`], or at its parent what is no folder: a folder, a
/// file, a link or a pipe, under any spelling its disk can take for the place. No link is followed, and what cannot be
/// looked at is refused too.
fn check_place_free(root: &OwnedFd) -> Result<(), Refusal> {
    let (parent, leaf) = TESTS.split_once('/').expect("the place is two folders");
    let in_the_way = |path: &str, why: &str| {
        Refusal::unkeyed(format!(
            "`{path}` is in the way of the test files: {why}, and they go to `{TESTS}/`, which must be free"
        ))
    };
    // What `name` is in `dir`, at the path `path`: `None` for nothing. Both the listing and the file system are asked,
    // since each knows spellings that the other does not.
    let look = |dir: &OwnedFd, prefix: &str, name: &str| -> Result<Option<libc::stat>, Refusal> {
        let path = format!("{prefix}{name}");
        let unread =
            |e: &std::io::Error| in_the_way(&path, &format!("it cannot be looked at ({e})"));
        let mut listed = false;
        for other in list_names(dir).map_err(|e| unread(&e))? {
            let other = other.to_string_lossy();
            if other == name {
                listed = true;
            } else if folded(&other) == folded(name) {
                let why = "the project has that name, which the disk can take for another";
                return Err(in_the_way(&format!("{prefix}{other}"), why));
            }
        }
        let c_name = CString::new(name).expect("a part of a literal");
        match stat_at(dir, &c_name) {
            Some(st) if listed => Ok(Some(st)),
            Some(_) => Err(in_the_way(&path, "the disk has it under another spelling")),
            None => {
                let e = std::io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(libc::ENOENT) => Ok(None),
                    _ => Err(unread(&e)),
                }
            }
        }
    };
    let Some(st) = look(root, "", parent)? else {
        return Ok(());
    };
    if file_type(&st) != libc::S_IFDIR {
        return Err(in_the_way(
            parent,
            "the project has it, and it is no folder",
        ));
    }
    let c_parent = CString::new(parent).expect("a part of a literal");
    let dir = step_dir(root, &c_parent, false).map_err(|e| symlink_refusal(parent, &e))?;
    match look(&dir, &format!("{parent}/"), leaf)? {
        Some(_) => Err(in_the_way(TESTS, "the project has it")),
        None => Ok(()),
    }
}

/// Copies the tree under `src` into the empty directory `dst` through descriptors that follow no
/// symlink: directories (owner-accessible, so the host can still walk them), regular files with their
/// permission bits, symlinks as the same links. Any other file type is skipped and never opened. A
/// path (relative to the walk's root) matching a mask is never read or written, and is added to `left_out`. Refuses a directory
/// below `MAX_DEPTH` and anything that cannot be copied.
fn copy_tree(
    src: &OwnedFd,
    dst: &OwnedFd,
    prefix: &str,
    masks: &[glob::Pattern],
    depth: usize,
    left_out: &mut Vec<String>,
) -> Result<(), Refusal> {
    let names = list_names(src).map_err(|e| symlink_refusal(prefix, &e))?;
    for name in names {
        let leaf = name.to_string_lossy();
        let rel = if prefix.is_empty() {
            leaf.into_owned()
        } else {
            format!("{prefix}/{leaf}")
        };
        if masks.iter().any(|m| m.matches_with(&rel, MASK_OPTIONS)) {
            left_out.push(rel);
            continue;
        }
        let Some(st) = stat_at(src, &name) else {
            continue;
        };
        let fail = |what: &str, e: &std::io::Error| {
            Refusal::unkeyed(format!("{what} {rel:?} failed: {e}"))
        };
        match file_type(&st) {
            libc::S_IFDIR => {
                if depth >= MAX_DEPTH {
                    return Err(Refusal::unkeyed(format!(
                        "directory {rel:?} is nested deeper than the project is copied"
                    )));
                }
                mkdir_at(dst, &name).map_err(|e| fail("creating", &e))?;
                let from = step_dir(src, &name, false).map_err(|e| symlink_refusal(&rel, &e))?;
                let to = step_dir(dst, &name, false).map_err(|e| symlink_refusal(&rel, &e))?;
                copy_tree(&from, &to, &rel, masks, depth + 1, left_out)?;
                let mode = libc::mode_t::from(st.st_mode & 0o777) | 0o700;
                // SAFETY: a valid descriptor.
                unsafe { libc::fchmod(to.as_raw_fd(), mode) };
            }
            libc::S_IFREG => {
                let mut from = open_regular(src, &name).ok_or_else(|| {
                    Refusal::unkeyed(format!("{rel:?} could not be opened as a regular file"))
                })?;
                // SAFETY: valid fd and C string; O_EXCL, so nothing already there is written through.
                let fd = unsafe {
                    libc::openat(
                        dst.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_WRONLY
                            | libc::O_CREAT
                            | libc::O_EXCL
                            | libc::O_NOFOLLOW
                            | libc::O_CLOEXEC,
                        0o600 as libc::c_uint,
                    )
                };
                let mut to = File::from(own(fd).map_err(|e| fail("creating", &e))?);
                std::io::copy(&mut from, &mut to).map_err(|e| fail("copying", &e))?;
                // SAFETY: a valid descriptor.
                unsafe { libc::fchmod(to.as_raw_fd(), st.st_mode & 0o777) };
            }
            libc::S_IFLNK => {
                let mut buf = vec![0u8; libc::PATH_MAX as usize + 1];
                // SAFETY: valid fd and C string; the buffer holds `buf.len()` bytes.
                let n = unsafe {
                    libc::readlinkat(
                        src.as_raw_fd(),
                        name.as_ptr(),
                        buf.as_mut_ptr().cast(),
                        buf.len(),
                    )
                };
                if n < 0 {
                    return Err(fail("reading the link", &std::io::Error::last_os_error()));
                }
                buf.truncate(n as usize);
                let target = CString::new(buf).map_err(|_| {
                    Refusal::unkeyed(format!("the link {rel:?} has a NUL in its target"))
                })?;
                // SAFETY: valid C strings and descriptor.
                if unsafe { libc::symlinkat(target.as_ptr(), dst.as_raw_fd(), name.as_ptr()) } < 0 {
                    return Err(fail("creating the link", &std::io::Error::last_os_error()));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn io_refusal(what: &str, path: &Path, e: &std::io::Error) -> Refusal {
    Refusal::unkeyed(format!("could not {what} at {}: {e}", path.display()))
}

/// The normal components of a relative path. `RunSpec::check()` already refused absolute paths and
/// `..`; anything else here is a bug, refused rather than trusted.
fn components(rel: &str) -> Result<Vec<CString>, Refusal> {
    let mut out = Vec::new();
    for c in Path::new(rel).components() {
        match c {
            Component::Normal(s) => out.push(
                CString::new(s.as_encoded_bytes())
                    .map_err(|_| Refusal::unkeyed(format!("path {rel:?} contains a NUL")))?,
            ),
            Component::CurDir => {}
            _ => return Err(Refusal::unkeyed(format!("path {rel:?} is not relative"))),
        }
    }
    if out.is_empty() {
        return Err(Refusal::unkeyed(format!("path {rel:?} is empty")));
    }
    Ok(out)
}

fn mkdir_at(parent: &OwnedFd, name: &CStr) -> std::io::Result<()> {
    // SAFETY: valid fd and C string.
    if unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Opens (creating when `create` is set) the directory `name` under `parent`, refusing a symlink.
fn step_dir(parent: &OwnedFd, name: &CStr, create: bool) -> std::io::Result<OwnedFd> {
    if create
        && let Err(e) = mkdir_at(parent, name)
        && e.raw_os_error() != Some(libc::EEXIST)
    {
        return Err(e);
    }
    // SAFETY: valid fd and C string.
    own(unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    })
}

/// Descends `dirs` from `root`, following no symlink; a duplicate of `root` when `dirs` is empty.
fn descend(root: &OwnedFd, dirs: &[CString], create: bool) -> std::io::Result<OwnedFd> {
    let mut fd = root.try_clone()?;
    for d in dirs {
        fd = step_dir(&fd, d, create)?;
    }
    Ok(fd)
}

fn symlink_refusal(rel: &str, e: &std::io::Error) -> Refusal {
    Refusal::unkeyed(format!(
        "path {rel:?} inside the run directory cannot be used ({e}); a symlink or special file on the path is refused"
    ))
}

/// Writes `content` at `rel` under `root`, creating directories, following no symlink. The file is
/// opened `O_NONBLOCK` and must be a regular file: a FIFO the project holds at that path is refused
/// instead of blocking the open.
fn write_nofollow(root: &OwnedFd, rel: &str, content: &[u8]) -> Result<(), Refusal> {
    let parts = components(rel)?;
    let (last, dirs) = parts.split_last().expect("components() is never empty");
    let fd = descend(root, dirs, true).map_err(|e| symlink_refusal(rel, &e))?;
    // SAFETY: valid fd and C string. No O_TRUNC: it must not run before the type check below.
    let file_fd = unsafe {
        libc::openat(
            fd.as_raw_fd(),
            last.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
            0o644 as libc::c_uint,
        )
    };
    let mut f = File::from(own(file_fd).map_err(|e| symlink_refusal(rel, &e))?);
    if !f.metadata().is_ok_and(|m| m.is_file()) {
        return Err(symlink_refusal(
            rel,
            &std::io::Error::other("not a regular file"),
        ));
    }
    f.set_len(0)
        .and_then(|()| f.write_all(content))
        .map_err(|e| Refusal::unkeyed(format!("writing {rel:?} failed: {e}")))
}

/// Makes every directory of `rel` under `root`, following no symlink.
fn make_dirs_nofollow(root: &OwnedFd, rel: &str) -> Result<(), Refusal> {
    descend(root, &components(rel)?, true)
        .map(drop)
        .map_err(|e| symlink_refusal(rel, &e))
}

/// Reads at most `cap` bytes of the regular file `name` under `parent`, following no symlink. `None`
/// when it is not a regular file any more. The flag says the cap cut the content.
fn read_at(parent: &OwnedFd, name: &CStr, cap: u64) -> Option<(Vec<u8>, bool)> {
    let f = open_regular(parent, name)?;
    let mut buf = Vec::new();
    f.take(cap.saturating_add(1)).read_to_end(&mut buf).ok()?;
    let cut = buf.len() as u64 > cap;
    buf.truncate(cap as usize);
    Some((buf, cut))
}

/// Opens `name` under `parent` read-only, following no symlink and never blocking; `None` unless it
/// is a regular file.
fn open_regular(parent: &OwnedFd, name: &CStr) -> Option<File> {
    // O_NONBLOCK keeps a FIFO the workload left behind from blocking the open.
    // SAFETY: valid fd and C string.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    let f = File::from(own(fd).ok()?);
    f.metadata().ok()?.is_file().then_some(f)
}

fn stat_at(parent: &OwnedFd, name: &CStr) -> Option<libc::stat> {
    // SAFETY: valid fd and C string; `st` is fully written when the call returns 0.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        (libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            &mut st,
            libc::AT_SYMLINK_NOFOLLOW,
        ) == 0)
            .then_some(st)
    }
}

fn file_type(st: &libc::stat) -> libc::mode_t {
    st.st_mode & libc::S_IFMT
}

unsafe extern "C" {
    fn acl_init(count: libc::c_int) -> *mut libc::c_void;
    fn acl_set_fd(fd: libc::c_int, acl: *mut libc::c_void) -> libc::c_int;
    fn acl_free(obj: *mut libc::c_void) -> libc::c_int;
    fn acl_set_link_np(
        path: *const libc::c_char,
        kind: libc::c_uint,
        acl: *mut libc::c_void,
    ) -> libc::c_int;
}

/// `ACL_TYPE_EXTENDED` (`<sys/acl.h>`), the only ACL type macOS has.
const ACL_TYPE_EXTENDED: libc::c_uint = 0x0000_0100;

/// [`clear_acl_at_path`] for the entry `name` of the directory `parent`, whose path the kernel gives
/// (`F_GETPATH`). The same conditions hold: nothing may be changing the tree meanwhile.
fn clear_acl_at(parent: &OwnedFd, name: &CStr) {
    let mut buf = [0u8; libc::PATH_MAX as usize];
    // SAFETY: a valid descriptor; F_GETPATH writes at most PATH_MAX bytes, NUL-terminated, into `buf`.
    if unsafe { libc::fcntl(parent.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) } < 0 {
        return;
    }
    let Ok(dir) = CStr::from_bytes_until_nul(&buf) else {
        return;
    };
    use std::os::unix::ffi::OsStrExt;
    let dir = Path::new(std::ffi::OsStr::from_bytes(dir.to_bytes()));
    clear_acl_at_path(&dir.join(std::ffi::OsStr::from_bytes(name.to_bytes())));
}

/// Undoes, for `path` itself and following no symlink as its last component, what would stop it from
/// being opened or emptied: its ACL (by path), its user flags and a mode that denies the owner. A
/// cleanup between native runs calls it on each directory it empties before opening it; the same
/// conditions as [`clear_acl_at_path`] hold. Nothing to do for a path that does not exist.
pub(crate) fn unlock_path(path: &Path) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let Ok(parent) = open_dir(dir) else {
        return;
    };
    let Ok(name) = CString::new(name.as_encoded_bytes()) else {
        return;
    };
    clear_acl_at_path(path);
    if let Some(st) = stat_at(&parent, &name) {
        unfreeze_at(&parent, &name, &st);
    }
}

/// Replaces the ACL of `path` with an empty one without opening it and without following a symlink as
/// its last component — the only way to undo an ACL that denies the owner `list` or `search`, which
/// makes every `open` of the directory fail. Path-based, so its other components must be ones nothing
/// else is changing meanwhile. Best effort.
fn clear_acl_at_path(path: &Path) {
    let Ok(c) = CString::new(path.as_os_str().as_encoded_bytes()) else {
        return;
    };
    // SAFETY: a valid C string; the empty ACL is freed after the call that reads it.
    unsafe {
        let empty = acl_init(0);
        if !empty.is_null() {
            acl_set_link_np(c.as_ptr(), ACL_TYPE_EXTENDED, empty);
            acl_free(empty);
        }
    }
}

/// `UF_APPEND` (`<sys/stat.h>`), which the `libc` crate lacks.
const UF_APPEND: libc::c_uint = 0x0000_0004;

/// Strips what stops the owner from removing the entry behind `fd`: the user immutable and append-only
/// flags, and every ACL entry (a `deny delete` is one). `fd` is opened on the entry itself, never on
/// a link's target. Best effort: a system flag, or an entry another user owns, stays and the removal
/// that follows fails, which the callers that need a clean tree check.
fn unprotect(fd: libc::c_int) {
    // SAFETY: `fd` is a valid descriptor; `st` is fully written when fstat returns 0; the ACL is
    // freed after the call that reads it, and an empty one replaces whatever the entry had.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        if libc::fstat(fd, &mut st) == 0 && st.st_flags & (libc::UF_IMMUTABLE | UF_APPEND) != 0 {
            libc::fchflags(fd, st.st_flags & !(libc::UF_IMMUTABLE | UF_APPEND));
        }
        let empty = acl_init(0);
        if !empty.is_null() {
            acl_set_fd(fd, empty);
            acl_free(empty);
        }
    }
}

/// Opens the entry `name` of `parent` itself (a symlink is opened as the link, a FIFO does not
/// block) and [`unprotect`]s it. An entry that cannot be opened, a socket for one, is left as it is.
fn unprotect_entry(parent: &OwnedFd, name: &CStr) {
    // SAFETY: valid fd and C string; the descriptor is closed below.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_SYMLINK | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd >= 0 {
        unprotect(fd);
        // SAFETY: `fd` was opened above and is not used again.
        unsafe { libc::close(fd) };
    }
}

/// `struct attrlist` (`<sys/attr.h>`).
#[repr(C)]
struct AttrList {
    bitmapcount: u16,
    reserved: u16,
    commonattr: u32,
    volattr: u32,
    dirattr: u32,
    fileattr: u32,
    forkattr: u32,
}

unsafe extern "C" {
    fn setattrlistat(
        fd: libc::c_int,
        path: *const libc::c_char,
        attrlist: *const AttrList,
        buf: *const libc::c_void,
        size: libc::size_t,
        options: libc::c_uint,
    ) -> libc::c_int;
}

/// Sets the BSD flags of the entry `name` of `parent` to `flags` without opening it and without
/// following a final symlink; macOS has no `chflagsat`, and `setattrlistat` with `ATTR_CMN_FLAGS` is
/// the call that takes a descriptor and a name.
fn set_flags_at(parent: &OwnedFd, name: &CStr, flags: u32) {
    const ATTR_BIT_MAP_COUNT: u16 = 5;
    const ATTR_CMN_FLAGS: u32 = 0x0004_0000;
    const FSOPT_NOFOLLOW: libc::c_uint = 0x0000_0001;
    let list = AttrList {
        bitmapcount: ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: ATTR_CMN_FLAGS,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: 0,
    };
    // SAFETY: valid fd and C string; the buffer is the one u32 the attribute list asks for.
    unsafe {
        setattrlistat(
            parent.as_raw_fd(),
            name.as_ptr(),
            &list,
            (&raw const flags).cast(),
            size_of::<u32>(),
            FSOPT_NOFOLLOW,
        );
    }
}

/// How many entries one cleanup visits before it gives up and leaves the rest; the caller then sees
/// survivors and refuses. Far above anything a run can create in its time limit.
const MAX_ENTRIES: u64 = 1 << 24;

/// The state of one cleanup: the directory it empties, what it may still visit, and the too-deep
/// subtrees it has moved up into that directory and still has to remove.
struct Sweep {
    root: OwnedFd,
    left: u64,
    moved: Vec<CString>,
    serial: u64,
    /// Whether each entry's ACL is replaced by path before it is touched ([`clear_acl_at`]): only
    /// where nothing else can change the tree meanwhile.
    by_path: bool,
}

impl Sweep {
    fn new(root: &OwnedFd) -> std::io::Result<Sweep> {
        Ok(Sweep {
            root: root.try_clone()?,
            left: MAX_ENTRIES,
            moved: Vec::new(),
            serial: 0,
            by_path: false,
        })
    }

    /// A [`Sweep`] that also clears every entry's ACL by path, which undoes an ACL denying the owner
    /// `list`, `search`, `read` or `delete` — what no descriptor-based call can, since such an entry
    /// cannot be opened. Only where no component of a path can change: between native runs, under the native lock after a sweep found the
    /// launchers' containers empty, and in the trash, which no launcher lets its command write in.
    fn unlocking(root: &OwnedFd) -> std::io::Result<Sweep> {
        let mut sweep = Sweep::new(root)?;
        sweep.by_path = true;
        Ok(sweep)
    }

    /// Removes the subtrees moved up to the root, which may move deeper ones up in turn.
    fn drain(&mut self) {
        while let Some(name) = self.moved.pop() {
            let root = self.root.try_clone();
            if let Ok(root) = root {
                remove_entry(&root, &name, 0, self);
            }
        }
    }

    /// Moves the directory `name` of `parent` to a fresh name in the root, so that what is inside
    /// it is only a few levels deep again. A rename follows no link and opens nothing.
    fn move_up(&mut self, parent: &OwnedFd, name: &CStr) {
        loop {
            self.serial += 1;
            let fresh = CString::new(format!(".deep-{}", self.serial)).expect("no NUL");
            if stat_at(&self.root, &fresh).is_some() {
                continue;
            }
            // SAFETY: valid descriptors and C strings.
            let rc = unsafe {
                libc::renameat(
                    parent.as_raw_fd(),
                    name.as_ptr(),
                    self.root.as_raw_fd(),
                    fresh.as_ptr(),
                )
            };
            if rc == 0 {
                self.moved.push(fresh);
            }
            return;
        }
    }
}

/// Clears, without opening the entry `name` of `parent`, what stops its removal or its opening: the
/// user immutable and append-only flags, then a mode that denies the owner. Follows no link. Best
/// effort: a system flag, or an entry another user owns, stays and the removal fails.
fn unfreeze_at(parent: &OwnedFd, name: &CStr, st: &libc::stat) {
    let kind = file_type(st);
    if st.st_flags & (libc::UF_IMMUTABLE | UF_APPEND) != 0 {
        set_flags_at(
            parent,
            name,
            st.st_flags & !(libc::UF_IMMUTABLE | UF_APPEND),
        );
    }
    // SAFETY: valid fd and C string; nothing is read back.
    unsafe {
        if kind != libc::S_IFLNK {
            let mode = if kind == libc::S_IFDIR { 0o700 } else { 0o600 };
            libc::fchmodat(
                parent.as_raw_fd(),
                name.as_ptr(),
                mode,
                libc::AT_SYMLINK_NOFOLLOW,
            );
        }
    }
}

/// Removes everything inside `dir`, descending through descriptors and unlinking symlinks as links.
/// A directory the workload made unreadable is made accessible first, and flags and ACLs that would
/// stop a removal are cleared first. A subtree nested deeper than `MAX_DEPTH` is moved up into the
/// root of the cleanup and removed from there.
fn remove_children(dir: &OwnedFd, depth: usize, sweep: &mut Sweep) {
    unprotect(dir.as_raw_fd());
    let Ok(names) = list_names(dir) else { return };
    for name in names {
        remove_entry(dir, &name, depth, sweep);
    }
}

/// Removes the entry `name` of `parent`, a directory at `depth`.
fn remove_entry(parent: &OwnedFd, name: &CStr, depth: usize, sweep: &mut Sweep) {
    if sweep.left == 0 {
        return;
    }
    sweep.left -= 1;
    if sweep.by_path {
        clear_acl_at(parent, name);
    }
    let Some(st) = stat_at(parent, name) else {
        return;
    };
    unfreeze_at(parent, name, &st);
    if file_type(&st) == libc::S_IFDIR {
        if let Ok(sub) = step_dir(parent, name, false) {
            unprotect(sub.as_raw_fd());
            // SAFETY: a valid descriptor.
            unsafe { libc::fchmod(sub.as_raw_fd(), 0o700) };
            if depth < MAX_DEPTH {
                remove_children(&sub, depth + 1, sweep);
            }
        }
        // SAFETY: valid fd and C string.
        let gone =
            unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) } == 0;
        if !gone && depth >= MAX_DEPTH {
            sweep.move_up(parent, name);
        }
    } else {
        unprotect_entry(parent, name);
        // SAFETY: valid fd and C string.
        unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), 0) };
    }
}

/// Removes the entry `name` of the directory `dir`, whatever it is, following no symlink.
pub(crate) fn remove_in(dir: &Path, name: &str) -> std::io::Result<()> {
    let parent = open_dir(dir)?;
    let name = CString::new(name)?;
    let mut sweep = Sweep::new(&parent)?;
    remove_entry(&parent, &name, 0, &mut sweep);
    sweep.drain();
    Ok(())
}

/// [`remove_in`] for a cleanup between native runs: the entry and everything in it are unlocked first,
/// ACLs included ([`Sweep::unlocking`]).
pub(crate) fn remove_in_unlocking(dir: &Path, name: &str) -> std::io::Result<()> {
    let parent = open_dir(dir)?;
    let name = CString::new(name)?;
    let mut sweep = Sweep::unlocking(&parent)?;
    remove_entry(&parent, &name, 0, &mut sweep);
    sweep.drain();
    Ok(())
}

/// [`empty_dir`] for a cleanup between native runs: `dir` itself ([`unlock_path`]) and everything in it
/// are unlocked first, ACLs included ([`Sweep::unlocking`]).
pub(crate) fn empty_dir_unlocking(dir: &Path) -> std::io::Result<()> {
    unlock_path(dir);
    let fd = open_dir(dir)?;
    let mut sweep = Sweep::unlocking(&fd)?;
    remove_children(&fd, 0, &mut sweep);
    sweep.drain();
    Ok(())
}

/// Removes everything inside the directory `dir`, following no symlink. A tree nested deeper than
/// `MAX_DEPTH`, or an entry the workload made both unreadable and immutable, goes too; only a system
/// flag, another owner, or more than `MAX_ENTRIES` entries leaves something behind.
#[cfg(test)]
pub(crate) fn empty_dir(dir: &Path) -> std::io::Result<()> {
    empty_fd(&open_dir(dir)?)
}

fn empty_fd(dir: &OwnedFd) -> std::io::Result<()> {
    let mut sweep = Sweep::new(dir)?;
    remove_children(dir, 0, &mut sweep);
    sweep.drain();
    Ok(())
}

/// Brings `<data>/Library`, the `Library` of an App Sandbox container whose `Data` directory is `data`,
/// back to the skeleton `containermanagerd` makes, following no symlink. Kept: a symlink named in
/// `links` (paths relative to `Library`, from [`original_mirror_links`]) that still mirrors the user's
/// own `Library` (at `Library/<rel>`, pointing at `../` repeated once per component of `<rel>` plus
/// three, then `<rel>`), at the top or one level down, and a real top-level directory named in
/// `skeleton_dirs` — emptied of everything but those symlinks, and made again when it is missing. Everything else goes, a
/// link as a link: its target is never touched. `Library` itself, every kept directory and every entry
/// directly in one of them are first stripped of the flags and ACLs and given back the mode that would
/// stop the emptying — an ACL by path ([`clear_acl_at_path`]), since one denying `list` or `search`
/// makes the directory impossible to open — so a workload cannot freeze one to keep what it holds.
/// The paths are built from `data` down, and nothing runs in the container meanwhile (the caller holds
/// the native lock after a sweep found it empty), so no component of them changes under the call. A `Library` that is not a directory is removed (the link
/// or file only); one that does not exist is left so.
///
/// A mirror-form symlink a workload plants under a name of its own is not in `links`, so it goes like
/// any other leftover: nothing a run names reaches the next one, nor piles up.
///
/// Returns what is still there that the skeleton does not have (a system flag, another owner), as
/// paths relative to `data`: empty when the reset worked.
pub(crate) fn reset_library(
    data: &Path,
    skeleton_dirs: &[&str],
    links: &std::collections::BTreeSet<String>,
) -> std::io::Result<Vec<String>> {
    let parent = open_dir(data)?;
    let name = CString::new("Library").expect("a literal without NUL");
    let Some(st) = stat_at(&parent, &name) else {
        return Ok(Vec::new());
    };
    let mut sweep = Sweep::unlocking(&parent)?;
    if file_type(&st) != libc::S_IFDIR {
        remove_entry(&parent, &name, 0, &mut sweep);
        sweep.drain();
        let left = stat_at(&parent, &name).is_some();
        return Ok(if left {
            vec!["Library".to_owned()]
        } else {
            Vec::new()
        });
    }
    let lib = data.join("Library");
    clear_acl_at_path(&lib);
    unfreeze_at(&parent, &name, &st);
    let fd = step_dir(&parent, &name, false)?;
    unprotect(fd.as_raw_fd());
    prune_library(&fd, &lib, skeleton_dirs, links, Some(&mut sweep))?;
    sweep.drain();
    for d in skeleton_dirs {
        let name = CString::new(*d)?;
        if stat_at(&fd, &name).is_none() {
            let _ = mkdir_at(&fd, &name);
        }
    }
    Ok(prune_library(&fd, &lib, skeleton_dirs, links, None)?
        .into_iter()
        .map(|rel| format!("Library/{rel}"))
        .collect())
}

/// The paths, relative to `Library`, that are not part of the skeleton [`reset_library`] keeps;
/// removed as they are found when `sweep` is given, after each kept directory is made emptiable.
fn prune_library(
    fd: &OwnedFd,
    lib: &Path,
    skeleton_dirs: &[&str],
    links: &std::collections::BTreeSet<String>,
    mut sweep: Option<&mut Sweep>,
) -> std::io::Result<Vec<String>> {
    let mut extra = Vec::new();
    for name in list_names(fd)? {
        let Some(st) = stat_at(fd, &name) else {
            continue;
        };
        let text = name.to_string_lossy().into_owned();
        let kind = file_type(&st);
        if kind == libc::S_IFLNK && links.contains(&text) && is_mirror_link(fd, &name, &text) {
            continue;
        }
        if kind == libc::S_IFDIR && skeleton_dirs.contains(&text.as_str()) {
            if sweep.is_some() {
                clear_acl_at_path(&lib.join(&text));
                unfreeze_at(fd, &name, &st);
            }
            if let Ok(sub) = step_dir(fd, &name, false) {
                if sweep.is_some() {
                    unprotect(sub.as_raw_fd());
                }
                for child in list_names(&sub)? {
                    let rel = format!("{text}/{}", child.to_string_lossy());
                    let link =
                        stat_at(&sub, &child).is_some_and(|c| file_type(&c) == libc::S_IFLNK);
                    if !(link && links.contains(&rel) && is_mirror_link(&sub, &child, &rel)) {
                        if let Some(sweep) = sweep.as_deref_mut() {
                            clear_acl_at_path(&lib.join(&rel));
                            remove_entry(&sub, &child, 1, sweep);
                        }
                        extra.push(rel);
                    }
                }
                continue;
            }
        }
        if let Some(sweep) = sweep.as_deref_mut() {
            clear_acl_at_path(&lib.join(&text));
            remove_entry(fd, &name, 0, sweep);
        }
        extra.push(text);
    }
    Ok(extra)
}

/// The mirror symlinks of `<data>/Library` (see [`reset_library`]), at the top or directly in a
/// directory named in `skeleton_dirs`, born no more than `window_secs` after `Library` itself: the
/// ones `containermanagerd` made with it, and not one a run planted later. Read once per container, the
/// first time a cleanup sees it, and kept as the only links [`reset_library`] leaves. Empty when there
/// is no `Library` directory. Follows no symlink; like [`reset_library`], first clears what would stop
/// `Library` or a skeleton directory from opening, so it must run where that one may.
pub(crate) fn original_mirror_links(
    data: &Path,
    skeleton_dirs: &[&str],
    window_secs: i64,
) -> std::io::Result<std::collections::BTreeSet<String>> {
    let mut found = std::collections::BTreeSet::new();
    let parent = open_dir(data)?;
    let name = CString::new("Library").expect("a literal without NUL");
    let Some(st) = stat_at(&parent, &name) else {
        return Ok(found);
    };
    if file_type(&st) != libc::S_IFDIR {
        return Ok(found);
    }
    let born = st.st_birthtime;
    // A workload may have made `Library` or a skeleton directory impossible to open; undo that as
    // [`reset_library`] does, under the same conditions.
    let lib = data.join("Library");
    clear_acl_at_path(&lib);
    unfreeze_at(&parent, &name, &st);
    let fd = step_dir(&parent, &name, false)?;
    let original = |dir: &OwnedFd, entry: &CStr, rel: &str| {
        stat_at(dir, entry).is_some_and(|e| {
            file_type(&e) == libc::S_IFLNK
                && e.st_birthtime <= born.saturating_add(window_secs)
                && is_mirror_link(dir, entry, rel)
        })
    };
    for entry in list_names(&fd)? {
        let text = entry.to_string_lossy().into_owned();
        if original(&fd, &entry, &text) {
            found.insert(text);
        } else if skeleton_dirs.contains(&text.as_str())
            && let Some(dst) = stat_at(&fd, &entry)
            && file_type(&dst) == libc::S_IFDIR
            && let Ok(sub) = {
                clear_acl_at_path(&lib.join(&text));
                unfreeze_at(&fd, &entry, &dst);
                step_dir(&fd, &entry, false)
            }
        {
            for child in list_names(&sub)? {
                let rel = format!("{text}/{}", child.to_string_lossy());
                if original(&sub, &child, &rel) {
                    found.insert(rel);
                }
            }
        }
    }
    Ok(found)
}

/// Whether the symlink `name` of `parent`, at `Library/<rel>`, points at the user's own `Library/<rel>`.
fn is_mirror_link(parent: &OwnedFd, name: &CStr, rel: &str) -> bool {
    let mut buf = [0u8; 1024];
    // SAFETY: valid fd and C string; `buf` is writable for the length passed.
    let n = unsafe {
        libc::readlinkat(
            parent.as_raw_fd(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    let Ok(n) = usize::try_from(n) else {
        return false;
    };
    let ups = rel.split('/').count() + 3;
    buf[..n] == *format!("{}{rel}", "../".repeat(ups)).as_bytes()
}

/// Makes `dir` an empty plain directory at 0700 whatever the workload left there: a regular file or a
/// symlink in its place is unlinked (the link itself, its target untouched), a directory is stripped of
/// flags and ACLs, made accessible and emptied, and so is every entry in it — ACLs by path
/// ([`Sweep::unlocking`]), since one denying `list` or `delete` cannot be undone through a descriptor.
/// Its parent is created when missing. Follows no symlink. For the native root only, between runs: it
/// runs under the native lock after a sweep found the launchers' containers empty.
///
/// Errors: `refused` with key `setup` naming the path and the command that repairs it, when the
/// directory cannot be made, or entries remain after the emptying (a system flag or another owner).
pub(crate) fn reset_dir(dir: &Path) -> Result<(), Refusal> {
    let fix = |why: String| {
        Refusal::keyed(
            "setup",
            format!(
                "the native work root {} cannot be reset ({why}); remove it by hand: `chflags -R nouchg,noschg {0} ; chmod -R -N {0} ; rm -rf {0}`",
                dir.display()
            ),
        )
    };
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else {
        return Err(fix("it has no parent".to_owned()));
    };
    std::fs::create_dir_all(parent)
        .map_err(|e| fix(format!("create {}: {e}", parent.display())))?;
    let parent_fd = open_dir(parent).map_err(|e| fix(format!("open {}: {e}", parent.display())))?;
    let name = CString::new(name.as_encoded_bytes()).map_err(|e| fix(e.to_string()))?;
    if let Some(st) = stat_at(&parent_fd, &name) {
        if file_type(&st) == libc::S_IFDIR {
            // Neither an ACL, a mode that denies the owner nor a flag may stop the open below.
            clear_acl_at_path(dir);
            unfreeze_at(&parent_fd, &name, &st);
            let fd = step_dir(&parent_fd, &name, false).map_err(|e| fix(e.to_string()))?;
            let mut sweep = Sweep::unlocking(&fd).map_err(|e| fix(e.to_string()))?;
            remove_children(&fd, 0, &mut sweep);
            sweep.drain();
            // SAFETY: a valid descriptor.
            unsafe { libc::fchmod(fd.as_raw_fd(), 0o700) };
            return match list_names(&fd) {
                Ok(left) if left.is_empty() => Ok(()),
                Ok(left) => Err(fix(format!("{} entries survived the removal", left.len()))),
                Err(e) => Err(fix(e.to_string())),
            };
        }
        let mut sweep = Sweep::unlocking(&parent_fd).map_err(|e| fix(e.to_string()))?;
        remove_entry(&parent_fd, &name, 0, &mut sweep);
        sweep.drain();
    }
    mkdir_at(&parent_fd, &name).map_err(|e| fix(e.to_string()))
}

/// Whether `rel`, under the directory `base`, is a regular file with an execute bit, reached without
/// following a symlink on any component (`base` itself must not be one). A `rel` with a `..` or an
/// absolute component is not.
pub(crate) fn is_executable_nofollow(base: &Path, rel: &Path) -> bool {
    let mut names = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(n) => match CString::new(n.as_encoded_bytes()) {
                Ok(c) => names.push(c),
                Err(_) => return false,
            },
            Component::CurDir => {}
            _ => return false,
        }
    }
    let Some((last, dirs)) = names.split_last() else {
        return false;
    };
    let Ok(base_fd) = open_dir(base) else {
        return false;
    };
    let Ok(dir) = descend(&base_fd, dirs, false) else {
        return false;
    };
    stat_at(&dir, last).is_some_and(|st| file_type(&st) == libc::S_IFREG && st.st_mode & 0o111 != 0)
}

/// Compiles the policy's `masks`; a mask that is not a valid glob is refused, naming `masks`.
fn mask_matcher(masks: &[String]) -> Result<Vec<glob::Pattern>, Refusal> {
    masks
        .iter()
        .map(|m| {
            crate::policy::compile_mask(m)
                .map_err(|why| Refusal::keyed("masks", format!("masks entry {m:?} {why}")))
        })
        .collect()
}

const MASK_OPTIONS: glob::MatchOptions = glob::MatchOptions {
    case_sensitive: false,
    require_literal_separator: true,
    require_literal_leading_dot: false,
};

/// Removes from the tree under `dir` every entry whose path relative to the walk's root matches a
/// mask, through descriptors that follow no symlink; a matched directory goes whole and is not entered.
/// Fails closed: an entry that is still there after its removal, or a directory below `MAX_DEPTH`,
/// refuses the stage. Adds the paths it removed to `removed`.
fn apply_masks(
    dir: &OwnedFd,
    prefix: &str,
    masks: &[glob::Pattern],
    depth: usize,
    removed: &mut Vec<String>,
) -> Result<(), Refusal> {
    if masks.is_empty() {
        return Ok(());
    }
    let names = list_names(dir).map_err(|e| symlink_refusal(prefix, &e))?;
    for name in names {
        let leaf = name.to_string_lossy();
        let rel = if prefix.is_empty() {
            leaf.into_owned()
        } else {
            format!("{prefix}/{leaf}")
        };
        if masks.iter().any(|m| m.matches_with(&rel, MASK_OPTIONS)) {
            if let Ok(mut sweep) = Sweep::new(dir) {
                remove_entry(dir, &name, 0, &mut sweep);
                sweep.drain();
            }
            removed.push(rel.clone());
            if stat_at(dir, &name).is_some() {
                return Err(Refusal::unkeyed(format!(
                    "the masked path {rel:?} could not be removed from the clone"
                )));
            }
            continue;
        }
        let Some(st) = stat_at(dir, &name) else {
            continue;
        };
        if file_type(&st) != libc::S_IFDIR {
            continue;
        }
        if depth >= MAX_DEPTH {
            return Err(Refusal::unkeyed(format!(
                "directory {rel:?} is nested deeper than masks are applied"
            )));
        }
        let sub = step_dir(dir, &name, false).map_err(|e| symlink_refusal(&rel, &e))?;
        apply_masks(&sub, &rel, masks, depth + 1, removed)?;
    }
    Ok(())
}

fn fstat_dev(fd: &OwnedFd) -> Option<libc::dev_t> {
    // SAFETY: valid fd; `st` is fully written when the call returns 0.
    unsafe {
        let mut st: libc::stat = std::mem::zeroed();
        (libc::fstat(fd.as_raw_fd(), &mut st) == 0).then_some(st.st_dev)
    }
}

#[cfg(test)]
mod hash_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    const CAP: u64 = 1 << 20;

    /// The hash of everything under `dir`, by path.
    fn tree_digest(dir: &Path) -> BTreeMap<String, Id> {
        let root = open_dir(dir).unwrap();
        let (entries, gaps) = tree::list(&root);
        assert_eq!(gaps, Gaps::default());
        let end = Instant::now() + tree::BUDGET;
        let hashes = tree::hash(&root, &entries, end, &|| false);
        hashes.ids.into_iter().collect()
    }

    /// Sets the user immutable flag on `p` without following a final symlink.
    fn uchg(p: &Path) {
        let c = CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid C string; a failure is caught by the assertion.
        let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_SYMLINK) };
        assert!(fd >= 0, "open {}", p.display());
        // SAFETY: a valid descriptor, closed right after.
        let rc = unsafe { libc::fchflags(fd, libc::UF_IMMUTABLE) };
        unsafe { libc::close(fd) };
        assert_eq!(rc, 0, "fchflags {}", p.display());
    }

    /// Adds an ACL entry denying deletion of `p` to everyone.
    fn deny_delete(p: &Path) {
        let st = std::process::Command::new("/bin/chmod")
            .args(["+a", "everyone deny delete"])
            .arg(p)
            .status()
            .unwrap();
        assert!(st.success());
    }

    /// Class: the workload picks which entries a cleanup cannot remove. Flags and ACLs it sets on its
    /// own files must not make them outlive the stage, the emptying of a directory, or a removal by name.
    #[test]
    fn cleanup_defeats_immutable_flags_and_acls() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let stuck = root.join("stuck");
        std::fs::create_dir(&stuck).unwrap();
        std::fs::write(stuck.join("flagged"), "s1").unwrap();
        uchg(&stuck.join("flagged"));
        std::fs::write(stuck.join("acl"), "s2").unwrap();
        deny_delete(&stuck.join("acl"));
        std::fs::create_dir(stuck.join("dir")).unwrap();
        std::fs::write(stuck.join("dir/inner"), "s3").unwrap();
        uchg(&stuck.join("dir/inner"));
        uchg(&stuck.join("dir"));
        std::os::unix::fs::symlink("/nonexistent", stuck.join("link")).unwrap();
        uchg(&stuck.join("link"));
        empty_dir(&stuck).unwrap();
        assert_eq!(names_in(&stuck).unwrap(), Vec::<String>::new());
        uchg(&stuck);
        remove_in(&root, "stuck").unwrap();
        assert_eq!(names_in(&root).unwrap(), Vec::<String>::new());

        // A stage whose files the workload froze is still removed when it is dropped.
        let work = root.join("work");
        let st = Stage::create(&work, "r", None, &BTreeMap::new(), None).unwrap();
        std::fs::write(st.dir().join("f"), "x").unwrap();
        uchg(&st.dir().join("f"));
        deny_delete(st.root());
        drop(st);
        assert_eq!(names_in(&work).unwrap(), Vec::<String>::new());
    }

    /// Class: the native root is replaced by something that is not a directory, or frozen. It is
    /// recreated empty at 0700; a symlink is removed as a link, never followed.
    #[test]
    fn reset_dir_recovers_a_root_that_is_not_a_plain_directory() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(t.path()).unwrap();
        let root = base.join("work/native");
        let outside = base.join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("keep"), "k").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;

        reset_dir(&root).unwrap();
        assert_eq!(mode(&root), 0o700);

        for breakage in ["file", "link", "frozen", "full"] {
            std::fs::remove_dir_all(&root).ok();
            match breakage {
                "file" => std::fs::write(&root, "f").unwrap(),
                "link" => std::os::unix::fs::symlink(&outside, &root).unwrap(),
                "frozen" => {
                    std::fs::create_dir(&root).unwrap();
                    uchg(&root);
                }
                _ => {
                    std::fs::create_dir(&root).unwrap();
                    std::fs::write(root.join("old"), "o").unwrap();
                    uchg(&root.join("old"));
                    std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o000))
                        .unwrap();
                }
            }
            reset_dir(&root).unwrap_or_else(|e| panic!("{breakage}: {e:?}"));
            assert_eq!(names_in(&root).unwrap(), Vec::<String>::new(), "{breakage}");
            assert_eq!(mode(&root), 0o700, "{breakage}");
            assert!(root.symlink_metadata().unwrap().is_dir(), "{breakage}");
        }
        assert_eq!(std::fs::read(outside.join("keep")).unwrap(), b"k");
    }

    /// Class: the workload chooses a shape the cleanup cannot finish, to make the native root
    /// unresettable for every later run. A tree deeper than `MAX_DEPTH`, and an entry that is both
    /// mode 000 and immutable (the mode blocks the open that would clear the flag), must still go.
    #[test]
    fn reset_dir_removes_a_too_deep_tree_and_a_frozen_unreadable_entry() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(t.path()).unwrap();
        let root = base.join("work/native");
        reset_dir(&root).unwrap();

        let mut deep = root.join("run");
        for _ in 0..(MAX_DEPTH * 2 + 6) {
            deep.push("d");
        }
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("leaf"), "l").unwrap();
        let locked = |p: &Path| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o000)).unwrap();
            // By path: mode 000 refuses the open that `uchg` uses.
            let c = CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: a valid C string; a failure is caught by the assertion.
            assert_eq!(unsafe { libc::chflags(c.as_ptr(), libc::UF_IMMUTABLE) }, 0);
        };
        std::fs::write(root.join("file000"), "f").unwrap();
        locked(&root.join("file000"));
        std::fs::create_dir_all(root.join("dir000/inner")).unwrap();
        std::fs::write(root.join("dir000/inner/x"), "x").unwrap();
        locked(&root.join("dir000/inner"));
        locked(&root.join("dir000"));

        reset_dir(&root).unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(names_in(&root).unwrap(), Vec::<String>::new());
        // The same input under `remove_in` and `empty_dir`, the cleanup of the launchers' containers.
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(root.join("file000"), "f").unwrap();
        locked(&root.join("file000"));
        empty_dir(&root).unwrap();
        assert_eq!(names_in(&root).unwrap(), Vec::<String>::new());
        std::fs::create_dir_all(&deep).unwrap();
        remove_in(&root, "run").unwrap();
        assert_eq!(names_in(&root).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn clone_leaves_the_original_unchanged_and_writes_inline_files() {
        let t = tempfile::tempdir().unwrap();
        let project = t.path().join("project");
        std::fs::create_dir_all(project.join("sub")).unwrap();
        std::fs::write(project.join("a.txt"), "original").unwrap();
        std::fs::write(project.join("sub/b.txt"), "b").unwrap();
        let before = tree_digest(&project);

        let work = t.path().join("work");
        let stage = Stage::create(
            &work,
            "run1",
            Some(&project),
            &files(&[("new/c.txt", "c")]),
            Some("sub"),
        )
        .unwrap();
        std::fs::write(stage.dir().join("a.txt"), "changed in the clone").unwrap();
        assert_eq!(
            std::fs::read_to_string(stage.dir().join("new/c.txt")).unwrap(),
            "c"
        );
        assert_eq!(tree_digest(&project), before, "the original changed");
        let dir = stage.dir().to_path_buf();
        drop(stage);
        assert!(!dir.exists(), "the run directory outlived the stage");
    }

    #[test]
    fn changed_files_lists_created_and_modified_only() {
        let t = tempfile::tempdir().unwrap();
        let project = t.path().join("p");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join("same.txt"), "same").unwrap();
        std::fs::write(project.join("edit.txt"), "old").unwrap();
        let stage =
            Stage::create(&t.path().join("w"), "r", Some(&project), &files(&[]), None).unwrap();
        std::fs::write(stage.dir().join("edit.txt"), "new").unwrap();
        std::fs::write(stage.dir().join("made.txt"), "made").unwrap();
        let (changed, truncated) = stage.changed_files(1024);
        let paths: Vec<_> = changed.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["edit.txt", "made.txt"]);
        assert_eq!(changed[0].content.as_deref(), Some("new"));
        assert!(!truncated);
    }

    #[test]
    fn changed_file_content_respects_the_cap() {
        let t = tempfile::tempdir().unwrap();
        let stage =
            Stage::create(&t.path().join("w"), "r", None, &files(&[("x", "")]), None).unwrap();
        std::fs::write(stage.dir().join("big.txt"), "0123456789").unwrap();
        let (changed, truncated) = stage.changed_files(11);
        assert_eq!(changed[0].content.as_deref(), Some("0123"));
        assert!(changed[0].truncated && truncated);
    }

    #[test]
    fn a_symlink_planted_in_the_run_dir_is_not_followed_when_reading_back() {
        let t = tempfile::tempdir().unwrap();
        let secret = t.path().join("secret.txt");
        std::fs::write(&secret, "host secret").unwrap();
        let stage =
            Stage::create(&t.path().join("w"), "r", None, &files(&[("x", "")]), None).unwrap();
        std::os::unix::fs::symlink(&secret, stage.dir().join("leak")).unwrap();
        std::fs::create_dir(stage.dir().join("d")).unwrap();
        std::os::unix::fs::symlink(t.path(), stage.dir().join("d/up")).unwrap();
        let (changed, _) = stage.changed_files(1024);
        for c in &changed {
            assert_ne!(c.content.as_deref(), Some("host secret"), "{}", c.path);
        }
        assert!(
            changed
                .iter()
                .any(|c| c.path == "leak" && c.content.is_none())
        );
    }

    #[test]
    fn an_inline_file_through_a_project_symlink_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let outside = t.path().join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let project = t.path().join("p");
        std::fs::create_dir_all(&project).unwrap();
        std::os::unix::fs::symlink(&outside, project.join("out")).unwrap();
        let err = Stage::create(
            &t.path().join("w"),
            "r",
            Some(&project),
            &files(&[("out/escaped.txt", "x")]),
            None,
        )
        .unwrap_err();
        assert!(err.reason.contains("symlink"), "{}", err.reason);
        assert!(
            !outside.join("escaped.txt").exists(),
            "wrote through the link"
        );
        assert!(
            !t.path().join("w/r").exists(),
            "a refused stage left its directory"
        );
    }

    #[test]
    fn a_cwd_through_a_project_symlink_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let project = t.path().join("p");
        std::fs::create_dir_all(&project).unwrap();
        std::os::unix::fs::symlink(t.path(), project.join("up")).unwrap();
        let err = Stage::create(
            &t.path().join("w"),
            "r",
            Some(&project),
            &files(&[]),
            Some("up/x"),
        )
        .unwrap_err();
        assert!(err.reason.contains("symlink"), "{}", err.reason);
        assert!(!t.path().join("x").exists());
    }

    fn maxrss_bytes() -> u64 {
        // SAFETY: getrusage fills the zeroed struct it is given.
        let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
        ru.ru_maxrss as u64
    }

    /// Class: the host follows a path the workload controls. A FIFO where an inline file goes, and a
    /// run directory renamed away and replaced by a link, must neither hang nor reach the host.
    #[test]
    fn a_path_the_workload_controls_never_hangs_or_leaves_the_run() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let project = root.join("p");
        std::fs::create_dir_all(&project).unwrap();
        let fifo = CString::new(project.join("pipe").as_os_str().as_encoded_bytes()).unwrap();
        // SAFETY: a valid C string.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let (work, p) = (root.join("w"), project.clone());
        std::thread::spawn(move || {
            let r = Stage::create(&work, "r", Some(&p), &files(&[("pipe", "x")]), None);
            tx.send(r.map(|_| ()).map_err(|e| e.reason)).ok();
        });
        let r = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("Stage::create hung on a FIFO at an inline-file path");
        let reason = r.unwrap_err();
        assert!(reason.contains("pipe"), "{reason}");
        assert!(
            !root.join("w/r").exists(),
            "a refused stage left its directory"
        );

        // The run directory swapped for a link to a host directory mid-run.
        let host = root.join("host");
        std::fs::create_dir_all(&host).unwrap();
        std::fs::write(host.join("secret.txt"), "host secret").unwrap();
        let stage = Stage::create(&root.join("w"), "s", None, &files(&[("a", "1")]), None).unwrap();
        std::fs::write(stage.dir().join("made"), "made").unwrap();
        std::fs::rename(root.join("w/s"), root.join("w/s.moved")).unwrap();
        std::os::unix::fs::symlink(&host, root.join("w/s")).unwrap();
        let (changed, _) = stage.changed_files(1024);
        let paths: Vec<_> = changed.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["made"], "read through the swapped link");
        drop(stage);
        assert_eq!(
            std::fs::read_to_string(host.join("secret.txt")).unwrap(),
            "host secret",
            "the removal followed the swapped link"
        );
        assert!(
            !root.join("w/s.moved/project/made").exists(),
            "the real run directory was not emptied"
        );
    }

    /// Class: hostile size makes the host's work unbounded. A 1.5 GB sparse file is hashed for
    /// two seconds at most and never held, and thousands of files cannot grow the list past the cap.
    #[test]
    fn hostile_size_is_bounded_by_the_output_cap() {
        let t = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(t.path()).unwrap();
        let project = root.join("p");
        std::fs::create_dir_all(&project).unwrap();
        let old = File::create(project.join("old-sparse")).unwrap();
        old.set_len(1536 << 20).unwrap();
        let cap = 65_536;
        let rss_before = maxrss_bytes();
        let started = std::time::Instant::now();
        let stage = Stage::create(&root.join("w"), "r", Some(&project), &files(&[]), None).unwrap();
        let sparse = File::create(stage.dir().join("big")).unwrap();
        sparse.set_len(1536 << 20).unwrap();
        for i in 0..5000 {
            std::fs::write(stage.dir().join(format!("f{i}")), "x").unwrap();
        }
        let (changed, truncated) = stage.changed_files(100);
        assert!(truncated, "5000 files fit a cap of 100");
        let bytes: usize = changed.iter().map(|c| c.path.len()).sum();
        assert!(
            bytes <= 100 && changed.len() <= 100,
            "{} files, {bytes} bytes",
            changed.len()
        );
        let (changed, truncated) = stage.changed_files(cap);
        assert!(truncated && changed.len() < 5001);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "{:?}",
            started.elapsed()
        );
        let grown = maxrss_bytes().saturating_sub(rss_before);
        assert!(grown < 256 << 20, "host memory grew by {} MiB", grown >> 20);
    }

    fn masked_project(masks: &[&str]) -> (tempfile::TempDir, Stage) {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("p");
        std::fs::create_dir_all(p.join("sub/deep")).unwrap();
        std::fs::create_dir_all(p.join("secrets")).unwrap();
        for f in [
            "keep.txt",
            ".env",
            ".env.local",
            "env.txt",
            "a.pem",
            "sub/b.pem",
            "sub/deep/c.pem",
            "sub/ok.txt",
            "secrets/s",
        ] {
            std::fs::write(p.join(f), "x").unwrap();
        }
        let masks: Vec<String> = masks.iter().map(|m| m.to_string()).collect();
        let stage = Stage::create_masked(
            &t.path().join("w"),
            "m",
            Some(&p.canonicalize().unwrap()),
            &files(&[]),
            None,
            &masks,
        )
        .unwrap();
        (t, stage)
    }

    fn present(stage: &Stage) -> Vec<String> {
        let mut v: Vec<String> = tree_digest(stage.dir()).into_keys().collect();
        v.sort();
        v
    }

    #[test]
    fn masks_remove_matching_files_and_directories_from_the_clone_not_the_original() {
        let (t, stage) = masked_project(&[".env", ".env.*", "**/*.pem", "secrets"]);
        assert_eq!(present(&stage), ["env.txt", "keep.txt", "sub/ok.txt"]);
        assert!(!stage.dir().join("secrets").exists());
        assert!(t.path().join("p/.env").exists(), "the original was touched");
        assert!(t.path().join("p/secrets/s").exists());
    }

    #[test]
    fn masked_paths_never_appear_in_changed_files() {
        let (_t, stage) = masked_project(&["**/*.pem", ".env*"]);
        std::fs::write(stage.dir().join("new.txt"), "n").unwrap();
        let (changed, cut) = stage.changed_files(CAP);
        assert!(!cut);
        let paths: Vec<_> = changed.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["new.txt"]);
    }

    #[test]
    fn a_mask_is_relative_to_the_root_and_a_star_stops_at_a_slash() {
        let (_t, stage) = masked_project(&["*.pem", "sub/*.pem"]);
        assert_eq!(
            present(&stage),
            [
                ".env",
                ".env.local",
                "env.txt",
                "keep.txt",
                "secrets/s",
                "sub/deep/c.pem",
                "sub/ok.txt"
            ]
        );
    }

    #[test]
    fn masks_match_case_insensitively() {
        let (_t, stage) = masked_project(&[".ENV"]);
        assert!(!stage.dir().join(".env").exists());
    }

    #[test]
    fn no_masks_leave_the_clone_whole() {
        let (_t, stage) = masked_project(&[]);
        assert_eq!(present(&stage).len(), 9);
    }

    #[test]
    fn an_invalid_mask_refuses_the_stage_naming_masks_and_leaves_no_directory() {
        let t = tempfile::tempdir().unwrap();
        let r = Stage::create_masked(
            &t.path().join("w"),
            "m",
            None,
            &files(&[]),
            None,
            &["[".to_string()],
        )
        .unwrap_err();
        assert_eq!(r.key.as_deref(), Some("masks"));
        assert!(!t.path().join("w/m").exists());
    }

    #[test]
    fn a_symlink_planted_in_the_project_is_masked_as_a_link_never_followed() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("p");
        let outside = t.path().join("outside");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("secret.pem"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, p.join("link")).unwrap();
        std::os::unix::fs::symlink(&outside, p.join("key.pem")).unwrap();
        let stage = Stage::create_masked(
            &t.path().join("w"),
            "m",
            Some(&p.canonicalize().unwrap()),
            &files(&[]),
            None,
            &["**/*.pem".to_string(), "link".to_string()],
        )
        .unwrap();
        assert!(std::fs::symlink_metadata(stage.dir().join("key.pem")).is_err());
        assert!(std::fs::symlink_metadata(stage.dir().join("link")).is_err());
        assert!(outside.join("secret.pem").exists(), "a link was followed");
    }

    /// Class: a project the host cannot clone. On another volume than the run directory, a clone
    /// cannot cross: the stage is refused naming the project and saying so, never filled by a copy,
    /// and the run directory it began is gone.
    #[cfg(feature = "integration")]
    #[test]
    fn a_project_on_another_volume_is_refused_not_copied() {
        let volume = crate::testkit::SparseVolume::attach();
        let project = volume.path().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("f"), "x").unwrap();
        let t = tempfile::tempdir().unwrap();
        let work = t.path().join("w");

        let err = Stage::create(&work, "r", Some(&project), &BTreeMap::new(), None).unwrap_err();

        assert!(err.reason.contains("another volume"), "{err:?}");
        assert!(
            err.reason.contains(&project.display().to_string()),
            "{err:?}"
        );
        assert!(
            names_in(&work).unwrap().is_empty(),
            "the run directory was left"
        );
    }
}

#[cfg(all(test, feature = "integration"))]
pub(crate) mod hard_disk_tests;

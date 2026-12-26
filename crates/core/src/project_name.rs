// SPDX-License-Identifier: Apache-2.0
//! The facts that name a project: its `origin` remote and the name its root manifest declares.
//!
//! The project is untrusted, so its files are read as data: no `git` runs, no include is followed, and
//! every file is opened without following a link as its last component or blocking on a pipe, must be a
//! regular file, and is read up to [`MAX_FILE_BYTES`]. Nothing here fails: a fact that cannot be read is
//! absent.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The most bytes read of a git or manifest file; a larger one is treated as absent.
const MAX_FILE_BYTES: u64 = 1 << 20;

/// The longest origin, name or subpath a project may supply; a longer one is treated as absent. The
/// identifier they build is written to the queue and the journal, outside every limit on output.
const MAX_FACT_BYTES: usize = 1024;

/// The `origin` of the repository that holds a project, in the scheme's `origin-url` form.
#[derive(Debug, PartialEq, Eq)]
pub struct Repository {
    /// `https://host/path`, lowercase, with no user, port, `.git` or trailing slash.
    pub origin: String,
    /// The last segment of the origin's path.
    pub name: String,
    /// The project's path inside the repository; `None` when it is the repository's root.
    pub subpath: Option<String>,
}

/// The git directories of a project, and where it is in their checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// The checkout's own directory, with its `HEAD`.
    pub own: PathBuf,
    /// The directory with the objects and the branches; another than `own` only in a linked worktree.
    pub common: PathBuf,
    /// The project's path in the checkout; empty at its root.
    pub inside: String,
}

/// The checkout that holds `project`, found upwards from it as git does; `None` when there is none. A `.git`
/// file is followed only where the repository it names confirms it.
pub fn checkout(project: &Path) -> Option<Checkout> {
    let project = std::fs::canonicalize(project).ok()?;
    let (root, dot_git) = dot_git_above(&project)?;
    let GitDirs { own, common } = git_dirs(&dot_git)?;
    let inside = project.strip_prefix(root).ok()?.to_str()?.to_owned();
    Some(Checkout {
        own,
        common,
        inside,
    })
}

/// The nearest folder from `project` up that has a `.git`, and it.
fn dot_git_above(project: &Path) -> Option<(&Path, PathBuf)> {
    project
        .ancestors()
        .map(|dir| (dir, dir.join(".git")))
        .find(|(_, git)| git.symlink_metadata().is_ok())
}

/// The repository that holds `project`, found upwards from it as git does; `None` when there is none, or
/// its `origin` is missing or not a network address.
pub fn repository(project: &Path) -> Option<Repository> {
    let project = std::fs::canonicalize(project).ok()?;
    let (root, dot_git) = dot_git_above(&project)?;
    let config = read_text(&git_dirs(&dot_git)?.common.join("config"))?;
    let origin = normalise_origin(&origin_url(&config)?)?;
    let name = origin.rsplit('/').next()?.to_owned();
    let inside = project.strip_prefix(root).ok()?.to_str()?;
    if origin.len() > MAX_FACT_BYTES || inside.len() > MAX_FACT_BYTES {
        return None;
    }
    Some(Repository {
        origin,
        name,
        subpath: (!inside.is_empty()).then(|| inside.to_owned()),
    })
}

/// The name the project's root `Cargo.toml` declares, else its `package.json`'s.
pub fn manifest_name(project: &Path) -> Option<String> {
    let cargo = || {
        let table: toml::Table = read_text(&project.join("Cargo.toml"))?.parse().ok()?;
        Some(table.get("package")?.get("name")?.as_str()?.to_owned())
    };
    let npm = || {
        let text = read_text(&project.join("package.json"))?;
        let json: serde_json::Value = serde_json::from_str(&text).ok()?;
        Some(json.get("name")?.as_str()?.to_owned())
    };
    cargo()
        .or_else(npm)
        .filter(|name| name.len() <= MAX_FACT_BYTES)
}

/// The two directories git keeps for a checkout: its own, and the one with the repository's `config`,
/// which differ only in a linked worktree.
struct GitDirs {
    own: PathBuf,
    common: PathBuf,
}

/// The git directories behind `dot_git`, the `.git` of a canonical path.
///
/// A `.git` file and all it leads to can be the project's own, so it is believed only for a place the
/// named repository itself made: `<common>/worktrees/<name>`, which names the `.git` file back, or a
/// directory under the `modules` of the checkout above, whose `core.worktree` is this checkout.
/// Otherwise a project could name its runs after any repository on the machine.
fn git_dirs(dot_git: &Path) -> Option<GitDirs> {
    // A `.git` that is a symlink is neither, so it names nothing.
    if dot_git.symlink_metadata().ok()?.is_dir() {
        return Some(GitDirs {
            own: dot_git.to_owned(),
            common: dot_git.to_owned(),
        });
    }
    let root = dot_git.parent()?;
    let own = {
        let pointer = read_text(dot_git)?;
        std::fs::canonicalize(root.join(pointer.strip_prefix("gitdir:")?.trim())).ok()?
    };
    let leads_to = |file: &str| {
        let path = read_text(&own.join(file))?;
        std::fs::canonicalize(own.join(path.trim())).ok()
    };
    if leads_to("gitdir").is_some_and(|back| back == dot_git) {
        let common = leads_to("commondir")?;
        return (own.parent()? == common.join("worktrees")).then_some(GitDirs { own, common });
    }
    // A submodule. Only the nearest checkout above counts, as for git, so the walk stays linear.
    let above = root
        .ancestors()
        .skip(1)
        .map(|dir| dir.join(".git"))
        .find(|git| git.symlink_metadata().is_ok())?;
    let modules = git_dirs(&above)?.own.join("modules");
    let config = read_text(&own.join("config"))?;
    let checkout = own.join(config_value(&config, "core", "", "worktree")?);
    let is_ours = own.starts_with(modules) && std::fs::canonicalize(checkout).ok()? == root;
    is_ours.then(|| GitDirs {
        common: own.clone(),
        own,
    })
}

/// The text of the regular file at `path`, opened without following a link as its last component or blocking on a
/// pipe; `None` for another kind of file, one over 1 MiB, and one that is not UTF-8.
pub fn read_text(path: &Path) -> Option<String> {
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    (text.len() as u64 <= MAX_FILE_BYTES).then_some(text)
}

/// The first `url` of `[remote "origin"]` in a git config.
fn origin_url(config: &str) -> Option<String> {
    let url = config_value(config, "remote", "\"origin\"", "url")?;
    Some(url.split([' ', '\t']).next()?.to_owned())
}

/// The first `key` of `[section]`, or of `[section subsection]`, in a git config; `subsection` is as
/// written there, quotes included, and empty for none. A value that is empty, has an escape or is
/// continued on the next line is absent.
fn config_value(config: &str, section: &str, subsection: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for line in config.lines() {
        let mut line = line.trim();
        if let Some(header) = line.strip_prefix('[') {
            let (header, rest) = header.split_once(']')?;
            let (name, sub) = header
                .split_once(char::is_whitespace)
                .unwrap_or((header, ""));
            inside = name.eq_ignore_ascii_case(section) && sub.trim() == subsection;
            line = rest.trim();
        }
        if inside
            && let Some((found, value)) = line.split_once('=')
            && found.trim().eq_ignore_ascii_case(key)
        {
            let value = value.trim();
            let value = match value.strip_prefix('"') {
                Some(quoted) => quoted.split_once('"')?.0,
                None => value.split(['#', ';']).next()?.trim(),
            };
            return (!value.is_empty() && !value.contains('\\')).then(|| value.to_owned());
        }
    }
    None
}

/// Rewrites a remote into `https://host/path`: the SSH forms too, without user, password, port, `.git`
/// or trailing slash, in lowercase. `None` for a local path or another scheme. The result is a candidate:
/// the `ref-id` crate still decides whether it is well formed.
fn normalise_origin(url: &str) -> Option<String> {
    let (authority, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            let known = ["https", "http", "ssh", "git", "git+ssh", "ssh+git"];
            if !known.contains(&scheme.to_ascii_lowercase().as_str()) {
                return None;
            }
            rest.split_once('/')?
        }
        // `user@host:path`; a colon after a slash belongs to a local path.
        None => url
            .split_once(':')
            .filter(|(host, _)| !host.contains('/'))?,
    };
    let host = authority.rsplit('@').next()?;
    let host = host.split(':').next()?;
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(format!("https://{host}/{path}").to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn every_spelling_of_a_remote_is_one_origin() {
        for url in [
            "https://github.com/Acme/Handbook.git",
            "https://github.com/acme/handbook/",
            "https://user:token@github.com/acme/handbook",
            "http://github.com:8080/acme/handbook.git/",
            "ssh://git@github.com:22/acme/handbook.git",
            "git@github.com:acme/handbook.git",
            "github.com:/acme/handbook",
        ] {
            assert_eq!(
                normalise_origin(url).as_deref(),
                Some("https://github.com/acme/handbook"),
                "{url}"
            );
        }
        for url in [
            "/srv/git/x.git",
            "../x",
            "file:///srv/x",
            "./a:b/c",
            "https://h",
        ] {
            assert_eq!(normalise_origin(url), None, "{url}");
        }
    }

    #[test]
    fn the_config_is_read_as_data() {
        let url = |c: &str| origin_url(c);
        let want = Some("https://h.io/a".to_owned());
        assert_eq!(
            url(
                "[core]\n\turl = no\n[remote \"origin\"]\n\tfetch = +x\n\turl = https://h.io/a # c\n\turl = second"
            ),
            want
        );
        assert_eq!(url("[REMOTE \"origin\"] URL = \"https://h.io/a\""), want);
        assert_eq!(url("[remote \"Origin\"]\nurl = https://h.io/a"), None);
        assert_eq!(
            url("[include]\npath = /etc/passwd\n[remote \"up\"]\nurl = x"),
            None
        );
        assert_eq!(url("[remote \"origin\"]\nurl = https://h.io/\\\na"), None);
        assert_eq!(url("[remote \"origin\"\nurl = x"), None);
        assert_eq!(url("[remote \"origin\"]\nurl = \"https://h.io/a"), None);
    }

    #[test]
    fn a_clone_a_worktree_and_a_subdirectory_share_the_origin() {
        let t = tempfile::tempdir().unwrap();
        let config = "[remote \"origin\"]\n\turl = git@github.com:acme/handbook.git\n";
        write(&t.path().join("clone/.git/config"), config);
        write(
            &t.path().join("clone/.git/worktrees/w/commondir"),
            "../..\n",
        );
        let pointer = t.path().join("clone/.git/worktrees/w");
        let back = t.path().join("elsewhere/.git");
        write(&pointer.join("gitdir"), &format!("{}\n", back.display()));
        write(
            &t.path().join("elsewhere/.git"),
            &format!("gitdir: {}\n", pointer.display()),
        );
        std::fs::create_dir_all(t.path().join("elsewhere/packages/x")).unwrap();

        let of = |p: &str| repository(&t.path().join(p)).unwrap();
        assert_eq!(of("clone"), of("elsewhere"));
        assert_eq!(of("clone").name, "handbook");
        assert_eq!(of("clone").subpath, None);
        assert_eq!(
            of("elsewhere/packages/x").subpath.as_deref(),
            Some("packages/x")
        );

        let of_sub = |back: &str| format!("[core]\n\tworktree = {back}\n{config}");
        write(
            &t.path().join("clone/.git/modules/sub/config"),
            &of_sub("../../../sub"),
        );
        write(
            &t.path().join("clone/sub/.git"),
            "gitdir: ../.git/modules/sub\n",
        );
        assert_eq!(of("clone/sub").subpath, None);

        // A project that points at a repository which does not know it takes no name from it.
        write(
            &t.path().join("hostile/.git"),
            &format!("gitdir: {}\n", pointer.display()),
        );
        assert_eq!(repository(&t.path().join("hostile")), None);

        // A submodule checked out in a linked worktree is kept under that worktree's git directory.
        write(
            &pointer.join("modules/sub/config"),
            &of_sub(t.path().join("elsewhere/sub").to_str().unwrap()),
        );
        write(
            &t.path().join("elsewhere/sub/.git"),
            &format!("gitdir: {}\n", pointer.join("modules/sub").display()),
        );
        assert_eq!(of("elsewhere/sub").name, "handbook");
    }

    /// Class: a git directory the project made for itself, which leads to another repository.
    #[test]
    fn a_forged_git_directory_borrows_no_name() {
        let t = tempfile::tempdir().unwrap();
        let at = |p: &str| t.path().join(p);
        let config = "[remote \"origin\"]\n\turl = https://h.io/private/victim\n";
        write(&at("victim/.git/config"), config);
        write(&at("victim/.git/modules/s/config"), config);
        write(&at("victim/.git/worktrees/w/modules/s/config"), config);

        write(&at("victim/evil/.git"), "gitdir: ../.git/modules/s\n");
        assert_eq!(repository(&at("victim/evil")), None, "names no checkout");
        let elsewhere = format!("[core]\n\tworktree = ../../../real\n{config}");
        write(&at("victim/.git/modules/s/config"), &elsewhere);
        std::fs::create_dir_all(at("victim/real")).unwrap();
        assert_eq!(repository(&at("victim/evil")), None, "names another one");

        write(&at("a/.git"), "gitdir: g\n");
        write(&at("a/g/gitdir"), "../.git\n");
        write(&at("a/g/commondir"), "../../victim/.git\n");
        assert_eq!(repository(&at("a")), None, "a worktree outside `worktrees`");

        write(&at("b/p/.git"), "gitdir: ../.git/modules/x\n");
        write(
            &at("b/.git/modules/x/commondir"),
            "../../../../victim/.git\n",
        );
        assert_eq!(repository(&at("b/p")), None, "a submodule's `commondir`");

        write(&at("c/.git"), "gitdir: ../victim/.git/worktrees/w\n");
        write(
            &at("c/p/.git"),
            "gitdir: ../../victim/.git/worktrees/w/modules/s\n",
        );
        assert_eq!(
            repository(&at("c/p")),
            None,
            "a checkout above that is forged"
        );

        std::fs::create_dir_all(at("d/.git/modules")).unwrap();
        std::os::unix::fs::symlink(at("victim/.git/modules/s"), at("d/.git/modules/s")).unwrap();
        write(&at("d/p/.git"), "gitdir: ../.git/modules/s\n");
        assert_eq!(repository(&at("d/p")), None, "a link inside `modules`");
    }

    /// Every directory of a deep path names the one above; the walk must not multiply.
    #[test]
    fn a_deep_chain_of_git_files_ends_at_once() {
        let t = tempfile::tempdir().unwrap();
        let mut dir = t.path().to_owned();
        for _ in 0..200 {
            write(&dir.join(".git"), "gitdir: .\n");
            dir.push("d");
        }
        write(&dir.join(".git"), "gitdir: .\n");
        let start = std::time::Instant::now();
        assert_eq!(repository(&dir), None);
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }

    /// Class: a project's file that is not a plain small file. None may block, be followed or be read.
    #[test]
    fn a_hostile_file_is_absent() {
        let t = tempfile::tempdir().unwrap();
        let good = "[package]\nname = \"victim\"\n";
        write(&t.path().join("outside.toml"), good);
        let with = |name: &str, make: &dyn Fn(&Path)| {
            let dir = t.path().join(name);
            std::fs::create_dir_all(&dir).unwrap();
            make(&dir.join("Cargo.toml"));
            manifest_name(&dir)
        };
        let fifo = |p: &Path| {
            let c = std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
            // SAFETY: a valid C string.
            assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        };
        let link = |p: &Path| std::os::unix::fs::symlink(t.path().join("outside.toml"), p).unwrap();
        let big = |p: &Path| {
            write(
                p,
                &format!("{good}#{}", "x".repeat(MAX_FILE_BYTES as usize)),
            )
        };
        let deep = |p: &Path| write(p, &format!("{good}a = {}", "[".repeat(200_000)));
        assert_eq!(with("good", &|p| write(p, good)).as_deref(), Some("victim"));
        assert_eq!(with("fifo", &fifo), None);
        assert_eq!(with("link", &link), None);
        assert_eq!(with("big", &big), None);
        assert_eq!(with("deep", &deep), None);
        assert_eq!(with("dir", &|p| std::fs::create_dir(p).unwrap()), None);
    }
}

// SPDX-License-Identifier: Apache-2.0
//! What a person is asked before a call of a model goes on, and the word that comes back. A model's arguments never hold a yes: it is the word of what
//! starts the command, for the one folder that the person was shown.

use std::path::{Path, PathBuf};

use explosive_sandbox_core::certificate::Request;

use crate::backend::native;
use crate::certificate;
use crate::data;
use crate::document::validate_with;
use crate::mcp;
use crate::policy::{ContainerService, Policy, Refusal, VerifyNetwork};
use crate::spec::{NetworkProfile, RunSpec};

/// What a person said yes to, for one call. Each is a canonical path.
#[derive(Debug, Clone, Default)]
pub struct Word {
    /// The folder that the run may use though the policy does not admit it.
    pub folder: Option<PathBuf>,
    /// The folder whose packages the network may be asked about.
    pub network: Option<PathBuf>,
    /// The folder a certificate may be written in, after its texts were shown.
    pub certificate: Option<PathBuf>,
    /// Whether who asks started the run it asks about.
    pub is_own_run: bool,
}

/// The most hidden links of a home that are followed.
const MAX_LINKS: usize = 256;
/// The most links that one of them may lead by.
const MAX_STEPS: usize = 32;

/// Whether a person may admit `folder`, a canonical path, for every run to come: neither the root, nor the home or what holds it, nor a hidden folder of the home or its
/// Library, where programs keep keys and settings, with what is in them, nor where a link among those leads, nor `data`, the data directory, what is in it and what holds it. Where any of it cannot be told, no. A run in such a folder can still be allowed once.
pub fn may_always(folder: &Path, home: &Path, data: &Path) -> bool {
    let touches = |guarded: &Path| {
        let guarded = guarded
            .canonicalize()
            .unwrap_or_else(|_| guarded.to_owned());
        // A disk that takes a name in any letter case has the same folder under each.
        let [folder, guarded] =
            [folder, &guarded].map(|path| path.to_string_lossy().to_lowercase());
        let (folder, guarded) = (Path::new(&folder), Path::new(&guarded));
        folder.starts_with(guarded) || guarded.starts_with(folder)
    };
    let home = data::canonical(home);
    // Programs keep their keys and settings in a hidden folder of the home, or in its Library. Which ones do changes with each new program.
    let is_guarded = |folder: &Path| {
        let first = folder
            .strip_prefix(&home)
            .ok()
            .and_then(|inside| inside.iter().next());
        first.is_some_and(|first| {
            let first = first.to_string_lossy();
            first.starts_with('.') || first.eq_ignore_ascii_case("library")
        })
    };
    // Such an entry can be a link to a place with a plain name.
    let mut links = 0;
    let mut is_apart = |entry: std::io::Result<std::fs::DirEntry>| -> std::io::Result<bool> {
        let entry = entry?;
        if !is_guarded(&entry.path()) || !entry.file_type()?.is_symlink() {
            return Ok(true);
        }
        links += 1;
        Ok(links <= MAX_LINKS && !link_touches(&entry.path(), folder)?)
    };
    let are_links_apart = std::fs::read_dir(&home)
        .is_ok_and(|mut entries| entries.all(|entry| is_apart(entry).unwrap_or(false)));
    !home.starts_with(folder)
        && !is_guarded(folder)
        && are_links_apart
        && !touches(data)
        && !["/etc", "/System", "/Library", "/var/root"]
            .iter()
            .any(|dir| touches(Path::new(dir)))
}

/// Whether `folder`, a canonical path, holds a place that the link at `link` leads by or to, is that place, or is in it. Each link on the way counts, one in
/// the middle of a path too. Places are told by what they are and not by their spelling. An error where that is not known: something that cannot be read,
/// and more than [`MAX_STEPS`] links.
fn link_touches(link: &Path, folder: &Path) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;
    let id = |path: &Path| {
        let found = path.symlink_metadata()?;
        std::io::Result::Ok((found.dev(), found.ino()))
    };
    let own = id(folder)?;
    // Up from a place to the first thing that is there, and on to the root.
    let holds = |place: &Path| {
        for up in place.ancestors() {
            match id(up) {
                Ok(up) if up == own => return Ok(true),
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(false)
    };
    // What is still to be walked, the next step last.
    let steps = |path: &Path| -> Vec<std::ffi::OsString> {
        path.iter().rev().map(ToOwned::to_owned).collect()
    };
    let (mut at, mut left, mut followed) = (PathBuf::new(), steps(link), 0);
    while let Some(step) = left.pop() {
        if step == ".." {
            // Of what is not there, or is no folder, there is none.
            if !at.symlink_metadata()?.is_dir() {
                return Err(std::io::ErrorKind::NotADirectory.into());
            }
            at.pop();
            continue;
        }
        // The root, which comes first of a whole path, takes the place of all before it.
        let next = at.join(step);
        match next.symlink_metadata() {
            Ok(found) if found.is_symlink() => {
                followed += 1;
                if followed > MAX_STEPS {
                    return Err(std::io::ErrorKind::QuotaExceeded.into());
                }
                if holds(&next)? {
                    return Ok(true);
                }
                left.extend(steps(&std::fs::read_link(&next)?));
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => at = next,
        }
    }
    if holds(&at)? {
        return Ok(true);
    }
    let end = match id(&at) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        end => end?,
    };
    for up in folder.ancestors() {
        if id(up)? == end {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Adds `folder` to the policy's `projectPaths`, on a person's word. Refuses one that is no whole path of a folder, or leads elsewhere, and one that
/// [`may_always`] keeps out.
pub fn allow_always(folder: &Path) -> Result<(), Refusal> {
    let data = data::canonical(&data::data_dir()?);
    data::check_private(&data)?;
    let is_itself = folder.canonicalize().is_ok_and(|real| real == folder) && folder.is_dir();
    if !is_itself {
        return Err(Refusal::unkeyed(
            "it is not the path of a folder, or it leads to another one",
        ));
    }
    let home = native::user_home()
        .ok_or_else(|| Refusal::unkeyed("the home of this user is not known"))?;
    if !may_always(folder, &home, &data) {
        return Err(Refusal::keyed(
            "projectPaths",
            "this folder is not one to admit for every run: it is the home, holds it, or has to do with keys and settings",
        ));
    }
    crate::document::allow_folder(&data::policy_path_from_env()?, folder)
}

/// The spec's project as it is now, when it can be resolved.
fn project_of(spec: &RunSpec) -> Option<PathBuf> {
    spec.project.as_deref()?.canonicalize().ok()
}

/// What of the call of the tool `name` with the arguments `text` waits for a person: `folder`, `network` and `certificate`, each with what they have to be
/// shown, and whether a stopped container system may be asked about. A call that is refused whatever they say asks nothing.
pub fn needs(name: &str, text: &str, secure: bool) -> serde_json::Value {
    let nothing = || serde_json::json!({});
    let Ok(path) = data::policy_path_from_env() else {
        return nothing();
    };
    let Ok(policy) = Policy::load(&path) else {
        return nothing();
    };
    let mut out = serde_json::Map::new();
    let network = policy.verify_network == VerifyNetwork::Ask;
    // `elsewhere`: in another folder than the root of the project's repository.
    let certificate = |folder: PathBuf, elsewhere: bool, request: &Request| {
        serde_json::json!({
            "folder": folder, "elsewhere": elsewhere, "about": request.about, "reading": request.reading,
        })
    };
    match name {
        "sandbox_run" => {
            let Some(asked) = mcp::run_asked(text) else {
                return nothing();
            };
            let project = project_of(&asked.spec);
            let spec = serde_json::to_string(&asked.spec).unwrap_or_default();
            let admitted = validate_with(&spec, &path, None).is_ok();
            if !admitted {
                // Only what one yes would let go on is asked.
                let Some(folder) = &project else {
                    return nothing();
                };
                if policy.admits_project(folder) {
                    return nothing();
                }
                let Ok((_, run)) = validate_with(&spec, &path, Some(folder)) else {
                    return nothing();
                };
                let network = run.network != NetworkProfile::Offline;
                let home = native::user_home();
                let data = data::data_dir().map(|data| data::canonical(&data));
                let always = home
                    .zip(data.ok())
                    .is_some_and(|(home, data)| may_always(folder, &home, &data));
                out.insert(
                    "folder".into(),
                    serde_json::json!({"folder": folder, "always": always, "network": network}),
                );
            }
            let request = asked
                .certificate
                .as_ref()
                .filter(|request| !secure && !asked.spec.secure && request.check().is_ok());
            if let Some(request) = request
                && let Some(folder) = asked.spec.project.as_deref().and_then(certificate::root)
            {
                out.insert("certificate".into(), certificate(folder, false, request));
            }
            if (asked.verify || request.is_some())
                && network
                && let Some(project) = &project
            {
                out.insert("network".into(), serde_json::json!({"folder": project}));
            }
            let asks = ContainerService::effective(&policy) == Ok(ContainerService::Refuse);
            out.insert("container".into(), asks.into());
        }
        "sandbox_verify" | "sandbox_certificate_save" => {
            let Some((repo, saved)) = mcp::about_a_run(name, text) else {
                return nothing();
            };
            if let Some((folder, request)) = saved.filter(|_| !secure) {
                let elsewhere = certificate::root(&repo).as_ref() != Some(&folder);
                out.insert(
                    "certificate".into(),
                    certificate(folder, elsewhere, &request),
                );
            }
            if network {
                out.insert("network".into(), serde_json::json!({"folder": repo}));
            }
        }
        _ => {}
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Class: a folder whose files are keys, or that has them somewhere below, admitted for good by one click.
    #[test]
    fn no_folder_that_has_to_do_with_keys_is_admitted_for_good() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().canonicalize().unwrap().join("me");
        std::fs::create_dir_all(home.join(".ssh/deep")).unwrap();
        for dir in ["work/a", "work/.hidden", "Library-of-mine"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        let data = home.join("other/sandbox");
        let may = |folder: &Path| may_always(folder, &home, &data);
        for folder in [
            ".ssh",
            ".ssh/deep",
            ".SSH",
            ".config/gh",
            "Library/Keychains",
            "other",
            "other/sandbox/journal",
            "",
        ] {
            assert!(!may(&home.join(folder)), "{folder}");
        }
        for folder in [
            Path::new("/"),
            home.parent().unwrap(),
            Path::new("/private/etc/ssh"),
            Path::new("/private"),
        ] {
            assert!(!may(folder), "{folder:?}");
        }
        std::fs::create_dir_all(home.join("dotfiles/aws/x")).unwrap();
        std::os::unix::fs::symlink(home.join("dotfiles/aws"), home.join(".aws")).unwrap();
        for folder in ["dotfiles", "dotfiles/aws", "dotfiles/aws/x"] {
            assert!(!may(&home.join(folder)), "{folder}");
        }
        for folder in ["work", "work/a", "work/.hidden", "Library-of-mine"] {
            assert!(may(&home.join(folder)), "{folder}");
        }
    }

    /// Class: a hidden entry of the home leads, by one link or by several, to a place that can be admitted for good.
    #[test]
    fn where_a_hidden_link_of_the_home_leads_is_guarded_too() {
        use std::os::unix::fs::symlink;
        let t = tempfile::tempdir().unwrap();
        let home = t.path().canonicalize().unwrap().join("me");
        for dir in ["a/dot/in", "b/hop", "c/end", "d/real", "work"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        let may = |folder: &str| may_always(&home.join(folder), &home, &home.join("data"));
        for folder in [
            "a", "a/dot", "a/dot/in", "b", "b/hop", "c", "c/end", "d", "d/real", "work",
        ] {
            assert!(may(folder), "{folder}");
        }

        // A file, by a relative path.
        std::fs::write(home.join("a/dot/netrc"), "x").unwrap();
        symlink("a/dot/netrc", home.join(".netrc")).unwrap();
        assert!(!may("a") && !may("a/dot") && may("a/dot/in") && may("work"));

        // A chain: each place on the way, and the last.
        symlink(home.join("c/end/file"), home.join("b/hop/next")).unwrap();
        symlink("b/hop/next", home.join(".chain")).unwrap();
        assert!(!may("b") && !may("b/hop") && may("work"));
        // The last place need not be there yet.
        assert!(!may("c") && !may("c/end"));

        // A link that is a folder on the way.
        symlink(home.join("d"), home.join("e")).unwrap();
        symlink("e/real", home.join(".by")).unwrap();
        assert!(!may("d") && !may("d/real") && may("work"));

        // One that goes round leads nowhere that is known.
        symlink(".round", home.join(".round")).unwrap();
        assert!(!may("work"));
        std::fs::remove_file(home.join(".round")).unwrap();
        assert!(may("work"));

        // Too many to look at.
        for n in 0..=MAX_LINKS {
            symlink("work", home.join(format!(".n{n}"))).unwrap();
        }
        std::fs::create_dir(home.join("plain")).unwrap();
        assert!(!may("plain"));
    }

    /// What cannot be read is not known to be harmless.
    #[test]
    fn a_home_or_a_link_that_cannot_be_read_admits_nothing_for_good() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let t = tempfile::tempdir().unwrap();
        let home = t.path().canonicalize().unwrap().join("me");
        for dir in ["shut/in", "work"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        symlink("shut/in/x", home.join(".x")).unwrap();
        let mode = |path: &str, mode| {
            std::fs::set_permissions(home.join(path), PermissionsExt::from_mode(mode)).unwrap();
        };
        let may = || may_always(&home.join("work"), &home, &home.join("data"));
        assert!(may());
        mode("shut", 0o0);
        let shut = may();
        mode("shut", 0o700);
        mode("", 0o300);
        let unlisted = may();
        mode("", 0o700);
        assert!(!shut && !unlisted);
        assert!(!may_always(
            &home.join("work"),
            &home.join("none"),
            &home.join("data")
        ));
    }
}

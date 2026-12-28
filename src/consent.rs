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

/// Whether a person may admit `folder`, a canonical path, for every run to come: neither the root, nor the home or what holds it, nor a hidden folder of the home or its
/// Library, where programs keep keys and settings, with what is in them, nor `data`, the data directory, what is in it and what holds it. A run in such a folder can still be allowed once.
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
    // Such a folder can be a link to one with a plain name.
    let hidden = std::fs::read_dir(&home).into_iter().flatten().flatten();
    let mut links = hidden
        .map(|entry| entry.path())
        .filter(|path| is_guarded(path) && path.is_symlink() && path.is_dir());
    !home.starts_with(folder)
        && !is_guarded(folder)
        && !links.any(|link| touches(&link))
        && !touches(data)
        && !["/etc", "/System", "/Library", "/var/root"]
            .iter()
            .any(|dir| touches(Path::new(dir)))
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
        std::fs::create_dir_all(home.join("work/a")).unwrap();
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
        std::fs::create_dir_all(home.join("dotfiles/aws")).unwrap();
        std::os::unix::fs::symlink(home.join("dotfiles/aws"), home.join(".aws")).unwrap();
        for folder in ["dotfiles", "dotfiles/aws", "dotfiles/aws/x"] {
            assert!(!may(&home.join(folder)), "{folder}");
        }
        for folder in ["work", "work/a", "work/.hidden", "Library-of-mine"] {
            assert!(may(&home.join(folder)), "{folder}");
        }
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The three signed programs that put a command into App Sandbox: where they are, and how they are signed.
//!
//! What a launcher lets its command write in is in its signature. The app's are signed with the app, for the usual data directory of whichever home,
//! and run from where they are in it. For another data directory `setup` signs copies on the machine.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use sha2::{Digest, Sha256};

use super::{setup_refusal, user_home};
use crate::data::{self, USUAL_IN_HOME, native_root};
use crate::policy::Refusal;
use crate::spec::NetworkProfile;

pub const BUNDLE_PREFIX: &str = "local.explosive-sandbox";
/// The read-only prefixes the launchers are signed with: where Homebrew keeps its tools, which the native backend's `PATH` includes.
pub const RUNTIME_PREFIXES: [&str; 1] = ["/opt/homebrew/"];

pub fn profile_name(p: NetworkProfile) -> &'static str {
    match p {
        NetworkProfile::Offline => "offline",
        NetworkProfile::NetClient => "net-client",
        NetworkProfile::NetServer => "net-server",
    }
}

pub(super) const PROFILES: [NetworkProfile; 3] = [
    NetworkProfile::Offline,
    NetworkProfile::NetClient,
    NetworkProfile::NetServer,
];

/// The launchers of the app that `exe` is in, a link or not: `Contents/Helpers/launchers`, beside the `MacOS` it is in. `None` when there are
/// none there, as for a binary built by Cargo.
fn bundled_beside(exe: &Path) -> Option<PathBuf> {
    let exe = exe.canonicalize().ok()?;
    let contents = exe
        .parent()
        .filter(|d| d.file_name().is_some_and(|name| name == "MacOS"))?
        .parent()?;
    Some(contents.join("Helpers/launchers")).filter(|d| d.is_dir())
}

/// The launchers of the app this process is, by where it was when this was first asked, which the command does as it starts. An app that is moved or
/// deleted while a run waits leaves the run with none, and it is refused: the ones in the data directory can be of another version.
pub fn bundled() -> Option<PathBuf> {
    static BUNDLED: OnceLock<Option<PathBuf>> = OnceLock::new();
    let find = || bundled_beside(&std::env::current_exe().ok()?);
    BUNDLED.get_or_init(find).clone()
}

/// Whether the app's launchers serve the data directory `data_dir`, a canonical path: it is the usual one of the user's home, and no link leads to
/// it, since the exception in their signature is for that place alone.
pub fn app_serves(data_dir: &Path) -> bool {
    user_home().is_some_and(|home| data::canonical(&home).join(USUAL_IN_HOME) == data_dir)
}

/// The folder of the launchers for `data_dir`: the app's own when they serve it, and else those that `setup` signed. The app's are of the version that is
/// installed: a run that waited while the app was updated starts the new one's, so a launcher has to take the arguments of the version before.
pub(super) fn of(data_dir: &Path) -> PathBuf {
    bundled()
        .filter(|_| app_serves(data_dir))
        .unwrap_or_else(|| data_dir.join("launchers"))
}

/// Refuses a launcher that `setup` signed from another version than that of this app. One of the app itself, and any for a binary that is in no app, passes.
pub(super) fn check_version(launcher: &Path) -> Result<(), Refusal> {
    match bundled() {
        Some(bundled) if launcher.parent() != Some(&bundled) => is_from(launcher, &bundled),
        _ => Ok(()),
    }
}

fn is_from(launcher: &Path, bundled: &Path) -> Result<(), Refusal> {
    let name = launcher.file_name().unwrap_or_default();
    let now = hash_of(&bundled.join(name))
        .map_err(|e| setup_refusal(format!("read the app's {} launcher: {e}", name.display())))?;
    match std::fs::read_to_string(hash_file(launcher)) {
        Ok(then) if then == now => Ok(()),
        _ => Err(setup_refusal(format!(
            "the {} launcher at {} is not of this version of the app: run `setup` again",
            name.display(),
            launcher.display()
        ))),
    }
}

/// Where the hash is of what the launcher at `launcher` was before it was signed on this machine.
fn hash_file(launcher: &Path) -> PathBuf {
    launcher.with_extension("sha256")
}

fn hash_of(file: &Path) -> std::io::Result<String> {
    let hash = Sha256::digest(std::fs::read(file)?);
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// The entitlements of the app's own launcher `name`, which the build of the app signs it with.
pub fn entitlements_in_app(name: &str) -> Option<String> {
    let p = PROFILES.into_iter().find(|p| profile_name(*p) == name)?;
    let work = native_root(Path::new(USUAL_IN_HOME));
    let prefixes = RUNTIME_PREFIXES.map(PathBuf::from);
    Some(entitlements(p, Reach::InHome(&work), &prefixes))
}

/// Copies the launchers from `from` into `<data_dir>/launchers/` and signs each
/// ad-hoc with its profile's entitlements, in place of the signature it can have. The hash of what was copied is put beside it, for
/// [`check_version`]. [`native_root`]`(data_dir)` gets the read-write exception;
/// `runtime_prefixes` (absolute, ending in `/`) get read-only ones. Called by `setup`; a launcher
/// signed before the native root existed must be signed again.
///
/// Errors: `refused` with key `setup` when a launcher cannot be copied, its entitlements cannot be
/// written, or `codesign` fails.
pub fn sign_launchers(
    from: &Path,
    data_dir: &Path,
    runtime_prefixes: &[PathBuf],
) -> Result<(), Refusal> {
    let work_root = native_root(data_dir);
    let work_root = work_root.as_path();
    let dest = data_dir.join("launchers");
    std::fs::create_dir_all(&dest)
        .map_err(|e| setup_refusal(format!("create {}: {e}", dest.display())))?;
    for p in PROFILES {
        let name = profile_name(p);
        let bin = dest.join(name);
        let copied = std::fs::copy(from.join(name), &bin).and_then(|_| {
            // Of the copy, before it is signed: what is signed is what the hash is of.
            std::fs::write(hash_file(&bin), hash_of(&bin)?)
        });
        copied.map_err(|e| setup_refusal(format!("copy the {name} launcher: {e}")))?;
        let ent = dest.join(format!("{name}.entitlements"));
        std::fs::write(
            &ent,
            entitlements(p, Reach::Folder(work_root), runtime_prefixes),
        )
        .map_err(|e| setup_refusal(format!("write {}: {e}", ent.display())))?;
        let out = Command::new("/usr/bin/codesign")
            .args(["-s", "-", "-f", "--entitlements"])
            .arg(&ent)
            .arg("-i")
            .arg(format!("{BUNDLE_PREFIX}.{name}"))
            .arg(&bin)
            .output()
            .map_err(|e| setup_refusal(format!("run codesign: {e}")))?;
        if !out.status.success() {
            return Err(setup_refusal(format!(
                "codesign {name}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
    }
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn dir_string(p: &Path) -> String {
    let mut s = p.to_string_lossy().into_owned();
    if !s.ends_with('/') {
        s.push('/');
    }
    xml_escape(&s)
}

/// What a launcher lets its command write in.
#[derive(Clone, Copy)]
pub(super) enum Reach<'a> {
    /// This folder, for a launcher signed on the machine that has it.
    Folder(&'a Path),
    /// This folder of whichever home, for one that is signed before it reaches a Mac.
    InHome(&'a Path),
}

pub(super) fn entitlements(
    p: NetworkProfile,
    reach: Reach,
    runtime_prefixes: &[PathBuf],
) -> String {
    let mut keys = String::from("<key>com.apple.security.app-sandbox</key><true/>\n");
    if matches!(p, NetworkProfile::NetClient | NetworkProfile::NetServer) {
        keys.push_str("<key>com.apple.security.network.client</key><true/>\n");
    }
    if matches!(p, NetworkProfile::NetServer) {
        keys.push_str("<key>com.apple.security.network.server</key><true/>\n");
    }
    keys.push_str(
        "<key>com.apple.security.temporary-exception.files.absolute-path.read-only</key><array>",
    );
    for r in runtime_prefixes {
        keys.push_str(&format!("<string>{}</string>", dir_string(r)));
    }
    keys.push_str("</array>\n");
    let (kind, folder) = match reach {
        Reach::Folder(folder) => ("absolute-path", folder.to_owned()),
        // It starts with a slash all the same.
        Reach::InHome(folder) => ("home-relative-path", Path::new("/").join(folder)),
    };
    keys.push_str(&format!(
        "<key>com.apple.security.temporary-exception.files.{kind}.read-write</key><array><string>{}</string></array>\n",
        dir_string(&folder)
    ));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict>\n{keys}</dict></plist>\n"
    )
}

/// Whether the signature of `bin` carries `com.apple.security.app-sandbox`: a launcher signed
/// without it would run its command with no sandbox at all.
pub(super) fn has_sandbox_entitlement(bin: &Path) -> bool {
    Command::new("/usr/bin/codesign")
        .args(["-d", "--entitlements", "-"])
        .arg(bin)
        .stdin(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("com.apple.security.app-sandbox"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_has_its_launchers_beside_its_executable() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().canonicalize().unwrap();
        let macos = root.join("Some.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(macos.join("Some"), "").unwrap();
        std::os::unix::fs::symlink("Some", macos.join("explosive-sandbox")).unwrap();
        let outside = root.join("linked");
        std::os::unix::fs::symlink(macos.join("explosive-sandbox"), &outside).unwrap();
        assert_eq!(bundled_beside(&outside), None, "none in the app");

        let launchers = root.join("Some.app/Contents/Helpers/launchers");
        std::fs::create_dir_all(&launchers).unwrap();
        for exe in [macos.join("explosive-sandbox"), outside] {
            assert_eq!(bundled_beside(&exe), Some(launchers.clone()));
        }
        std::fs::write(root.join("plain"), "").unwrap();
        assert_eq!(bundled_beside(&root.join("plain")), None);
    }

    /// Class: a data directory that the signature of the app's launchers does not cover, by a link, another folder or one inside.
    #[test]
    fn the_app_serves_the_usual_data_directory_alone() {
        let usual = data::canonical(&user_home().unwrap()).join(USUAL_IN_HOME);
        assert!(app_serves(&usual));
        for other in [usual.join("x"), usual.parent().unwrap().into(), "/".into()] {
            assert!(!app_serves(&other), "{other:?}");
        }
    }

    /// Class: a launcher that is not made from the one this version has.
    #[test]
    fn a_launcher_of_another_version_is_refused_and_setup_named() {
        let t = tempfile::tempdir().unwrap();
        let (app, signed) = (t.path().join("app"), t.path().join("signed/offline"));
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(signed.parent().unwrap()).unwrap();
        std::fs::write(app.join("offline"), "one").unwrap();
        let refused = || is_from(&signed, &app).unwrap_err().key.unwrap() == "setup";
        assert!(refused(), "one that a version before this rule signed");
        std::fs::write(hash_file(&signed), hash_of(&app.join("offline")).unwrap()).unwrap();
        is_from(&signed, &app).unwrap();
        std::fs::write(app.join("offline"), "two").unwrap();
        assert!(refused());
        std::fs::remove_file(app.join("offline")).unwrap();
        assert!(refused());
    }

    #[test]
    fn the_apps_launchers_write_in_the_work_folder_of_any_home() {
        let text = entitlements_in_app("offline").unwrap();
        let folder = "<string>/Library/Application Support/explosive-sandbox/work/native/</string>";
        assert!(text.contains(&format!(
            "home-relative-path.read-write</key><array>{folder}"
        )));
        assert!(!text.contains("absolute-path.read-write"), "{text}");
        assert_eq!(entitlements_in_app("other"), None);
    }
}

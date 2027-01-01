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

/// The identifier that the launcher for `p` is signed with, which names its container under `~/Library/Containers`. macOS ties a container to
/// who signed the program that made it, and asks the person when another's claims it: each team has names of its own, and the launchers
/// signed ad hoc, which have no team, keep those they always had. The scripts that sign the app make the same name.
pub(super) fn identifier(team: Option<&str>, p: NetworkProfile) -> String {
    match team {
        Some(team) => format!("{BUNDLE_PREFIX}.{team}.{}", profile_name(p)),
        None => format!("{BUNDLE_PREFIX}.{}", profile_name(p)),
    }
}

/// Whether `id` is what [`identifier`] makes for some team, or none, and some profile.
pub(super) fn is_identifier(id: &str) -> bool {
    let Some(rest) = id
        .strip_prefix(BUNDLE_PREFIX)
        .and_then(|r| r.strip_prefix('.'))
    else {
        return false;
    };
    let profile = match rest.split_once('.') {
        Some((team, profile)) if is_team(team) => profile,
        Some(_) => return false,
        None => rest,
    };
    PROFILES.into_iter().any(|p| profile_name(p) == profile)
}

/// The form of Apple's team identifiers.
pub(super) fn is_team(text: &str) -> bool {
    text.len() == 10
        && text
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// A launcher whose signature was read.
pub(super) struct Launcher {
    pub bin: PathBuf,
    /// The team of who signed it; `None` for one signed ad hoc.
    pub team: Option<String>,
}

/// What `codesign` says of the signature of `bin`: its identifier, its team and whether it has the entitlement of App Sandbox, without which the
/// launcher would run its command with no sandbox at all.
struct Signature {
    identifier: String,
    team: Option<String>,
    is_sandboxed: bool,
}

fn signature(bin: &Path) -> Option<Signature> {
    let out = Command::new("/usr/bin/codesign")
        .args(["-d", "-v", "--entitlements", "-"])
        .arg(bin)
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    let said = String::from_utf8_lossy(&out.stderr);
    let field = |name: &str| {
        said.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
    };
    Some(Signature {
        identifier: field("Identifier")?.to_owned(),
        team: field("TeamIdentifier")
            .filter(|team| *team != "not set")
            .map(str::to_owned),
        is_sandboxed: String::from_utf8_lossy(&out.stdout)
            .contains("com.apple.security.app-sandbox"),
    })
}

/// Reads the signature of the launcher `bin`, for `p`, and checks that it is valid, puts its command in App Sandbox and has the identifier of
/// who signed it.
pub(super) fn read_signed(bin: PathBuf, p: NetworkProfile) -> Result<Launcher, Refusal> {
    let is_valid = Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(&bin)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let signature = signature(&bin).filter(|s| is_valid && s.is_sandboxed);
    let Some(Signature {
        identifier: id,
        team,
        ..
    }) = signature
    else {
        return Err(setup_refusal(format!(
            "the {} launcher fails codesign --verify or lacks the app-sandbox entitlement: run `setup` again",
            profile_name(p)
        )));
    };
    if !is_identifier(&id) || id != identifier(team.as_deref(), p) {
        return Err(setup_refusal(format!(
            "the {} launcher is not signed with the identifier of who signed it: run `setup` again",
            profile_name(p)
        )));
    }
    Ok(Launcher { bin, team })
}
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
        sign(&bin, &ent, p)?;
    }
    Ok(())
}

/// In a debug build alone: who the tests sign the launchers as, in place of ad hoc, since macOS treats those of a team otherwise.
fn test_identity() -> Option<String> {
    cfg!(debug_assertions)
        .then(|| std::env::var("EXPLOSIVE_SANDBOX_TEST_IDENTITY").ok())
        .flatten()
}

/// Signs the launcher `bin`, for `p`, with the entitlements in the file `ent`.
pub(super) fn sign(bin: &Path, ent: &Path, p: NetworkProfile) -> Result<(), Refusal> {
    let identity = test_identity();
    let with = |id: &str| {
        let mut cmd = Command::new("/usr/bin/codesign");
        cmd.args(["-f", "-s", identity.as_deref().unwrap_or("-")]);
        if identity.is_some() {
            cmd.args(["--timestamp=none", "--options", "runtime"]);
        }
        let out = cmd
            .arg("--entitlements")
            .arg(ent)
            .args(["-i", id])
            .arg(bin)
            .output()
            .map_err(|e| setup_refusal(format!("run codesign: {e}")))?;
        if out.status.success() {
            return Ok(());
        }
        Err(setup_refusal(format!(
            "codesign {}: {}",
            profile_name(p),
            String::from_utf8_lossy(&out.stderr).trim()
        )))
    };
    with(&identifier(None, p))?;
    // Only a signature says the team that its identity has.
    match signature(bin).and_then(|s| s.team) {
        Some(team) => with(&identifier(Some(&team), p)),
        None => Ok(()),
    }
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

    /// Class: two signers, or a signer and none, whose launchers would share a container, and a name that is taken for one of ours.
    #[test]
    fn each_signer_has_containers_of_its_own() {
        let (one, other) = ("ABCDE12345", "ABCDE12346");
        let mut all = std::collections::BTreeSet::new();
        for team in [None, Some(one), Some(other)] {
            for p in PROFILES {
                let id = identifier(team, p);
                assert!(is_identifier(&id), "{id}");
                all.insert(id);
            }
        }
        assert_eq!(all.len(), 9);
        assert!(
            all.contains("local.explosive-sandbox.offline"),
            "as in 0.2.0"
        );
        for id in [
            "local.explosive-sandbox",
            "local.explosive-sandbox.",
            "local.explosive-sandbox.zz-other-app",
            "local.explosive-sandbox.offline.more",
            "local.explosive-sandbox.offlines",
            "local.explosive-sandbox..offline",
            "local.explosive-sandbox.short.offline",
            "local.explosive-sandbox.abcde12345.offline",
            "local.explosive-sandbox.ABCDE12345.x.offline",
            "local.explosive-sandbox.ABCDE/2345.offline",
            "xlocal.explosive-sandbox.offline",
        ] {
            assert!(!is_identifier(id), "{id}");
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

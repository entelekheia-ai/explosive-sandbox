// SPDX-License-Identifier: Apache-2.0
//! Where the `container` program is, that its signature is valid, and whether it is Apple's. The command line and the
//! app both ask here, so both start the same one.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::policy::Refusal;

/// Where Apple's installer and Homebrew put `container`, the only places it is taken from.
pub const PLACES: [&str; 2] = ["/usr/local/bin/container", "/opt/homebrew/bin/container"];

const CODESIGN: &str = "/usr/bin/codesign";
/// What the signature of Apple's own `container` meets. Homebrew builds its one from source, so it does not.
const REQUIREMENT: &str = "anchor apple generic and identifier \"com.apple.container.cli\" and certificate leaf[subject.OU] = \"UPBK2H6LZM\"";
/// How long the check of the signature may take; it takes a tenth of a second.
const CHECK_DEADLINE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(5);

/// The `container` program that is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    /// Its absolute path, one of [`PLACES`].
    pub path: PathBuf,
    /// Whether Apple signed it. `false` for a valid signature of anyone else or of nobody, as an ad hoc one is.
    pub signed_by_apple: bool,
}

/// The `container` in the first of [`PLACES`] that has a program. The `PATH` is not consulted.
///
/// Its signature is checked before the first answer of this process, and again when the file is no longer the one
/// that was checked. Blocks while it is, for ten seconds at most.
///
/// Refuses with key `setup` when neither place has one, when the signature of the one found is not valid, and when
/// that could not be told. The second place is never tried in place of a program that was refused.
pub fn container() -> Result<Container, Refusal> {
    static ACCEPTED: Mutex<Option<Accepted>> = Mutex::new(None);
    checked(&PLACES.map(Path::new), &ACCEPTED, &|program| {
        signature(program, Instant::now() + CHECK_DEADLINE)
    })
}

/// What the signature of a program is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Signature {
    Apples,
    /// Of anyone else, or of nobody.
    Other,
    Invalid,
}

/// What tells a file from the one that takes its place, and from itself after a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Identity {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Identity {
    /// That of the file at `path`, or of the one a link there leads to.
    fn of(path: &Path) -> std::io::Result<Identity> {
        let m = path.metadata()?;
        Ok(Identity {
            device: m.dev(),
            inode: m.ino(),
            size: m.size(),
            modified: (m.mtime(), m.mtime_nsec()),
            changed: (m.ctime(), m.ctime_nsec()),
        })
    }
}

/// A program whose signature was accepted.
type Accepted = (Container, Identity);

/// The first of `places` that is a program, once `check` finds its signature valid. `check` gives why when that cannot
/// be told, and is not asked about the one in `accepted`.
fn checked(
    places: &[&Path],
    accepted: &Mutex<Option<Accepted>>,
    check: &dyn Fn(&Path) -> Result<Signature, String>,
) -> Result<Container, Refusal> {
    let refuse = |reason: String| Refusal::keyed("setup", reason);
    let Some(path) = first(places) else {
        let places: Vec<_> = places.iter().map(|p| p.display().to_string()).collect();
        return Err(refuse(format!(
            "there is no `container` at {}: install it with Apple's installer or Homebrew",
            places.join(" or ")
        )));
    };
    let unknown = |why: String| {
        refuse(format!(
            "the signature of {} could not be found valid: {why}",
            path.display()
        ))
    };
    let identity = || Identity::of(&path).map_err(|e| unknown(e.to_string()));

    // Held during the check, so that callers that come together wait for one.
    let mut accepted = accepted.lock().unwrap_or_else(PoisonError::into_inner);
    let found = identity()?;
    if let Some((container, checked)) = &*accepted
        && (&container.path, checked) == (&path, &found)
    {
        return Ok(container.clone());
    }
    let signed_by_apple = match check(&path).map_err(unknown)? {
        Signature::Apples => true,
        Signature::Other => false,
        Signature::Invalid => {
            return Err(refuse(format!(
                "the signature of {} is not valid: install `container` again with Apple's installer or Homebrew",
                path.display()
            )));
        }
    };
    if identity()? != found {
        return Err(unknown("the file changed meanwhile".into()));
    }
    let container = Container {
        path,
        signed_by_apple,
    };
    *accepted = Some((container.clone(), found));
    Ok(container)
}

/// The signature of `program`, as `codesign` finds it by `end`.
fn signature(program: &Path, end: Instant) -> Result<Signature, String> {
    if is_valid(program, Some(REQUIREMENT), end)? {
        return Ok(Signature::Apples);
    }
    Ok(match is_valid(program, None, end)? {
        true => Signature::Other,
        false => Signature::Invalid,
    })
}

/// The first of `places` that is a program.
fn first(places: &[&Path]) -> Option<PathBuf> {
    let is_program = |place: &&&Path| {
        place
            .metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    places.iter().find(is_program).map(|p| p.to_path_buf())
}

/// Whether `program` has a valid signature, and one that meets `requirement` when there is one. `Err` when `codesign`
/// could not be run, ended in a way that says neither, or did not end by `end`; it is then killed.
fn is_valid(program: &Path, requirement: Option<&str>, end: Instant) -> Result<bool, String> {
    let mut child = Command::new(CODESIGN)
        .args(["--verify", "--strict"])
        .args(requirement.map(|r| format!("-R={r}")))
        .arg(program)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("could not run `{CODESIGN}`: {e}"))?;
    let why = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return match status.code() {
                    Some(0) => Ok(true),
                    // A signature that is not valid, and one that is not the one asked for.
                    Some(1 | 3) => Ok(false),
                    _ => Err(format!("`{CODESIGN}` ended with {status}")),
                };
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(POLL),
            Ok(None) => break format!("`{CODESIGN}` did not finish in time"),
            Err(e) => break format!("waiting for `{CODESIGN}`: {e}"),
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    Err(why)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn program(path: &Path, text: &str, mode: u32) {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_directory_or_a_file_that_cannot_run_is_passed_over() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        std::fs::create_dir(at("folder")).unwrap();
        for (name, mode) in [("text", 0o644), ("one", 0o755), ("two", 0o755)] {
            program(&at(name), "", mode);
        }
        let found = |names: &[&str]| {
            let places: Vec<_> = names.iter().map(|n| at(n)).collect();
            first(&places.iter().map(|p| p.as_path()).collect::<Vec<_>>())
        };
        assert_eq!(
            found(&["none", "folder", "text", "one", "two"]),
            Some(at("one"))
        );
        assert_eq!(found(&["none", "folder", "text"]), None);
    }

    #[test]
    fn a_refusal_names_the_places_or_the_file_and_the_other_place_is_not_tried() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("one"), dir.path().join("two"));
        let ask = |answer: Result<Signature, String>| {
            checked(&[&one, &two], &Mutex::new(None), &|p| {
                assert_eq!(p, one);
                answer.clone()
            })
            .unwrap_err()
        };
        let names = |r: &Refusal, path: &Path| r.reason.contains(path.to_str().unwrap());

        let missing = ask(Ok(Signature::Apples));
        assert!(
            names(&missing, &one) && names(&missing, &two),
            "{missing:?}"
        );
        program(&one, "", 0o755);
        program(&two, "", 0o755);
        let invalid = ask(Ok(Signature::Invalid));
        assert!(
            names(&invalid, &one) && !names(&invalid, &two),
            "{invalid:?}"
        );
        assert!(invalid.reason.contains("is not valid"), "{invalid:?}");
        let unknown = ask(Err("no answer".into()));
        assert!(names(&unknown, &one), "{unknown:?}");
        assert!(unknown.reason.contains("no answer"), "{unknown:?}");
        for refusal in [missing, invalid, unknown] {
            assert_eq!(refusal.key.as_deref(), Some("setup"), "{refusal:?}");
        }
    }

    /// The plugin's hook runs without this crate.
    #[test]
    fn the_hook_has_the_same_places() {
        let hook = include_str!("../../../hooks/register.ts");
        for place in PLACES {
            assert!(hook.contains(&format!("'{place}'")), "{place}");
        }
    }

    /// Class: every way the file at the place can become another one after it was accepted.
    #[test]
    fn an_accepted_file_is_checked_again_only_when_it_is_another_one() {
        let dir = tempfile::tempdir().unwrap();
        let (place, beside) = (dir.path().join("container"), dir.path().join("beside"));
        program(&place, "apple", 0o755);
        let (accepted, checks) = (Mutex::new(None), Cell::new(0));
        let ask = || {
            let found = checked(&[&place], &accepted, &|p| {
                checks.set(checks.get() + 1);
                Ok(match std::fs::read_to_string(p).unwrap().as_str() {
                    "apple" => Signature::Apples,
                    "other" => Signature::Other,
                    _ => Signature::Invalid,
                })
            });
            found.ok().map(|c| {
                assert_eq!(c.path, place);
                c.signed_by_apple
            })
        };

        // The size and the time of the last write stay as they were.
        let written = place.metadata().unwrap().modified().unwrap();
        let keep_time = |path: &Path| {
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(written).unwrap();
        };
        let change = |how: &str, text: &str| match how {
            "written over" => {
                std::fs::write(&place, text).unwrap();
                keep_time(&place);
            }
            _ => {
                program(&beside, text, 0o755);
                keep_time(&beside);
                std::fs::rename(&beside, &place).unwrap();
            }
        };
        for how in ["written over", "replaced"] {
            for (text, answer, checked) in [
                ("other", Some(false), 1),
                // A refusal is not kept.
                ("wrong", None, 2),
                ("apple", Some(true), 1),
            ] {
                change(how, text);
                let before = checks.get();
                assert_eq!((ask(), ask()), (answer, answer), "{how} {text}");
                assert_eq!(checks.get(), before + checked, "{how} {text}");
            }
        }
    }

    #[test]
    fn a_file_replaced_during_its_check_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (place, beside) = (dir.path().join("container"), dir.path().join("beside"));
        program(&place, "one", 0o755);
        let accepted = Mutex::new(None);
        let refused = checked(&[&place], &accepted, &|_| {
            program(&beside, "two", 0o755);
            std::fs::rename(&beside, &place).unwrap();
            Ok(Signature::Apples)
        });
        assert!(refused.unwrap_err().reason.contains("changed"));
        assert_eq!(*accepted.lock().unwrap(), None);
    }

    /// The signature itself, as the system finds it.
    #[cfg(target_os = "macos")]
    mod signatures {
        use super::*;

        fn of(path: &Path) -> Signature {
            signature(path, Instant::now() + Duration::from_secs(60)).unwrap()
        }

        #[test]
        fn a_program_is_apples_another_ones_or_not_validly_signed() {
            let dir = tempfile::tempdir().unwrap();
            let at = |name: &str| dir.path().join(name);
            let copy = |from: &Path, name: &str, more: &[u8]| {
                let mut bytes = std::fs::read(from).unwrap();
                bytes.extend(more);
                std::fs::write(at(name), bytes).unwrap();
                std::fs::set_permissions(at(name), PermissionsExt::from_mode(0o755)).unwrap();
            };
            // Apple's, and another program.
            copy(Path::new("/usr/bin/true"), "system", b"");
            // As Homebrew has it: the name of Apple's, signed with no certificate.
            copy(Path::new("/usr/bin/true"), "adhoc", b"");
            let signed = Command::new(CODESIGN)
                .args(["--force", "--sign", "-", "--identifier"])
                .arg("com.apple.container.cli")
                .arg(at("adhoc"))
                .output()
                .unwrap();
            assert!(signed.status.success(), "{signed:?}");
            copy(&at("adhoc"), "longer", b"x");
            program(&at("unsigned"), "#!/bin/sh\n", 0o755);
            for (name, signature) in [
                ("system", Signature::Other),
                ("adhoc", Signature::Other),
                ("longer", Signature::Invalid),
                ("unsigned", Signature::Invalid),
            ] {
                assert_eq!(of(&at(name)), signature, "{name}");
            }
            // The whole way: the ad hoc one is used, and known as not Apple's.
            let ask = |name: &str| {
                let check = |p: &Path| Ok(of(p));
                checked(&[&at(name)], &Mutex::new(None), &check).map(|c| c.signed_by_apple)
            };
            assert_eq!(ask("adhoc"), Ok(false));
            assert!(ask("longer").is_err());

            // A requirement that cannot be read ends with 1, and would make everything another one's.
            let read = Command::new(CODESIGN)
                .args(["--verify", "--strict"])
                .arg(format!("-R={REQUIREMENT}"))
                .arg(at("system"))
                .output()
                .unwrap();
            assert_eq!(read.status.code(), Some(3), "{read:?}");

            let installed = first(&PLACES.map(Path::new));
            let Some(installed) = installed.filter(|p| of(p) == Signature::Apples) else {
                eprintln!("skipped: Apple's own `container` is not installed");
                return;
            };
            copy(&installed, "copy", b"");
            copy(&installed, "changed", b"x");
            assert_eq!(of(&at("copy")), Signature::Apples);
            assert_eq!(of(&at("changed")), Signature::Invalid);
        }

        #[test]
        fn a_check_that_does_not_end_in_time_is_no_answer() {
            let late = signature(Path::new("/usr/bin/true"), Instant::now());
            assert!(late.unwrap_err().contains("did not finish"));
        }
    }
}

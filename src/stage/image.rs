// SPDX-License-Identifier: Apache-2.0
//! The disk image a `hard` disk run works in: a sparse APFS image of `diskMiB`, created with
//! `hdiutil` inside the run directory and attached `-nobrowse` at a mount point beside it, so the
//! kernel refuses a write past the image's size. Detached when the stage is dropped; an image a dead
//! host left attached is found through `hdiutil info` (the kernel's list, never a path read inside a
//! run directory) and detached by the next container run's sweep.
//!
//! Layout inside `<work_root>/<run_id>/`: [`IMAGE_FILE`] (the image's backing file) and [`MOUNT_DIR`]
//! (its mount point), whose `project/` subdirectory is the stage's clone.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::policy::Refusal;

const HDIUTIL: &str = "/usr/bin/hdiutil";
const PLUTIL: &str = "/usr/bin/plutil";
/// How long `hdiutil create` and `hdiutil attach` may take.
const CREATE_DEADLINE: Duration = Duration::from_secs(60);
/// How long a listing or a detach may take.
const QUICK_DEADLINE: Duration = Duration::from_secs(30);
/// The most of a tool's output that is kept; the rest is drained and dropped.
const OUTPUT_CAP: u64 = 4 << 20;
/// How many more times a flaky `hdiutil` step is tried, and the pause before each.
const TRIES: u32 = 4;
const RETRY_PAUSE: Duration = Duration::from_millis(300);
/// Held across each `hdiutil` step that changes what is attached: the tool fails now and then, with
/// no message, when several create, attach or detach at once.
static MUTATING: std::sync::Mutex<()> = std::sync::Mutex::new(());
const POLL: Duration = Duration::from_millis(10);

/// The image's backing file, a direct child of the run directory.
pub(crate) const IMAGE_FILE: &str = "disk.sparseimage";
/// The image's mount point, a direct child of the run directory.
pub(crate) const MOUNT_DIR: &str = "disk";

/// One image the kernel has attached, as `hdiutil info` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attached {
    /// The image's backing file (`image-path`).
    pub image_path: PathBuf,
    /// The image's own whole disk (the first `dev-entry`, e.g. `/dev/disk13`); detaching it detaches
    /// every volume of the image.
    pub device: String,
    /// Every `mount-point` of the image's volumes.
    pub mount_points: Vec<PathBuf>,
}

/// A finished tool: whether it succeeded, and its output.
struct Done {
    ok: bool,
    stdout: Vec<u8>,
    stderr: String,
}

/// Reads `r` to its end, keeping the first [`OUTPUT_CAP`] bytes, so a full pipe never blocks the tool.
fn drain<R: Read + Send + 'static>(mut r: R) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let _ = (&mut r).take(OUTPUT_CAP).read_to_end(&mut kept);
        let _ = std::io::copy(&mut r, &mut std::io::sink());
        kept
    })
}

/// Runs `program args` with `input` on its stdin, killing it when `deadline` passes. `Err` says what
/// stopped it from running to its end.
fn run_tool(
    program: &str,
    args: &[&str],
    input: Option<Vec<u8>>,
    deadline: Duration,
) -> Result<Done, String> {
    let what = format!("{program} {}", args.first().copied().unwrap_or(""));
    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run `{what}`: {e}"))?;
    let out = drain(child.stdout.take().expect("piped"));
    let err = drain(child.stderr.take().expect("piped"));
    if let (Some(bytes), Some(mut stdin)) = (input, child.stdin.take()) {
        // Written apart from the wait loop: a tool that stops reading must not stall the deadline.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&bytes);
        });
    }
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < deadline => std::thread::sleep(POLL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("`{what}` did not finish in {deadline:?}"));
            }
            Err(e) => return Err(format!("waiting for `{what}`: {e}")),
        }
    };
    Ok(Done {
        ok: status.success(),
        stdout: out.join().unwrap_or_default(),
        stderr: String::from_utf8_lossy(&err.join().unwrap_or_default())
            .trim()
            .to_owned(),
    })
}

/// Runs `hdiutil args`; `Err` carries its stderr when it fails.
fn hdiutil(args: &[&str], deadline: Duration) -> Result<Done, String> {
    let done = run_tool(HDIUTIL, args, None, deadline)?;
    if done.ok {
        Ok(done)
    } else {
        Err(format!(
            "`hdiutil {}` failed: {}",
            args.first().copied().unwrap_or(""),
            done.stderr
        ))
    }
}

/// Parses `hdiutil info -plist` converted to JSON (`plutil -convert json`) into the attached images.
/// An entry without an `image-path` or a `dev-entry` is skipped; text that is not that JSON is an
/// error.
pub(crate) fn parse_info_json(json: &str) -> Result<Vec<Attached>, String> {
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|e| format!("hdiutil info is not JSON: {e}"))?;
    let root = value
        .as_object()
        .ok_or_else(|| "hdiutil info is not a JSON object".to_owned())?;
    let mut out = Vec::new();
    for image in root
        .get("images")
        .and_then(|i| i.as_array())
        .into_iter()
        .flatten()
    {
        let Some(image_path) = image.get("image-path").and_then(|p| p.as_str()) else {
            continue;
        };
        let entities = image
            .get("system-entities")
            .and_then(|e| e.as_array())
            .map_or(&[][..], Vec::as_slice);
        let Some(device) = entities
            .first()
            .and_then(|e| e.get("dev-entry"))
            .and_then(|d| d.as_str())
        else {
            continue;
        };
        out.push(Attached {
            image_path: PathBuf::from(image_path),
            device: device.to_owned(),
            mount_points: entities
                .iter()
                .filter_map(|e| e.get("mount-point").and_then(|m| m.as_str()))
                .map(PathBuf::from)
                .collect(),
        });
    }
    Ok(out)
}

/// The images attached now, from `hdiutil info -plist`. An error when `hdiutil` or `plutil` fails or
/// times out.
pub(crate) fn attached() -> Result<Vec<Attached>, String> {
    let info = hdiutil(&["info", "-plist"], QUICK_DEADLINE)?;
    let json = run_tool(
        PLUTIL,
        &["-convert", "json", "-o", "-", "-"],
        Some(info.stdout),
        QUICK_DEADLINE,
    )?;
    if !json.ok {
        return Err(format!("`plutil -convert` failed: {}", json.stderr));
    }
    parse_info_json(&String::from_utf8_lossy(&json.stdout))
}

/// Detaches the image `target` names, forcing it when a plain detach fails. `target` is a mount
/// point or a device. Prefer a mount point: device numbers are reused at once, so a device read
/// earlier may now be another run's image, while `hdiutil` refuses a path that is not a mount point,
/// even with `-force`. Returns `hdiutil`'s message when both tries fail.
pub(crate) fn detach(target: &str) -> Result<(), String> {
    let _one_at_a_time = MUTATING.lock().unwrap_or_else(|e| e.into_inner());
    detach_unlocked(target)
}

/// [`detach`] for a caller that already holds [`MUTATING`].
fn detach_unlocked(target: &str) -> Result<(), String> {
    match hdiutil(&["detach", "-quiet", target], QUICK_DEADLINE) {
        Ok(_) => Ok(()),
        Err(_) => hdiutil(&["detach", "-quiet", "-force", target], QUICK_DEADLINE).map(drop),
    }
}

/// An image this process created and attached; dropping it detaches it.
#[derive(Debug)]
pub(crate) struct DiskImage {
    /// The mount point the image attached at; what drop detaches by.
    mount_point: String,
    /// The image's device, kept only when the attach succeeded but `mount_point` is not mounted:
    /// then no mount point can name the image.
    unmounted_device: Option<String>,
}

impl DiskImage {
    /// Creates a sparse APFS image of `size_mib` at `image` and attaches it `-nobrowse` at the
    /// existing empty directory `mount_point`. Refuses when `hdiutil` fails or times out; a refused
    /// call leaves nothing attached. A failed create is keyed `diskMiB` and carries `hdiutil`'s
    /// message: the image is never made larger than asked.
    pub(crate) fn create_attached(
        image: &Path,
        mount_point: &Path,
        size_mib: u64,
    ) -> Result<DiskImage, Refusal> {
        let (Some(image_s), Some(mount_s)) = (image.to_str(), mount_point.to_str()) else {
            return Err(Refusal::unkeyed("the disk image paths are not UTF-8"));
        };
        let size = format!("{size_mib}m");
        let _one_at_a_time = MUTATING.lock().unwrap_or_else(|e| e.into_inner());
        let create = || {
            hdiutil(
                &[
                    "create",
                    "-quiet",
                    "-size",
                    &size,
                    "-type",
                    "SPARSE",
                    "-fs",
                    "APFS",
                    "-volname",
                    "explosive-sandbox",
                    image_s,
                ],
                CREATE_DEADLINE,
            )
        };
        // `hdiutil` fails now and then with no message when several run at once; a second try is
        // enough, and the image is never made larger on the way.
        let mut made = create();
        for _ in 0..TRIES {
            if made.is_ok() {
                break;
            }
            let _ = std::fs::remove_file(image);
            std::thread::sleep(RETRY_PAUSE);
            made = create();
        }
        made.map_err(|e| {
            Refusal::keyed(
                "diskMiB",
                format!("could not create a {size_mib} MiB disk image: {e}"),
            )
        })?;
        if !image.is_file() {
            return Err(Refusal::unkeyed(format!(
                "hdiutil did not create {}",
                image.display()
            )));
        }
        hdiutil(
            &[
                "attach",
                "-quiet",
                "-nobrowse",
                "-noautoopen",
                "-mountpoint",
                mount_s,
                image_s,
            ],
            CREATE_DEADLINE,
        )
        .map_err(|e| {
            // A timed-out attach may still have completed: detaching by mount point undoes it.
            let _ = detach_unlocked(mount_s);
            Refusal::unkeyed(format!("could not attach the disk image: {e}"))
        })?;
        // The kernel's list can lag the attach while other images come and go. The entry matching
        // `image` exactly (never the first listed) says whether the volume is mounted.
        let mut device = Err(String::new());
        for _ in 0..=TRIES {
            device = attached().and_then(|all| {
                all.into_iter()
                    .find(|a| a.image_path == image)
                    .map(|a| (a.device, a.mount_points))
                    .ok_or_else(|| format!("{} is not listed as attached", image.display()))
            });
            if device.is_ok() {
                break;
            }
            std::thread::sleep(RETRY_PAUSE);
        }
        match device {
            Ok((device, mounts)) => {
                let mounted = mounts.iter().any(|m| m == mount_point);
                Ok(DiskImage {
                    mount_point: mount_s.to_owned(),
                    unmounted_device: (!mounted).then_some(device),
                })
            }
            Err(e) => {
                let _ = detach_unlocked(mount_s);
                Err(Refusal::unkeyed(format!(
                    "could not find the attached disk image: {e}"
                )))
            }
        }
    }
}

impl Drop for DiskImage {
    fn drop(&mut self) {
        let target = self
            .unmounted_device
            .as_deref()
            .unwrap_or(&self.mount_point);
        let _ = detach(target);
    }
}

#[cfg(test)]
mod tests;

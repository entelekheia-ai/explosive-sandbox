// SPDX-License-Identifier: Apache-2.0
//! How many runs are at work at once, over the built binary: with a fake `container` and a machine that is made up, and over real sandboxes
//! (`--features integration`).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{MACHINE, Rig, Running, fake_rig, quick, run, wait_for};
use serde_json::Value;

/// Makes up the machine of `rig`: 24 GiB and 12 processors, with `available_mib` and the kernel's `level` of pressure.
fn make_up(rig: &Rig, available_mib: u64, level: u32) -> PathBuf {
    let file = rig.root.join("machine");
    let new = rig.root.join("machine.new");
    std::fs::write(&new, format!("24576 {available_mib} {level} 12")).unwrap();
    std::fs::rename(new, &file).unwrap();
    file
}

/// Starts `command` on the machine in the file `machine`.
fn start(mut command: Command, machine: &Path) -> Running {
    Running(command.env(MACHINE, machine).spawn().unwrap())
}

/// The status of `rig`, on the machine it has made up.
fn status_on(rig: &Rig) -> Value {
    let out = rig
        .cmd()
        .arg("status")
        .env(MACHINE, rig.root.join("machine"))
        .output();
    serde_json::from_slice(&out.unwrap().stdout).unwrap()
}

fn count(status: &Value, list: &str) -> usize {
    status[list].as_array().unwrap().len()
}

/// Waits until `holders` runs are at work and one waits for `what`, and gives the status then.
fn wait_until(rig: &Rig, holders: usize, what: &str) -> Value {
    let mut seen = Value::Null;
    wait_for(&format!("{holders} at work and one for {what}"), || {
        seen = status_on(rig);
        count(&seen, "holders") == holders
            && count(&seen, "waiters") == 1
            && seen["waiters"][0]["waitsFor"] == what
    });
    seen
}

fn end(rig: &Rig) {
    std::fs::write(rig.root.join("gate"), "").unwrap();
}

/// With no number in the policy, and room.
#[test]
fn four_are_at_work_and_the_fifth_waits_for_a_slot() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = fake_rig(None);
    let machine = make_up(&rig, 20000, 1);
    let mut runs: Vec<Running> = (0..5)
        .map(|_| start(run(&rig, &quick()), &machine))
        .collect();
    let seen = wait_until(&rig, 4, "slot");
    assert_eq!(seen["budget"]["maxConcurrent"], 4);
    assert_eq!(seen["budget"]["automatic"], true);
    assert_eq!(seen["machine"]["roomFor"], 0);
    end(&rig);
    for run in &mut runs {
        run.0.wait().unwrap();
    }
}

#[test]
fn a_policy_with_one_means_one() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = fake_rig(Some(1));
    let machine = make_up(&rig, 20000, 1);
    let _runs = [(); 2].map(|()| start(run(&rig, &quick()), &machine));
    let seen = wait_until(&rig, 1, "slot");
    assert_eq!(seen["budget"]["maxConcurrent"], 1);
    assert_eq!(seen["budget"].get("automatic"), None);
    end(&rig);
}

/// A second waits and says for what, and enters when that has passed.
#[test]
fn a_second_waits_while_memory_is_short_or_the_system_warns() {
    if !common::takes_a_fake() {
        return;
    }
    for (available, level, what) in [(3000, 1, "memory"), (20000, 2, "pressure")] {
        let rig = fake_rig(None);
        let machine = make_up(&rig, available, level);
        let _runs = [(); 2].map(|()| start(run(&rig, &quick()), &machine));
        let seen = wait_until(&rig, 1, what);
        assert_eq!(seen["machine"]["roomFor"], 0);
        make_up(&rig, 20000, 1);
        wait_for("both to be at work", || {
            count(&status_on(&rig), "holders") == 2
        });
        end(&rig);
    }
}

/// A machine that cannot be read is one with room for one.
#[test]
fn an_unread_machine_has_one_at_work() {
    if !common::takes_a_fake() {
        return;
    }
    let rig = fake_rig(None);
    let machine = rig.root.join("machine");
    std::fs::write(&machine, "?").unwrap();
    let _runs = [(); 2].map(|()| start(run(&rig, &quick()), &machine));
    let seen = wait_until(&rig, 1, "slot");
    assert_eq!(seen.get("machine"), None);
    assert_eq!(seen["budget"]["maxConcurrent"], 1);
    end(&rig);
}

#[cfg(feature = "integration")]
mod real {
    use std::time::Duration;

    use super::*;
    use common::{policy, status};
    use serde_json::json;

    fn rig() -> Option<Rig> {
        if !common::takes_a_fake() || !common::container_ready("alpine") {
            return None;
        }
        use std::os::unix::fs::PermissionsExt;
        let rig = Rig::new();
        rig.setup_launchers();
        let mut policy = policy(&rig.root, &[], "alpine");
        policy["queue"]
            .as_object_mut()
            .unwrap()
            .remove("maxConcurrent");
        rig.write_policy(&policy);
        let mode = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(&rig.data, mode).unwrap();
        Some(rig)
    }

    fn sleeping(rig: &Rig, backend: &str, seconds: u32) -> Command {
        let spec = json!({
            "backend": backend,
            "argv": ["/bin/sleep", seconds.to_string()],
            "project": rig.project("p", &[("a", "b")]),
            "limits": {"timeoutMs": 60000, "memoryMiB": 128},
        });
        run(rig, &spec)
    }

    fn verdict(run: Running) -> Value {
        use std::io::Read;
        let mut run = run;
        let mut text = String::new();
        let out = run.0.stdout.as_mut().unwrap();
        out.read_to_string(&mut text).unwrap();
        run.0.wait().unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// Four virtual machines at work, each saying what it uses, and a fifth run that enters after them.
    #[test]
    fn container_four_are_at_work_with_their_use_and_a_fifth_waits() {
        let Some(rig) = rig() else { return };
        let machine = make_up(&rig, 20000, 1);
        let mut runs: Vec<Running> = (0..5)
            .map(|_| start(sleeping(&rig, "apple-container", 12), &machine))
            .collect();
        let mut seen = Value::Null;
        wait_for("four that say what they use", || {
            seen = status_on(&rig);
            let holders = seen["holders"].as_array().unwrap().iter();
            holders.filter(|h| h["usage"]["memoryMiB"].is_u64()).count() == 4
        });
        assert_eq!(seen["waiters"][0]["waitsFor"], "slot");
        for holder in seen["holders"].as_array().unwrap() {
            let host = holder["usage"]["hostMiB"].as_u64().unwrap();
            assert!((64..=256).contains(&host), "a machine of 256 MiB: {holder}");
        }
        for run in runs.drain(..) {
            let verdict = verdict(run);
            assert_eq!(verdict["verdict"], "ok", "{verdict}");
            assert_eq!(verdict["enforced"]["memory"], "hard");
        }
        assert_eq!(
            std::fs::read_dir(rig.data.join("usage")).unwrap().count(),
            0
        );
    }

    /// Of three native runs one has a slot, and the two that wait for it have none, so a container run enters beside it.
    #[test]
    fn native_runs_wait_with_no_slot_and_a_container_run_enters_beside_them() {
        let Some(rig) = rig() else { return };
        let machine = make_up(&rig, 20000, 1);
        let natives = [(); 3].map(|()| start(sleeping(&rig, "macos-native", 8), &machine));
        let mut seen = Value::Null;
        wait_for("one native run at work and two that wait", || {
            seen = status_on(&rig);
            count(&seen, "holders") == 1 && count(&seen, "waiters") == 2
        });
        for waiter in seen["waiters"].as_array().unwrap() {
            assert_eq!(waiter["waitsFor"], "native", "{waiter}");
        }
        wait_for("what the one at work uses", || {
            seen = status_on(&rig);
            seen["holders"][0]["usage"]["hostMiB"].is_u64()
        });
        let usage = &seen["holders"][0]["usage"];
        assert_eq!(usage["memoryMiB"], usage["hostMiB"]);
        let beside = start(sleeping(&rig, "apple-container", 1), &machine);
        let verdict = verdict(beside);
        assert_eq!(verdict["verdict"], "ok", "{verdict}");
        assert_eq!(
            count(&status_on(&rig), "waiters"),
            2,
            "it did not wait for them"
        );

        // One that is killed while it waits holds neither the lock nor a slot, and the others go on.
        let [first, mut second, third] = natives;
        second.0.kill().unwrap();
        for run in [first, third] {
            let verdict = super::real::verdict(run);
            assert_eq!(verdict["verdict"], "ok", "{verdict}");
            assert_eq!(verdict["enforced"]["memory"], "soft");
        }
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(count(&status_on(&rig), "holders"), 0);
        assert_eq!(count(&status(&rig), "waiters"), 0);
    }
}

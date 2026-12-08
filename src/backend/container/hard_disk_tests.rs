// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the container backend's hard disk mode: the builder and the `enforced` claim.

use std::path::PathBuf;

use super::*;
use crate::policy::ResolvedLimits;
use crate::spec::DiskMode;

fn run(disk: DiskMode) -> ResolvedRun {
    ResolvedRun {
        argv: vec!["sh".into(), "-c".into(), "true".into()],
        project: None,
        files: BTreeMap::new(),
        cwd: None,
        env: BTreeMap::new(),
        backend: BackendId::AppleContainer,
        network: NetworkProfile::Offline,
        image: Some("alpine".into()),
        limits: ResolvedLimits {
            memory_mib: 256,
            timeout_ms: 3_000,
            output_bytes: 1 << 20,
            pids: 32,
            cpus: 2,
            disk_mib: 64,
            disk,
        },
    }
}

/// A hard run is built, not refused: the stage hands the builder the project directory inside the
/// mounted image, and the builder binds whatever directory it is given exactly as it binds a clone.
#[test]
fn a_hard_run_is_built_like_a_soft_one_on_the_directory_it_is_given() {
    let dir = PathBuf::from("/data/work/container/r1-a-0/disk/project");
    let hard = invocations(&run(DiskMode::Hard), "es-r1", &dir)
        .unwrap_or_else(|r| panic!("a hard run was refused: {r:?}"));
    let soft = invocations(&run(DiskMode::Soft), "es-r1", &dir).unwrap();
    assert_eq!(hard, soft);
    assert!(
        hard[START]
            .iter()
            .any(|a| a == "type=bind,source=/data/work/container/r1-a-0/disk/project,target=/work"),
        "{:?}",
        hard[START]
    );
}

/// The verdict claims `disk: hard` exactly for a hard run, and nothing else changes with the mode.
#[test]
fn enforced_disk_follows_the_runs_mode() {
    let b = ContainerBackend::new("alpine");
    let hard = b.enforced(&run(DiskMode::Hard));
    let soft = b.enforced(&run(DiskMode::Soft));
    assert_eq!(hard.disk, Strength::Hard);
    assert_eq!(soft.disk, Strength::Soft);
    assert_eq!(
        Enforced {
            disk: Strength::Soft,
            ..hard
        },
        soft
    );
}

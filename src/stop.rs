// SPDX-License-Identifier: Apache-2.0
//! `stop`: asks the process of one run to end it, and waits until it has.

use std::path::Path;
use std::time::{Duration, Instant};

use crate::context::is_local_name;
use crate::data;
use crate::policy::Refusal;
use crate::process::{send_stop, start_of};
use crate::queue::{self, QueueError, Signalled};

/// How long a run has to leave the queue. Ending a container takes some seconds, and so does the sweep of a native run.
const WAIT: Duration = Duration::from_secs(30);

/// Stops the run `name` of the data directory `data`, waiting or at work, and returns once it has left the queue; its verdict is then
/// written, or about to be. A run that ended by itself in the meantime counts as stopped here, and keeps its own verdict.
///
/// Refuses a name no run can have, one no live run has, a run of a version that cannot be stopped, and one whose process does not
/// answer within thirty seconds. Never kills: a run whose process is killed leaves its sandbox behind, and no record.
pub fn stop(data: &Path, name: &str) -> Result<(), Refusal> {
    stop_within(data, name, wait())
}

/// [`WAIT`], or in a debug build the whole seconds a test gives in `EXPLOSIVE_SANDBOX_TEST_STOP_WAIT`. A shipped build never reads it.
fn wait() -> Duration {
    // A test of a run that does not answer would otherwise wait the product's full time.
    #[cfg(debug_assertions)]
    if let Some(secs) = std::env::var("EXPLOSIVE_SANDBOX_TEST_STOP_WAIT")
        .ok()
        .and_then(|secs| secs.parse().ok())
    {
        return Duration::from_secs(secs);
    }
    WAIT
}

fn stop_within(data: &Path, name: &str, wait: Duration) -> Result<(), Refusal> {
    let refuse = |why: String| Err(Refusal::unkeyed(why));
    if !is_local_name(name) {
        return refuse("that is not the name of a run".to_owned());
    }
    data::check_private(data)?;
    let queue = data::queue_dir(data);
    let unread = |e: QueueError| Refusal::unkeyed(format!("the queue cannot be read: {e}"));
    match queue::signal_owner(&queue, name, &start_of, &send_stop).map_err(unread)? {
        Signalled::Yes => {}
        Signalled::NotLive => return refuse(format!("no run named {name} is waiting or at work")),
        Signalled::Unwilling => {
            return refuse(format!(
                "{name} is of an older version, whose process can own other runs and cannot end one: it ends by itself, \
                 or with the session that started it"
            ));
        }
        Signalled::OtherProcess => {
            return refuse(format!(
                "the process that {name} names is not the one that started it, so nothing was done"
            ));
        }
    }
    let end = Instant::now() + wait;
    while is_live(&queue, name).map_err(unread)? {
        if Instant::now() >= end {
            return refuse(format!(
                "{name} did not stop within {} s and was not killed, which would leave its sandbox behind: its own \
                 timeout still ends it",
                wait.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Whether the run `name` holds a slot or waits.
fn is_live(queue: &Path, name: &str) -> Result<bool, QueueError> {
    let now = queue::snapshot(queue)?;
    let mut all = now.holders.iter().flatten().chain(&now.waiters);
    Ok(all.any(|e| e.data.get("localName").and_then(|n| n.as_str()) == Some(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::RunContext;
    use crate::queue::Queue;
    use crate::spec::BackendId;
    use crate::state::{Entry, QueueEntry};

    /// A data directory where a run holds a slot, with the start of its process as `start` says.
    fn held(start: Option<String>) -> (tempfile::TempDir, queue::Slot, String) {
        let t = tempfile::tempdir().unwrap();
        let mut run = RunContext::mint(Entry::Cli, None, false);
        run.owner_start = start;
        let entry = QueueEntry::waiting(&run, BackendId::AppleContainer, 1);
        let policy = crate::policy::Policy::default().queue;
        let queue = Queue::new(data::queue_dir(t.path()), &policy, || None);
        let (slot, _) = queue.acquire(&entry, None).unwrap();
        (t, slot, run.local_name)
    }

    fn reason(data: &Path, name: &str) -> String {
        let refusal = stop_within(data, name, Duration::ZERO).unwrap_err();
        refusal.reason
    }

    /// None of these may signal: the pid of each entry is this test's own, which the signal would end.
    #[test]
    fn a_process_not_proven_to_be_the_runs_is_never_signalled() {
        let (t, _slot, name) = held(None);
        assert!(reason(t.path(), &name).contains("older version"));
        let (t, _slot, name) = held(Some("1.000000".into()));
        assert!(reason(t.path(), &name).contains("not the one that started it"));
        let (t, slot, name) = held(start_of(std::process::id()));
        drop(slot);
        assert!(reason(t.path(), &name).contains("no run named"));
        for name in ["", "../r1", "slot-0", "r1-0-20261226T000000000000000Z/x"] {
            assert!(reason(t.path(), name).contains("not the name"), "{name:?}");
        }
    }
}

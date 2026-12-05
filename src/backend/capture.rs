// SPDX-License-Identifier: Apache-2.0
//! Reading a child's output without trusting it: every backend reads stdout and stderr on a thread,
//! keeps at most the run's output cap, and gives a reader that never finishes (something still holds
//! the pipe) a deadline instead of waiting on it.

use std::io::Read;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

/// How long the output readers get to finish once the run's processes are gone.
pub(super) const READER_DEADLINE: Duration = Duration::from_secs(2);

/// A finished reader's bytes and whether the cap cut any.
pub(super) type Captured = (Vec<u8>, bool);

/// Reads a stream to its end on a thread, keeping at most `cap` bytes; the receiver gets the bytes and
/// a flag saying bytes were dropped.
pub(super) fn capped_reader<R: Read + Send + 'static>(mut r: R, cap: u64) -> Receiver<Captured> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut cut = false;
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = cap.saturating_sub(kept.len() as u64) as usize;
                    cut |= n > room;
                    kept.extend_from_slice(&buf[..n.min(room)]);
                }
            }
        }
        tx.send((kept, cut)).ok();
    });
    rx
}

/// Waits for a reader up to [`READER_DEADLINE`]; see [`collect_within`].
pub(super) fn collect(rx: &Receiver<Captured>) -> Captured {
    collect_within(rx, READER_DEADLINE)
}

/// Waits for a reader up to `deadline`; a reader that does not finish yields what is known, nothing,
/// flagged as cut.
pub(super) fn collect_within(rx: &Receiver<Captured>, deadline: Duration) -> Captured {
    match rx.recv_timeout(deadline) {
        Ok(c) => c,
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => (Vec::new(), true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_at_the_cap_is_kept_whole_and_past_it_is_cut() {
        let at = collect(&capped_reader(&b"abcd"[..], 4));
        assert_eq!(at, (b"abcd".to_vec(), false));
        let past = collect(&capped_reader(&b"abcdef"[..], 4));
        assert_eq!(past, (b"abcd".to_vec(), true));
        let none = collect(&capped_reader(&b"abc"[..], 0));
        assert_eq!(none, (Vec::new(), true));
    }

    #[test]
    fn a_reader_that_never_finishes_yields_nothing_flagged_as_cut() {
        // The write end stays open in this test, so the reader blocks for as long as it lives.
        let (r, _w) = std::io::pipe().unwrap();
        let rx = capped_reader(r, 16);
        let started = std::time::Instant::now();
        assert_eq!(
            collect_within(&rx, Duration::from_millis(50)),
            (Vec::new(), true)
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}

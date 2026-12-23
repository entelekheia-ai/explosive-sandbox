// SPDX-License-Identifier: Apache-2.0
//! Reading a child's output without trusting it: every backend reads stdout and stderr on a thread,
//! keeps at most the run's output cap, and gives a reader that never finishes (something still holds
//! the pipe) a deadline instead of waiting on it: what it had read by then is the output.

use std::io::Read;
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How long the output readers get to finish once the run's processes are gone.
pub(super) const READER_DEADLINE: Duration = Duration::from_secs(2);

/// What a reader kept and whether any output is missing from it: past the cap, or not read by the
/// deadline.
pub(super) type Captured = (Vec<u8>, bool);

/// A stream being read on a thread of its own; [`collect`] takes what it kept.
pub(super) struct Reader {
    shared: Arc<Mutex<Kept>>,
    /// Disconnects when the thread ends.
    done: Receiver<()>,
}

/// What the thread has read so far.
#[derive(Default)]
struct Kept {
    bytes: Vec<u8>,
    cut: bool,
    /// The bytes were taken: the thread goes on emptying the stream, and keeps nothing.
    taken: bool,
}

fn locked(shared: &Mutex<Kept>) -> MutexGuard<'_, Kept> {
    shared.lock().unwrap_or_else(|p| p.into_inner())
}

/// Reads a stream to its end on a thread, keeping at most `cap` bytes and noting whether more came.
pub(super) fn capped_reader<R: Read + Send + 'static>(mut r: R, cap: u64) -> Reader {
    let (tx, done) = channel();
    let shared = Arc::new(Mutex::new(Kept::default()));
    let mine = shared.clone();
    std::thread::spawn(move || {
        let _ended = tx;
        let mut buf = [0u8; 8192];
        loop {
            // Never under the lock: this blocks for as long as something holds the pipe.
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut kept = locked(&mine);
                    if kept.taken {
                        continue;
                    }
                    let room = cap.saturating_sub(kept.bytes.len() as u64) as usize;
                    kept.cut |= n > room;
                    kept.bytes.extend_from_slice(&buf[..n.min(room)]);
                }
            }
        }
    });
    Reader { shared, done }
}

/// Waits for a reader up to [`READER_DEADLINE`]; see [`collect_within`].
pub(super) fn collect(reader: &Reader) -> Captured {
    collect_within(reader, READER_DEADLINE)
}

/// Waits for a reader up to `deadline` and takes what it kept. One that has not finished by then yields
/// what it had read, flagged as cut, and keeps nothing it reads later. A second call on the same reader
/// yields nothing.
pub(super) fn collect_within(reader: &Reader, deadline: Duration) -> Captured {
    let ended = reader.done.recv_timeout(deadline) == Err(RecvTimeoutError::Disconnected);
    let mut kept = locked(&reader.shared);
    kept.taken = true;
    (std::mem::take(&mut kept.bytes), kept.cut || !ended)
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

    /// Something still holds the pipe at the deadline: what was read by then is the output, flagged as
    /// cut, the cap holds, and the wait is bounded.
    #[test]
    fn a_reader_that_never_finishes_yields_what_it_read_flagged_as_cut() {
        use std::io::Write;
        for (sent, kept) in [
            ("", ""),
            ("partial\n", "partial\n"),
            ("0123456789abcdefXYZ", "0123456789abcdef"),
        ] {
            // The write end stays open until the end of the turn, so the reader blocks until then.
            let (r, mut w) = std::io::pipe().unwrap();
            let rx = capped_reader(r, 16);
            w.write_all(sent.as_bytes()).unwrap();
            let started = std::time::Instant::now();
            let got = collect_within(&rx, Duration::from_millis(300));
            assert_eq!(got, (kept.as_bytes().to_vec(), true));
            assert!(started.elapsed() < Duration::from_secs(1));
        }
    }

    /// Whoever holds the pipe goes on writing after the output was taken: the reader empties the pipe, so
    /// the writer never blocks, and keeps none of it.
    #[test]
    fn a_reader_keeps_nothing_after_its_output_was_taken() {
        use std::io::Write;
        let (r, mut w) = std::io::pipe().unwrap();
        let reader = capped_reader(r, 1 << 30);
        assert_eq!(
            collect_within(&reader, Duration::from_millis(20)),
            (Vec::new(), true)
        );
        w.write_all(&vec![b'x'; 1 << 20]).unwrap();
        drop(w);
        let ended = reader.done.recv_timeout(Duration::from_secs(5));
        assert_eq!(ended, Err(RecvTimeoutError::Disconnected));
        let kept = locked(&reader.shared);
        assert_eq!((kept.bytes.len(), kept.bytes.capacity()), (0, 0));
    }
}

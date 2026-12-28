// SPDX-License-Identifier: Apache-2.0
//! The journal: one line per ended run in `<data>/journal/runs.jsonl`, a [`JournalEntry`], in at most
//! two files: `runs.jsonl` and the one before it, `runs.1.jsonl`. Beside them, in files of the same kind, one line per
//! [`Verification`]: a run's own line is never written again.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, FileExt};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;

use crate::context::RunContext;
use crate::data;
use crate::dirs::rename;
use crate::queue::{self, QueueError};
use crate::spec::RunSpec;
use crate::state::{
    JournalEntry, Provenance, StoredEntry, VERIFICATION_VERSION, Verification, VerifyResult,
};
use crate::verdict::Verdict;

const FILE: &str = "runs.jsonl";
const PREVIOUS: &str = "runs.1.jsonl";
/// The file a line goes to, and the one before it.
type Names = [&'static str; 2];
const RUNS: Names = [FILE, PREVIOUS];
const VERIFICATIONS: Names = ["verifications.jsonl", "verifications.1.jsonl"];
const LOCK: &str = "journal.lock";

/// The most lines a journal file holds.
const MAX_LINES: u64 = 1000;

/// The size a journal file does not pass, unless a single line does.
const MAX_BYTES: u64 = 64 << 20;

/// The most bytes of a line, its newline not counted: none longer is written, and a reader passes over one. Under the default policy the
/// longest has three texts of 8 MiB, each byte of them as six (`\u0000`), and the 16 MiB of a spec, which is 160 MiB with what is bounded.
const MAX_LINE: u64 = 256 << 20;

/// How long to wait for another process that holds the journal: a record takes milliseconds, and a
/// process stopped in the middle of one must not withhold everybody's verdicts.
pub const LOCK_WAIT: Duration = Duration::from_secs(2);

/// The user's variable, and the one the plugin's `secure` setting sets. They are two because a client
/// lays its plugin's variables over the user's: with one, the setting's default would turn off what the
/// user asked for. Any value but `false` or none asks for it, so a mistyped one keeps text out of the
/// journal instead of letting it in.
const SECURE_ENV: [&str; 2] = [
    "EXPLOSIVE_SANDBOX_SECURE",
    "EXPLOSIVE_SANDBOX_PLUGIN_SECURE",
];

/// Whether the environment asks that the journal keep no text.
pub fn secure_from_env() -> bool {
    SECURE_ENV
        .iter()
        .any(|name| turns_on(std::env::var_os(name).as_deref()))
}

fn turns_on(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| !v.is_empty() && v != "false")
}

/// Whether `text`, a spec that could not be read, may ask for `secure`: its refusal can quote it. Text
/// that is not JSON, or that names `secure` twice, asks for it by holding the word.
pub fn unreadable_asks_for_secure(text: &str) -> bool {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(v) if text.matches("\"secure\"").count() < 2 => {
            v.get("secure").is_some_and(|v| *v != false && !v.is_null())
        }
        _ => text.contains("secure"),
    }
}

/// Records that `run` ended with `verdict` in the journal of this process's data directory; `spec` is
/// `None` when it could not be read, and `provenance` when the run ended before it had a stage. For a [`secure`](RunContext::secure) run sizes are kept in place of
/// text ([`JournalEntry::ended_without_text`]), and for one whose line would pass [`MAX_LINE`] too, which is said on standard error. Never
/// fails: why a run was not recorded goes to standard error. Waits at most [`LOCK_WAIT`] while another process records.
pub fn record_ended(
    run: &RunContext,
    spec: Option<&RunSpec>,
    verdict: &Verdict,
    provenance: Option<Provenance>,
) {
    let recorded = data::data_dir()
        .map_err(|refusal| refusal.reason)
        .and_then(|dir| {
            record_fitting(&dir, run, spec, verdict, provenance, MAX_LINE)
                .map_err(|e| e.to_string())
        });
    match recorded {
        Ok(true) => {}
        Ok(false) => tell(format!(
            "journal: the run is recorded without its text, which takes more than {} MiB",
            MAX_LINE >> 20
        )),
        Err(why) => report(&why),
    }
}

/// [`record_ended`] in the journal under `data`, for lines of at most `max_line` bytes. `false` when the text was left out for that alone.
fn record_fitting(
    data: &Path,
    run: &RunContext,
    spec: Option<&RunSpec>,
    verdict: &Verdict,
    provenance: Option<Provenance>,
    max_line: u64,
) -> io::Result<bool> {
    let line_of = |entry: JournalEntry| {
        let entry = match provenance.clone() {
            Some(provenance) => entry.with_provenance(provenance),
            None => entry,
        };
        entry.to_line().map_err(io::Error::other)
    };
    let full = (!run.secure).then(|| line_of(JournalEntry::ended(run, spec, verdict.clone())));
    let fits = full
        .transpose()?
        .filter(|line| line.len() as u64 <= max_line);
    let is_whole = run.secure || fits.is_some();
    let line = match fits {
        Some(line) => line,
        None => line_of(JournalEntry::ended_without_text(run, spec, verdict))?,
    };
    append(data, RUNS, &line, MAX_LINES, MAX_BYTES)?;
    Ok(is_whole)
}

/// Writes why a run is not recorded to standard error, once per reason and for a bounded number of
/// them.
pub fn report(why: &str) {
    static REPORTED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let new = is_new(&mut REPORTED.lock().unwrap_or_else(|e| e.into_inner()), why);
    if !new {
        return;
    }
    tell(format!("journal: the run is not recorded: {why}"));
}

/// Writes `line` to standard error. A client that never reads it can leave its pipe full, so a thread of its own does
/// the write, and only a moment is given to it.
pub fn tell(line: String) {
    let (written, done) = std::sync::mpsc::channel();
    let writer = std::thread::Builder::new().spawn(move || {
        // Not `eprintln!`: it panics when standard error is closed.
        let _ = writeln!(io::stderr(), "{line}");
        let _ = written.send(());
    });
    if writer.is_ok() {
        let _ = done.recv_timeout(Duration::from_millis(200));
    }
}

/// Adds `why` to `reported` unless it is there or eight are.
fn is_new(reported: &mut Vec<String>, why: &str) -> bool {
    let new = reported.len() < 8 && !reported.iter().any(|r| r == why);
    if new {
        reported.push(why.to_owned());
    }
    new
}

/// Takes the lock on `file`, shared or not, or errors after [`LOCK_WAIT`].
fn lock(file: &File, shared: bool) -> io::Result<()> {
    if queue::lock_within(file, shared, LOCK_WAIT)? {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        format!("another process has held {LOCK} for over {LOCK_WAIT:?}"),
    ))
}

/// Opens the journal directory with the check the queue directory has.
fn open_journal(dir: &Path) -> io::Result<OwnedFd> {
    queue::open_queue_dir(dir).map_err(|e| match e {
        // The shared check names the directory a queue's.
        QueueError::Io(e) => match e.to_string().strip_prefix("queue directory") {
            Some(rest) => io::Error::new(e.kind(), format!("journal directory{rest}")),
            None => e,
        },
        other => io::Error::other(other),
    })
}

/// Keeps `one` beside the journal under `data`. The run keeps its line as it is, and earlier answers theirs. Errors as a record of a
/// run does.
pub fn record_verification(data: &Path, one: &Verification) -> io::Result<()> {
    let line = serde_json::to_string(one).map_err(io::Error::other)?;
    append(data, VERIFICATIONS, &line, MAX_LINES, MAX_BYTES)
}

/// Appends `line` to the journal under `data`, rotating first when the file holds `max_lines` lines
/// or the line would take it past `max_bytes`. Errors, writing nothing, when the data directory or
/// the journal is one another user can change, a part of the journal is a link, or another process holds
/// the journal for over [`LOCK_WAIT`]. A write that fails leaves the file as it was.
fn append(
    data: &Path,
    [name, previous]: Names,
    line: &str,
    max_lines: u64,
    max_bytes: u64,
) -> io::Result<()> {
    data::check_private(&data::canonical(data))
        .map_err(|refusal| io::Error::other(refusal.reason))?;
    let path = data::journal_dir(data);
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&path)?;
    let dir = open_journal(&path)?;
    let mutex = queue::open(&dir, LOCK, true)?;
    lock(&mutex, false)?;

    let mut file = queue::open(&dir, name, true)?;
    let len = file.metadata()?.len();
    let mut last = [b'\n'];
    if len > 0 {
        file.read_exact_at(&mut last, len - 1)?;
    }
    let mut cut = last != [b'\n'];
    let added = u64::from(cut) + line.len() as u64 + 1;
    // An empty file is never rotated: it would replace the previous one with nothing.
    if len > 0 && (len.saturating_add(added) > max_bytes || holds_lines(&file, cut, max_lines)?) {
        rename(&dir, name, previous)?;
        file = queue::open(&dir, name, true)?;
        cut = false;
    }
    let mut bytes = Vec::with_capacity(line.len() + 2);
    if cut {
        bytes.push(b'\n');
    }
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    append_only(&file)?;
    let before = file.metadata()?.len();
    file.write_all(&bytes).inspect_err(|_| {
        // A part of a line left behind would count as one, and a large part as a full file, so the
        // next record would rotate it over the history.
        let _ = file.set_len(before);
    })
}

/// Whether `file` has at least `max` lines, a last one without its newline (`cut`) included.
fn holds_lines(file: &File, cut: bool, max: u64) -> io::Result<bool> {
    let mut lines = u64::from(cut);
    let mut chunk = [0u8; 64 * 1024];
    let mut at = 0;
    while lines < max {
        let read = file.read_at(&mut chunk, at)?;
        if read == 0 {
            break;
        }
        lines += chunk[..read].iter().filter(|b| **b == b'\n').count() as u64;
        at += read as u64;
    }
    Ok(lines >= max)
}

/// Sets `O_APPEND` on `file`, so a write lands at the end whatever the descriptor's offset.
fn append_only(file: &File) -> io::Result<()> {
    // SAFETY: a valid descriptor; `F_SETFL` takes an int.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, libc::O_APPEND) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `None` for a file that is not there.
fn absent_is_none<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(found) => Ok(Some(found)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The newest `n` entries of the journal under `data`, newest first, across both files. A line that
/// is not an envelope is passed over. A journal that does not exist is empty, and nothing is created.
/// Errors when the journal directory is not private to the user, or a file of it cannot be read.
pub fn recent(data: &Path, n: usize) -> io::Result<Vec<StoredEntry>> {
    let mut found = Vec::new();
    for mut lines in files(data, RUNS)? {
        while found.len() < n
            && let Some(line) = lines.before()?
        {
            found.extend(serde_json::from_slice::<StoredEntry>(line));
        }
    }
    Ok(found)
}

/// The entry of the journal under `data` for the run `name`: its `data.localName`, or its identifier with or without the
/// `over=` the entry added to it. From either file, the newest first, holding one
/// line at a time; `None` when there is none, as for a run that was rotated out. A line that is not an
/// envelope is passed over. Creates nothing, and errors as [`recent`] does.
pub fn find(data: &Path, name: &str) -> io::Result<Option<StoredEntry>> {
    /// The one field looked at: the rest of a line, megabytes of output in some, is only skipped.
    #[derive(Deserialize)]
    struct Named {
        id: String,
        data: LocalName,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct LocalName {
        local_name: String,
    }
    for mut lines in files(data, RUNS)? {
        while let Some(line) = lines.before()? {
            let is_it = |n: Named| {
                let rest = n.id.strip_prefix(name);
                n.data.local_name == name
                    || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with(";over="))
            };
            if serde_json::from_slice::<Named>(line).is_ok_and(is_it)
                && let Ok(entry) = serde_json::from_slice(line)
            {
                return Ok(Some(entry));
            }
        }
    }
    Ok(None)
}

/// The answers kept for the runs with the identifiers `runs`, by the identifier, the newest first. None is given for an answer that
/// was rotated out, nor for a line this version cannot read. Creates nothing, and errors as [`recent`] does.
pub fn verifications(data: &Path, runs: &[&str]) -> io::Result<HashMap<String, Vec<Verification>>> {
    let mut found: HashMap<String, Vec<Verification>> = HashMap::new();
    if runs.is_empty() {
        return Ok(found);
    }
    for mut lines in files(data, VERIFICATIONS)? {
        while let Some(line) = lines.before()? {
            let one = serde_json::from_slice::<Verification>(line).ok();
            if let Some(mut one) = one.filter(|one| runs.contains(&one.run.as_str())) {
                if one.format_version > VERIFICATION_VERSION {
                    // Its words can have another meaning.
                    one.result = VerifyResult::None;
                    one.refusal = Some("a later version of explosive-sandbox answered".to_owned());
                }
                found.entry(one.run.clone()).or_default().push(one);
            }
        }
    }
    Ok(found)
}

/// The files of the journal under `data`, the current one first; none when there is no journal.
fn files(data: &Path, [name, previous]: Names) -> io::Result<Vec<Lines>> {
    let Some(dir) = absent_is_none(open_journal(&data::journal_dir(data)))? else {
        return Ok(Vec::new());
    };
    let Some(mutex) = absent_is_none(queue::open(&dir, LOCK, false))? else {
        return Ok(Vec::new());
    };
    // Both files are opened under the lock, so a rotation cannot show one of them twice.
    lock(&mutex, true)?;
    let files = [
        absent_is_none(queue::open(&dir, name, false))?,
        absent_is_none(queue::open(&dir, previous, false))?,
    ];
    // Still under the lock: no writer has a part of a line in a file, nor takes one back.
    let lines = files.into_iter().flatten();
    lines.map(|file| Lines::of(file, MAX_LINE)).collect()
}

/// How much of a file is read at once.
const CHUNK: usize = 64 * 1024;

/// The lines of a file from its end, as it was when this was made.
struct Lines {
    file: File,
    max_line: u64,
    /// The end of the next line to give, before its newline; `None` when all were given.
    end: Option<u64>,
    /// What was read last, and where it is in the file.
    chunk: Vec<u8>,
    at: u64,
    /// The last line that is not whole in a chunk.
    line: Vec<u8>,
}

impl Lines {
    fn of(file: File, max_line: u64) -> io::Result<Lines> {
        let len = file.metadata()?.len();
        let mut last = [0];
        if len > 0 {
            file.read_exact_at(&mut last, len - 1)?;
        }
        Ok(Lines {
            file,
            max_line,
            end: (len > 0).then(|| len - u64::from(last == [b'\n'])),
            chunk: Vec::new(),
            at: len,
            line: Vec::new(),
        })
    }

    /// The line before the last one given, without its newline; `None` at the start of the file. One longer than `max_line` is passed over, and
    /// never held.
    fn before(&mut self) -> io::Result<Option<&[u8]>> {
        while let Some(end) = self.end {
            let start = self.start_of(end)?;
            self.end = start.checked_sub(1);
            if end - start > self.max_line {
                continue;
            }
            // The chunk is another by now when the line goes on past one.
            if start >= self.at && end <= self.at + self.chunk.len() as u64 {
                return Ok(Some(
                    &self.chunk[(start - self.at) as usize..(end - self.at) as usize],
                ));
            }
            self.line.resize((end - start) as usize, 0);
            self.file.read_exact_at(&mut self.line, start)?;
            return Ok(Some(&self.line));
        }
        Ok(None)
    }

    /// Where the line that ends at `end` starts. The chunk is then the one that has the newline before it.
    fn start_of(&mut self, end: u64) -> io::Result<u64> {
        let mut to = end;
        loop {
            if to <= self.at && self.at > 0 {
                self.at = to.saturating_sub(CHUNK as u64);
                self.chunk.resize((to - self.at) as usize, 0);
                self.file.read_exact_at(&mut self.chunk, self.at)?;
            }
            let newline = self.chunk[..(to - self.at) as usize]
                .iter()
                .rposition(|b| *b == b'\n');
            if let Some(newline) = newline {
                return Ok(self.at + newline as u64 + 1);
            }
            if self.at == 0 {
                return Ok(0);
            }
            to = self.at;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::Instant;

    use super::*;
    use crate::policy::{Policy, Refusal};
    use crate::spec::{BackendId, Limits};
    use crate::state::{Entry, OMITTED_REASON, Omitted};
    use crate::verdict::*;

    const ENFORCED: Enforced = Enforced {
        memory: Strength::Soft,
        network: NetworkEnforcement::Blocked,
        filesystem: FilesystemEnforcement::Clone,
        pids: Strength::None,
        disk: Strength::None,
        tree: TreeEnforcement::BestEffort,
    };

    fn spec(argv: &str) -> RunSpec {
        RunSpec {
            description: None,
            secure: false,
            argv: vec![argv.to_owned()],
            project: None,
            files: Default::default(),
            cwd: None,
            env: Default::default(),
            backend: None,
            network: None,
            image: None,
            limits: Limits::default(),
        }
    }

    fn finished(stdout: &str, stderr: &str, changed: Vec<ChangedFile>) -> Verdict {
        Verdict::finished(
            &Observations {
                exit_code: Some(0),
                ..Default::default()
            },
            BackendId::MacosNative,
            ENFORCED,
            RunOutcome {
                peak_mib: Some(1),
                disk_peak_mib: None,
                duration_ms: 1,
                queued_ms: 0,
                stdout: stdout.into(),
                stderr: stderr.into(),
                cut: Vec::new(),
                changed_files: changed,
            },
        )
    }

    /// An entry whose command is `name`.
    fn entry(name: &str) -> JournalEntry {
        let run = RunContext::mint(Entry::Cli, None, false);
        JournalEntry::ended(&run, Some(&spec(name)), finished("", "", Vec::new()))
    }

    fn record_within(
        data: &Path,
        entry: &JournalEntry,
        max_lines: u64,
        max_bytes: u64,
    ) -> io::Result<()> {
        let line = entry.to_line().map_err(io::Error::other)?;
        super::append(data, RUNS, &line, max_lines, max_bytes)
    }

    fn line_bytes(entry: &JournalEntry) -> u64 {
        entry.to_line().unwrap().len() as u64 + 1
    }

    fn data() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let data = t.path().join("data");
        (t, data)
    }

    /// The command of each entry, in the order of the file; asserts each `enforced`.
    fn names(data: &Path, file: &str) -> Vec<String> {
        let text = std::fs::read_to_string(data.join("journal").join(file)).unwrap_or_default();
        text.lines()
            .map(|l| {
                let e: JournalEntry = serde_json::from_str(l).unwrap();
                assert_eq!(e.data.verdict.enforced, Some(ENFORCED));
                e.data.argv.unwrap().remove(0)
            })
            .collect()
    }

    fn recent_names(data: &Path, n: usize) -> Vec<String> {
        recent(data, n)
            .unwrap()
            .into_iter()
            .map(|e| {
                assert_eq!(e.data["verdict"]["enforced"]["tree"], "best-effort");
                e.data["argv"][0].as_str().unwrap().to_owned()
            })
            .collect()
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn chmod(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_record_is_one_line_in_a_private_file() {
        let (_t, data) = data();
        record_within(&data, &entry("a"), MAX_LINES, MAX_BYTES).unwrap();
        record_within(&data, &entry("b"), MAX_LINES, MAX_BYTES).unwrap();
        assert_eq!(names(&data, "runs.jsonl"), ["a", "b"]);
        assert_eq!(mode(&data), 0o700);
        assert_eq!(mode(&data.join("journal")), 0o700);
        assert_eq!(mode(&data.join("journal/runs.jsonl")), 0o600);
        assert_eq!(mode(&data.join("journal/journal.lock")), 0o600);
    }

    #[test]
    fn the_file_past_the_line_limit_rotates_and_one_previous_file_is_kept() {
        let (_t, data) = data();
        for name in ["a", "b", "c", "d", "e", "f", "g"] {
            record_within(&data, &entry(name), 3, MAX_BYTES).unwrap();
        }
        assert_eq!(names(&data, "runs.1.jsonl"), ["d", "e", "f"]);
        assert_eq!(names(&data, "runs.jsonl"), ["g"]);
    }

    #[test]
    fn the_line_that_would_pass_the_byte_limit_rotates_first() {
        let (_t, data) = data();
        let (a, b, c) = (entry("a"), entry("b"), entry("c"));
        let two = line_bytes(&a) + line_bytes(&b);
        record_within(&data, &a, MAX_LINES, two).unwrap();
        record_within(&data, &b, MAX_LINES, two).unwrap();
        assert_eq!(names(&data, "runs.jsonl"), ["a", "b"]);
        record_within(&data, &c, MAX_LINES, two).unwrap();
        assert_eq!(names(&data, "runs.1.jsonl"), ["a", "b"]);
        assert_eq!(names(&data, "runs.jsonl"), ["c"]);
    }

    #[test]
    fn a_line_over_the_byte_limit_takes_a_file_of_its_own() {
        let (_t, data) = data();
        record_within(&data, &entry("a"), MAX_LINES, 1).unwrap();
        // An empty file is never rotated over the previous one.
        assert_eq!(names(&data, "runs.jsonl"), ["a"]);
        assert!(!data.join("journal/runs.1.jsonl").exists());
        record_within(&data, &entry("b"), MAX_LINES, 1).unwrap();
        assert_eq!(names(&data, "runs.1.jsonl"), ["a"]);
        assert_eq!(names(&data, "runs.jsonl"), ["b"]);
    }

    fn append(data: &Path, bytes: &[u8]) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(data.join("journal/runs.jsonl"))
            .unwrap();
        f.write_all(bytes).unwrap();
    }

    #[test]
    fn a_line_cut_by_a_crash_is_closed_before_the_next_and_counts() {
        let (_t, data) = data();
        record_within(&data, &entry("a"), 3, MAX_BYTES).unwrap();
        append(&data, b"{\"id\":\"cut");
        record_within(&data, &entry("b"), 3, MAX_BYTES).unwrap();
        let text = std::fs::read_to_string(data.join("journal/runs.jsonl")).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert_eq!(recent_names(&data, 10), ["b", "a"]);
        append(&data, b"{\"cut");
        record_within(&data, &entry("c"), 4, MAX_BYTES).unwrap();
        assert_eq!(recent_names(&data, 1), ["c"]);
        assert_eq!(names(&data, "runs.jsonl"), ["c"], "four lines rotated");
    }

    #[test]
    fn recent_is_newest_first_across_both_files_and_skips_what_is_no_envelope() {
        let (_t, data) = data();
        for name in ["a", "b", "c", "d"] {
            record_within(&data, &entry(name), 3, MAX_BYTES).unwrap();
        }
        append(&data, b"not json\n\xff\xfe\n{\"id\":\"x\"}\n\n");
        assert_eq!(recent_names(&data, 10), ["d", "c", "b", "a"]);
        assert_eq!(recent_names(&data, 2), ["d", "c"]);
        assert_eq!(recent_names(&data, 1), ["d"]);
        assert!(recent_names(&data, 0).is_empty());
    }

    /// A process stopped in the middle of a record holds the lock for as long as it is stopped.
    #[test]
    fn a_lock_held_for_good_ends_in_an_error() {
        let (_t, data) = data();
        record_within(&data, &entry("a"), MAX_LINES, MAX_BYTES).unwrap();
        let held = File::open(data.join("journal").join(LOCK)).unwrap();
        held.lock().unwrap();
        let start = Instant::now();
        let e = record_within(&data, &entry("b"), MAX_LINES, MAX_BYTES).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        // `recent` waits for a rotation in progress too, and gives up the same way.
        let e = recent(&data, 1).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        assert!(start.elapsed() < LOCK_WAIT * 3);
        drop(held);
        assert_eq!(recent_names(&data, 5), ["a"]);
    }

    #[test]
    fn writers_that_rotate_at_once_lose_nothing() {
        let (_t, data) = data();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..10 {
                        record_within(&data, &entry("a"), 50, MAX_BYTES).unwrap();
                    }
                });
            }
        });
        assert_eq!(names(&data, PREVIOUS).len(), 50);
        assert_eq!(names(&data, FILE).len(), 30);
    }

    #[test]
    fn an_unreadable_spec_that_may_ask_for_secure_is_heard() {
        let deep = format!(
            r#"{{"secure": true, "a": {}1{}}}"#,
            "[".repeat(200),
            "]".repeat(200)
        );
        for (text, asked) in [
            (r#"{"secure": true, "unknown": 1}"#, true),
            (r#"{"secure": "yes"}"#, true),
            (r#"{"\u0073ecure": true}"#, true),
            (r#"{"secure": true, "secure": false}"#, true),
            (r#"{"secure": true,}"#, true),
            (r#"{"secure": true, "a": 1e999}"#, true),
            (r#"{"secure": true, "a": "\ud800"}"#, true),
            (deep.as_str(), true),
            (r#"{"secure": false}"#, false),
            (r#"{"argv": ["secure"]}"#, false),
            ("not json", false),
        ] {
            assert_eq!(unreadable_asks_for_secure(text), asked, "{text}");
        }
    }

    #[test]
    fn the_variable_turns_secure_on_for_any_value_but_false_and_empty() {
        for (value, on) in [
            (None, false),
            (Some(""), false),
            (Some("false"), false),
            (Some("true"), true),
            (Some("ture"), true),
        ] {
            assert_eq!(turns_on(value.map(std::ffi::OsStr::new)), on, "{value:?}");
        }
    }

    #[test]
    fn a_reason_is_reported_once_and_eight_at_most() {
        let mut reported = Vec::new();
        assert!(is_new(&mut reported, "a"));
        assert!(!is_new(&mut reported, "a"));
        let new = (0..20).filter(|n| is_new(&mut reported, &n.to_string()));
        assert_eq!(new.count(), 7);
    }

    /// A later version can write a kind of verdict this one does not know; its line is passed on whole.
    #[test]
    fn recent_keeps_a_line_whose_verdict_is_unknown() {
        let (_t, data) = data();
        record_within(&data, &entry("a"), MAX_LINES, MAX_BYTES).unwrap();
        let mut later = serde_json::to_value(entry("later")).unwrap();
        later["data"]["verdict"]["verdict"] = serde_json::json!("a_later_kind");
        append(&data, format!("{later}\n").as_bytes());
        record_within(&data, &entry("b"), MAX_LINES, MAX_BYTES).unwrap();
        assert_eq!(recent_names(&data, 10), ["b", "later", "a"]);
        let kept = &recent(&data, 10).unwrap()[1];
        assert_eq!(serde_json::to_value(kept).unwrap(), later);
    }

    #[test]
    fn recent_creates_nothing() {
        let (t, data) = data();
        assert!(recent(&data, 5).unwrap().is_empty());
        assert!(!data.exists());
        std::fs::create_dir(t.path().join("data")).unwrap();
        assert!(recent(&data, 5).unwrap().is_empty());
        assert_eq!(std::fs::read_dir(&data).unwrap().count(), 0);
    }

    #[test]
    fn a_journal_others_can_reach_or_a_link_in_it_is_refused() {
        let (t, data) = data();
        record_within(&data, &entry("a"), MAX_LINES, MAX_BYTES).unwrap();
        chmod(&data.join("journal"), 0o750);
        assert!(record_within(&data, &entry("b"), MAX_LINES, MAX_BYTES).is_err());
        assert!(recent(&data, 5).is_err());
        chmod(&data.join("journal"), 0o700);
        assert_eq!(names(&data, "runs.jsonl"), ["a"]);

        let elsewhere = t.path().join("elsewhere");
        std::fs::write(&elsewhere, "").unwrap();
        std::fs::remove_file(data.join("journal/runs.jsonl")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, data.join("journal/runs.jsonl")).unwrap();
        assert!(record_within(&data, &entry("c"), MAX_LINES, MAX_BYTES).is_err());
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"");
    }

    /// Several processes can create the lock file at once, and macOS then answers one of them
    /// "no such file".
    #[test]
    fn writers_that_create_the_journal_at_once_all_record() {
        let entry = entry("a");
        for round in 0..300 {
            let (_t, data) = data();
            let start = std::sync::Barrier::new(8);
            std::thread::scope(|s| {
                for _ in 0..8 {
                    s.spawn(|| {
                        start.wait();
                        let recorded = record_within(&data, &entry, MAX_LINES, MAX_BYTES);
                        assert!(recorded.is_ok(), "round {round}: {recorded:?}");
                    });
                }
            });
            assert_eq!(names(&data, "runs.jsonl").len(), 8, "round {round}");
        }
    }

    #[test]
    fn a_data_directory_others_can_write_gets_no_journal() {
        let (_t, data) = data();
        std::fs::create_dir(&data).unwrap();
        chmod(&data, 0o770);
        assert!(record_within(&data, &entry("a"), MAX_LINES, MAX_BYTES).is_err());
        assert!(!data.join("journal").exists());
    }

    #[test]
    fn a_secure_entry_holds_sizes_and_no_text() {
        let verdict = finished(
            "MARK-out",
            "MARK-errors",
            vec![
                ChangedFile {
                    bytes: None,
                    path: "MARK-path".into(),
                    content: Some("MARK-content".into()),
                    truncated: false,
                },
                ChangedFile {
                    bytes: None,
                    path: "MARK-binary".into(),
                    content: None,
                    truncated: false,
                },
            ],
        );
        let run = RunContext::mint(Entry::Cli, None, false);
        let kept = JournalEntry::ended_without_text(&run, Some(&spec("MARK-argv")), &verdict);
        assert!(!kept.to_line().unwrap().contains("MARK"));
        assert_eq!(
            kept.data.omitted,
            Some(Omitted {
                stdout_bytes: 8,
                stderr_bytes: 11,
                changed_files: 2,
                changed_files_bytes: 12,
            })
        );
        assert_eq!(kept.data.verdict.enforced, Some(ENFORCED));
        assert_eq!(kept.data.verdict.verdict, verdict.verdict);
        assert!(kept.data.argv.is_none());

        let refused = Verdict::refused(
            Refusal::keyed("image", "image MARK is not allowed"),
            None,
            None,
        );
        let kept = JournalEntry::ended_without_text(&run, None, &refused);
        assert!(!kept.to_line().unwrap().contains("MARK"));
        let refusal = kept.data.verdict.refusal.unwrap();
        assert_eq!(refusal.key.as_deref(), Some("image"));
        assert_eq!(refusal.reason, OMITTED_REASON);
        assert_eq!(kept.data.verdict.enforced, None);
    }

    /// Class: a reader that goes from the end and one that goes from the start tell the lines apart in different places.
    #[test]
    fn the_lines_from_the_end_are_those_from_the_start() {
        let sizes = [0, 1, CHUNK - 1, 0, CHUNK, 7, CHUNK + 1, 3 * CHUNK, 2, 0];
        for (last, bound) in [("", CHUNK + 1), ("\n", CHUNK + 1), ("\n", 1)] {
            let lines = sizes.iter().enumerate();
            let lines: Vec<_> = lines
                .map(|(n, size)| char::from(b'a' + n as u8).to_string().repeat(*size))
                .collect();
            let t = tempfile::tempfile().unwrap();
            let text = lines.join("\n") + last;
            t.write_all_at(text.as_bytes(), 0).unwrap();
            let mut read = Lines::of(t, bound as u64).unwrap();
            let mut found = Vec::new();
            while let Some(line) = read.before().unwrap() {
                found.push(String::from_utf8(line.to_vec()).unwrap());
            }
            assert!(read.line.capacity() <= bound, "one past the bound was held");
            let want = text.lines().rev().filter(|line| line.len() <= bound);
            // `lines` gives no empty line after the last newline, and this does not either.
            let want: Vec<_> = want.map(str::to_owned).collect();
            assert!(found == want, "bound {bound}, ends with {last:?}");
        }
        let empty = Lines::of(tempfile::tempfile().unwrap(), 9);
        assert!(empty.unwrap().before().unwrap().is_none());
    }

    /// Class: a line that no reader would take, by the policy of a user who lets a run print more than most do.
    #[test]
    fn a_run_whose_line_no_reader_would_take_is_recorded_without_its_text() {
        let (_t, data) = data();
        let verdict = finished(&"x".repeat(5000), "", Vec::new());
        for (max_line, is_whole) in [(MAX_LINE, true), (5000, false)] {
            let run = RunContext::mint(Entry::Cli, None, false);
            let kept = record_fitting(&data, &run, Some(&spec("sh")), &verdict, None, max_line);
            assert_eq!(kept.unwrap(), is_whole);
            let entry = find(&data, &run.local_name).unwrap().unwrap().data;
            assert_eq!(entry["argv"].is_array(), is_whole);
            assert_eq!(entry["omitted"]["stdoutBytes"] == 5000, !is_whole);
            assert_eq!(entry["verdict"]["verdict"], "ok");
        }
    }

    /// The size of a line when each of `stdout`, `stderr` and the changed files is at the output cap,
    /// filled with one byte value. Plain text costs one byte a byte, a NUL costs six (`\u0000`).
    #[test]
    fn a_line_at_the_output_cap_is_bounded() {
        let bound = Policy::default().output_bytes;
        for cap in [bound.default, bound.max] {
            let cap = usize::try_from(cap).unwrap();
            for (fill, cost) in [("a", 1), ("\0", 6)] {
                let text = fill.repeat(cap);
                let verdict = finished(
                    &text,
                    &text,
                    // A changed file's path counts against the cap with its content.
                    vec![ChangedFile {
                        bytes: None,
                        path: "f".into(),
                        content: Some(fill.repeat(cap - 1)),
                        truncated: true,
                    }],
                );
                let run = RunContext::mint(Entry::Cli, None, false);
                let line = line_bytes(&JournalEntry::ended(&run, Some(&spec("sh")), verdict));
                let texts = (3 * cap - 1) as u64 * cost;
                assert!(line >= texts && line < texts + 2048, "{cap} {cost}: {line}");
                // With the largest spec, which its command or a refusal can repeat.
                assert!(line + (16 << 20) < MAX_LINE, "a reader would pass over it");
            }
        }
    }
}

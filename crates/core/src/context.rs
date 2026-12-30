// SPDX-License-Identifier: Apache-2.0
//! What a run is before it is validated or queued: its `ref:` identifier, its local name and the
//! entrance it came through.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use ref_id::{BuildParts, FolderFacts, NameInput, NameUse, QualifierValue};

use crate::project_name::{Repository, manifest_name, repository};
use crate::spec::RunSpec;
use crate::state::{Entry, Unnamed};

/// What the name in an identifier of type `unknown` starts with when this tool gave it.
pub(crate) const UNNAMED_PREFIX: &str = "explosive-sandbox:";

/// The identity of one run, minted by an entrance as soon as it has read the spec.
#[derive(Debug, Clone)]
pub struct RunContext {
    /// The run's `ref:` identifier: the project read, by this binary, at one moment.
    pub id: String,
    /// The name of the run's stage directory, container and waiting file.
    pub local_name: String,
    /// The entrance the run came through.
    pub entry: Entry,
    /// Why the identifier names no project; `None` when it does.
    pub unnamed: Option<Unnamed>,
    /// Whether no text of the run is kept: its queue entry has no command, and its journal line has sizes in
    /// place of text.
    pub secure: bool,
    /// What the caller says the run is for; `None` too for a run that keeps no text, and for a text that is refused.
    pub description: Option<String>,
    /// The folder that a person let this run use though the policy does not admit it, a canonical path; `None` from [`mint`](Self::mint).
    pub allowed_once: Option<PathBuf>,
    /// When this process started, given by one that takes a signal as a request to end this run and owns no other; `None` from
    /// [`mint`](Self::mint).
    pub owner_start: Option<String>,
    /// What named the project, when the spec had one that can be named.
    named: Option<BuildParts>,
}

impl RunContext {
    /// Names a run of `spec`; `None` is a spec that could not be read. `secure` is whether the entrance asks
    /// that no text of the run be kept; the run is secure when it does or `spec` does. Reads the project's git and
    /// manifest files, so it may block on the disk. Never fails: a project the scheme cannot name gets
    /// the form [`Unnamed`] describes.
    pub fn mint(entry: Entry, spec: Option<&RunSpec>, secure: bool) -> RunContext {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let (parts, unnamed) = match spec {
            None => unnamed_parts(Unnamed::UnreadableSpec),
            Some(spec) => match &spec.project {
                None => unnamed_parts(Unnamed::InlineFiles),
                Some(project) => match project_parts(project) {
                    Some(parts) => (parts, None),
                    None => unnamed_parts(Unnamed::UnnamedProject),
                },
            },
        };
        let named = unnamed.is_none().then(|| parts.clone());
        let when = Timestamp::next();
        let secure = secure || spec.is_some_and(|s| s.secure);
        RunContext {
            id: identify(parts, &when),
            local_name: format!(
                "r{}-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed),
                when.compact()
            ),
            entry,
            unnamed,
            secure,
            description: spec
                .filter(|spec| !secure && spec.check_description().is_ok())
                .and_then(|spec| spec.description.clone()),
            allowed_once: None,
            owner_start: None,
            named,
        }
    }

    /// Whether the project at `path`, the folder of this run's spec, is named as when the run was. A run that was minted without its spec was given no
    /// name to hold it to.
    pub fn is_named_by(&self, path: &Path) -> bool {
        self.unnamed == Some(Unnamed::UnreadableSpec) || project_parts(path) == self.named
    }

    /// The type and the locator of [`id`](RunContext::id): what the run is a reading of.
    pub fn subject(&self) -> (&str, &str) {
        let subject = self.id.split(';').next().unwrap_or_default();
        let subject = subject.strip_prefix("ref:").unwrap_or(subject);
        subject.split_once(':').unwrap_or((subject, ""))
    }

    /// The project's name, and its path inside its repository when it is not the root: the locator of
    /// [`id`](RunContext::id), in the characters the scheme allows a folder (letters, digits, `.`, `_`, `-` and
    /// `/`). `None` for a run [`unnamed`](RunContext::unnamed) says has no name. The project claims it.
    pub fn project(&self) -> Option<&str> {
        if self.unnamed.is_some() {
            return None;
        }
        self.id.strip_prefix("ref:folder:")?.split(';').next()
    }
}

/// Adds this reading's qualifiers to `parts` and builds the identifier.
fn identify(mut parts: BuildParts, when: &Timestamp) -> String {
    let instrument = ref_id::build(&BuildParts {
        r#type: "url".into(),
        locator: concat!(
            "entelekheia.ai/p/explosive-sandbox@",
            env!("CARGO_PKG_VERSION")
        )
        .into(),
        ..Default::default()
    })
    .expect("this package's own name and version are well formed");
    parts.qualifiers.extend([
        ("state".into(), QualifierValue::Plain("none".into())),
        ("by".into(), QualifierValue::Nested(instrument)),
        ("when".into(), QualifierValue::Plain(when.rfc3339())),
    ]);
    ref_id::build(&parts).expect("`name` accepted these parts, and the qualifiers are fixed forms")
}

/// The parts that name the project at `path`: its repository, else its manifest, else `None`.
fn project_parts(path: &Path) -> Option<BuildParts> {
    // The spec is not validated yet: a path it will be refused for is never opened.
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    repository(path)
        .and_then(
            |Repository {
                 origin,
                 name,
                 subpath,
             }| folder(name, Some(origin), subpath),
        )
        .or_else(|| folder(manifest_name(path)?, None, None))
}

fn folder(name: String, origin: Option<String>, subpath: Option<String>) -> Option<BuildParts> {
    let choice = NameUse {
        r#type: "folder".into(),
        version: false,
        subpath: subpath.is_some(),
        origin: origin.is_some(),
    };
    ref_id::name(&NameInput {
        package: None,
        folder: Some(FolderFacts { name, origin }),
        subpath,
        r#use: choice,
    })
    .ok()
    .map(|named| named.parts)
}

/// The parts for a run with no project name: a type no folder has, and a name under this tool's.
fn unnamed_parts(case: Unnamed) -> (BuildParts, Option<Unnamed>) {
    let parts = BuildParts {
        r#type: "unknown".into(),
        locator: format!("{UNNAMED_PREFIX}{}", case.as_str()),
        ..Default::default()
    };
    (parts, Some(case))
}

/// A moment in UTC, to the nanosecond.
#[derive(Debug, Clone, Copy)]
pub struct Timestamp {
    nanos: u64,
}

impl Timestamp {
    /// Now.
    pub fn now() -> Timestamp {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
        Timestamp { nanos }
    }

    /// Now, or one nanosecond past the last one returned in this process: the clock repeats values.
    fn next() -> Timestamp {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let now = Timestamp::now().nanos;
        let after = |last: u64| now.max(last.saturating_add(1));
        let last = LAST
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |l| Some(after(l)))
            .unwrap_or_else(|l| l);
        Timestamp { nanos: after(last) }
    }

    /// `2026-12-10T14:03:11.123456789Z`.
    pub fn rfc3339(&self) -> String {
        let (y, mo, d, h, mi, s, n) = self.fields();
        format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{n:09}Z")
    }

    /// Reads what [`Timestamp::rfc3339`] writes, with a fraction of one to nine digits or none; `None` for
    /// any other form, a date that does not exist, or one outside 1970 to 2554.
    pub fn parse(text: &str) -> Option<Timestamp> {
        let body = text.strip_suffix('Z')?;
        let (seconds, fraction) = body.split_once('.').unwrap_or((body, "0"));
        if !(1..=9).contains(&fraction.len()) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let part = |range: std::ops::Range<usize>| seconds.get(range)?.parse::<u64>().ok();
        let (y, mo, d) = (part(0..4)?, part(5..7)?, part(8..10)?);
        let (h, mi, s) = (part(11..13)?, part(14..16)?, part(17..19)?);
        // The inverse of `fields`: years start on 1 March.
        let year = y.checked_sub(u64::from(mo <= 2))?;
        let day_of_year = (153 * ((mo + 9) % 12) + 2) / 5 + d;
        let days =
            (year * 365 + year / 4 - year / 100 + year / 400 + day_of_year).checked_sub(719_469)?;
        let nanos = (days * 86_400 + h * 3_600 + mi * 60 + s)
            .checked_mul(1_000_000_000)?
            .checked_add(format!("{fraction:0<9}").parse().ok()?)?;
        let read = Timestamp { nanos };
        // A separator, a sign or a field out of its range does not come back as it was.
        (read.rfc3339().get(..19) == Some(seconds)).then_some(read)
    }

    /// Whole milliseconds from `earlier` to this moment; zero when `earlier` is later.
    pub fn millis_since(&self, earlier: &Timestamp) -> u64 {
        self.nanos.saturating_sub(earlier.nanos) / 1_000_000
    }

    /// `20261210T140311123456789Z`: no character a file or a container name refuses.
    fn compact(&self) -> String {
        let (y, mo, d, h, mi, s, n) = self.fields();
        format!("{y:04}{mo:02}{d:02}T{h:02}{mi:02}{s:02}{n:09}Z")
    }

    fn fields(&self) -> (u64, u64, u64, u64, u64, u64, u64) {
        let secs = self.nanos / 1_000_000_000;
        let (days, rest) = (secs / 86_400, secs % 86_400);
        // Days since 1970-01-01 to a Gregorian date, over 400-year eras that start on 1 March.
        let z = days + 719_468;
        let day_of_era = z % 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * day_of_year + 2) / 153;
        let month = if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        };
        (
            year_of_era + z / 146_097 * 400 + u64::from(month <= 2),
            month,
            day_of_year - (153 * shifted + 2) / 5 + 1,
            rest / 3_600,
            rest / 60 % 60,
            rest % 60,
            self.nanos % 1_000_000_000,
        )
    }
}

/// The name of the container, and so of the VM, that a run named `local_name` gets.
pub fn container_name(local_name: &str) -> String {
    format!("es-{local_name}")
}

/// Whether the host that made the run directory or queue waiting file `name` (a run's
/// [`local_name`](RunContext::local_name)) may still run: its pid names a
/// live process. A pid reused since by another process keeps the stage until that process ends too —
/// a stage kept too long is a leak, and one removed under a live run breaks it. Neither the process's
/// start time nor the name's timestamp is compared: both are wall-clock, and a clock stepped back would
/// make a live host look like a reused pid. The form
/// `r<pid>-<nanos hex>-<counter>` is what versions up to 0.1.2 left behind. `None` for any other name:
/// such a directory is never touched.
pub fn owner_alive(name: &str) -> Option<bool> {
    let pid = owner(name)?;
    // SAFETY: signal 0 checks existence and permission only.
    let alive = unsafe { libc::kill(pid, 0) } == 0
        || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    Some(alive)
}

/// Whether `name` has the form of a run's [`local_name`](RunContext::local_name), or the one versions up to
/// 0.1.2 gave. Such a name has no path separator.
pub fn is_local_name(name: &str) -> bool {
    owner(name).is_some()
}

/// The pid in a run's name; `None` when `name` has neither form.
fn owner(name: &str) -> Option<libc::pid_t> {
    // The number parsers below take a sign.
    if name.contains('+') {
        return None;
    }
    let mut parts = name.strip_prefix('r')?.split('-');
    let pid: libc::pid_t = parts.next()?.parse().ok()?;
    let (second, third) = (parts.next()?, parts.next()?);
    let compact_when = |s: &str| {
        s.len() == 25
            && s.bytes().enumerate().all(|(i, b)| match i {
                8 => b == b'T',
                24 => b == b'Z',
                _ => b.is_ascii_digit(),
            })
    };
    let current = second.parse::<u64>().is_ok() && compact_when(third);
    let old = u128::from_str_radix(second, 16).is_ok() && third.parse::<u64>().is_ok();
    if !(current || old) || parts.next().is_some() || pid <= 0 {
        return None;
    }
    Some(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_container_is_named_after_its_run() {
        assert_eq!(container_name("r1-0-x"), "es-r1-0-x");
    }

    fn spec(project: Option<&Path>) -> RunSpec {
        let mut json = serde_json::json!({"argv": ["true"], "files": {"a": "b"}});
        if let Some(p) = project {
            json["project"] = serde_json::json!(p);
        }
        serde_json::from_value(json).unwrap()
    }

    fn mint(project: &Path) -> RunContext {
        RunContext::mint(Entry::Cli, Some(&spec(Some(project))), false)
    }

    fn head(c: &RunContext) -> &str {
        c.id.split_once(";state=none;by=").unwrap().0
    }

    /// Class: what a caller says of its run, kept where it asked that no text be, or in a form that is refused.
    #[test]
    fn a_description_is_kept_only_as_it_is_seen_and_when_text_may_be() {
        let of = |text: &str, secure: bool, entrance_is: bool| {
            let mut one = spec(None);
            (one.description, one.secure) = (Some(text.to_owned()), secure);
            RunContext::mint(Entry::Mcp, Some(&one), entrance_is).description
        };
        assert_eq!(
            of("Runs the tests", false, false).as_deref(),
            Some("Runs the tests")
        );
        for (text, secure, entrance_is) in [
            ("SECRET", true, false),
            ("SECRET", false, true),
            ("a\nCommand: true", false, false),
            ("a\u{202e}b", false, false),
            (" ", false, false),
            (&"a".repeat(121), false, false),
        ] {
            assert_eq!(of(text, secure, entrance_is), None, "{text:?}");
        }
    }

    #[test]
    fn a_run_is_a_reading_of_its_project_by_this_binary() {
        let t = tempfile::tempdir().unwrap();
        let git = t.path().join(".git");
        std::fs::create_dir(&git).unwrap();
        std::fs::write(
            git.join("config"),
            "[remote \"origin\"]\nurl = https://me:s3cret@github.com/acme/handbook.git\n",
        )
        .unwrap();
        std::fs::write(t.path().join("Cargo.toml"), "[package]\nname = \"other\"\n").unwrap();
        let (a, b) = (mint(t.path()), mint(t.path()));
        assert_eq!(
            head(&a),
            "ref:folder:handbook;origin=https://github.com/acme/handbook"
        );
        assert!(!a.id.contains("s3cret"));
        assert_eq!(a.unnamed, None);
        let by = concat!(
            ";by=ref:url:entelekheia.ai/p/explosive-sandbox@",
            env!("CARGO_PKG_VERSION"),
            ";when="
        );
        assert!(a.id.contains(by), "{}", a.id);
        assert_eq!(ref_id::parse(&a.id).unwrap().status, "ok");
        assert!(!ref_id::same_identifier(a.id.as_str(), b.id.as_str()));
    }

    #[test]
    fn without_an_origin_the_manifest_names_the_project_and_nothing_rewrites_a_name() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(mint(t.path()).unnamed, Some(Unnamed::UnnamedProject));
        let manifest = t.path().join("package.json");
        std::fs::write(&manifest, r#"{"name": "my-project"}"#).unwrap();
        assert_eq!(head(&mint(t.path())), "ref:folder:my-project");
        std::fs::write(&manifest, r#"{"name": "@acme/x"}"#).unwrap();
        let scoped = mint(t.path());
        assert_eq!(
            head(&scoped),
            "ref:unknown:explosive-sandbox:unnamed-project"
        );
        assert_eq!(scoped.unnamed, Some(Unnamed::UnnamedProject));
    }

    #[test]
    fn a_run_with_no_project_says_which_case_it_is() {
        let inline = RunContext::mint(Entry::Mcp, Some(&spec(None)), false);
        assert_eq!(head(&inline), "ref:unknown:explosive-sandbox:inline-files");
        assert_eq!(inline.unnamed, Some(Unnamed::InlineFiles));
        let unread = RunContext::mint(Entry::Cli, None, false);
        assert_eq!(
            head(&unread),
            "ref:unknown:explosive-sandbox:unreadable-spec"
        );
        assert_eq!(unread.unnamed, Some(Unnamed::UnreadableSpec));
        for refused in ["relative/path", "/tmp/../tmp"] {
            assert_eq!(
                mint(Path::new(refused)).unnamed,
                Some(Unnamed::UnnamedProject)
            );
        }
    }

    /// Class: a name of the project's choosing that is more than a name where it is written.
    #[test]
    fn a_projects_name_has_only_the_schemes_characters_or_is_no_name() {
        let t = tempfile::tempdir().unwrap();
        let of = |name: &str| {
            let manifest = serde_json::json!({ "name": name }).to_string();
            std::fs::write(t.path().join("package.json"), manifest).unwrap();
            mint(t.path()).project().map(str::to_owned)
        };
        assert_eq!(of("my-project").as_deref(), Some("my-project"));
        for bad in [
            "a=b", "a,b", "a b", "-a", "--rm", "a;b", "a#b", "a\nb", "é", "", "../a", "/a",
        ] {
            assert_eq!(of(bad), None, "{bad:?}");
        }
        assert_eq!(RunContext::mint(Entry::Cli, None, false).project(), None);
    }

    /// Class: a name of the project's choosing that is unbounded once it is written to disk.
    #[test]
    fn a_projects_facts_never_make_an_identifier_past_the_published_bound() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join(".git")).unwrap();
        for n in [900, 1000, 100_000] {
            let long = "a".repeat(n);
            let config = format!("[remote \"origin\"]\nurl = https://h.io/{long}\n");
            std::fs::write(t.path().join(".git/config"), config).unwrap();
            let manifest = format!("{{\"name\": \"{long}\"}}");
            std::fs::write(t.path().join("package.json"), manifest).unwrap();
            let run = mint(t.path());
            assert!(run.id.len() <= crate::state::MAX_ID_BYTES);
            assert_eq!(run.unnamed.is_some(), n > 1024);
        }
    }

    #[test]
    fn a_timestamp_is_read_back_and_another_form_is_not() {
        let nanos = |t: &str| Timestamp::parse(t).map(|t| t.nanos);
        // Every day from 1970 past the last leap rule there is, 2400.
        for day in 0..160_000 {
            let at = Timestamp {
                nanos: (day * 86_400 + 86_399) * 1_000_000_000 + 5,
            };
            assert_eq!(nanos(&at.rfc3339()), Some(at.nanos), "{}", at.rfc3339());
        }
        assert_eq!(nanos("1970-01-01T00:00:01Z"), Some(1_000_000_000));
        assert_eq!(nanos("1970-01-01T00:00:01.5Z"), Some(1_500_000_000));
        for bad in [
            "",
            "Z",
            "yesterday",
            "2026-12-10T14:03:11",
            "2026-12-10T14:03:11.Z",
            "2026-12-10T14:03:11.1234567890Z",
            "2026-12-10T14:03:11.+1Z",
            "2026-12-10T14:03:11+00:00",
            "2026-12-10 14:03:11Z",
            "2026-12-10T14:03:111Z",
            "2026-02-29T00:00:00Z",
            "2026-00-10T00:00:00Z",
            "2026-13-10T00:00:00Z",
            "2026-12-00T00:00:00Z",
            "2026-12-10T24:00:00Z",
            "2026-12-10T14:60:00Z",
            "2026-12-+1T14:03:11Z",
            "0000-01-01T00:00:00Z",
            "1969-12-31T23:59:59Z",
            "9999-12-31T23:59:59Z",
            "é026-12-10T14:03:11Z",
        ] {
            assert_eq!(nanos(bad), None, "{bad}");
        }
        let (a, b) = (Timestamp { nanos: 1 }, Timestamp { nanos: 2_999_999 });
        assert_eq!((b.millis_since(&a), a.millis_since(&b)), (2, 0));
    }

    #[test]
    fn timestamps_are_utc_and_strictly_increasing() {
        for (secs, want) in [
            (0, "1970-01-01T00:00:00.000000007Z"),
            (951_782_400, "2000-02-29T00:00:00.000000007Z"),
            (1_796_911_391, "2026-12-10T14:03:11.000000007Z"),
            (4_107_542_399, "2100-02-28T23:59:59.000000007Z"),
            (4_107_542_400, "2100-03-01T00:00:00.000000007Z"),
        ] {
            let nanos = secs * 1_000_000_000 + 7;
            assert_eq!(Timestamp { nanos }.rfc3339(), want);
            assert_eq!(Timestamp::parse(want).unwrap().nanos, nanos);
        }
        let threads: Vec<Vec<u64>> = std::thread::scope(|s| {
            let take = || (0..1000).map(|_| Timestamp::next().nanos).collect();
            let threads: Vec<_> = (0..4).map(|_| s.spawn(take)).collect();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        for one in &threads {
            assert!(one.is_sorted_by(|a, b| a < b));
        }
        let distinct: std::collections::HashSet<_> = threads.iter().flatten().collect();
        assert_eq!(distinct.len(), 4000);
    }

    #[test]
    fn only_a_run_id_has_an_owner() {
        assert_eq!(
            owner_alive(&RunContext::mint(Entry::Cli, None, false).local_name),
            Some(true)
        );
        // A pid this user may not signal (launchd, root's) is alive all the same: EPERM is not ESRCH.
        assert_eq!(owner_alive("r1-189f3c6a5b7d1e00-0"), Some(true));
        for name in [
            "",
            "r",
            "r12",
            "rx-1-0",
            "r12-zz-0",
            "r12-1-0-extra",
            "r0-1-0",
            "r0-1-20261210T140311123456789Z",
            "r12-1-20261210T140311123456789",
            "r12-1-20261210X140311123456789Z",
            "q12-1-0",
            "r+12-1-0",
            "r12-+1-0",
            "r12-1-+0",
        ] {
            assert_eq!(owner_alive(name), None, "{name}");
            assert!(!is_local_name(name), "{name}");
        }
    }
}

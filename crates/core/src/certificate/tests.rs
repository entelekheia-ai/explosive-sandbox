// SPDX-License-Identifier: Apache-2.0
use serde_json::{Value, json};

use super::*;
use crate::context::RunContext;
use crate::spec::{BackendId, RunSpec};
use crate::state::{Entry, JournalEntry, VERIFICATION_VERSION};
use crate::verdict::*;

const COMMIT: &str = "2d00fbf0c1b2a3948576aabbccddeeff00112233";
const V: &str = "0.3.0";

fn request() -> Request {
    Request {
        about: "Hostile input".into(),
        reading: "No parser crashed".into(),
    }
}

/// The entry of a run with a distinct text in all it can hold, and the answer that its files are the commit's.
fn run(change: impl FnOnce(&mut Value, &mut Verification)) -> (StoredEntry, Verification) {
    let spec: RunSpec = serde_json::from_value(json!({
        "argv": ["MARK-argv"], "project": "/MARK-project", "files": {"MARK-file": "MARK-text"},
        "env": {"MARK-name": "MARK-value"}, "image": "MARK-image", "cwd": "MARK-cwd",
    }))
    .unwrap();
    let context = RunContext::mint(Entry::Mcp, Some(&spec), false);
    let enforced = Enforced {
        memory: Strength::Hard,
        network: NetworkEnforcement::Blocked,
        filesystem: FilesystemEnforcement::Clone,
        pids: Strength::Hard,
        disk: Strength::Soft,
        tree: TreeEnforcement::Contained,
    };
    let outcome = RunOutcome {
        peak_mib: Some(77_001),
        disk_peak_mib: Some(77_002),
        duration_ms: 77_003,
        queued_ms: 77_004,
        stdout: "MARK-stdout".into(),
        stderr: "MARK-stderr".into(),
        cut: Vec::new(),
        changed_files: vec![ChangedFile {
            bytes: None,
            path: "MARK-changed".into(),
            content: Some("MARK-content".into()),
            truncated: false,
        }],
    };
    let seen = Observations {
        exit_code: Some(0),
        ..Default::default()
    };
    let verdict = Verdict::finished(&seen, BackendId::AppleContainer, enforced, outcome);
    let entry = JournalEntry::ended(&context, Some(&spec), verdict);
    let mut entry: StoredEntry =
        serde_json::from_value(serde_json::to_value(&entry).unwrap()).unwrap();
    // What a later version adds to the line.
    entry.data["later"] = json!("MARK-later");
    let mut answer = Verification {
        format_version: VERIFICATION_VERSION,
        run: entry.id.clone(),
        local_name: context.local_name,
        at: "2026-12-26T00:00:00Z".into(),
        by: V.into(),
        offline: false,
        offline_because: None,
        commit: Some(COMMIT.into()),
        own_commit: true,
        result: VerifyResult::Verified,
        refusal: None,
        summary: "verified, except 1 file not checked, MARK-summary".into(),
        reasons: Vec::new(),
        vouched: serde_json::from_value(json!({"npm": {"signed": 117}, "cargo": {"locked": 25}}))
            .unwrap(),
        outside_lockfile: BTreeMap::new(),
        excepted: 0,
        test_files: 0,
    };
    change(&mut entry.data, &mut answer);
    (entry, answer)
}

fn of(change: impl FnOnce(&mut Value, &mut Verification)) -> Result<Declaration, Refusal> {
    let (entry, answer) = run(change);
    Declaration::of(&entry, &answer, &request(), None, V)
}

/// The words of `value`, and the names of its fields.
fn fields(value: &Value) -> Vec<&str> {
    value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect()
}

/// The form is a promise to readers outside: a field more, or one less, is a decision and no accident.
#[test]
fn a_declaration_has_these_fields_and_nothing_else_of_the_run() {
    let least = of(|_, answer| answer.vouched.clear()).unwrap();
    let least = serde_json::to_value(least.with_record(&"ab".repeat(32))).unwrap();
    let always = [
        "about", "by", "commit", "enforced", "reading", "record", "testedAt",
    ];
    assert_eq!(fields(&least), always);
    let (entry, answer) = run(|_, answer| {
        answer.outside_lockfile = BTreeMap::from([("npm".into(), 2)]);
        (answer.excepted, answer.test_files) = (1, 3);
    });
    let most = Declaration::of(&entry, &answer, &request(), Some("packages/a"), V).unwrap();
    let text = serde_json::to_string(&most.with_record(&"ab".repeat(32))).unwrap();
    for mark in ["MARK", "7700", entry.data["localName"].as_str().unwrap()] {
        assert!(!text.contains(mark), "{mark} in {text}");
    }
    let most: Value = serde_json::from_str(&text).unwrap();
    let mut all = always.to_vec();
    all.extend([
        "excepted",
        "outsideLockfile",
        "packages",
        "projectFolder",
        "testFiles",
    ]);
    all.sort_unstable();
    assert_eq!(fields(&most), all);
    assert_eq!(
        most["by"],
        "ref:url:entelekheia.ai/p/explosive-sandbox@0.3.0"
    );
    assert_eq!(most["testFiles"], 3);
    assert_eq!(most["packages"]["cargo"]["locked"], 25);
    assert_eq!(most["enforced"]["filesystem"], "clone");
}

/// Class: a run that did not pass, or whose files are not known to be the commit's.
#[test]
fn only_a_run_that_passed_on_verified_files_has_a_declaration() {
    assert!(of(|_, _| ()).is_ok());
    let refused = |what: &str, change: &dyn Fn(&mut Value, &mut Verification)| {
        let why = of(|data, answer| change(data, answer))
            .expect_err(what)
            .reason;
        assert!(
            why.starts_with("there is no declaration: "),
            "{what}: {why}"
        );
    };
    for kind in [
        "exit_nonzero",
        "timeout",
        "interrupted",
        "refused",
        "later-word",
    ] {
        refused(kind, &|data, _| data["verdict"]["verdict"] = json!(kind));
    }
    refused("another code", &|data, _| {
        data["verdict"]["exitCode"] = json!(1)
    });
    refused("no code", &|data, _| {
        data["verdict"]["exitCode"] = json!(null)
    });
    refused("secure", &|data, _| data["omitted"] = json!({}));
    refused("nothing enforced", &|data, _| {
        data["verdict"]["enforced"] = json!(null)
    });
    for result in [
        VerifyResult::Differs,
        VerifyResult::Unconfirmed,
        VerifyResult::None,
    ] {
        refused("not verified", &|_, answer| answer.result = result);
    }
    refused("another commit", &|_, answer| answer.own_commit = false);
    refused("another run", &|_, answer| answer.run.push('x'));
    refused("no commit", &|_, answer| answer.commit = None);
    refused("no full name", &|_, answer| {
        answer.commit = Some("2d00fbf".into())
    });
}

#[test]
fn a_text_is_bound_and_seen_as_it_is() {
    let check = |about: &str, reading: &str| {
        let one = Request {
            about: about.into(),
            reading: reading.into(),
        };
        one.check().is_ok()
    };
    assert!(check(&"é".repeat(MAX_ABOUT), &"é".repeat(MAX_READING)));
    assert!(check("Entrada hostil — 日本語 \"x\" <b>", "ok"));
    assert!(!check(&"a".repeat(MAX_ABOUT + 1), "ok"));
    assert!(!check("ok", &"a".repeat(MAX_READING + 1)));
    for bad in [
        "",
        " ",
        "a\nb",
        "a\tb",
        "a\u{1b}[2J",
        "a\u{7f}",
        "a\u{85}",
        "a\u{202e}b",
        "a\u{2066}b",
        "a\u{200b}b",
        "a\u{2028}b",
        "a\u{1d173}",
        "a\u{1bca0}",
        "\u{2800}",
        "a\u{feff}",
        "a\u{e0041}",
        "a\u{ad}b",
        "\u{3164}",
    ] {
        assert!(!check(bad, "ok"), "{bad:?}");
        assert!(!check("ok", bad), "{bad:?}");
    }
}

#[test]
fn a_declaration_is_read_as_it_was_written() {
    let one = of(|_, _| ()).unwrap();
    assert_eq!((one.digest(), one.file_name()), (None, None));
    let covered = one.covered();
    let one = one.with_record(&"ab".repeat(32));
    assert_eq!(one.covered(), covered);
    let name = one.file_name().unwrap();
    assert_eq!(
        name,
        format!("{}-2d00fbf0c1b2-abababab.json", one.tested_at)
    );
    let text = serde_json::to_string_pretty(&one).unwrap();
    assert_eq!(Declaration::parse(&text, V).unwrap(), one);
    // An earlier form is read by a later version.
    assert!(Declaration::parse(&text, "0.10.0").is_ok());
    let later = Declaration::parse(&text, "0.2.9").unwrap_err();
    assert!(later.reason.contains("later version"), "{later:?}");
}

/// Class: a name that is there twice. A person reads the first, and a program that keeps the last one would find the file as it was
/// written.
#[test]
fn a_name_that_is_there_twice_at_any_depth_is_no_declaration() {
    let (entry, answer) = run(|_, answer| {
        answer.outside_lockfile = BTreeMap::from([("npm".into(), 5)]);
    });
    let one = Declaration::of(&entry, &answer, &request(), Some("a"), V).unwrap();
    let good = serde_json::to_string(&one.with_record(&"ab".repeat(32))).unwrap();
    assert!(Declaration::parse(&good, V).is_ok());
    let names: Vec<_> = good.match_indices("\":").map(|(end, _)| end).collect();
    assert!(names.len() > 15, "{good}");
    for end in names {
        let start = good[..end].rfind('"').unwrap();
        let name = &good[start + 1..end];
        // The same name again, before it, with a value of the same kind and with another, and as an escape writes it.
        let escaped = format!("\\u{:04x}{}", name.as_bytes()[0], &name[1..]);
        for again in [name, &escaped] {
            for value in ["1", "\"x\"", "{}", "{\"signed\":117}"] {
                let twice = format!("{}\"{again}\":{value},{}", &good[..start], &good[start..]);
                assert!(Declaration::parse(&twice, V).is_err(), "{twice}");
            }
        }
    }
}

/// Class: a file that is another's. Nothing of it is repeated in the refusal.
#[test]
fn what_is_not_in_the_form_is_no_declaration() {
    let good = serde_json::to_value(of(|_, _| ()).unwrap().with_record(&"ab".repeat(32))).unwrap();
    let with = |name: &str, value: Value| {
        let mut one = good.clone();
        one[name] = value;
        one.to_string()
    };
    let mut bad = vec![
        String::new(),
        "MARK".into(),
        "[]".into(),
        "{}".into(),
        with("MARK", json!(1)),
        with("by", json!("MARK 0.3.0")),
        with("by", json!("explosive-sandbox 0.3")),
        with("by", json!("explosive-sandbox +0.3.0")),
        with(
            "by",
            json!("ref:url:entelekheia.ai/p/explosive-sandbox@0.3"),
        ),
        with(
            "by",
            json!("ref:url:entelekheia.ai/p/explosive-sandbox@0.3.0;x=y"),
        ),
        with("by", json!("ref:url:entelekheia.ai/p/other@0.3.0")),
        with("by", json!("ref:pkg:cargo/explosive-sandbox@0.3.0")),
        with("commit", json!("MARK")),
        with("commit", json!(COMMIT.to_uppercase())),
        with("testedAt", json!("2026-12-2\u{661}")),
        with("testedAt", json!("MARK")),
        with("about", json!("MARK\u{202e}")),
        with("reading", json!("MARK\u{1b}[2J")),
        with("projectFolder", json!("MARK\nx")),
        with("packages", json!({"MARK x": {"signed": 1}})),
        with("packages", json!({"npm": {"MARK": 1}})),
        with("outsideLockfile", json!({"MARK": 1})),
        with("enforced", json!({"MARK": 1})),
        with("excepted", json!(-1)),
        good.to_string().replacen('{', "{\"about\":\"MARK\",", 1),
    ];
    for record in [
        "",
        "MARK",
        "sha256:",
        "sha256:../../MARK",
        &format!("sha256:{}", "AB".repeat(32)),
    ] {
        bad.push(with("record", json!(record)));
    }
    for name in fields(&good) {
        let mut one = good.clone();
        one.as_object_mut().unwrap().remove(name);
        if name != "packages" {
            bad.push(one.to_string());
        }
    }
    for text in bad {
        let why = Declaration::parse(&text, V).expect_err(&text).reason;
        assert!(!why.contains("MARK"), "{why}");
    }
    assert!(Declaration::parse(&good.to_string(), V).is_ok());
    // As a build of 0.3.0 wrote it before the release.
    assert!(Declaration::parse(&with("by", json!("explosive-sandbox 0.3.0")), V).is_ok());
}

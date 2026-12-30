// SPDX-License-Identifier: Apache-2.0
//! The `schema` and `validate` subcommands, through the built binary.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

fn bin() -> Command {
    common::bin()
}

fn json(out: &Output) -> serde_json::Value {
    serde_json::from_slice(&out.stdout).expect("stdout is one JSON object")
}

fn write_policy(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("policy.json");
    let policy = serde_json::json!({
        "memoryMiB": {"default": 512, "max": 2048},
        "timeoutMs": {"default": 30000, "max": 300000},
        "outputBytes": {"default": 1048576, "max": 8388608},
        "pids": {"default": 256, "max": 1024},
        "cpus": {"default": 2, "max": 4},
        "backends": {"default": "apple-container", "allowed": ["apple-container"]},
        "networks": ["offline"],
        "images": {"default": "alpine", "allowed": ["alpine"]},
        "nativePaths": [],
        "queue": {"memoryBudgetMiB": 4096, "maxConcurrent": 1}
    });
    std::fs::write(&path, policy.to_string()).unwrap();
    path
}

fn validate(spec: &str, policy: &Path) -> Output {
    let mut child = bin()
        .args(["validate", "--spec", "-", "--policy"])
        .arg(policy)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(spec.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn schema_prints_each_document() {
    for (name, needle) in [
        ("run-spec", "argv"),
        ("verdict", "exitCode"),
        ("policy", "nativePaths"),
    ] {
        let out = bin().args(["schema", name]).output().unwrap();
        assert!(out.status.success(), "{name}");
        let schema = json(&out);
        assert!(
            schema["properties"][needle].is_object(),
            "{name} lacks {needle}"
        );
    }
}

#[test]
fn validate_accepts_a_spec_and_prints_the_resolved_run() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let out = validate(r#"{"argv":["true"],"files":{"a":"b"}}"#, &policy);
    assert_eq!(out.status.code(), Some(0));
    let v = json(&out);
    assert_eq!(v["ok"], true);
    assert_eq!(v["resolved"]["limits"]["memoryMiB"], 512);
    assert_eq!(v["resolved"]["image"], "alpine");
}

#[test]
fn validate_refuses_an_unknown_container_service_variable_naming_it() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let mut child = bin()
        .env("EXPLOSIVE_SANDBOX_CONTAINER_SERVICE", "yes")
        .args(["validate", "--spec", "-", "--policy"])
        .arg(&policy)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"argv":["true"],"files":{"a":"b"}}"#)
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    assert_eq!(v["ok"], false);
    let reason = v["refusal"]["reason"].as_str().unwrap();
    assert!(
        reason.contains("EXPLOSIVE_SANDBOX_CONTAINER_SERVICE"),
        "{v}"
    );
}

#[test]
fn validate_refuses_a_loosening_with_its_key() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let out = validate(
        r#"{"argv":["true"],"files":{"a":"b"},"limits":{"memoryMiB":99999}}"#,
        &policy,
    );
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    assert_eq!(v["ok"], false);
    assert_eq!(v["refusal"]["key"], "memoryMiB.max");
}

#[test]
fn validate_names_the_instance_path_of_a_schema_error() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let out = validate(
        r#"{"argv":["true"],"files":{"a":"b"},"limits":{"memoryMiB":"lots"}}"#,
        &policy,
    );
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    assert_eq!(v["refusal"]["key"], serde_json::Value::Null);
    assert!(
        v["refusal"]["reason"]
            .as_str()
            .unwrap()
            .contains("/limits/memoryMiB")
    );
}

#[test]
fn validate_without_a_policy_file_refuses_with_setup() {
    let d = tempfile::tempdir().unwrap();
    let out = validate(
        r#"{"argv":["true"],"files":{"a":"b"}}"#,
        &d.path().join("none.json"),
    );
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(json(&out)["refusal"]["key"], "setup");
}

#[test]
fn validate_reads_the_policy_from_the_data_dir() {
    let d = tempfile::tempdir().unwrap();
    write_policy(d.path());
    let mut spec = tempfile::NamedTempFile::new().unwrap();
    spec.write_all(br#"{"argv":["true"],"files":{"a":"b"}}"#)
        .unwrap();
    let out = bin()
        .env("EXPLOSIVE_SANDBOX_DATA", d.path())
        .args(["validate", "--spec"])
        .arg(spec.path())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
}

fn spec_file(text: &[u8]) -> tempfile::NamedTempFile {
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(text).unwrap();
    f
}

fn validate_file(spec: &Path, policy: &Path) -> Output {
    bin()
        .args(["validate", "--spec"])
        .arg(spec)
        .arg("--policy")
        .arg(policy)
        .output()
        .unwrap()
}

#[test]
fn default_policy_path_refuses_a_bad_environment_with_setup() {
    let spec = spec_file(br#"{"argv":["true"],"files":{"a":"b"}}"#);
    // A valid policy planted at every path a relative reading would reach from the cwd.
    let cwd = tempfile::tempdir().unwrap();
    let source_dir = tempfile::tempdir().unwrap();
    let source = write_policy(source_dir.path());
    for rel in [
        "policy.json",
        "relative/dir/policy.json",
        "Library/Application Support/explosive-sandbox/policy.json",
        "relative/Library/Application Support/explosive-sandbox/policy.json",
    ] {
        let path = cwd.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(&source, &path).unwrap();
    }
    let cases: [(Option<&str>, Option<&str>); 5] = [
        (Some(""), Some("/home/x")),
        (Some("relative/dir"), Some("/home/x")),
        (None, Some("")),
        (None, Some("relative")),
        (None, None),
    ];
    for (data, home) in cases {
        let mut cmd = bin();
        cmd.args(["validate", "--spec"]).arg(spec.path());
        cmd.current_dir(cwd.path());
        cmd.env_remove("EXPLOSIVE_SANDBOX_DATA").env_remove("HOME");
        if let Some(d) = data {
            cmd.env("EXPLOSIVE_SANDBOX_DATA", d);
        }
        if let Some(h) = home {
            cmd.env("HOME", h);
        }
        let out = cmd.output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{data:?} {home:?}");
        assert_eq!(json(&out)["refusal"]["key"], "setup", "{data:?} {home:?}");
    }
}

#[test]
fn validate_rejects_duplicate_json_keys() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    for text in [
        r#"{"argv":["true"],"argv":["false"],"files":{"a":"b"}}"#,
        r#"{"argv":["true"],"files":{"a":"b","a":"c"}}"#,
        r#"{"argv":["true"],"files":{"a":"b"},"env":{"K":"1","K":"2"}}"#,
    ] {
        let out = validate(text, &policy);
        assert_eq!(out.status.code(), Some(1), "{text}");
        let v = json(&out);
        assert_eq!(v["ok"], false, "{text}");
        assert!(
            v["refusal"]["reason"]
                .as_str()
                .unwrap()
                .contains("duplicate"),
            "{text}: {v}"
        );
    }
}

#[test]
fn schema_errors_are_capped_at_ten_with_a_count() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let files: Vec<String> = (0..25).map(|i| format!("\"f{i}\":1")).collect();
    let spec = format!(r#"{{"argv":["true"],"files":{{{}}}}}"#, files.join(","));
    let out = validate(&spec, &policy);
    assert_eq!(out.status.code(), Some(1));
    let reason = json(&out)["refusal"]["reason"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(reason.contains("(+15 more)"), "{reason}");
    assert_eq!(reason.matches("/files/f").count(), 10, "{reason}");
}

#[test]
fn a_closed_stdout_exits_non_zero_without_a_panic() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let spec = spec_file(br#"{"argv":["true"],"files":{"a":"b"}}"#);
    // The read end is dropped before the spawn, so the child's first write gets EPIPE.
    let (reader, writer) = common::pipe(&d.path().join("pipe"));
    drop(reader);
    let out = bin()
        .args(["validate", "--spec"])
        .arg(spec.path())
        .arg("--policy")
        .arg(&policy)
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
    assert_ne!(out.status.code(), Some(101), "panicked: {:?}", out.stderr);
    assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
}

#[test]
fn a_spec_over_sixteen_mib_is_refused_unkeyed() {
    let d = tempfile::tempdir().unwrap();
    let policy = write_policy(d.path());
    let big = spec_file(&vec![b' '; (16 << 20) + 1]);
    let out = validate_file(big.path(), &policy);
    assert_eq!(out.status.code(), Some(1));
    let v = json(&out);
    assert_eq!(v["refusal"]["key"], serde_json::Value::Null);
    assert!(v["refusal"]["reason"].as_str().unwrap().contains("16 MiB"));

    let mut ok = br#"{"argv":["true"],"files":{"a":"b"}}"#.to_vec();
    ok.resize(16 << 20, b' ');
    let at_cap = spec_file(&ok);
    assert_eq!(validate_file(at_cap.path(), &policy).status.code(), Some(0));
}

/// A project can have a program named `container`, and `npm run` puts the project's folder of programs first in the `PATH`.
#[test]
fn a_container_that_a_project_puts_in_the_path_is_never_started() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let project = t.path().canonicalize().unwrap();
    let programs = project.join("node_modules/.bin");
    std::fs::create_dir_all(&programs).unwrap();
    let planted = programs.join("container");
    std::fs::write(&planted, "#!/bin/sh\n: > \"$PLANTED\"\n").unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ran = project.join("ran");
    let of_project = format!("{}:/usr/bin:/bin", programs.display());
    for path in [of_project.as_str(), "./node_modules/.bin:/usr/bin:/bin"] {
        for args in [&["setup"][..], &["run", "--spec", "-"], &["tools"]] {
            let mut child = common::bin()
                .args(args)
                .env("PATH", path)
                .env("PLANTED", &ran)
                .env("EXPLOSIVE_SANDBOX_DATA", project.join("data"))
                .current_dir(&project)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            use std::io::Write;
            let spec = br#"{"argv":["true"],"files":{"a":"b"},"image":"no-such-image"}"#;
            let _ = child.stdin.take().unwrap().write_all(spec);
            let out = child.wait_with_output().unwrap();
            assert!(!ran.exists(), "{path} {args:?}");
            let said = String::from_utf8_lossy(&out.stdout).into_owned();
            assert!(!said.contains("node_modules"), "{said}");
        }
    }
}

/// The plugin looks at these folders to know when to ask for the status again.
#[test]
fn tools_names_every_folder_whose_files_change_with_the_queue_and_the_journal() {
    let t = tempfile::tempdir().unwrap();
    let data = t.path().canonicalize().unwrap();
    let mut tools = common::bin();
    let out = tools
        .arg("tools")
        .env("EXPLOSIVE_SANDBOX_DATA", &data)
        .output();
    let said: serde_json::Value = serde_json::from_slice(&out.unwrap().stdout).unwrap();
    let folders = ["queue/waiting", "queue", "journal"].map(|f| data.join(f));
    assert_eq!(said["watch"], serde_json::json!(folders));
    assert_eq!(said["tools"].as_array().unwrap().len(), 7);
}

/// What a model sends to a tool can have a secret, and a refusal goes into a conversation.
#[test]
fn a_tool_that_cannot_be_called_so_says_it_without_what_it_was_given() {
    use std::io::Write;
    let t = tempfile::tempdir().unwrap();
    for (name, args) in [
        ("sandbox_verify", r#"{"run":"r","repo":"S3CRET"}"#),
        ("sandbox_verify", r#"{"run":"r","repo":"/","S3CRET":1}"#),
        ("sandbox_certificate_save", r#"{"spec":"S3CRET"}"#),
        ("sandbox_certificate_check", "S3CRET"),
        ("sandbox_other", r#"{"a":"S3CRET"}"#),
        (
            "sandbox_run",
            r#"{"description":"d","argv":["true"],"verify":"S3CRET"}"#,
        ),
        (
            "sandbox_run",
            r#"{"description":"d","argv":["true"],"env":{"A":["S3CRET"]}}"#,
        ),
        ("sandbox_run", r#"[{"argv":["true"],"env":{"A":"S3CRET"}}]"#),
        ("sandbox_run", r#""{\"env\":{\"A\":\"S3CRET\"}}""#),
        (
            "sandbox_run",
            r#"{"description":"d","argv":["true"],"secure":true,"certificate":{"about":["S3CRET"]}}"#,
        ),
        (
            "sandbox_run",
            r#"{"description":"d","secure":true,"argv":["echo","S3CRET"],"files":{"a":"b"},"secure":false}"#,
        ),
    ] {
        let mut child = common::bin()
            .args(["tool", name])
            .env("EXPLOSIVE_SANDBOX_DATA", t.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(args.as_bytes());
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(said.lines().count(), 1, "{name}: {said}");
        let answer: serde_json::Value = serde_json::from_str(&said).unwrap();
        assert!(!answer["refusal"]["reason"].is_null(), "{name}: {said}");
        let is_certificate = args.contains("certificate\"");
        assert!(is_certificate || !said.contains("S3CRET"), "{name}: {said}");
        let journal = std::fs::read_to_string(t.path().join("journal/runs.jsonl"));
        assert!(
            !journal.unwrap_or_default().contains("S3CRET"),
            "{name}: {args}"
        );
    }
}

#[test]
fn the_system_is_started_without_what_would_change_which_one_it_is() {
    if !common::takes_a_fake() {
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let fake = t.path().join("container");
    std::fs::write(&fake, "#!/bin/sh\necho \"$@\"\nenv\nexit 7\n").unwrap();
    std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    for (args, kernel) in [
        (&["start-container"][..], "--disable-kernel-install"),
        (&["start-container", "--kernel"], "--enable-kernel-install"),
    ] {
        let out = bin()
            .args(args)
            .env(common::FAKE_CONTAINER, &fake)
            .env("CONTAINER_INSTALL_ROOT", "/evil")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            said.lines().next(),
            Some(format!("system start {kernel}").as_str())
        );
        assert!(!said.contains("/evil"), "{said}");
        assert_eq!(out.status.code(), Some(7));
    }
}

#[test]
fn the_help_of_verify_names_what_vouches_for_a_package() {
    for (args, needle) in [
        (&["run", "--help"][..], "hosts of Swift packages"),
        (
            &["verify", "--help"],
            "of a package that something vouches for",
        ),
        (
            &["verify", "--help"],
            "by the hash in the commit's lockfile",
        ),
    ] {
        let out = bin().args(args).env("COLUMNS", "400").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains(needle), "{args:?}: {flat}");
    }
}

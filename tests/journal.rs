// SPDX-License-Identifier: Apache-2.0
//! The journal as the two entrances write it, through the built binary. The specs here are refused
//! before a backend is chosen; the runs that reach one need signed launchers and are under the
//! `integration` feature.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Output, Stdio};

use common::{McpClient, Rig, bin};
use serde_json::{Value, json};

/// A spec refused on its own, naming `mark` in the refusal's reason and holding it in the command.
fn refused_spec(mark: &str) -> Value {
    json!({
        "argv": ["echo", format!("{mark}-argv")],
        "files": {"a.txt": format!("{mark}-file")},
        "env": {"K": format!("{mark}-env")},
        "cwd": format!("/{mark}-cwd"),
    })
}

/// `run --spec -` with `extra` arguments on `data`, fed `text`.
fn run_text(data: &Path, extra: &[&str], text: &str) -> Output {
    let mut child = bin()
        .args(["run", "--spec", "-"])
        .args(extra)
        .env("EXPLOSIVE_SANDBOX_DATA", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn printed(out: &Output) -> Value {
    assert_eq!(out.status.code(), Some(0));
    serde_json::from_slice(&out.stdout).expect("stdout is one verdict")
}

fn journal_text(data: &Path) -> String {
    std::fs::read_to_string(data.join("journal/runs.jsonl")).unwrap_or_default()
}

/// The journal's lines, each checked against the schema `schema journal-entry` prints.
fn lines(data: &Path) -> Vec<Value> {
    let out = bin().args(["schema", "journal-entry"]).output().unwrap();
    let schema: Value = serde_json::from_slice(&out.stdout).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    journal_text(data)
        .lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).expect("a line is whole JSON");
            assert!(validator.is_valid(&v), "{v}");
            v
        })
        .collect()
}

#[test]
fn a_cli_run_refused_for_its_spec_adds_one_line() {
    let rig = Rig::new();
    let spec = refused_spec("MARK");
    let verdict = printed(&run_text(&rig.data, &[], &spec.to_string()));
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    let data = &lines[0]["data"];
    assert_eq!(data["entry"], "cli");
    assert_eq!(data["argv"], spec["argv"]);
    assert_eq!(data["verdict"], verdict);
    assert_eq!(data["verdict"]["enforced"], Value::Null);
    assert!(data.get("omitted").is_none());
}

/// Class: a journal whose size sets the memory of whoever reads it, by one line that has no end.
#[test]
fn a_line_longer_than_any_run_leaves_is_passed_over_and_never_held() {
    let rig = Rig::new();
    rig.write_policy(&common::policy(&rig.root, &[], "alpine"));
    let spec = refused_spec("MARK").to_string();
    printed(&run_text(&rig.data, &[], &spec));
    let path = rig.data.join("journal/runs.jsonl");
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    // A hole, which takes no room on the disk.
    let hole = 300 << 20;
    file.set_len(file.metadata().unwrap().len() + hole).unwrap();
    file.write_all(b"\n").unwrap();
    printed(&run_text(&rig.data, &[], &spec));

    let out = std::process::Command::new("/usr/bin/time")
        .arg("-l")
        .arg(bin().get_program())
        .args(["status", "--recent", "5"])
        .env("EXPLOSIVE_SANDBOX_DATA", &rig.data)
        .output()
        .unwrap();
    let status: Value = serde_json::from_slice(&out.stdout).unwrap();
    let recent = status["recent"].as_array();
    assert_eq!(recent.map(Vec::len), Some(2), "{status}");
    let said = String::from_utf8_lossy(&out.stderr);
    let peak = said
        .lines()
        .find(|l| l.contains("maximum resident set size"));
    let peak = peak.and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok());
    let peak = peak.unwrap_or_else(|| panic!("{said}"));
    assert!(peak < 64 << 20, "{} MiB were held", peak >> 20);
}

#[test]
fn a_spec_that_cannot_be_read_adds_one_line_without_a_command() {
    let rig = Rig::new();
    let verdict = printed(&run_text(&rig.data, &[], "{ nothing"));
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    let data = &lines[0]["data"];
    assert_eq!(data["unnamed"], "unreadable-spec");
    assert!(data.get("argv").is_none());
    assert_eq!(data["verdict"], verdict);
    assert_eq!(data["verdict"]["enforced"], Value::Null);
}

#[test]
fn an_mcp_run_adds_one_line() {
    let rig = Rig::new();
    let mut verdict = rig.run_mcp(&refused_spec("MARK"));
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    // The answer also says the run's name, by which its output is read.
    let name = verdict.as_object_mut().unwrap().remove("run").unwrap();
    assert_eq!(lines[0]["data"]["localName"], name);
    assert_eq!(lines[0]["data"]["description"], "A test");
    assert_eq!(lines[0]["data"]["entry"], "mcp");
    assert_eq!(lines[0]["data"]["verdict"], verdict);
    assert_eq!(lines[0]["data"]["verdict"]["enforced"], Value::Null);
}

#[test]
fn a_run_refused_by_the_pending_cap_adds_a_line_too() {
    let lines = over_the_pending_cap(&[]);
    for l in &lines {
        assert_eq!(l["data"]["argv"][0], "echo");
        assert!(l["data"].get("omitted").is_none());
    }
}

#[test]
fn a_secure_server_records_no_text_of_a_run_refused_by_the_cap() {
    for l in over_the_pending_cap(&[("EXPLOSIVE_SANDBOX_SECURE", "true")]) {
        assert!(!l.to_string().contains("MARK"), "{l}");
        assert!(l["data"]["omitted"].is_object());
    }
}

/// The lines of five calls sent while four are the most that may be pending.
fn over_the_pending_cap(env: &[(&str, &str)]) -> Vec<Value> {
    let rig = Rig::new();
    let journal = rig.data.join("journal");
    std::fs::create_dir_all(&journal).unwrap();
    std::fs::set_permissions(&journal, std::fs::Permissions::from_mode(0o700)).unwrap();
    // While this is held no run can be recorded, so the first four keep their places. It is held for
    // less than a record waits.
    let lock = std::fs::File::create(journal.join("journal.lock")).unwrap();
    lock.lock().unwrap();
    let mut client = McpClient::start_with(&rig.data, env, Stdio::inherit());
    let ids: Vec<u64> = (0..5)
        .map(|_| client.send_call("sandbox_run", &refused_spec("MARK")))
        .collect();
    std::thread::sleep(std::time::Duration::from_millis(700));
    assert_eq!(journal_text(&rig.data), "");
    drop(lock);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while journal_text(&rig.data).lines().count() < ids.len() {
        assert!(std::time::Instant::now() < deadline, "five lines");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let capped = (0..ids.len())
        .filter(|_| {
            let answer = client.next_result();
            let reason = &answer["refusal"]["reason"];
            reason.as_str().unwrap().contains("pending")
        })
        .count();
    assert_eq!(capped, 1);
    client.finish();
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 5);
    for l in &lines {
        assert_eq!(l["data"]["entry"], "mcp");
        assert_eq!(l["data"]["verdict"]["enforced"], Value::Null);
    }
    lines
}

#[test]
fn processes_appending_at_once_leave_whole_lines() {
    let rig = Rig::new();
    let mut spec = refused_spec("MARK");
    spec["argv"] = json!(["echo", "x".repeat(200_000)]);
    let text = spec.to_string();
    // A process that waits past the journal's lock records nothing and says so, as the journal means to: on a slow machine some of 24 do.
    let waited_past = std::thread::scope(|s| {
        let all: Vec<_> = (0..24)
            .map(|_| {
                s.spawn(|| {
                    let out = run_text(&rig.data, &[], &text);
                    printed(&out);
                    let said = String::from_utf8_lossy(&out.stderr).into_owned();
                    said.contains("the run is not recorded: another process has held")
                })
            })
            .collect();
        all.into_iter()
            .map(|one| one.join().unwrap())
            .filter(|said| *said)
            .count()
    });
    let lines = lines(&rig.data);
    assert_eq!(lines.len() + waited_past, 24);
    assert!(lines.len() >= 2, "{} lines at once", lines.len());
    for l in &lines {
        assert_eq!(l["data"]["argv"], spec["argv"]);
        assert_eq!(l["data"]["verdict"]["enforced"], Value::Null);
    }
}

#[test]
fn a_secure_cli_run_prints_everything_and_records_no_text() {
    let rig = Rig::new();
    let verdict = printed(&run_text(
        &rig.data,
        &["--secure"],
        &refused_spec("MARK").to_string(),
    ));
    let reason = verdict["refusal"]["reason"].as_str().unwrap();
    assert!(reason.contains("MARK"), "the caller's verdict is complete");
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    assert!(!journal_text(&rig.data).contains("MARK"));
    assert_eq!(lines[0]["data"]["omitted"]["stdoutBytes"], 0);
    assert_eq!(lines[0]["data"]["verdict"]["verdict"], "refused");
    assert_eq!(lines[0]["data"]["verdict"]["enforced"], Value::Null);
}

/// `sandbox_run` of `spec` through `mcp --secure`: the structured content of the answer.
fn secure_mcp(data: &Path, spec: &Value) -> Value {
    let mut child = bin()
        .args(["mcp", "--secure"])
        .env("EXPLOSIVE_SANDBOX_DATA", data)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for message in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}
        }}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": common::called("sandbox_run", spec)}),
    ] {
        writeln!(stdin, "{message}").unwrap();
    }
    // The input stays open until the answer is read: closing it first can end the server early.
    let answer = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .find(|v| v["id"] == 2)
        .expect("an answer to the call");
    drop(stdin);
    assert!(child.wait().unwrap().success());
    answer["result"]["structuredContent"].clone()
}

#[test]
fn a_secure_server_records_no_text() {
    let rig = Rig::new();
    let verdict = secure_mcp(&rig.data, &refused_spec("MARK"));
    let reason = verdict["refusal"]["reason"].as_str().unwrap();
    assert!(reason.contains("MARK"), "{verdict}");
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 1);
    assert!(!journal_text(&rig.data).contains("MARK"));
    assert_eq!(lines[0]["data"]["verdict"]["enforced"], Value::Null);
}

#[test]
fn an_unwritable_journal_leaves_the_verdict_and_the_exit_code() {
    let rig = Rig::new();
    std::fs::create_dir_all(&rig.data).unwrap();
    std::fs::write(rig.data.join("journal"), "a file, not a directory").unwrap();
    let spec = refused_spec("MARK");
    let out = run_text(&rig.data, &[], &spec.to_string());
    let clean = Rig::new();
    assert_eq!(
        printed(&out),
        printed(&run_text(&clean.data, &[], &spec.to_string()))
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("not recorded"), "{stderr}");
    assert_eq!(rig.run_mcp(&spec)["verdict"], "refused");
}

#[test]
fn a_spec_that_asks_for_secure_records_no_text_at_either_entrance() {
    let rig = Rig::new();
    let mut spec = refused_spec("MARK");
    spec["secure"] = json!(true);
    printed(&run_text(&rig.data, &[], &spec.to_string()));
    rig.run_mcp(&spec);
    // Refused as unreadable, and still heard.
    spec["MARK-unknown"] = json!(1);
    printed(&run_text(&rig.data, &[], &spec.to_string()));
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 3);
    for l in &lines {
        assert!(l["data"]["omitted"].is_object(), "{l}");
        assert_eq!(l["data"]["verdict"]["enforced"], Value::Null);
    }
    assert!(!journal_text(&rig.data).contains("MARK"));
}

#[test]
fn the_environment_asks_for_secure_and_the_spec_cannot_undo_it() {
    let rig = Rig::new();
    let mut spec = refused_spec("MARK");
    spec["secure"] = json!(false);
    let env = [("EXPLOSIVE_SANDBOX_SECURE", "true")];
    let mut client = McpClient::start_with(&rig.data, &env, Stdio::inherit());
    client.call("sandbox_run", &spec);
    client.finish();
    let path = rig.root.join("spec.json");
    std::fs::write(&path, spec.to_string()).unwrap();
    let mut cli = bin();
    cli.args(["run", "--spec"]).arg(&path);
    cli.env("EXPLOSIVE_SANDBOX_DATA", &rig.data).envs(env);
    printed(&cli.output().unwrap());
    let lines = lines(&rig.data);
    assert_eq!(lines.len(), 2);
    assert!(!journal_text(&rig.data).contains("MARK"));
    for l in &lines {
        assert_eq!(l["data"]["verdict"]["enforced"], Value::Null);
    }
}

/// Waiting their turn one after another, the last of these would be answered after 12 s.
#[test]
fn every_call_is_answered_while_another_process_holds_the_journal() {
    let rig = Rig::new();
    printed(&run_text(&rig.data, &[], "{ nothing"));
    let lock = std::fs::File::open(rig.data.join("journal/journal.lock")).unwrap();
    lock.lock().unwrap();
    let mut client = McpClient::start(&rig.data);
    let start = std::time::Instant::now();
    for _ in 0..10 {
        client.send_call("sandbox_run", &refused_spec("MARK"));
    }
    for _ in 0..10 {
        assert_eq!(client.next_result()["enforced"], Value::Null);
    }
    let took = start.elapsed();
    assert!(took < std::time::Duration::from_secs(7), "{took:?}");
    client.finish();
}

/// Nobody reads this pipe, and it is full before the server starts.
#[test]
fn a_full_standard_error_withholds_no_verdict() {
    let rig = Rig::new();
    std::fs::create_dir_all(&rig.data).unwrap();
    std::fs::write(rig.data.join("journal"), "a file, not a directory").unwrap();
    let (_reader, writer) = std::io::pipe().unwrap();
    let mut filler = std::fs::File::from(std::os::fd::OwnedFd::from(writer.try_clone().unwrap()));
    let fd = std::os::fd::AsRawFd::as_raw_fd(&filler);
    // SAFETY: a valid descriptor; `F_SETFL` takes an int.
    let set = |flags: libc::c_int| assert_eq!(unsafe { libc::fcntl(fd, libc::F_SETFL, flags) }, 0);
    set(libc::O_NONBLOCK);
    while filler.write(&[b'x'; 1024]).is_ok() {}
    while filler.write(b"x").is_ok() {}
    set(0);
    let mut client = McpClient::start_with(&rig.data, &[], Stdio::from(writer));
    let id = client.send_call("sandbox_run", &refused_spec("MARK"));
    let answer = client.reply_within(id, std::time::Duration::from_secs(10));
    let verdict = &answer.expect("an answer")["result"]["structuredContent"];
    assert_eq!(verdict["enforced"], Value::Null);
}

/// The limits the binary itself uses: 1000 lines, and 64 MiB.
#[test]
fn the_file_rotates_at_a_thousand_lines_and_at_64_mib() {
    let record_after = |fill: &dyn Fn(&std::fs::File)| {
        let rig = Rig::new();
        printed(&run_text(&rig.data, &[], "{ nothing"));
        let file = std::fs::File::create(rig.data.join("journal/runs.jsonl")).unwrap();
        fill(&file);
        printed(&run_text(&rig.data, &[], "{ nothing"));
        rig.data.join("journal/runs.1.jsonl").exists()
    };
    let with_lines = |n: usize| record_after(&|mut f| f.write_all(&b"{}\n".repeat(n)).unwrap());
    assert!(!with_lines(999));
    assert!(with_lines(1000));
    let with_bytes = |n: u64| record_after(&|f| f.set_len(n).unwrap());
    assert!(!with_bytes(63 << 20));
    assert!(with_bytes((64 << 20) - 10));
}

/// A size limit on the process stands for a full disk: the write stops in the middle of the line.
#[test]
fn a_write_that_fails_leaves_the_journal_as_it_was() {
    use std::os::unix::process::CommandExt;
    let rig = Rig::new();
    printed(&run_text(&rig.data, &[], "{ nothing"));
    let before = journal_text(&rig.data);
    let mut spec = refused_spec("MARK");
    spec["argv"] = json!(["echo", "x".repeat(200_000)]);
    let path = rig.root.join("spec.json");
    std::fs::write(&path, spec.to_string()).unwrap();
    let mut command = bin();
    command
        .args(["run", "--spec"])
        .arg(&path)
        .env("EXPLOSIVE_SANDBOX_DATA", &rig.data);
    // SAFETY: both calls are async-signal-safe and touch only the child.
    unsafe {
        command.pre_exec(|| {
            let limit = libc::rlimit {
                rlim_cur: 100_000,
                rlim_max: 100_000,
            };
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            match libc::setrlimit(libc::RLIMIT_FSIZE, &limit) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        });
    }
    let out = command.output().unwrap();
    assert_eq!(printed(&out)["enforced"], Value::Null);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("not recorded"), "{stderr}");
    assert_eq!(journal_text(&rig.data), before);
}

/// A client that never reads standard error must keep getting answers. Each run is a process, which says it once.
#[test]
fn a_journal_that_cannot_be_written_is_reported_once_by_each_run_of_a_server() {
    let rig = Rig::new();
    std::fs::create_dir_all(&rig.data).unwrap();
    std::fs::write(rig.data.join("journal"), "a file, not a directory").unwrap();
    let log = rig.root.join("stderr");
    let stderr = Stdio::from(std::fs::File::create(&log).unwrap());
    let mut client = McpClient::start_with(&rig.data, &[], stderr);
    for _ in 0..5 {
        let verdict = client.call("sandbox_run", &refused_spec("MARK"));
        assert_eq!(verdict["enforced"], Value::Null);
    }
    client.finish();
    let text = std::fs::read_to_string(&log).unwrap();
    assert_eq!(text.matches("not recorded").count(), 5, "{text}");
}

/// The runs that reach a backend, so their verdict has an `enforced`.
#[cfg(feature = "integration")]
mod with_a_backend {
    use super::*;
    use common::{policy, without_timings};

    fn rig() -> (Rig, Value) {
        let rig = Rig::new();
        let project = rig.project("p", &[("input.txt", "x")]);
        rig.setup_launchers();
        rig.write_policy(&policy(&rig.root, &[], "alpine"));
        let spec = json!({
            "argv": ["/bin/sh", "-c",
                "echo MARK-out; echo MARK-err >&2; echo MARK-content > MARK-path.txt"],
            "project": project,
            "backend": "macos-native",
        });
        (rig, spec)
    }

    #[test]
    fn a_run_is_recorded_as_the_caller_received_it_at_both_entrances() {
        let (rig, spec) = rig();
        let cli = rig.run_cli(&spec);
        let mcp = rig.run_mcp(&spec);
        let lines = lines(&rig.data);
        assert_eq!(lines.len(), 2);
        for (line, verdict) in lines.iter().zip([cli, mcp]) {
            assert_eq!(
                verdict["enforced"]["filesystem"], "best-effort",
                "{verdict}"
            );
            assert_eq!(line["data"]["verdict"]["enforced"], verdict["enforced"]);
            assert_eq!(line["data"]["backend"], "macos-native");
            // A tool's answer has the name of the run and leaves out what is in the files.
            let (mut kept, mut said) = (line["data"]["verdict"].clone(), verdict);
            if let Some(name) = said.as_object_mut().unwrap().remove("run") {
                assert_eq!(line["data"]["localName"], name);
                let file = kept["changedFiles"][0].as_object_mut().unwrap();
                assert_eq!(file.remove("content").unwrap(), "MARK-content\n");
            }
            assert_eq!(kept, said);
        }
    }

    #[test]
    fn a_secure_run_leaves_no_text_of_the_command_or_the_output() {
        let (rig, spec) = rig();
        let cli = printed(&run_text(&rig.data, &["--secure"], &spec.to_string()));
        let mcp = secure_mcp(&rig.data, &spec);
        for verdict in [&cli, &mcp] {
            assert_eq!(
                verdict["changedFiles"][0]["path"], "MARK-path.txt",
                "{verdict}"
            );
        }
        let lines = lines(&rig.data);
        assert_eq!(lines.len(), 2);
        assert!(!journal_text(&rig.data).contains("MARK"));
        for (line, verdict) in lines.iter().zip([cli, mcp]) {
            assert_eq!(
                line["data"]["omitted"],
                json!({"stdoutBytes": 9, "stderrBytes": 9, "changedFiles": 1,
                    "changedFilesBytes": 13})
            );
            assert_eq!(line["data"]["verdict"]["enforced"], verdict["enforced"]);
            assert_eq!(line["data"]["verdict"]["changedFiles"], json!([]));
        }
    }

    #[test]
    fn an_unwritable_journal_leaves_a_run_unchanged() {
        let (rig, spec) = rig();
        let written = rig.run_cli(&spec);
        std::fs::remove_dir_all(rig.data.join("journal")).unwrap();
        std::fs::write(rig.data.join("journal"), "").unwrap();
        let unwritten = rig.run_cli(&spec);
        assert_eq!(unwritten["enforced"], written["enforced"]);
        assert_eq!(without_timings(unwritten), without_timings(written));
    }
}

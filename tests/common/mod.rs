// SPDX-License-Identifier: Apache-2.0
//! Shared by the end-to-end tests: a rig with its own data directory, the CLI, and an MCP client that
//! speaks JSON-RPC to the built binary over stdio.
#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// The command under test: Cargo's binary, or the one `EXPLOSIVE_SANDBOX_TEST_BIN` names, which is how the same tests run over
/// the app's executable.
pub fn bin() -> Command {
    let built = env!("CARGO_BIN_EXE_explosive-sandbox").into();
    let mut c = Command::new(std::env::var_os("EXPLOSIVE_SANDBOX_TEST_BIN").unwrap_or(built));
    c.env(MACHINE, roomy_machine());
    c
}

/// Names a file with the machine that the queue sees in place of this one, which only a debug build takes: the memory and what of it is
/// available, in MiB, the kernel's level of pressure, and the processors.
pub const MACHINE: &str = "EXPLOSIVE_SANDBOX_TEST_MACHINE";

/// A machine with room for every run a test starts, so that no test waits for the memory of the one it is on.
fn roomy_machine() -> &'static Path {
    static WRITTEN: OnceLock<PathBuf> = OnceLock::new();
    WRITTEN.get_or_init(|| {
        let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("roomy-machine");
        std::fs::write(&file, "65536 60000 1 16").unwrap();
        file
    })
}

/// Names the program that stands in for `container`, which only a debug build takes: a shipped one looks in two fixed places.
pub const FAKE_CONTAINER: &str = "EXPLOSIVE_SANDBOX_TEST_CONTAINER";

/// How long a debug build looks for the VM of a run, in milliseconds, in the place of five seconds: [`FAKE`] starts none, and a run
/// over it is refused when the wait is over, as it would be after the full one.
pub const NO_VM: (&str, &str) = ("EXPLOSIVE_SANDBOX_TEST_VM_WAIT", "200");

/// Whether the command under test can be given a [`FAKE_CONTAINER`]; the tests that need one are skipped over a shipped build.
pub fn takes_a_fake() -> bool {
    std::env::var_os("EXPLOSIVE_SANDBOX_TEST_BIN").is_none()
}

/// The two ends of a pipe made at `path`, for a test that closes the first and needs it closed everywhere. On macOS a nameless pipe is marked
/// to be closed in other programs only after it is made, and one that another test starts meanwhile keeps its ends open.
#[allow(dead_code)]
pub fn pipe(path: &std::path::Path) -> (std::fs::File, std::fs::File) {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: a valid path that ends in a NUL.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let mut reading = std::fs::OpenOptions::new();
    // Else it would wait for the other end.
    let reader = reading.read(true).custom_flags(libc::O_NONBLOCK);
    let reader = reader.open(path).unwrap();
    let writer = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    (reader, writer)
}

/// One test's world: a canonical temporary root holding the data directory and the projects.
pub struct Rig {
    _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub data: PathBuf,
}

impl Rig {
    pub fn new() -> Rig {
        let tmp = tempfile::tempdir().unwrap();
        // Canonical: the native sandbox matches its exceptions against real paths.
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let data = root.join("data");
        Rig {
            _tmp: tmp,
            root,
            data,
        }
    }

    /// The binary with this rig's data directory in its environment.
    pub fn cmd(&self) -> Command {
        let mut c = bin();
        c.env("EXPLOSIVE_SANDBOX_DATA", &self.data);
        c
    }

    /// A project directory holding `files`.
    pub fn project(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let p = self.root.join(name);
        std::fs::create_dir_all(&p).unwrap();
        for (rel, content) in files {
            std::fs::write(p.join(rel), content).unwrap();
        }
        p
    }

    pub fn write_policy(&self, policy: &Value) {
        std::fs::create_dir_all(&self.data).unwrap();
        std::fs::write(self.data.join("policy.json"), policy.to_string()).unwrap();
    }

    /// Builds the launchers once per test binary, then runs `setup --launchers` on this rig. Returns
    /// the lines `setup` printed; its exit code is not asserted because the container step depends on
    /// the machine.
    pub fn setup_launchers(&self) -> String {
        let out = self
            .cmd()
            .args(["setup", "--launchers"])
            .arg(built_launchers())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(text.contains("signed the launchers"), "setup said: {text}");
        text
    }

    /// `run --spec -` through the CLI: the verdict it printed. Asserts the exit code is 0.
    pub fn run_cli(&self, spec: &Value) -> Value {
        let mut child = self
            .cmd()
            .args(["run", "--spec", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(spec.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0), "a printed verdict exits 0");
        serde_json::from_slice(&out.stdout).expect("stdout is one verdict")
    }

    /// `sandbox_run` through a fresh MCP server on this rig.
    pub fn run_mcp(&self, spec: &Value) -> Value {
        let mut client = McpClient::start(&self.data);
        let verdict = client.call("sandbox_run", spec);
        client.finish();
        verdict
    }
}

/// A call of the tool `name`, with the description that a run of a model has to have, when `arguments` has none.
#[allow(dead_code)]
pub fn called(name: &str, arguments: &Value) -> Value {
    let mut arguments = arguments.clone();
    if name == "sandbox_run" && arguments.is_object() && arguments["description"].is_null() {
        arguments["description"] = json!("A test");
    }
    json!({"name": name, "arguments": arguments})
}

/// A policy allowing both backends, projects under `root`, and the masks given.
pub fn policy(root: &Path, masks: &[&str], image: &str) -> Value {
    json!({
        "memoryMiB": {"default": 256, "max": 512},
        "timeoutMs": {"default": 30000, "max": 120000},
        "outputBytes": {"default": 1048576, "max": 8388608},
        "pids": {"default": 256, "max": 1024},
        "cpus": {"default": 2, "max": 4},
        "backends": {"default": "apple-container", "allowed": ["apple-container", "macos-native"]},
        "networks": ["offline"],
        "images": {"default": image, "allowed": [image]},
        "projectPaths": [root],
        "nativePaths": [root],
        "masks": masks,
        "queue": {"memoryBudgetMiB": 4096, "maxConcurrent": 2}
    })
}

/// Answers the probe, and then takes as long to start a container as `gate` is absent.
pub const FAKE: &str = r#"#!/bin/sh
case "$1 $2" in
"system status") echo "status running" ;;
"image ls") echo alpine:latest ;;
"run -d")
  : > "$ES_FAKE_RIG/up"
  until [ -e "$ES_FAKE_RIG/gate" ] || [ ! -d "$ES_FAKE_RIG" ]; do sleep 0.02; done
  exit 0 ;;
"stop --time")
  [ ! -e "$ES_FAKE_RIG/nostop" ] ;;
esac
"#;

/// Killed when dropped, so a failed test leaves no process behind.
pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < end, "waited 30 s for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn status(rig: &Rig) -> Value {
    let out = rig.cmd().arg("status").output().unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

pub fn left_in(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| d.count())
}

/// A rig whose `container` is [`FAKE`], and whose policy lets `slots` runs in at once, or gives no number.
pub fn fake_rig(slots: Option<u32>) -> Rig {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    let mut policy = policy(&rig.root, &[], "alpine");
    let queue = policy["queue"].as_object_mut().unwrap();
    match slots {
        Some(slots) => queue.insert("maxConcurrent".into(), json!(slots)),
        None => queue.remove("maxConcurrent"),
    };
    rig.write_policy(&policy);
    let set = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap()
    };
    set(&rig.data, 0o700);
    let bin = rig.root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(bin.join("container"), FAKE).unwrap();
    set(&bin.join("container"), 0o755);
    rig
}

/// `run` of `spec` in `rig`, not started.
pub fn run(rig: &Rig, spec: &Value) -> Command {
    let file = rig.root.join(format!("spec-{}.json", left_in(&rig.root)));
    std::fs::write(&file, spec.to_string()).unwrap();
    let mut c = rig.cmd();
    let fake = rig.root.join("bin/container");
    if fake.exists() {
        c.env(FAKE_CONTAINER, fake).env(NO_VM.0, NO_VM.1);
    }
    c.args(["run", "--spec"])
        .arg(file)
        .env("ES_FAKE_RIG", &rig.root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    c
}

pub fn quick() -> Value {
    json!({"argv": ["true"], "files": {"a": "b"}, "limits": {"timeoutMs": 60000}})
}

/// The unsigned launchers, built once per test binary by `scripts/build-launchers.sh`.
pub fn built_launchers() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("launchers");
        let st = Command::new("sh")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/scripts/build-launchers.sh"
            ))
            .arg(&out)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "building the launchers failed");
        out
    })
}

/// Whether Apple `container` runs here with `image` present; a test that needs it is skipped otherwise.
pub fn container_ready(image: &str) -> bool {
    let ok = |args: &[&str]| {
        Command::new("container")
            .args(args)
            .output()
            .is_ok_and(|o| o.status.success())
    };
    ok(&["system", "status"])
        && Command::new("container")
            .args(["image", "ls"])
            .output()
            .is_ok_and(|o| {
                o.status.success()
                    && String::from_utf8_lossy(&o.stdout)
                        .lines()
                        .any(|l| l.split_whitespace().next() == Some(image))
            })
}

/// The fields of a verdict that vary between two runs of one spec: durations, the queue wait and the
/// measured peak.
pub fn without_timings(mut v: Value) -> Value {
    for key in ["durationMs", "queuedMs", "peakMiB"] {
        v[key] = Value::Null;
    }
    v
}

/// A client of `explosive-sandbox mcp`, spoken to over the binary's stdio.
pub struct McpClient {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    next_id: u64,
}

const REPLY_DEADLINE: Duration = Duration::from_secs(120);

impl McpClient {
    /// Spawns the server on `data` and completes the initialize handshake.
    pub fn start(data: &Path) -> McpClient {
        McpClient::start_with(data, &[], Stdio::inherit())
    }

    /// [`McpClient::start`] with more environment and another standard error.
    pub fn start_with(data: &Path, env: &[(&str, &str)], stderr: Stdio) -> McpClient {
        let mut child = bin()
            .arg("mcp")
            .env("EXPLOSIVE_SANDBOX_DATA", data)
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let stdin = child.stdin.take();
        let mut client = McpClient {
            child,
            stdin,
            lines,
            next_id: 1,
        };
        let init = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }),
        );
        assert!(
            init["result"]["capabilities"]["tools"].is_object(),
            "{init}"
        );
        client.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().unwrap();
        writeln!(stdin, "{message}").unwrap();
        stdin.flush().unwrap();
    }

    /// Sends one request without waiting; the id to wait for with [`McpClient::reply_within`].
    pub fn send_request(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }

    /// The response to request `id`, or `None` when none arrived within `limit`. Frames for other
    /// requests that arrive first are dropped.
    pub fn reply_within(&mut self, id: u64, limit: Duration) -> Option<Value> {
        let end = Instant::now() + limit;
        loop {
            let left = end.checked_duration_since(Instant::now())?;
            let line = self.lines.recv_timeout(left).ok()?;
            let v: Value = serde_json::from_str(&line).expect("stdout carries only JSON frames");
            if v["id"] == json!(id) {
                return Some(v);
            }
        }
    }

    /// One request and its response (the one with the same id).
    pub fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.send_request(method, params);
        self.reply_within(id, REPLY_DEADLINE)
            .expect("the server answered within the deadline")
    }

    /// Sends a `tools/call` without waiting; see [`McpClient::send_request`].
    pub fn send_call(&mut self, name: &str, arguments: &Value) -> u64 {
        self.send_request("tools/call", called(name, arguments))
    }

    /// The structured content of the next answer to arrive, whichever call it answers.
    pub fn next_result(&mut self) -> Value {
        let line = self.lines.recv_timeout(REPLY_DEADLINE).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        v["result"]["structuredContent"].clone()
    }

    /// Tells the server the client no longer wants the answer to request `id`.
    pub fn cancel(&mut self, id: u64) {
        self.send(&json!({
            "jsonrpc": "2.0",
            "method": "notifications/cancelled",
            "params": {"requestId": id, "reason": "test"}
        }));
    }

    /// How many threads the server has.
    pub fn threads(&self) -> usize {
        let out = Command::new("/bin/ps")
            .args(["-M", "-p", &self.child.id().to_string()])
            .output()
            .unwrap();
        // One line is the header.
        String::from_utf8_lossy(&out.stdout).lines().count() - 1
    }

    /// Closes the server's input and returns how long it took to exit, or `None` when it was still
    /// running after `limit` (it is killed on drop).
    pub fn close_and_wait(&mut self, limit: Duration) -> Option<Duration> {
        let start = Instant::now();
        drop(self.stdin.take());
        while start.elapsed() < limit {
            if self.child.try_wait().unwrap().is_some() {
                return Some(start.elapsed());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// `tools/call` of `name`; the structured content of its result, asserting it is not a tool error.
    pub fn call(&mut self, name: &str, arguments: &Value) -> Value {
        let reply = self.request("tools/call", called(name, arguments));
        assert!(reply["error"].is_null(), "{reply}");
        assert_ne!(reply["result"]["isError"], json!(true), "{reply}");
        reply["result"]["structuredContent"].clone()
    }

    /// Closes the server's input and waits for it to exit cleanly.
    pub fn finish(mut self) {
        drop(self.stdin.take());
        let status = self.child.wait().unwrap();
        assert!(status.success(), "the server exits 0 when its input closes");
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

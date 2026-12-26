// SPDX-License-Identifier: Apache-2.0
//! One data directory: `setup --adopt-policy-from` copies a policy once from a directory the plugin
//! used to own, and the server the plugin starts shares the CLI's directory. Every run here has a
//! scratch `HOME`, so nothing reaches the user's data. `setup` asks the `container` that is installed, if one
//! is, and changes nothing in it.

use std::ffi::CString;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const DEADLINE: Duration = Duration::from_secs(20);

/// A scratch `HOME`, an empty `PATH` directory and an old data directory to adopt from.
struct World {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl World {
    fn new() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        for dir in ["home", "path", "old"] {
            std::fs::create_dir(root.join(dir)).unwrap();
        }
        World { _tmp: tmp, root }
    }

    /// The default data directory under the scratch `HOME`.
    fn data(&self) -> PathBuf {
        self.root
            .join("home/Library/Application Support/explosive-sandbox")
    }

    fn old(&self) -> PathBuf {
        self.root.join("old")
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_explosive-sandbox"));
        c.env_clear()
            .env("HOME", self.root.join("home"))
            .env("PATH", self.root.join("path"))
            .current_dir(&self.root);
        c
    }

    /// `setup --adopt-policy-from from`: what it printed. The exit code says nothing here, as the
    /// container steps depend on the machine.
    fn adopt(&self, from: &Path) -> String {
        let mut child = self
            .cmd()
            .arg("setup")
            .arg("--adopt-policy-from")
            .arg(from)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        wait(&mut child);
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            text.contains("data directory"),
            "setup said: {text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
        text
    }

    fn policy_text(&self) -> Option<String> {
        std::fs::read_to_string(self.data().join("policy.json")).ok()
    }

    /// Writes `text` as the old directory's `policy.json`, with `mode`.
    fn old_policy(&self, text: &str, mode: u32) {
        let path = self.old().join("policy.json");
        std::fs::write(&path, text).unwrap();
        chmod(&path, mode);
    }

    /// The names in the data directory that hold the word `policy`.
    fn policy_files(&self) -> Vec<String> {
        std::fs::read_dir(self.data())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("policy"))
            .collect()
    }
}

fn wait(child: &mut std::process::Child) {
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > DEADLINE {
            child.kill().unwrap();
            panic!("the binary did not end");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn chmod(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A policy a user edited, in a layout `setup` would not write itself.
fn edited_policy() -> String {
    r#"{ "memoryMiB": {"default": 300, "max": 400},
  "timeoutMs": {"default": 30000, "max": 300000},
  "outputBytes": {"default": 1048576, "max": 8388608},
  "pids": {"default": 256, "max": 1024},
  "cpus": {"default": 2, "max": 4},
  "backends": {"default": "apple-container", "allowed": ["apple-container"]},
  "networks": ["offline"],
  "images": {"default": "alpine", "allowed": ["alpine"]},
  "nativePaths": [],
  "queue": {"memoryBudgetMiB": 4096, "maxConcurrent": 1} }
"#
    .to_owned()
}

/// The source is refused with a failed step holding `why`, and no policy, partial or default, is left.
fn assert_refused(world: &World, from: &Path, why: &str) {
    let out = world.adopt(from);
    let failed = out
        .lines()
        .find(|l| l.starts_with("FAILED: policy not adopted"))
        .unwrap_or_else(|| panic!("no failed adopt step: {out}"));
    assert!(failed.contains(why), "{failed} lacks {why:?}");
    assert!(!out.contains("wrote the default policy"), "{out}");
    assert_eq!(world.policy_files(), Vec::<String>::new(), "{out}");
}

#[test]
fn a_private_policy_is_copied_once_byte_for_byte_with_mode_0600() {
    let world = World::new();
    world.old_policy(&edited_policy(), 0o644);
    let out = world.adopt(&world.old());
    assert!(out.contains("ok: adopted the policy"), "{out}");
    assert_eq!(world.policy_text(), Some(edited_policy()));
    let mode = std::fs::metadata(world.data().join("policy.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(world.policy_files(), ["policy.json"]);
}

#[test]
fn an_existing_policy_wins_and_a_different_source_is_named() {
    let world = World::new();
    world.old_policy(&edited_policy(), 0o600);
    world.adopt(&world.old());
    std::fs::write(world.data().join("policy.json"), "mine").unwrap();
    // The second would be refused as a source, and is no failure when nothing is copied.
    for (text, mode) in [(edited_policy(), 0o600), ("not a policy".to_owned(), 0o666)] {
        world.old_policy(&text, mode);
        let out = world.adopt(&world.old());
        assert!(out.contains("ok: policy"), "{out}");
        assert!(out.contains("kept as it is"), "{out}");
        assert!(out.contains("NOT in use"), "{out}");
        assert_eq!(world.policy_text().as_deref(), Some("mine"));
    }
}

#[test]
fn a_policy_already_adopted_is_not_reported_again() {
    let world = World::new();
    world.old_policy(&edited_policy(), 0o600);
    world.adopt(&world.old());
    let out = world.adopt(&world.old());
    assert!(out.contains("kept as it is"), "{out}");
    assert!(!out.contains("NOT in use"), "{out}");
}

#[test]
fn a_missing_directory_or_file_is_no_failure() {
    for from in ["old", "no-such-directory"] {
        let world = World::new();
        let out = world.adopt(&world.root.join(from));
        assert!(out.contains("wrote the default policy"), "{from}: {out}");
        assert!(out.contains("there is no policy in"), "{from}: {out}");
    }
}

#[test]
fn a_relative_source_is_refused() {
    let world = World::new();
    world.old_policy(&edited_policy(), 0o600);
    assert_refused(&world, Path::new("old"), "absolute");
}

#[test]
fn a_link_in_place_of_the_source_is_refused() {
    let world = World::new();
    let real = world.root.join("elsewhere.json");
    std::fs::write(&real, edited_policy()).unwrap();
    std::os::unix::fs::symlink(&real, world.old().join("policy.json")).unwrap();
    assert_refused(&world, &world.old(), "following a link");
}

#[test]
fn a_fifo_source_is_refused_without_waiting_for_a_writer() {
    let world = World::new();
    let path = CString::new(world.old().join("policy.json").to_str().unwrap()).unwrap();
    // SAFETY: a valid C string.
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    assert_refused(&world, &world.old(), "regular file");
}

#[test]
fn a_directory_in_place_of_the_source_is_refused() {
    let world = World::new();
    std::fs::create_dir(world.old().join("policy.json")).unwrap();
    assert_refused(&world, &world.old(), "regular file");
}

#[test]
fn a_source_writable_by_group_or_others_is_refused() {
    for mode in [0o620, 0o602] {
        let world = World::new();
        world.old_policy(&edited_policy(), mode);
        assert_refused(&world, &world.old(), "writable by group or others");
    }
}

#[test]
fn an_oversized_source_is_refused() {
    let world = World::new();
    let padded = format!("{}{}", edited_policy(), " ".repeat(1 << 20));
    world.old_policy(&padded, 0o600);
    assert_refused(&world, &world.old(), "larger than");
}

#[test]
fn a_source_that_is_not_a_policy_is_refused() {
    let inconsistent = edited_policy().replace(r#""allowed": ["alpine"]"#, r#""allowed": []"#);
    for text in ["not json", "{}", inconsistent.as_str()] {
        let world = World::new();
        world.old_policy(text, 0o600);
        assert_refused(&world, &world.old(), "not a valid policy");
    }
}

fn plugin_file(name: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(name)).unwrap()
}

/// `sandbox_run` of `spec` on a server started with the arguments and environment `plugin.json`
/// gives it, the host's substitutions made: `${CLAUDE_PLUGIN_DATA}` is a directory of the plugin's
/// own, and a `${user_config.x}` is `settings`' value or else the option's default. `user` is what the
/// user's own environment holds, under the plugin's.
fn plugin_server_run(
    world: &World,
    user: &[(&str, &str)],
    settings: &[(&str, &str)],
    spec: &Value,
) {
    let plugin: Value = serde_json::from_str(&plugin_file(".claude-plugin/plugin.json")).unwrap();
    let server = &plugin["mcpServers"]["explosive-sandbox"];
    let substitute = |v: &str| -> String {
        if v == "${CLAUDE_PLUGIN_DATA}" {
            return world.root.join("plugin-data").display().to_string();
        }
        if let Some(key) = v
            .strip_prefix("${user_config.")
            .and_then(|v| v.strip_suffix('}'))
        {
            let chosen = settings.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
            return chosen
                .unwrap_or_else(|| {
                    plugin["userConfig"][key]["default"]
                        .as_str()
                        .expect("an option has a default")
                })
                .to_owned();
        }
        assert!(!v.contains("${"), "a substitution this test ignores: {v}");
        v.to_owned()
    };
    let mut cmd = world.cmd();
    cmd.envs(user.iter().copied());
    for arg in server["args"].as_array().unwrap() {
        cmd.arg(substitute(arg.as_str().unwrap()));
    }
    for (key, value) in server["env"].as_object().unwrap() {
        cmd.env(key, substitute(value.as_str().unwrap()));
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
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
    let mut stdin = child.stdin.take().unwrap();
    for message in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
            "params": {"name": "sandbox_run", "arguments": spec}}),
    ] {
        writeln!(stdin, "{message}").unwrap();
    }
    loop {
        let line = lines.recv_timeout(DEADLINE).expect("the server answers");
        let reply: Value = serde_json::from_str(&line).unwrap();
        if reply["id"] == 2 {
            assert!(reply["result"].is_object(), "{reply}");
            break;
        }
    }
    drop(stdin);
    wait(&mut child);
}

/// A spec the policy refuses before any backend, so no `container` is asked for.
fn refused_spec() -> Value {
    json!({"argv": ["echo", "MARK"], "files": {"a": "b"}, "limits": {"memoryMiB": 999999}})
}

fn journal(data: &Path) -> Vec<Value> {
    std::fs::read_to_string(data.join("journal/runs.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Writes `edited_policy` straight into the data directory.
fn place_policy(world: &World) {
    std::fs::create_dir_all(world.data()).unwrap();
    std::fs::write(world.data().join("policy.json"), edited_policy()).unwrap();
}

#[test]
fn the_plugins_server_and_the_cli_with_no_flag_use_one_directory() {
    let world = World::new();
    place_policy(&world);

    plugin_server_run(&world, &[], &[], &refused_spec());
    let mut child = world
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
        .write_all(refused_spec().to_string().as_bytes())
        .unwrap();
    wait(&mut child);

    let lines = journal(&world.data());
    let entries: Vec<&str> = lines
        .iter()
        .map(|l| l["data"]["entry"].as_str().unwrap())
        .collect();
    assert_eq!(entries, ["mcp", "cli"]);
    // Both read the one policy: the refusal is its limit, not a missing file.
    for l in &lines {
        assert_eq!(l["data"]["verdict"]["refusal"]["key"], "memoryMiB.max");
    }
}

#[test]
fn the_plugins_secure_setting_is_off_by_default_and_keeps_text_out_when_on() {
    for (settings, secure) in [(&[][..], false), (&[("secure", "true")][..], true)] {
        let world = World::new();
        place_policy(&world);
        plugin_server_run(&world, &[], settings, &refused_spec());
        // Wherever the server wrote, so this test is about the setting and not the directory.
        let mut lines = journal(&world.data());
        lines.extend(journal(&world.root.join("plugin-data")));
        assert_eq!(lines.len(), 1);
        assert_eq!(
            !lines[0].to_string().contains("MARK"),
            secure,
            "{settings:?}: {}",
            lines[0]
        );
    }
}

/// The client lays the plugin's variables over the user's, so the setting's default must not undo them.
#[test]
fn the_plugins_default_does_not_turn_off_the_users_variable() {
    let plugin: Value = serde_json::from_str(&plugin_file(".claude-plugin/plugin.json")).unwrap();
    let env = &plugin["mcpServers"]["explosive-sandbox"]["env"];
    assert!(env.get("EXPLOSIVE_SANDBOX_SECURE").is_none(), "{env}");
    let world = World::new();
    place_policy(&world);
    let user = [("EXPLOSIVE_SANDBOX_SECURE", "true")];
    plugin_server_run(&world, &user, &[], &refused_spec());
    let lines = journal(&world.data());
    assert_eq!(lines.len(), 1);
    assert!(!lines[0].to_string().contains("MARK"), "{}", lines[0]);
}

#[test]
fn the_setup_command_is_allowed_to_run_exactly_what_it_asks_for() {
    let command = plugin_file("commands/setup.md");
    let allowed = command
        .lines()
        .find_map(|l| l.strip_prefix("allowed-tools: Bash("))
        .and_then(|l| l.strip_suffix(')'))
        .unwrap();
    let run = command
        .split("```bash\n")
        .nth(1)
        .and_then(|rest| rest.split("\n```").next())
        .unwrap();
    assert_eq!(allowed, run);
    assert!(
        allowed.ends_with(r#"setup --adopt-policy-from "${CLAUDE_PLUGIN_DATA}""#),
        "{allowed}"
    );
}

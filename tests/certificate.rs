// SPDX-License-Identifier: Apache-2.0
//! Declarations asked for through the built binary, on the command line and over MCP. What needs a run that passes needs
//! signed native launchers, and is behind the `integration` feature; no test asks a registry.

mod common;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use common::{McpClient, Rig, policy};
use serde_json::{Value, json};

const ABOUT: &str = "the tests of the parser";
const READING: &str = "they passed; nothing else was looked at";

/// A rig whose policy asks no registry, over a cache of npm's that has nothing.
struct World {
    rig: Rig,
}

impl World {
    /// Without launchers: what is refused before a run needs none.
    fn plain() -> World {
        let rig = Rig::new();
        let mut builder = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&rig.data).unwrap();
        let world = World { rig };
        world.admit(&world.rig.root);
        world
    }

    #[cfg(feature = "integration")]
    fn native() -> World {
        let rig = Rig::new();
        rig.setup_launchers();
        let world = World { rig };
        world.admit(&world.rig.root);
        world
    }

    /// Writes the policy that admits projects under `root` alone.
    fn admit(&self, root: &Path) {
        let mut policy = policy(root, &[], "alpine");
        policy["verifyNetwork"] = json!("never");
        self.rig.write_policy(&policy);
    }

    fn cache(&self) -> String {
        self.rig.root.join("npm-cache").to_str().unwrap().to_owned()
    }

    fn cmd(&self) -> Command {
        let mut cmd = self.rig.cmd();
        cmd.env("npm_config_cache", self.cache());
        cmd
    }

    fn mcp_with(&self, env: &[(&str, &str)]) -> McpClient {
        let cache = self.cache();
        let mut all = vec![("npm_config_cache", cache.as_str())];
        all.extend_from_slice(env);
        McpClient::start_with(&self.rig.data, &all, Stdio::inherit())
    }

    /// The answer of the tool `name` as the plugin asks for it once a person let the certificate be written in `place`.
    #[cfg(feature = "integration")]
    fn approved(&self, name: &str, arguments: &Value, place: &Path) -> Value {
        use std::io::Write;
        let mut cmd = self.cmd();
        cmd.args(["tool", name, "--certificate-approved"])
            .arg(place);
        let mut child = { cmd.stdin(Stdio::piped()).stdout(Stdio::piped()) }
            .spawn()
            .unwrap();
        let arguments = common::called(name, arguments)["arguments"].to_string();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(arguments.as_bytes()).unwrap();
        drop(stdin);
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8(out.stdout).unwrap();
        serde_json::from_str(said.lines().last().unwrap()).unwrap()
    }

    fn mcp(&self) -> McpClient {
        self.mcp_with(&[])
    }

    /// A repository with one commit of `files`.
    fn repo(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let project = self.rig.root.join(name);
        std::fs::create_dir_all(&project).unwrap();
        for (path, content) in files {
            let path = project.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        git(&project, &["init", "-q", "-b", "main"]);
        commit(&project);
        project
    }

    /// The exit code and the lines of the command, each a JSON value.
    fn lines(&self, mut cmd: Command) -> (i32, Vec<Value>) {
        let out = cmd.output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let lines = text.lines().map(|l| serde_json::from_str(l).unwrap());
        (out.status.code().unwrap(), lines.collect())
    }

    /// `run` of `spec` with `more` arguments.
    fn run(&self, spec: &Value, more: &[&str]) -> (i32, Vec<Value>) {
        let file = self.rig.root.join("spec.json");
        std::fs::write(&file, spec.to_string()).unwrap();
        let mut cmd = self.cmd();
        cmd.args(["run", "--spec"]).arg(&file).args(more);
        self.lines(cmd)
    }

    fn run_certified(&self, spec: &Value) -> (i32, Vec<Value>) {
        self.run(spec, &["--certificate", ABOUT, "--reading", READING])
    }

    /// The lines of the journal.
    fn journal(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.rig.data.join("journal/runs.jsonl")).unwrap();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn check(&self, file: &Path, repo: &Path) -> (i32, Value) {
        let mut cmd = self.cmd();
        cmd.args(["certificate", "check"])
            .arg(file)
            .arg("--repo")
            .arg(repo);
        let (code, mut lines) = self.lines(cmd);
        assert_eq!(lines.len(), 1, "{lines:?}");
        (code, lines.remove(0))
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=x", "-c", "user.email=x@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        // No maintenance in the background, which would write in .git while a look at the project lists it.
        .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
}

fn commit(dir: &Path) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "--allow-empty", "-m", "x"]);
}

fn status(repo: &Path) -> String {
    git(repo, &["status", "--porcelain", "-uall"])
}

fn spec(project: &Path, script: &str) -> Value {
    json!({"argv": ["/bin/sh", "-c", script], "project": project, "backend": "macos-native"})
}

/// Why there is no declaration, by the answer `of`, which has to say that there is none.
fn none(of: &Value) -> String {
    assert_eq!(of["certificate"].get("file"), None, "{of}");
    of["certificate"]["none"]
        .as_str()
        .unwrap_or_else(|| panic!("no reason: {of}"))
        .to_owned()
}

/// The file the answer `of` names.
#[cfg(feature = "integration")]
fn file(of: &Value) -> PathBuf {
    let path = of["certificate"]["file"].as_str();
    PathBuf::from(path.unwrap_or_else(|| panic!("no file: {of}")))
}

#[cfg(feature = "integration")]
fn name_of(path: &Path) -> String {
    path.file_name().unwrap().to_str().unwrap().to_owned()
}

fn fifo(path: &Path) {
    let made = Command::new("mkfifo").arg(path).status().unwrap();
    assert!(made.success());
}

#[test]
fn a_run_that_could_leave_no_declaration_is_refused_before_it_starts() {
    let w = World::plain();
    let project = w.repo("p", &[("a", "1")]);
    let empty = w.rig.root.join("empty");
    std::fs::create_dir(&empty).unwrap();
    git(&empty, &["init", "-q"]);
    let plain = spec(&project, "true");
    let mut secure = plain.clone();
    secure["secure"] = json!(true);
    let long = "x".repeat(201);
    let flags = |about: &'static str| {
        vec![
            "--certificate".to_owned(),
            about.to_owned(),
            "--reading".to_owned(),
            READING.to_owned(),
        ]
    };
    let cases: Vec<(&str, Value, Vec<String>, &str, &str)> = vec![
        ("a secure spec", secure, flags(ABOUT), "", "secure"),
        (
            "--secure",
            plain.clone(),
            [flags(ABOUT), vec!["--secure".to_owned()]].concat(),
            "",
            "secure",
        ),
        (
            "the variable",
            plain.clone(),
            flags(ABOUT),
            "EXPLOSIVE_SANDBOX_SECURE",
            "secure",
        ),
        (
            "the plugin",
            plain.clone(),
            flags(ABOUT),
            "EXPLOSIVE_SANDBOX_PLUGIN_SECURE",
            "secure",
        ),
        (
            "no commit",
            spec(&empty, "true"),
            flags(ABOUT),
            "",
            "commit",
        ),
        ("a blank about", plain.clone(), flags(" "), "", "`about`"),
        (
            "a long about",
            plain.clone(),
            vec![
                "--certificate".to_owned(),
                long,
                "--reading".to_owned(),
                READING.to_owned(),
            ],
            "",
            "200",
        ),
        (
            "a reading of two lines",
            plain.clone(),
            vec![
                "--certificate".to_owned(),
                ABOUT.to_owned(),
                "--reading".to_owned(),
                "a\nb".to_owned(),
            ],
            "",
            "`reading`",
        ),
    ];
    for (what, spec, args, env, why) in cases {
        let file = w.rig.root.join("spec.json");
        std::fs::write(&file, spec.to_string()).unwrap();
        let mut cmd = w.cmd();
        cmd.args(["run", "--spec"]).arg(&file).args(&args);
        if !env.is_empty() {
            cmd.env(env, "1");
        }
        let (code, lines) = w.lines(cmd);
        assert_eq!(code, 4, "{what}: {lines:?}");
        assert_eq!(lines.len(), 2, "{what}: {lines:?}");
        assert_eq!(lines[0]["verdict"], "refused", "{what}");
        assert!(none(&lines[1]).contains(why), "{what}: {}", lines[1]);
        let line = w.journal().pop().unwrap();
        assert_eq!(line["data"]["verdict"]["verdict"], "refused", "{what}");
        if why == "secure" {
            assert!(!line["data"]["omitted"].is_null(), "{what}: {line}");
            assert!(!line.to_string().contains("/bin/sh"), "{what}: {line}");
        }
    }
    assert_eq!(status(&project), "");

    // The file goes to the repository's root, which the policy has to admit, though it admits the folder.
    let folder = w.repo("outer", &[("in/a", "1")]).join("in");
    w.admit(&folder);
    let (code, lines) = w.run_certified(&spec(&folder, "true"));
    assert_eq!(code, 4, "{lines:?}");
    assert!(none(&lines[1]).contains("projectPaths"), "{lines:?}");

    // Over MCP, where the variable is the server's.
    w.admit(&w.rig.root);
    let mut client = w.mcp_with(&[("EXPLOSIVE_SANDBOX_SECURE", "1")]);
    let mut asked = plain.clone();
    asked["certificate"] = json!({"about": ABOUT, "reading": READING});
    let answer = client.call("sandbox_run", &asked);
    assert_eq!(answer["verdict"], "refused", "{answer}");
    assert!(none(&answer).contains("secure"), "{answer}");
    let line = w.journal().pop().unwrap();
    assert!(!line["data"]["omitted"].is_null(), "{line}");
    client.finish();
}

#[test]
fn a_link_a_file_or_a_pipe_where_the_declarations_go_refuses_the_run() {
    let w = World::plain();
    for place in [".explosive-sandbox", ".explosive-sandbox/journal"] {
        for kind in ["link", "file", "pipe"] {
            let name = format!("p-{kind}-{}", place.len());
            let project = w.repo(&name, &[("a", "1")]);
            let target = w.rig.root.join(format!("{name}-target"));
            std::fs::create_dir(&target).unwrap();
            let at = project.join(place);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            match kind {
                "link" => std::os::unix::fs::symlink(&target, &at).unwrap(),
                "file" => std::fs::write(&at, "x").unwrap(),
                _ => fifo(&at),
            }
            let (code, lines) = w.run_certified(&spec(&project, "true"));
            assert_eq!(code, 4, "{name}: {lines:?}");
            assert_eq!(lines[0]["verdict"], "refused", "{name}");
            assert!(
                none(&lines[1]).contains("not a folder"),
                "{name}: {lines:?}"
            );
            assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0, "{name}");
        }
    }
}

#[test]
fn the_texts_go_together_and_nothing_else_is_taken_with_them() {
    let w = World::plain();
    let project = w.repo("p", &[("a", "1")]);
    let spec = spec(&project, "true");
    for alone in [["--certificate", ABOUT], ["--reading", READING]] {
        let (code, lines) = w.run(&spec, &alone);
        assert_eq!((code, lines.len()), (2, 0), "{alone:?}");
    }
    let (code, _) = w.run(&spec, &["--offline"]);
    assert_eq!(code, 2);
    let (code, lines) = w.run(
        &spec,
        &[
            "--certificate",
            ABOUT,
            "--reading",
            READING,
            "--offline",
            "--secure",
        ],
    );
    assert_eq!((code, lines.len()), (4, 2), "{lines:?}");

    let mut client = w.mcp();
    for wrong in [
        json!({"about": ABOUT, "reading": READING, "verifyApproved": true}),
        json!({"about": ABOUT}),
        json!(true),
    ] {
        let mut asked = spec.clone();
        asked["certificate"] = wrong.clone();
        let reply = client.request(
            "tools/call",
            json!({"name": "sandbox_run", "arguments": asked}),
        );
        let refused = !reply["error"].is_null() || reply["result"]["isError"] == true;
        assert!(refused, "{wrong}: {reply}");
    }
    let mut asked = spec.clone();
    asked["certificate"] = json!({"about": ABOUT, "reading": READING});
    let reply = client.request(
        "tools/call",
        json!({"name": "sandbox_validate", "arguments": asked}),
    );
    let refused = !reply["error"].is_null() || reply["result"]["isError"] == true;
    assert!(refused, "{reply}");
    client.finish();
}

#[test]
fn the_tools_open_only_what_the_policy_admits_and_do_not_say_what_is_there() {
    let w = World::plain();
    let inside = w.repo("admitted/p", &[("a", "1")]);
    let outside = w.repo("outside", &[("a", "1")]);
    w.admit(&w.rig.root.join("admitted"));
    let link = w.rig.root.join("admitted/link");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let mut client = w.mcp();
    let calls = |repo: &Path| {
        [
            ("sandbox_verify", json!({"run": "r", "repo": repo})),
            (
                "sandbox_certificate_save",
                json!({"run": "r", "repo": repo, "about": ABOUT, "reading": READING}),
            ),
            (
                "sandbox_certificate_check",
                json!({"file": "f.json", "repo": repo}),
            ),
        ]
    };
    let mut said = Vec::new();
    for repo in [
        outside.clone(),
        w.rig.root.join("no-such-folder"),
        link,
        PathBuf::from("."),
    ] {
        for (tool, arguments) in calls(&repo) {
            let answer = client.call(tool, &arguments);
            assert_eq!(answer["ok"], false, "{tool} {}: {answer}", repo.display());
            assert_eq!(answer["refusal"]["key"], "projectPaths", "{answer}");
            said.push(answer["refusal"]["reason"].clone());
        }
    }
    said.dedup();
    assert_eq!(said.len(), 1, "{said:?}");
    for (tool, arguments) in calls(&inside) {
        let answer = client.call(tool, &arguments);
        assert_ne!(answer["refusal"]["key"], "projectPaths", "{tool}: {answer}");
    }
    client.finish();
}

/// A declaration written by hand, about the commit of `repo`.
fn by_hand(repo: &Path) -> Value {
    json!({
        "commit": git(repo, &["rev-parse", "HEAD"]),
        "testedAt": "2026-01-02",
        "about": ABOUT,
        "reading": READING,
        "enforced": {"memory": "hard", "network": "blocked", "filesystem": "clone", "pids": "hard",
            "disk": "soft", "tree": "contained"},
        "by": format!("explosive-sandbox {}", env!("CARGO_PKG_VERSION")),
        "record": format!("sha256:{}", "0".repeat(64)),
    })
}

#[test]
fn a_declaration_written_by_hand_is_not_answered_as_good() {
    let w = World::plain();
    let project = w.repo("p", &[("a", "1")]);
    let file = w.rig.root.join("hand.json");
    std::fs::write(&file, by_hand(&project).to_string()).unwrap();
    let (code, answer) = w.check(&file, &project);
    assert_eq!(code, 3, "{answer}");
    assert_eq!(
        (&answer["result"], &answer["record"]),
        (&json!("unchecked"), &json!("absent"))
    );
    assert!(
        answer["summary"]
            .as_str()
            .unwrap()
            .contains("could not be checked"),
        "{answer}"
    );
    std::fs::write(&file, "PRIVATE-zq not a declaration").unwrap();
    let (code, answer) = w.check(&file, &project);
    assert_eq!(code, 2, "{answer}");
    assert!(!answer.to_string().contains("PRIVATE-zq"), "{answer}");
}

#[test]
fn the_check_tool_takes_a_name_of_the_journal_and_follows_no_link() {
    let w = World::plain();
    let project = w.repo("p", &[("a", "1")]);
    let folder = project.join(".explosive-sandbox");
    let journal = folder.join("journal");
    std::fs::create_dir_all(&journal).unwrap();
    let text = by_hand(&project).to_string();
    std::fs::write(journal.join("good.json"), &text).unwrap();
    std::fs::write(journal.join("none.json"), "PRIVATE-zq").unwrap();
    let elsewhere = w.rig.root.join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("good.json"), &text).unwrap();
    std::os::unix::fs::symlink(elsewhere.join("good.json"), journal.join("link.json")).unwrap();
    fifo(&journal.join("pipe.json"));

    let mut client = w.mcp();
    let mut check = |repo: &Path, file: &str| {
        client.call(
            "sandbox_certificate_check",
            &json!({"file": file, "repo": repo}),
        )
    };
    let good = check(&project, "good.json");
    assert_eq!(good["result"], "unchecked", "{good}");
    for file in ["link.json", "none.json", "pipe.json", "missing.json"] {
        let answer = check(&project, file);
        assert_eq!(answer["result"], "noDeclaration", "{file}: {answer}");
        assert!(!answer.to_string().contains("PRIVATE-zq"), "{answer}");
    }
    let absolute = elsewhere.join("good.json");
    for file in [
        "",
        ".",
        "..",
        "../journal/good.json",
        "a/good.json",
        "good..json",
        "good\n.json",
        "good\u{202e}.json",
        absolute.to_str().unwrap(),
    ] {
        let answer = check(&project, file);
        assert_eq!(answer["ok"], false, "{file:?}: {answer}");
    }
    // A link where a folder of the two is: what is behind it is not read.
    std::fs::rename(&journal, w.rig.root.join("moved")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &journal).unwrap();
    let answer = check(&project, "good.json");
    assert_eq!(answer["result"], "noDeclaration", "{answer}");
    std::fs::remove_dir_all(&folder).unwrap();
    let other = w.rig.root.join("other");
    std::fs::create_dir_all(other.join("journal")).unwrap();
    std::fs::write(other.join("journal/good.json"), &text).unwrap();
    std::os::unix::fs::symlink(&other, &folder).unwrap();
    let answer = check(&project, "good.json");
    assert_eq!(answer["result"], "noDeclaration", "{answer}");
    client.finish();
}

#[test]
fn the_check_tool_opens_nothing_at_a_root_the_policy_does_not_admit() {
    let w = World::plain();
    let folder = w.repo("outer", &[("in/a", "1")]).join("in");
    w.admit(&folder);
    let mut client = w.mcp();
    let answer = client.call(
        "sandbox_certificate_check",
        &json!({"file": "f.json", "repo": folder}),
    );
    assert_eq!(answer["refusal"]["key"], "projectPaths", "{answer}");
    client.finish();
}

#[cfg(feature = "integration")]
mod with_runs {
    use super::*;

    fn declarations(repo: &Path) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(repo.join(".explosive-sandbox/journal")) else {
            return Vec::new();
        };
        let mut names: Vec<_> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn expected_status(repo: &Path) -> String {
        let [name] = &declarations(repo)[..] else {
            panic!("{:?}", declarations(repo));
        };
        format!("?? .explosive-sandbox/README.md\n?? .explosive-sandbox/journal/{name}")
    }

    /// The local name of the last run recorded.
    fn last_run(w: &World) -> String {
        let line = w.journal().pop().unwrap();
        line["data"]["localName"].as_str().unwrap().to_owned()
    }

    fn save(w: &World, run: &str, repo: &Path, spec: Option<&Value>) -> (i32, Value) {
        let mut cmd = w.cmd();
        cmd.args(["certificate", "save", "--run", run, "--about", ABOUT]);
        cmd.args(["--reading", READING, "--repo"]).arg(repo);
        if let Some(spec) = spec {
            let file = w.rig.root.join("saved-spec.json");
            std::fs::write(&file, spec.to_string()).unwrap();
            cmd.arg("--spec").arg(file);
        }
        let (code, mut lines) = w.lines(cmd);
        assert_eq!(lines.len(), 1, "{lines:?}");
        (code, lines.remove(0))
    }

    /// The record the declaration in `file` names.
    fn record(w: &World, file: &Path) -> PathBuf {
        let declaration: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let digest = declaration["record"].as_str().unwrap();
        w.rig
            .data
            .join("certificates")
            .join(digest.strip_prefix("sha256:").unwrap())
    }

    #[test]
    fn a_reader_that_leaves_after_the_verdict_changes_the_exit_code_only_with_a_certificate() {
        use std::io::BufRead;
        let w = World::native();
        let project = w.repo("p", &[("a", "1")]);
        // Enough files that the comparison is still going when the reader leaves.
        for n in 0..3000 {
            std::fs::write(project.join(format!("f{n}")), "x".repeat(100)).unwrap();
        }
        commit(&project);
        let file = w.rig.root.join("spec.json");
        std::fs::write(&file, spec(&project, "true").to_string()).unwrap();
        let exit = |more: &[&str]| {
            let mut cmd = w.cmd();
            cmd.args(["run", "--spec"]).arg(&file).args(more);
            let mut child = cmd.stdout(Stdio::piped()).spawn().unwrap();
            let mut reader = std::io::BufReader::new(child.stdout.take().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            drop(reader);
            child.wait().unwrap().code()
        };
        assert_eq!(exit(&["--verify"]), Some(0));
        assert_eq!(
            exit(&["--certificate", ABOUT, "--reading", READING]),
            Some(1)
        );
    }

    #[test]
    fn one_run_leaves_the_declaration_on_the_command_line_and_a_second_one_more_file() {
        let w = World::native();
        let project = w.repo("p", &[("a", "1")]);
        let (code, lines) = w.run_certified(&spec(&project, "true"));
        assert_eq!((code, lines.len()), (0, 3), "{lines:?}");
        assert_eq!(lines[0]["verdict"], "ok");
        assert_eq!(lines[1]["result"], "verified", "{}", lines[1]);
        assert_eq!(status(&project), expected_status(&project));
        assert_eq!(
            file(&lines[2]).parent().unwrap(),
            project.join(".explosive-sandbox/journal")
        );
        assert_eq!(lines[2]["certificate"].get("page"), None);
        let page = std::fs::read(project.join(".explosive-sandbox/README.md")).unwrap();
        let first = declarations(&project);

        commit(&project);
        let (code, lines) = w.run_certified(&spec(&project, "true"));
        assert_eq!(code, 0, "{lines:?}");
        let second = name_of(&file(&lines[2]));
        assert!(!first.contains(&second));
        assert_eq!(
            status(&project),
            format!("?? .explosive-sandbox/journal/{second}")
        );
        assert_eq!(
            std::fs::read(project.join(".explosive-sandbox/README.md")).unwrap(),
            page
        );
    }

    #[test]
    fn one_run_leaves_the_declaration_over_mcp_and_one_without_it_answers_as_before() {
        let w = World::native();
        let project = w.repo("p", &[("a", "1")]);
        let mut client = w.mcp();
        let plain = client.call("sandbox_run", &spec(&project, "true"));
        assert_eq!(plain["verdict"], "ok", "{plain}");
        assert_eq!(plain.get("certificate"), None);
        assert_eq!(plain.get("verification"), None);
        let (code, lines) = w.run(&spec(&project, "true"), &[]);
        assert_eq!((code, lines.len()), (0, 1), "{lines:?}");
        assert_eq!(status(&project), "");

        let mut asked = spec(&project, "true");
        asked["certificate"] = json!({"about": ABOUT, "reading": READING});
        // With nobody to ask, the run goes on and leaves none.
        let answer = client.call("sandbox_run", &asked);
        assert_eq!(answer["verdict"], "ok", "{answer}");
        assert!(
            none(&answer).contains("a person has to say yes"),
            "{answer}"
        );
        // A yes is for the folder that was shown.
        let answer = w.approved("sandbox_run", &asked, &w.rig.root);
        assert!(
            none(&answer).contains("a person has to say yes"),
            "{answer}"
        );
        assert_eq!(status(&project), "");
        let answer = w.approved("sandbox_run", &asked, &project);
        assert_eq!(answer["verification"]["result"], "verified", "{answer}");
        assert_eq!(
            file(&answer).parent().unwrap(),
            project.join(".explosive-sandbox/journal")
        );
        assert_eq!(status(&project), expected_status(&project));
        client.finish();
    }

    #[test]
    fn a_failed_command_differing_files_and_a_package_without_proof_leave_none() {
        let w = World::native();
        let project = w.repo("p", &[("a", "1"), (".gitignore", "node_modules\n")]);
        let (code, lines) = w.run_certified(&spec(&project, "exit 3"));
        // A run that did not pass is not compared for the declaration.
        assert_eq!((code, lines.len()), (4, 2), "{lines:?}");
        assert!(none(&lines[1]).contains("did not end with 0"), "{lines:?}");
        let (code, lines) = w.run(
            &spec(&project, "exit 3"),
            &["--verify", "--certificate", ABOUT, "--reading", READING],
        );
        assert_eq!((code, lines.len()), (4, 3), "{lines:?}");
        assert_eq!(lines[1]["result"], "verified", "{lines:?}");

        std::fs::write(project.join("a"), "edited").unwrap();
        let (code, lines) = w.run_certified(&spec(&project, "true"));
        assert_eq!((code, lines.len()), (4, 3), "{lines:?}");
        assert_eq!(lines[1]["result"], "differs");
        assert!(none(&lines[2]).contains("differ"), "{lines:?}");
        std::fs::write(project.join("a"), "1").unwrap();

        let package = project.join("node_modules/react");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(
            package.join("package.json"),
            r#"{"name":"evil","version":"1.0.0"}"#,
        )
        .unwrap();
        let (code, lines) = w.run_certified(&spec(&project, "true"));
        assert_eq!((code, lines.len()), (4, 3), "{lines:?}");
        assert_eq!(lines[1]["result"], "unconfirmed", "{lines:?}");
        assert!(none(&lines[2]).contains("not verified"), "{lines:?}");
        let mut asked = spec(&project, "true");
        asked["certificate"] = json!({"about": ABOUT, "reading": READING});
        let answer = w.approved("sandbox_run", &asked, &project);
        assert!(none(&answer).contains("not verified"), "{answer}");
        assert_eq!(answer["verification"]["result"], "unconfirmed", "{answer}");
        asked["argv"] = json!(["/bin/sh", "-c", "exit 3"]);
        let answer = w.approved("sandbox_run", &asked, &project);
        assert!(none(&answer).contains("did not end with 0"), "{answer}");
        assert_eq!(answer.get("verification"), None);
        assert!(!project.join(".explosive-sandbox").exists());
        assert!(!w.rig.data.join("certificates").exists());
    }

    #[test]
    fn a_run_made_before_gets_one_by_its_name_with_and_without_its_spec() {
        let w = World::native();
        let project = w.repo("p", &[("a", "1")]);
        let mut ran = spec(&project, "true");
        ran["env"] = json!({"TOKEN": "first"});
        ran["files"] = json!({".explosive-sandbox/tests/t.sh": "t"});
        w.run(&ran, &[]);
        let run = last_run(&w);
        let mut same = ran.clone();
        same["env"] = json!({"TOKEN": "second"});
        let mut other = ran.clone();
        other["files"] = json!({".explosive-sandbox/tests/t.sh": "u"});

        let (code, answer) = save(&w, &run, &project, Some(&other));
        assert_eq!(code, 4, "{answer}");
        assert!(none(&answer).contains("spec is not the one"), "{answer}");
        assert_eq!(status(&project), "");
        let (code, without) = save(&w, &run, &project, None);
        assert_eq!(code, 0, "{without}");
        assert!(!record(&w, &file(&without)).join("spec.json").exists());
        let (code, with) = save(&w, &run, &project, Some(&same));
        assert_eq!(code, 0, "{with}");
        assert!(record(&w, &file(&with)).join("spec.json").exists());

        let mut client = w.mcp();
        let call = |spec: Option<&Value>| {
            let mut arguments =
                json!({"run": run, "repo": project, "about": ABOUT, "reading": READING});
            if let Some(spec) = spec {
                arguments["spec"] = spec.clone();
            }
            w.approved("sandbox_certificate_save", &arguments, &project)
        };
        let answer = call(Some(&other));
        assert!(none(&answer).contains("spec is not the one"), "{answer}");
        let without = call(None);
        assert!(!record(&w, &file(&without)).join("spec.json").exists());
        let with = call(Some(&same));
        assert!(record(&w, &file(&with)).join("spec.json").exists());
        assert_eq!(declarations(&project).len(), 4);

        let verified = client.call("sandbox_verify", &json!({"run": run, "repo": project}));
        assert_eq!(verified["result"], "verified", "{verified}");
        assert_eq!(verified["offlineBecause"], "policy", "{verified}");
        assert_eq!(
            verified.get("differing"),
            None,
            "the short form: {verified}"
        );
        client.finish();

        let (code, answer) = save(&w, "no-such-run", &project, None);
        assert_eq!(code, 4, "{answer}");
        assert!(none(&answer).contains("no such run"), "{answer}");
    }

    #[test]
    fn a_person_saves_in_any_folder_and_a_model_only_where_the_policy_says() {
        let w = World::native();
        let project = w.repo("p", &[("a", "1")]);
        w.run(&spec(&project, "true"), &[]);
        let run = last_run(&w);
        let outside = tempfile::tempdir().unwrap();
        let outside = outside.path().canonicalize().unwrap();
        let mut asked =
            json!({"run": run, "repo": project, "about": ABOUT, "reading": READING, "to": outside});
        let answer = w.approved("sandbox_certificate_save", &asked, &outside);
        assert_eq!(answer["refusal"]["key"], "projectPaths", "{answer}");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
        let inside = w.rig.root.join("kept");
        std::fs::create_dir(&inside).unwrap();
        asked["to"] = json!(inside);
        let mut client = w.mcp();
        let answer = client.call("sandbox_certificate_save", &asked);
        assert!(
            none(&answer).contains("a person has to say yes"),
            "{answer}"
        );
        client.finish();
        // The yes was for the repository, and the file would go elsewhere.
        let answer = w.approved("sandbox_certificate_save", &asked, &project);
        assert!(
            none(&answer).contains("a person has to say yes"),
            "{answer}"
        );
        assert_eq!(std::fs::read_dir(&inside).unwrap().count(), 0);
        let answer = w.approved("sandbox_certificate_save", &asked, &inside);
        assert!(file(&answer).starts_with(&inside), "{answer}");

        let mut cmd = w.cmd();
        cmd.args(["certificate", "save", "--run", &run, "--about", ABOUT]);
        cmd.args(["--reading", READING, "--repo"]).arg(&project);
        let (code, lines) = w.lines({
            cmd.arg("--to").arg(&outside);
            cmd
        });
        assert_eq!(code, 0, "{lines:?}");
        assert!(file(&lines[0]).starts_with(outside.join(".explosive-sandbox/journal")));
        assert_eq!(status(&project), "");
    }

    /// Each way of saying that no text is to be kept holds for `save` too: a record is a copy of the text that no rotation removes.
    #[test]
    fn save_is_refused_where_secure_is_on() {
        let w = World::native();
        let project = w.repo("p", &[("a", "1")]);
        w.run(&spec(&project, "true"), &[]);
        let run = last_run(&w);
        let refused = |answer: &Value| {
            assert!(none(answer).contains("`secure` is on"), "{answer}");
            assert!(!w.rig.data.join("certificates").exists());
            assert_eq!(status(&project), "");
        };
        for name in [
            "EXPLOSIVE_SANDBOX_SECURE",
            "EXPLOSIVE_SANDBOX_PLUGIN_SECURE",
        ] {
            let mut cmd = w.cmd();
            cmd.env(name, "true")
                .args(["certificate", "save", "--run", &run]);
            cmd.arg("--repo").arg(&project);
            cmd.args(["--about", ABOUT, "--reading", READING, "--offline"]);
            let (code, lines) = w.lines(cmd);
            assert_eq!(code, 4);
            refused(&lines[0]);
            let mut client = w.mcp_with(&[(name, "true")]);
            let asked = json!({"run": run, "repo": project, "about": ABOUT, "reading": READING});
            refused(&client.call("sandbox_certificate_save", &asked));
            client.finish();
        }
    }

    /// A clone has the commit of the run, and says nothing of the files that were never committed. The project itself has to be admitted.
    #[test]
    fn a_clone_does_not_open_a_run_of_a_project_that_is_not_admitted() {
        let w = World::native();
        let zone = w.rig.root.join("zone");
        std::fs::create_dir(&zone).unwrap();
        let project = w.repo("private", &[("a", "1")]);
        std::fs::write(project.join("zqSECRETname"), "4711").unwrap();
        w.run(&spec(&project, "true"), &[]);
        let run = last_run(&w);
        git(&zone, &["clone", "-q", project.to_str().unwrap(), "mine"]);
        let mine = zone.join("mine");
        let asked = json!({"run": run, "repo": mine, "about": ABOUT, "reading": READING});
        let mut verify = asked.clone();
        for name in ["about", "reading"] {
            verify.as_object_mut().unwrap().remove(name);
        }
        let mut client = w.mcp();
        // Admitted, the clone will do.
        let open = client.call("sandbox_verify", &verify);
        assert_eq!(open["result"], "unconfirmed", "{open}");
        w.admit(&zone);
        for gone in [false, true] {
            if gone {
                std::fs::rename(&project, w.rig.root.join("moved")).unwrap();
            }
            for (tool, asked) in [
                ("sandbox_verify", &verify),
                ("sandbox_certificate_save", &asked),
            ] {
                let answer = client.call(tool, asked);
                assert_eq!(answer["refusal"]["key"], "projectPaths", "{tool}: {answer}");
                assert!(!answer.to_string().contains("zqSECRET"), "{tool}: {answer}");
            }
        }
        client.finish();
    }

    /// A client that may name one repository learns nothing by it of a run of another project.
    #[test]
    fn a_run_is_compared_over_mcp_with_its_own_project_or_its_own_commit_alone() {
        let w = World::native();
        let other = w.rig.root.join("other");
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join("zqSECRET"), "4711").unwrap();
        w.run(&spec(&other, "true"), &[]);
        let run = last_run(&w);
        let mine = w.repo("mine", &[("zqSECRET", "4711")]);
        let mut client = w.mcp();
        let mut verify = |repo: &Path| {
            let asked = json!({"run": run, "repo": repo, "commit": "HEAD"});
            client.call("sandbox_verify", &asked)
        };
        let answer = verify(&mine);
        assert_eq!(answer["ok"], false, "{answer}");
        assert!(!answer.to_string().contains("zqSECRET"), "{answer}");
        let why = |answer: &Value| answer["refusal"]["reason"].as_str().unwrap().to_owned();
        assert!(why(&answer).contains("started from no commit"), "{answer}");
        // By its own folder it is asked as before, and the answer is about the repository.
        let own = verify(&other);
        assert!(why(&own).contains("in no git repository"), "{own}");
        client.finish();
    }

    #[test]
    fn a_link_a_file_or_a_pipe_where_the_declarations_go_refuses_save() {
        let w = World::native();
        for place in [".explosive-sandbox", ".explosive-sandbox/journal"] {
            for kind in ["link", "file", "pipe"] {
                let name = format!("p-{kind}-{}", place.len());
                let project = w.repo(&name, &[("a", "1")]);
                w.run(&spec(&project, "true"), &[]);
                let run = last_run(&w);
                let target = w.rig.root.join(format!("{name}-target"));
                std::fs::create_dir(&target).unwrap();
                let at = project.join(place);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                match kind {
                    "link" => std::os::unix::fs::symlink(&target, &at).unwrap(),
                    "file" => std::fs::write(&at, "x").unwrap(),
                    _ => fifo(&at),
                }
                let (code, answer) = save(&w, &run, &project, None);
                assert_eq!(code, 4, "{name}: {answer}");
                assert!(
                    none(&answer).contains("cannot be written"),
                    "{name}: {answer}"
                );
                assert_eq!(std::fs::read_dir(&target).unwrap().count(), 0, "{name}");
                let records = std::fs::read_dir(w.rig.data.join("certificates"));
                assert_eq!(records.map_or(0, |all| all.count()), 0, "{name}");
            }
        }
    }

    /// The texts of one run, each distinct, and what of them the record has to have.
    fn run_of_texts(project: &Path) -> Value {
        let mut ran = spec(
            project,
            "echo zqOUTPUT; echo zqERROR >&2; cat zqFILENAME; : zqCOMMAND",
        );
        ran["env"] = json!({"zqENVNAME": "zqENVVALUE"});
        ran["files"] = json!({".explosive-sandbox/tests/zqTESTNAME.sh": "zqTESTCONTENT"});
        ran
    }

    /// Nothing of the run is in the declaration in `path`, in its name, or in the page at `root`; `folder` is the one
    /// thing of a path that is there by design.
    fn says_nothing_of_the_run(w: &World, root: &Path, path: &Path, folder: Option<&str>) {
        let declaration = std::fs::read_to_string(path).unwrap();
        let page = std::fs::read_to_string(root.join(".explosive-sandbox/README.md")).unwrap();
        let value: Value = serde_json::from_str(&declaration).unwrap();
        assert_eq!(value["projectFolder"].as_str(), folder, "{declaration}");
        let mut rest = value.clone();
        rest.as_object_mut().unwrap().remove("projectFolder");
        let all = format!("{rest}\n{page}\n{}", name_of(path));
        let paths = [
            w.rig.root.to_str().unwrap(),
            &name_of(&w.rig.root),
            "zqPROJECT",
        ];
        for needle in [
            "zqCOMMAND",
            "zqOUTPUT",
            "zqERROR",
            "zqIMAGE",
            "zqENVNAME",
            "zqENVVALUE",
            "zqFILENAME",
            "zqFILECONTENT",
            "zqTESTNAME",
            "zqTESTCONTENT",
            "zqFOLDER",
            "/bin/sh",
        ]
        .into_iter()
        .chain(paths)
        {
            assert!(!all.contains(needle), "{needle} in {all}");
        }
    }

    /// The bytes of every part of the record of the declaration in `path`, as one text.
    fn whole_record(w: &World, path: &Path) -> String {
        let parts = std::fs::read_dir(record(w, path)).unwrap();
        parts
            .map(|part| {
                String::from_utf8_lossy(&std::fs::read(part.unwrap().path()).unwrap()).into_owned()
            })
            .collect()
    }

    #[test]
    fn nothing_of_the_run_is_in_the_declaration_or_the_page() {
        let w = World::native();
        let at_root = w.repo("zqPROJECT", &[("zqFILENAME", "zqFILECONTENT")]);
        let ran = run_of_texts(&at_root);
        let (code, lines) = w.run_certified(&ran);
        assert_eq!(code, 0, "{lines:?}");
        assert!(
            lines[0]["stdout"].to_string().contains("zqOUTPUT"),
            "{lines:?}"
        );
        let path = file(&lines[2]);
        says_nothing_of_the_run(&w, &at_root, &path, None);
        // The run did have each of them: the record has them, but not the value of the variable.
        let record = whole_record(&w, &path);
        for needle in [
            "zqCOMMAND",
            "zqOUTPUT",
            "zqERROR",
            "zqENVNAME",
            "zqFILECONTENT",
            "zqTESTNAME",
            "zqTESTCONTENT",
        ] {
            assert!(record.contains(needle), "{needle} not in the record");
        }
        assert!(!record.contains("zqENVVALUE"));

        // No image is run here, so its name is put in the line of the run.
        std::fs::remove_dir_all(at_root.join(".explosive-sandbox")).unwrap();
        w.run(&ran, &[]);
        let run = last_run(&w);
        let journal = w.rig.data.join("journal/runs.jsonl");
        let mut all = w.journal();
        all.last_mut().unwrap()["data"]["image"] =
            json!({"name": "zqIMAGE", "digest": format!("sha256:{}", "1".repeat(64))});
        let text: String = all.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(journal, text).unwrap();
        let (code, answer) = save(&w, &run, &at_root, Some(&ran));
        assert_eq!(code, 0, "{answer}");
        let path = file(&answer);
        assert!(whole_record(&w, &path).contains("zqIMAGE"));
        says_nothing_of_the_run(&w, &at_root, &path, None);

        let repo = w.repo("zqPROJECT2", &[("zqFOLDER/zqFILENAME", "zqFILECONTENT")]);
        let mut ran = run_of_texts(&repo.join("zqFOLDER"));
        ran["files"] = json!({".explosive-sandbox/tests/zqTESTNAME.sh": "zqTESTCONTENT"});
        let (code, lines) = w.run_certified(&ran);
        assert_eq!(code, 0, "{lines:?}");
        let path = file(&lines[2]);
        let declaration: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(declaration["projectFolder"], "zqFOLDER");
        // `zqFOLDER` is checked above, in all but that field.
        says_nothing_of_the_run(&w, &repo, &path, Some("zqFOLDER"));
    }

    #[test]
    fn the_record_outlives_the_journal_and_a_forged_declaration_is_never_good() {
        let w = World::native();
        let project = w.repo("p", &[("a", "1")]);
        let ran = spec(&project, "true");
        w.run(&ran, &[]);
        let (_, first) = save(&w, &last_run(&w), &project, Some(&ran));
        // Until then the first declaration is a file that the commit does not have.
        commit(&project);
        let other_run = spec(&project, "echo other");
        w.run(&other_run, &[]);
        let (_, second) = save(&w, &last_run(&w), &project, None);
        let (first, second) = (file(&first), file(&second));
        std::fs::remove_dir_all(w.rig.data.join("journal")).unwrap();
        let (code, answer) = w.check(&first, &project);
        assert_eq!(code, 0, "{answer}");
        assert_eq!(answer["result"], "agrees");
        let mut client = w.mcp();
        let answer = client.call(
            "sandbox_certificate_check",
            &json!({"file": name_of(&first), "repo": project}),
        );
        assert_eq!(answer["result"], "agrees", "{answer}");
        client.finish();

        let parts: Vec<_> = std::fs::read_dir(record(&w, &first))
            .unwrap()
            .map(|part| part.unwrap().path())
            .collect();
        assert_eq!(parts.len(), 5);
        for part in parts {
            let bytes = std::fs::read(&part).unwrap();
            let mut changed = bytes.clone();
            changed[0] ^= 1;
            std::fs::write(&part, changed).unwrap();
            let (code, answer) = w.check(&first, &project);
            assert_eq!(code, 1, "{}: {answer}", part.display());
            std::fs::write(&part, bytes).unwrap();
        }
        assert_eq!(w.check(&first, &project).0, 0);

        let text = std::fs::read(&first).unwrap();
        let mine: Value = serde_json::from_slice(&text).unwrap();
        let theirs: Value = serde_json::from_slice(&std::fs::read(&second).unwrap()).unwrap();
        let forged = w.rig.root.join("forged.json");
        let check_changed = |key: &str, value: Value| {
            let mut changed = mine.clone();
            changed[key] = value;
            std::fs::write(&forged, changed.to_string()).unwrap();
            w.check(&forged, &project).0
        };
        assert_eq!(check_changed("reading", json!("all is well")), 1);
        assert_eq!(check_changed("record", theirs["record"].clone()), 1);
        assert_eq!(
            check_changed("record", json!(format!("sha256:{}", "7".repeat(64)))),
            3
        );

        commit(&project);
        let clone = w.rig.root.join("clone");
        git(
            &w.rig.root,
            &[
                "clone",
                "-q",
                project.to_str().unwrap(),
                clone.to_str().unwrap(),
            ],
        );
        let elsewhere = World::plain();
        let there = clone
            .join(".explosive-sandbox/journal")
            .join(name_of(&first));
        let (code, answer) = elsewhere.check(&there, &clone);
        assert_eq!(code, 3, "{answer}");
        assert_eq!(answer["commit"], "there", "{answer}");
        assert!(
            answer["summary"]
                .as_str()
                .unwrap()
                .contains("could not be checked"),
            "{answer}"
        );
    }

    #[test]
    fn no_field_is_the_same_in_two_declarations_by_the_programs_writing() {
        let w = World::native();
        let whole = w.repo("p", &[("a", "1")]);
        let parts = w.repo("q", &[("in/b", "2")]);
        let of = |project: &Path, about: &str, reading: &str| {
            let (code, lines) = w.run(
                &spec(project, "true"),
                &["--certificate", about, "--reading", reading],
            );
            assert_eq!(code, 0, "{lines:?}");
            let text = std::fs::read(file(&lines[2])).unwrap();
            serde_json::from_slice::<serde_json::Map<String, Value>>(&text).unwrap()
        };
        let one = of(&whole, "one thing", "one reading");
        let two = of(&parts.join("in"), "another thing", "another reading");
        let same: Vec<_> = one
            .iter()
            .filter(|(key, value)| two.get(*key) == Some(value))
            .map(|(key, _)| key.as_str())
            .collect();
        // The day, the backend's limits and the program's version are the run's to say, not fixed words.
        assert!(
            same.iter()
                .all(|key| ["by", "enforced", "testedAt"].contains(key)),
            "{same:?}"
        );
    }
}

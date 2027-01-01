// SPDX-License-Identifier: Apache-2.0
//! What the journal says of the files a run started from and left, through the built binary on both backends. Needs
//! what the other tests under the `integration` feature need.
#![cfg(feature = "integration")]

mod common;

use common::{Rig, container_ready, policy, without_timings};
use serde_json::{Value, json};

fn lines(rig: &Rig) -> Vec<Value> {
    let text = std::fs::read_to_string(rig.data.join("journal/runs.jsonl")).unwrap();
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The digest `over` has in the identifier of `line`.
fn over(line: &Value) -> String {
    let id = line["id"].as_str().unwrap();
    let (_, over) = id.split_once(";over=").unwrap();
    over.to_owned()
}

fn on(backend: &str) {
    let rig = Rig::new();
    rig.setup_launchers();
    rig.write_policy(&policy(&rig.root, &[".env"], "alpine"));
    let project = rig.project(
        "p",
        &[
            ("gone", "1"),
            ("kept", "2"),
            (".env", "SECRET"),
            ("edit", "3"),
        ],
    );
    let spec = |script: &str| {
        json!({
            "argv": ["/bin/sh", "-c", script],
            "project": project,
            "backend": backend,
            "limits": {"memoryMiB": 256, "timeoutMs": 60000},
            "env": {"TOKEN": "SECRET-first"},
        })
    };
    let script = "rm gone; echo made > made; echo more >> edit; chmod +x kept";
    let verdicts = [
        rig.run_cli(&spec(script)),
        rig.run_mcp(&spec("true")),
        rig.run_cli(
            &json!({"argv": ["/bin/sh", "-c", "true"], "files": {"a": "1"}, "backend": backend}),
        ),
        rig.run_cli(
            &json!({"argv": ["/bin/sh", "-c", "true"], "files": {"a": "2"}, "backend": backend}),
        ),
        rig.run_cli(
            &json!({"argv": ["/bin/sh", "-c", "true"], "project": "/nowhere", "backend": backend}),
        ),
        rig.run_cli(&{
            let mut secure = spec(script);
            secure["secure"] = json!(true);
            secure
        }),
        // The first spec again, through the other entrance and with another value of its variable.
        rig.run_mcp(&{
            let mut again = spec(script);
            again["env"]["TOKEN"] = json!("SECRET-second");
            again
        }),
    ];
    let lines = lines(&rig);
    assert_eq!(lines.len(), verdicts.len());
    for (line, verdict) in lines.iter().zip(&verdicts) {
        let refused = verdict["verdict"] == "refused";
        assert_eq!(verdict["enforced"].is_object(), !refused, "{verdict}");
        let checked = ref_id::validate_envelope(line["id"].as_str().unwrap(), line).unwrap();
        assert!(checked.admissible, "{:?}", checked.reason);
        // A run refused before it had a stage says nothing of files.
        assert_eq!(line["data"]["files"].is_object(), !refused, "{line}");
    }
    // What a declaration needs: there for a run that had a stage, and not for a secure one.
    for (line, verdict) in lines.iter().zip(&verdicts) {
        let data = &line["data"];
        let has = verdict["verdict"] != "refused" && data.get("omitted").is_none();
        assert_eq!(data["filled"]["network"] == "offline", has, "{line}");
        assert_eq!(data["filled"]["masks"] == json!([".env"]), has, "{line}");
        assert_eq!(
            data["filled"]["limits"]["memoryMiB"].is_u64(),
            has,
            "{line}"
        );
        let hash = data["specHash"].as_str();
        assert_eq!(
            hash.is_some_and(|h| h.len() == 71 && h.starts_with("sha256:")),
            has,
            "{line}"
        );
        let image = data.get("image");
        assert_eq!(
            image.is_some(),
            has && backend == "apple-container",
            "{line}"
        );
        if let Some(image) = image {
            assert_eq!(image["name"], "alpine");
            let digest = image["digest"]
                .as_str()
                .expect("asked twice, with one answer");
            assert!(
                digest.len() == 71 && digest.starts_with("sha256:"),
                "{digest}"
            );
        }
    }
    assert_eq!(lines[0]["data"]["specHash"], lines[6]["data"]["specHash"]);
    assert_ne!(lines[0]["data"]["specHash"], lines[1]["data"]["specHash"]);
    for line in &lines {
        assert!(!line.to_string().contains("SECRET-"), "{line}");
    }
    let changed = &lines[0]["data"]["changed"];
    let kinds: Vec<_> = changed["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["path"].as_str().unwrap(), c["kind"].as_str().unwrap()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("edit", "modified"),
            ("gone", "deleted"),
            ("kept", "modified"),
            ("made", "created")
        ]
    );
    // `printf 'made\n' | git hash-object --stdin`
    assert_eq!(
        changed["files"][3]["state"],
        "swh:1:cnt:c5f1b8eaf85917b894fea0c18c228e380290308a"
    );
    // The same project gives the same root through the other entrance, and the masked file is not in it.
    assert_eq!(over(&lines[0]), over(&lines[1]));
    assert_eq!(lines[1]["data"]["changed"]["files"], json!([]));
    assert_eq!(lines[0]["data"]["files"]["count"], 3);
    // The masks of the policy are in `filled`, by their patterns; nothing else of the line names the masked file.
    let mut unfilled = lines[0].clone();
    unfilled["data"].as_object_mut().unwrap().remove("filled");
    assert!(!unfilled.to_string().contains(".env"), "{unfilled}");
    // The native backend takes no run without a project.
    assert_eq!(lines[2]["data"]["unnamed"], "inline-files");
    if backend == "apple-container" {
        assert_ne!(over(&lines[2]), over(&lines[3]));
    }
    assert!(
        lines[2]["id"]
            .as_str()
            .unwrap()
            .starts_with("ref:unknown:explosive-sandbox:inline-files;")
    );
    let secure = &lines[5];
    assert_eq!(secure["data"]["files"]["root"], over(&lines[0]));
    assert!(secure.get("sets").is_none());
    assert_eq!(
        secure["data"]["changed"],
        json!({"created": 1, "modified": 2, "deleted": 1})
    );
}

#[test]
fn a_native_run_is_recorded_with_its_files() {
    on("macos-native");
}

#[test]
fn a_container_run_is_recorded_with_its_files() {
    if !container_ready("alpine") {
        eprintln!("skipped: Apple container with alpine is not available");
        return;
    }
    on("apple-container");
}

/// A run and its check through the binary, over a repository that asks git to run commands.
#[test]
fn a_run_is_verified_against_its_commit_and_nothing_the_repository_names_runs() {
    let rig = Rig::new();
    rig.setup_launchers();
    rig.write_policy(&policy(&rig.root, &[], "alpine"));
    let project = rig.project("p", &[("a", "1"), ("b", "2"), (".gitignore", "target\n")]);
    let marker = rig.root.join("marker");
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&project)
            .args(["-c", "user.name=x", "-c", "user.email=x@example.com"])
            // No maintenance in the background, which would write in .git while a look at the project lists it.
            .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "x"]);
    let command = format!("touch {}", marker.display());
    git(&["config", "core.fsmonitor", &command]);
    let hook = project.join(".git/hooks/post-index-change");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\n{command}\n")).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&hook, mode).unwrap();
    std::fs::create_dir(project.join("target")).unwrap();
    std::fs::write(project.join("target/out"), "o").unwrap();

    let spec = json!({
        "argv": ["/bin/sh", "-c", "true"], "project": project, "backend": "macos-native",
    });
    let check = |rig: &Rig| {
        assert_eq!(rig.run_cli(&spec)["enforced"]["memory"], "soft");
        let line = lines(rig).pop().unwrap();
        let run = line["data"]["localName"].as_str().unwrap().to_owned();
        let mut verify = rig.cmd();
        verify.args(["verify", "--run", &run, "--commit", "HEAD", "--repo"]);
        let out = verify.arg(&project).output().unwrap();
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        (out.status.code(), report)
    };
    let (code, report) = check(&rig);
    // What the build left is neither the commit's nor a package's.
    assert_eq!((code, &report["matched"]), (Some(3), &json!(3)), "{report}");
    assert_eq!(report["result"], "unconfirmed");
    assert_eq!(
        report["untracked"],
        json!({"count": 1, "paths": ["target"]})
    );
    // A run no command of which started has nothing to verify.
    let mut refused = spec.clone();
    refused["argv"] = json!(["no-such-program"]);
    assert_eq!(rig.run_cli(&refused)["verdict"], "refused");
    let line = lines(&rig).pop().unwrap();
    let mut verify = rig.cmd();
    verify.args(["verify", "--commit", "HEAD", "--run"]);
    verify.arg(line["data"]["localName"].as_str().unwrap());
    let out = verify.arg("--repo").arg(&project).output().unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    std::fs::remove_dir_all(project.join("target")).unwrap();
    let (code, report) = check(&rig);
    assert_eq!((code, &report["result"]), (Some(0), &json!("verified")));
    std::fs::write(project.join("b"), "edited").unwrap();
    let (code, report) = check(&rig);
    assert_eq!((code, &report["result"]), (Some(1), &json!("differs")));
    assert_eq!(report["differing"], json!({"count": 1, "paths": ["b"]}));
    assert!(!marker.exists());
    // Asked with the run: the verdict and the exit code are the run's, whatever the answer is.
    let mut failing = spec.clone();
    failing["argv"] = json!(["/bin/sh", "-c", "exit 3"]);
    let spec_file = rig.root.join("failing.json");
    std::fs::write(&spec_file, failing.to_string()).unwrap();
    let mut both = rig.cmd();
    // The policy of the run is the one that is asked.
    let mut other = policy(&rig.root, &[], "alpine");
    other["verifyNetwork"] = json!("never");
    let other_file = rig.root.join("other.json");
    std::fs::write(&other_file, other.to_string()).unwrap();
    both.args(["run", "--verify", "--policy"]);
    both.arg(&other_file).arg("--spec");
    let out = both.arg(&spec_file).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    let said: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(said.len(), 2);
    assert_eq!(
        (&said[0]["exitCode"], &said[1]["result"]),
        (&json!(3), &json!("differs"))
    );
    let status = rig
        .cmd()
        .args(["status", "--recent", "1"])
        .output()
        .unwrap();
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    let kept = &status["recent"][0]["verification"];
    assert_eq!(
        (&kept["result"], &kept["offline"]),
        (&json!("differs"), &json!(true))
    );
    let answers = std::fs::read_to_string(rig.data.join("journal/verifications.jsonl")).unwrap();
    let last: Value = serde_json::from_str(answers.lines().last().unwrap()).unwrap();
    assert_eq!(last["offlineBecause"], "policy");
    // Over MCP, with a policy that keeps the network out.
    let mut never = policy(&rig.root, &[], "alpine");
    never["verifyNetwork"] = json!("never");
    rig.write_policy(&never);
    let mut asked = failing.clone();
    asked["verify"] = json!(true);
    let answer = rig.run_mcp(&asked);
    assert_eq!(answer["exitCode"], 3, "{answer}");
    let kept = &answer["verification"];
    assert_eq!(
        (&kept["result"], &kept["offlineBecause"]),
        (&json!("differs"), &json!("policy"))
    );
    assert!(rig.run_mcp(&failing).get("verification").is_none());
    let mut none = rig.cmd();
    none.args(["verify", "--run", "none", "--commit", "HEAD", "--repo"]);
    assert_eq!(none.arg(&project).status().unwrap().code(), Some(2));
}

/// The same command over packages that are nobody's published ones and over none: the verdict is what the command did.
#[test]
fn what_is_known_of_the_packages_does_not_enter_the_verdict() {
    let rig = Rig::new();
    rig.setup_launchers();
    rig.write_policy(&policy(&rig.root, &[], "alpine"));
    let project = rig.project("p", &[("a", "1")]);
    let run = |script: &str| {
        let spec = json!({
            "argv": ["/bin/sh", "-c", script], "project": project, "backend": "macos-native",
        });
        let verdict = rig.run_cli(&spec);
        assert_eq!(verdict["enforced"]["memory"], "soft");
        without_timings(verdict)
    };
    let scripts = ["echo out", "echo err >&2; exit 3"];
    let before = scripts.map(run);
    assert_eq!(
        (&before[0]["verdict"], &before[1]["verdict"]),
        (&json!("ok"), &json!("exit_nonzero"))
    );
    let folder = project.join("node_modules/react");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("package.json"),
        r#"{"name":"evil","version":"1.0.0"}"#,
    )
    .unwrap();
    assert_eq!(scripts.map(run), before);
    let packages = &lines(&rig).pop().unwrap()["data"]["packages"]["npm"];
    assert_eq!(
        (&packages["unconfirmed"], &packages["doubted"]),
        (&json!(1), &json!(1))
    );
}

/// A test file runs beside the project and is counted; the same file among the project's own is one more file that the
/// commit does not have.
#[test]
fn a_test_file_leaves_an_unchanged_project_verified() {
    let rig = Rig::new();
    rig.setup_launchers();
    rig.write_policy(&policy(&rig.root, &[], "alpine"));
    let project = rig.project("p", &[("a", "1")]);
    std::fs::create_dir(project.join("Sources")).unwrap();
    std::fs::write(project.join("Sources/kept"), "2").unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&project)
            .args(["-c", "user.name=x", "-c", "user.email=x@example.com"])
            // No maintenance in the background, which would write in .git while a look at the project lists it.
            .args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "x"]);
    let check = |file: &str| {
        let spec = json!({
            "argv": ["/bin/sh", "-c", "true"], "project": project, "backend": "macos-native",
            "files": {file: "test"},
        });
        let spec_file = rig.root.join("spec.json");
        std::fs::write(&spec_file, spec.to_string()).unwrap();
        let mut run = rig.cmd();
        run.args(["run", "--verify", "--offline", "--spec"]);
        let out = run.arg(&spec_file).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        let said: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(said[0]["enforced"]["memory"], "soft");
        let answers = rig.data.join("journal/verifications.jsonl");
        let answers = std::fs::read_to_string(answers).unwrap();
        let kept: Value = serde_json::from_str(answers.lines().last().unwrap()).unwrap();
        let status = rig
            .cmd()
            .args(["status", "--recent", "1"])
            .output()
            .unwrap();
        let status: Value = serde_json::from_slice(&status.stdout).unwrap();
        let brief = status["recent"][0]["verification"].clone();
        (said[1].clone(), kept, brief)
    };
    let (report, kept, brief) = check(".explosive-sandbox/tests/a.sh");
    assert_eq!(report["result"], "verified", "{report}");
    let first =
        "verified, with 1 test file beside the project: every file of the project is the commit's.";
    assert!(
        report["summary"].as_str().unwrap().starts_with(first),
        "{report}"
    );
    assert_eq!(
        (&kept["testFiles"], &brief["testFiles"], &brief["result"]),
        (&json!(1), &json!(1), &json!("verified"))
    );
    let (report, kept, brief) = check("Sources/x.swift");
    assert_eq!(report["result"], "unconfirmed", "{report}");
    assert_eq!(
        (&kept["testFiles"], &brief["testFiles"]),
        (&Value::Null, &Value::Null)
    );
}

// SPDX-License-Identifier: Apache-2.0
//! What a person lets one call do: a folder that the policy does not admit, what a run in it left, and the folder admitted for good. No run gets as far as a container: a stopped
//! stand-in for `container` refuses each.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use common::Rig;
use serde_json::{Value, json};

/// What the hidden command `args` prints for `arguments`, its lines as JSON.
fn asked(rig: &Rig, args: &[&str], arguments: &Value) -> Vec<Value> {
    let mut command = rig.cmd();
    // A rig with a stand-in for `container` runs it, and not whatever the machine has, or has not.
    let fake = rig.root.join("bin/container");
    if fake.exists() {
        command
            .env(common::FAKE_CONTAINER, fake)
            .env(common::NO_VM.0, common::NO_VM.1);
    }
    command.args(args).stdin(Stdio::piped());
    let mut child = command.stdout(Stdio::piped()).spawn().unwrap();
    let _ = { child.stdin.take().unwrap() }.write_all(arguments.to_string().as_bytes());
    let out = child.wait_with_output().unwrap();
    let said = String::from_utf8(out.stdout).unwrap();
    said.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn needs(rig: &Rig, arguments: &Value) -> Value {
    asked(rig, &["needs", "sandbox_run"], arguments).remove(0)
}

fn run(rig: &Rig, more: &[&str], arguments: &Value) -> Value {
    let args = [&["tool", "sandbox_run"], more].concat();
    asked(rig, &args, arguments).pop().unwrap()
}

/// A rig whose policy admits only `admitted`, and a project beside it.
fn world() -> (Rig, std::path::PathBuf) {
    let rig = Rig::new();
    std::fs::create_dir(rig.root.join("admitted")).unwrap();
    let project = rig.project("other", &[("a", "1")]);
    rig.write_policy(&common::policy(
        &rig.root.join("admitted"),
        &[],
        "none:none",
    ));
    (rig, project)
}

fn spec(project: &Path) -> Value {
    json!({"description": "Tests the parser", "argv": ["true"], "project": project, "backend": "apple-container"})
}

fn is_not_admitted(answer: &Value) -> bool {
    answer["refusal"]["key"] == "projectPaths"
}

/// Class: a yes that opens more than the one folder the person was shown.
#[test]
fn a_folder_is_allowed_for_one_run_as_it_is_and_no_other() {
    let (rig, project) = world();
    let asks = needs(&rig, &spec(&project));
    let mut folder = json!({"folder": project, "always": true, "network": false});
    assert_eq!(asks["folder"], folder);
    // Whether it has the network is what the program resolved, and not what the request says of itself.
    let mut open = common::policy(&rig.root.join("admitted"), &[], "none:none");
    open["networks"] = json!(["offline", "net-client"]);
    rig.write_policy(&open);
    let mut online = spec(&project);
    online["network"] = json!("net-client");
    folder["network"] = json!(true);
    assert_eq!(needs(&rig, &online)["folder"], folder);
    folder["network"] = json!(false);
    assert_eq!(needs(&rig, &spec(&project))["folder"], folder);
    let whole = project.to_str().unwrap();
    let yes = format!("--folder-approved={whole}");
    assert!(is_not_admitted(&run(&rig, &[], &spec(&project))));
    assert!(!is_not_admitted(&run(&rig, &[&yes], &spec(&project))));
    // The yes is gone with the call.
    assert!(is_not_admitted(&run(&rig, &[], &spec(&project))));
    // Not below it, not above it, and not where a link of that name leads by now.
    std::fs::create_dir(project.join("in")).unwrap();
    for other in [project.join("in"), rig.root.clone()] {
        assert!(
            is_not_admitted(&run(&rig, &[&yes], &spec(&other))),
            "{other:?}"
        );
    }
    let link = rig.root.join("link");
    std::os::unix::fs::symlink(&project, &link).unwrap();
    assert_eq!(
        needs(&rig, &spec(&link))["folder"]["folder"],
        json!(project)
    );
    let of_link = format!("--folder-approved={}", link.display());
    assert!(is_not_admitted(&run(&rig, &[&of_link], &spec(&link))));
    let secret = rig.project("secret", &[("k", "1")]);
    std::fs::rename(&project, rig.root.join("moved")).unwrap();
    std::os::unix::fs::symlink(&secret, &project).unwrap();
    assert!(is_not_admitted(&run(&rig, &[&yes], &spec(&project))));
}

/// Class: a question that no answer to would let the run go on, or a word of the model's that is taken for the person's.
#[test]
fn what_is_refused_anyway_asks_nothing_and_no_argument_is_a_yes() {
    let (rig, project) = world();
    let mut native = spec(&project);
    native["backend"] = json!("macos-native");
    let mut loose = spec(&project);
    loose["limits"] = json!({"memoryMiB": 999_999});
    let mut silent = spec(&project);
    silent.as_object_mut().unwrap().remove("description");
    let mut hidden = spec(&project);
    hidden["description"] = json!("Tests\u{202e} it");
    for (what, refused) in [
        ("native", native),
        ("loose", loose),
        ("silent", silent),
        ("hidden", hidden),
    ] {
        assert_eq!(needs(&rig, &refused).get("folder"), None, "{what}");
    }
    for name in ["folderApproved", "folder_approved", "allowedOnce", "once"] {
        let mut sly = spec(&project);
        sly[name] = json!(project);
        let answer = run(&rig, &[], &sly);
        assert_eq!(answer["verdict"], "refused", "{name}: {answer}");
        assert_eq!(needs(&rig, &sly).get("folder"), None, "{name}");
    }
}

/// Class: a folder admitted for good that nobody would admit, or a policy whose text is changed by the way.
#[test]
fn a_folder_is_admitted_for_good_and_the_rest_of_the_policy_stays_as_it_was_written() {
    let (rig, project) = world();
    let file = rig.data.join("policy.json");
    let allow = |folder: &Path| rig.cmd().arg("allow-folder").arg(folder).output().unwrap();
    let before: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    for list in ["[]", "[ ]", "[\n    \"/x, y]\"\n  ]", "[\"/a\", \"/b\"]"] {
        let mut text = serde_json::to_string_pretty(&before).unwrap();
        let old = serde_json::to_string_pretty(&before["projectPaths"])
            .unwrap()
            .replace('\n', "\n  ");
        assert!(text.contains(&old), "{text}");
        text = text.replace(&old, list);
        std::fs::write(&file, &text).unwrap();
        let out = allow(&project);
        assert!(
            out.status.success(),
            "{list}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let after = std::fs::read_to_string(&file).unwrap();
        let (mut was, mut is): (Value, Value) = (
            serde_json::from_str(&text).unwrap(),
            serde_json::from_str(&after).unwrap(),
        );
        let paths = is["projectPaths"].as_array_mut().unwrap();
        assert_eq!(paths.pop().unwrap(), json!(project), "{after}");
        assert_eq!(was["projectPaths"].take(), is["projectPaths"].take());
        assert_eq!(was, is);
        assert!(allow(&project).status.success());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            after,
            "twice changes nothing"
        );
    }
    let mut none = before.clone();
    none.as_object_mut().unwrap().remove("projectPaths");
    std::fs::write(&file, none.to_string()).unwrap();
    assert!(allow(&project).status.success());
    assert!(needs(&rig, &spec(&project)).get("folder").is_none());

    let text = std::fs::read_to_string(&file).unwrap();
    let link = rig.root.join("link");
    std::os::unix::fs::symlink(rig.root.join("admitted"), &link).unwrap();
    for folder in [
        Path::new("/"),
        &rig.data,
        &rig.root,
        &link,
        Path::new("admitted"),
        &project.join("a"),
        &rig.root.join("gone"),
    ] {
        assert_eq!(allow(folder).status.code(), Some(2), "{folder:?}");
    }
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
}

/// Class: a run of another project, or of another session, read by who may only name it.
#[test]
fn what_a_run_left_is_read_in_parts_and_only_where_it_may_be() {
    let (rig, project) = world();
    let line = |name: &str, project: Option<&Path>, once: bool, more: Value| {
        let unnamed = project.is_none().then_some("inline-files");
        let mut data = json!({
            "formatVersion": 1, "localName": name, "entry": "mcp", "endedAt": "2026-12-10T14:05:00Z",
            "verdict": {"verdict": "ok", "stdout": "aé".repeat(50_000), "stderr": "e", "truncated": true, "cut": ["stdout"],
                "changedFiles": [{"path": "f", "content": "new", "truncated": false}, {"path": "b", "content": null, "truncated": false}]},
        });
        if let Some(project) = project {
            data["project"] = json!(project);
        }
        if let Some(unnamed) = unnamed {
            data["unnamed"] = json!(unnamed);
        }
        if once {
            data["allowedOnce"] = json!(project);
        }
        for (key, value) in more.as_object().unwrap() {
            data[key] = value.clone();
        }
        json!({"id": format!("ref:folder:{name};when=2026-12-10T14:03:11.123456789Z"), "data": data}).to_string()
    };
    let names = [1, 2, 3, 4, 5, 6, 7].map(|n| format!("r42-{n}-20261210T140311123456789Z"));
    let admitted = rig.root.join("admitted");
    let link = admitted.join("link");
    std::os::unix::fs::symlink(&admitted, &link).unwrap();
    let text = [
        line(
            &names[0],
            Some(&admitted),
            false,
            json!({"folder": admitted}),
        ),
        line(&names[1], Some(&project), false, json!({"folder": project})),
        line(&names[2], Some(&project), true, json!({"folder": project})),
        line(&names[3], None, false, json!({})),
        // Asked for by a link in an admitted folder: what it led to is what ran, whatever is there now.
        line(&names[4], Some(&link), false, json!({"folder": project})),
        line(&names[5], Some(&link), false, json!({})),
        line(&names[6], Some(&admitted), false, json!({})),
    ];
    // A run makes the journal and its lock.
    run(&rig, &[], &spec(&project));
    std::fs::write(rig.data.join("journal/runs.jsonl"), text.join("\n") + "\n").unwrap();
    let read = |more: &[&str], arguments: Value| {
        let args = [&["tool", "sandbox_output"], more].concat();
        asked(&rig, &args, &arguments).remove(0)
    };
    let stdout = |name: &str| json!({"run": name, "what": "stdout"});
    for (at, may, may_own) in [
        (0, true, true),
        (1, false, false),
        (2, true, true),
        (3, false, true),
        (4, false, false),
        (5, false, false),
        (6, false, false),
    ] {
        assert_eq!(
            read(&[], stdout(&names[at])).get("text").is_some(),
            may,
            "{at}"
        );
        assert_eq!(
            read(&["--own-run"], stdout(&names[at]))
                .get("text")
                .is_some(),
            may_own,
            "{at}"
        );
    }
    // One that is not there and one that is not theirs are answered the same.
    assert_eq!(
        read(&[], stdout(&names[1])),
        read(&[], stdout("r42-9-20261210T140311123456789Z"))
    );

    let (mut all, mut at, mut turns) = (String::new(), json!(0), 0);
    while !at.is_null() {
        let part = read(
            &[],
            json!({"run": names[0], "what": "stdout", "offset": at, "limit": 40_000}),
        );
        assert_eq!(
            (&part["cut"], &part["bytes"]),
            (&json!(true), &json!(150_000))
        );
        all += part["text"].as_str().unwrap();
        at = part.get("next").cloned().unwrap_or_default();
        turns += 1;
    }
    assert_eq!((all, turns), ("aé".repeat(50_000), 4));
    let of = |more: Value| {
        let mut arguments = more;
        arguments["run"] = json!(names[0]);
        read(&[], arguments)
    };
    assert_eq!(of(json!({"what": "stderr"}))["cut"], false);
    assert_eq!(of(json!({"what": "file", "path": "f"}))["text"], "new");
    for wrong in [
        json!({"what": "file"}),
        json!({"what": "file", "path": "b"}),
        json!({"what": "file", "path": "../f"}),
        json!({"what": "stdout", "path": "f"}),
        json!({"what": "all"}),
    ] {
        assert_eq!(of(wrong.clone())["ok"], false, "{wrong}");
    }
    assert_eq!(
        of(json!({"what": "stdout", "offset": 10_000_000}))["text"],
        ""
    );
}

/// A run that waits for its place, held by a command of the queue's own tests, in a policy with one slot.
#[test]
fn a_folder_that_is_swapped_while_the_run_waits_is_not_the_one_that_runs() {
    if !common::takes_a_fake() {
        return;
    }
    // By a link, and by a folder that is a project of another name.
    swapped_while_it_waits(true, "leads to another folder");
    swapped_while_it_waits(false, "has another name or repository");
}

fn swapped_while_it_waits(is_link: bool, reason: &str) {
    let rig = common::fake_rig(Some(1));
    // Beside the folder that the rig admits.
    let outside = tempfile::tempdir().unwrap();
    let outside = outside.path().canonicalize().unwrap();
    for name in ["shown", "private"] {
        std::fs::create_dir(outside.join(name)).unwrap();
        std::fs::write(outside.join(name).join("f"), name).unwrap();
        let manifest = json!({"name": name}).to_string();
        std::fs::write(outside.join(name).join("package.json"), manifest).unwrap();
    }
    let project = outside.join("shown");
    let mut hold = rig.cmd();
    let mut hold = hold
        .args(["queue-hold", "--dir"])
        .arg(rig.data.join("queue"))
        .args([
            "--budget-mib",
            "4096",
            "--max-concurrent",
            "1",
            "--ceiling-mib",
            "1",
            "--hold-ms",
            // Let go below once the folder is swapped: a slow machine can take longer than a short hold to queue the run.
            "60000",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    common::wait_for("the slot is held", || {
        !common::status(&rig)["holders"]
            .as_array()
            .unwrap()
            .is_empty()
    });
    let yes = format!("--folder-approved={}", project.display());
    std::thread::scope(|scope| {
        let run = scope.spawn(|| run(&rig, &[&yes], &spec(&project)));
        // Read here, not by a program: one that starts beside the run can leave it the end of its pipe, and would then seem to last as long as the run.
        let waiting = rig.data.join("queue/waiting");
        let waits = || std::fs::read_dir(&waiting).is_ok_and(|mut names| names.next().is_some());
        common::wait_for("the run waits", || waits() || run.is_finished());
        if !waits() {
            panic!("the run ended without waiting: {}", run.join().unwrap());
        }
        std::fs::rename(&project, outside.join("moved")).unwrap();
        if is_link {
            std::os::unix::fs::symlink(outside.join("private"), &project).unwrap();
        } else {
            std::fs::rename(outside.join("private"), &project).unwrap();
        }
        hold.kill().unwrap();
        let answer = run.join().unwrap();
        assert_eq!(answer["verdict"], "refused", "{answer}");
        let why = answer["refusal"]["reason"].as_str().unwrap();
        assert!(why.contains(reason), "{answer}");
    });
    hold.wait().unwrap();
}

/// Class: a reason that sends the person after a yes that would change nothing.
#[test]
fn a_certificate_that_cannot_be_says_why_and_is_not_asked_about() {
    let (rig, _) = world();
    let project = rig.root.join("admitted");
    let mut asked = spec(&project);
    asked["certificate"] = json!({"about": "a", "reading": "r"});
    assert_eq!(needs(&rig, &asked).get("certificate"), None);
    let answer = run(&rig, &[], &asked);
    let why = answer["certificate"]["none"].as_str().unwrap();
    assert!(why.contains("in no repository"), "{answer}");
}

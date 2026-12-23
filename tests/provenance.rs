// SPDX-License-Identifier: Apache-2.0
//! What the journal says of the files a run started from and left, through the built binary on both backends. Needs
//! what the other tests under the `integration` feature need.
#![cfg(feature = "integration")]

mod common;

use common::{Rig, container_ready, policy};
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
    assert!(!lines[0].to_string().contains(".env"));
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

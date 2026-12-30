// SPDX-License-Identifier: Apache-2.0
//! Every backend refuses, naming `setup`, before it runs when the machine is not set up; and the MCP
//! path cannot loosen what the policy tightens. None of these needs a signed launcher or a running
//! container.

mod common;

use common::{McpClient, Rig, policy};
use serde_json::json;

fn spec(project: &std::path::Path, backend: &str) -> serde_json::Value {
    json!({"argv": ["/bin/sh", "-c", "echo ran"], "project": project, "backend": backend})
}

#[test]
fn an_empty_data_dir_refuses_naming_setup() {
    let rig = Rig::new();
    std::fs::create_dir_all(&rig.data).unwrap();
    let project = rig.project("p", &[("a", "b")]);
    let v = rig.run_cli(&spec(&project, "macos-native"));
    assert_eq!(v["verdict"], "refused", "{v}");
    assert_eq!(v["refusal"]["key"], "setup");
    assert_eq!(v["stdout"], "");
}

#[test]
fn native_without_signed_launchers_refuses_naming_setup() {
    let rig = Rig::new();
    let project = rig.project("p", &[("a", "b")]);
    rig.write_policy(&policy(&rig.root, &[], "alpine"));
    let v = rig.run_cli(&spec(&project, "macos-native"));
    assert_eq!(v["verdict"], "refused", "{v}");
    assert_eq!(v["refusal"]["key"], "setup", "{v}");
    assert_eq!(v["backend"], "macos-native");
    // A verdict never claims more than was enforced, refusals included.
    assert_eq!(v["enforced"]["memory"], "soft");
    // Refused before the queue and the stage: nothing was created.
    assert!(!rig.data.join("work").exists() && !rig.data.join("queue").exists());
}

#[test]
fn container_without_its_image_refuses_naming_setup() {
    let rig = Rig::new();
    let project = rig.project("p", &[("a", "b")]);
    rig.write_policy(&policy(&rig.root, &[], "explosive-sandbox-no-such-image"));
    let v = rig.run_cli(&spec(&project, "apple-container"));
    assert_eq!(v["verdict"], "refused", "{v}");
    assert_eq!(v["refusal"]["key"], "setup", "{v}");
    assert_eq!(v["backend"], "apple-container");
    assert_eq!(v["enforced"]["memory"], "hard");
}

#[test]
fn the_mcp_path_cannot_loosen_a_limit() {
    let rig = Rig::new();
    let project = rig.project("p", &[("a", "b")]);
    rig.write_policy(&policy(&rig.root, &[], "alpine"));
    let mut loose = spec(&project, "apple-container");
    loose["limits"] = json!({"memoryMiB": 513});
    let mut client = McpClient::start(&rig.data);
    let v = client.call("sandbox_run", &loose);
    assert_eq!(v["verdict"], "refused", "{v}");
    assert_eq!(v["refusal"]["key"], "memoryMiB.max", "{v}");
    let checked = client.call("sandbox_validate", &loose);
    assert_eq!(checked["ok"], false);
    assert_eq!(checked["refusal"]["key"], "memoryMiB.max");
    client.finish();
    assert_eq!(rig.run_cli(&loose)["refusal"]["key"], "memoryMiB.max");
}

#[test]
fn the_mcp_server_lists_its_tools_with_their_schemas() {
    let rig = Rig::new();
    let mut client = McpClient::start(&rig.data);
    let list = client.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let mut names: Vec<_> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort();
    assert_eq!(
        names,
        [
            "sandbox_certificate_check",
            "sandbox_certificate_save",
            "sandbox_output",
            "sandbox_run",
            "sandbox_status",
            "sandbox_validate",
            "sandbox_verify"
        ]
    );
    for tool in tools {
        let argument = match tool["name"].as_str().unwrap() {
            "sandbox_status" => "recent",
            "sandbox_verify" | "sandbox_certificate_save" | "sandbox_output" => "run",
            "sandbox_certificate_check" => "file",
            _ => "argv",
        };
        assert!(
            tool["inputSchema"]["properties"][argument].is_object(),
            "{tool}"
        );
    }
    client.finish();
}

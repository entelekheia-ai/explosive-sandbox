// SPDX-License-Identifier: Apache-2.0
import Foundation
import XCTest

@testable import SandboxKit

/// A Mac of its own for one test: a home, a data directory, preferences, an app, and a `claude` that keeps what it is
/// told in a folder and answers in the form of the real one.
final class MadeUpMac {
  let root: String
  let data: DataDirectory
  let preferences = Preferences()
  var app: AppPlace
  var refusal: String?
  var configuration: String?
  /// Another data directory than `data`.
  var dataDir: String?

  init() throws {
    root = FileManager.default.temporaryDirectory.appendingPathComponent("connect-\(UUID().uuidString)").path
    data = try DataDirectory()
    app = AppPlace(bundle: "\(root)/Applications/Explosive Sandbox.app")
    for folder in ["home/.local/bin", "home/.claude", "claude/m", "claude/p", "claude/o", "claude/f"] {
      try FileManager.default.createDirectory(atPath: "\(root)/\(folder)", withIntermediateDirectories: true)
    }
    try write("home/.local/bin/claude", Self.script.replacingOccurrences(of: "@STATE@", with: "\(root)/claude"), mode: 0o755)
    try makeApp()
  }

  deinit { try? FileManager.default.removeItem(atPath: root) }

  var home: String { "\(root)/home" }
  var link: String { "\(home)/.local/bin/explosive-sandbox" }

  func write(_ path: String, _ text: String, mode: Int = 0o644) throws {
    let path = "\(root)/\(path)"
    try FileManager.default.createDirectory(
      atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
    XCTAssertTrue(
      FileManager.default.createFile(atPath: path, contents: Data(text.utf8), attributes: [.posixPermissions: mode]))
  }

  func read(_ path: String) -> String? {
    FileManager.default.contents(atPath: "\(root)/\(path)").map {
      String(decoding: $0, as: UTF8.self).trimmingCharacters(in: .newlines)
    }
  }

  private func makeApp() throws {
    let contents = "Applications/Explosive Sandbox.app/Contents"
    try write("\(contents)/Resources/marketplace/explosive-sandbox/plugin", "")
    try write("\(contents)/Helpers/launchers/offline", "one")
    // Its setup, as it is where the container system is stopped.
    try write(
      "\(contents)/MacOS/explosive-sandbox",
      """
      #!/bin/sh
      echo "app $*" >> "\(root)/claude/log"
      [ -e "\(root)/claude/f/say-variables" ] && env > "\(root)/claude/variables-app"
      [ -e "\(root)/claude/f/setup" ] && { echo "ok: data directory"; echo "FAILED: policy x: denied"; exit 1; }
      mkdir -p "$2/launchers"; echo signed > "$2/launchers/offline"
      [ -e "$2/policy.json" ] || echo '{}' > "$2/policy.json"
      echo "ok: data directory $2"
      echo "FAILED: container: the container system is not running"
      exit 1
      """, mode: 0o755)
  }

  /// Moves the app, as a person does in the Finder.
  func moveApp() throws {
    let to = "\(root)/Elsewhere/Explosive Sandbox.app"
    try FileManager.default.createDirectory(atPath: "\(root)/Elsewhere", withIntermediateDirectories: true)
    try FileManager.default.moveItem(atPath: app.bundle, toPath: to)
    app = AppPlace(bundle: to)
  }

  /// Version 0.2.0 as its user has it, with the options that are set.
  func installOld(_ options: [String: String], scope: String = "user") throws {
    try write("claude/m/entelekheia", "/x/old")
    try write("claude/p/\(ClaudeCode.oldPlugin)", scope)
    try write("claude/p/other-plugin@entelekheia", "user")
    for (name, value) in options { try write("claude/o/\(ClaudeCode.oldPlugin)/\(name)", value) }
  }

  func fault(_ name: String, _ text: String = "") throws { try write("claude/f/\(name)", text) }
  func mend() throws {
    try FileManager.default.removeItem(atPath: "\(root)/claude/f")
    try FileManager.default.createDirectory(atPath: "\(root)/claude/f", withIntermediateDirectories: true)
  }

  func setPolicy(starts: Bool) throws {
    let path = "\(data.path)/policy.json"
    let text = try String(contentsOfFile: path, encoding: .utf8)
    try Data(text.replacingOccurrences(of: "{\n  \"memoryMiB\"", with: "{\n  \"containerService\": \"\(starts ? "start" : "refuse")\",\n  \"memoryMiB\"").utf8)
      .write(to: URL(fileURLWithPath: path))
  }

  /// What was asked that changes something, in order.
  var changes: [String] {
    (read("claude/log") ?? "").split(separator: "\n").map(String.init).filter {
      !$0.hasSuffix("list --json") && !$0.contains(" configure ") && $0 != "claude --version"
    }.map { $0.replacingOccurrences(of: app.bundle, with: "APP").replacingOccurrences(of: data.path, with: "DATA") }
  }

  func forgetLog() throws { try write("claude/log", "") }

  func option(_ name: String, of id: String) -> String? { read("claude/o/\(id)/\(name)") }
  func has(_ id: String) -> Bool { read("claude/p/\(id)") != nil }

  @MainActor func model() -> ConnectModel {
    let refusal = refusal
    return ConnectModel(
      .success(
        Connector(
          app: app, home: home, configuration: configuration, dataDir: dataDir ?? data.path, places: ClaudeCode.places(home: home).filter { $0.hasPrefix(root) },
          refusal: { refusal })), preferences: preferences)
  }

  /// `m/` holds the folder of each marketplace, `p/` the scope of each plugin, `o/` the options that are set, and `f/`
  /// what is to go wrong.
  private static let script = #"""
    #!/bin/sh
    S="@STATE@"
    echo "claude $*" >> "$S/log"
    [ -e "$S/f/say-variables" ] && env > "$S/variables-claude"
    say() { printf '{"command":"x","outcome":"%s","message":"%s"%s}\n' "$1" "$2" "$3"; [ "$1" = ok ]; exit; }
    declared() { case $1 in *@entelekheia) [ -e "$S/f/undeclared" ] || echo secure; echo container_service;; *) echo secure;; esac; }
    if [ "$1" = --version ]; then cat "$S/f/version" 2>/dev/null || echo "2.1.358 (Claude Code)"; exit 0; fi
    [ "$1" = plugin ] || exit 9
    shift
    case "$1 $2" in
    "marketplace list")
      sep=; printf '['
      for m in "$S"/m/*; do [ -e "$m" ] || continue
        printf '%s{"name":"%s","source":"directory","path":"%s","installLocation":"x"}' "$sep" "${m##*/}" "$(cat "$m")"; sep=,
      done; echo ']';;
    "marketplace add")
      [ -e "$S/f/add" ] && say failed "no such marketplace"
      [ -d "$3" ] || say failed "Path does not exist: $3"
      printf %s "$3" > "$S/m/entelekheia-explosive-sandbox"
      say ok "Successfully added";;
    "list --json")
      [ -e "$S/f/list" ] && { cat "$S/f/list"; exit 0; }
      printf '[{"id":"x@builtin","version":"unknown","scope":"user","enabled":true}'
      for p in "$S"/p/*; do [ -e "$p" ] || continue
        id=${p##*/}; from=$(cat "$S/m/${id#*@}" 2>/dev/null); more=
        case $id in *@entelekheia-explosive-sandbox)
          if [ -e "$S/f/no-folder" ]; then :; elif [ -d "$from" ]; then more=",\"readFromFolder\":\"$from/explosive-sandbox\""; else more=',"errors":["cache-miss"]'; fi;;
        esac
        [ "$(cat "$p")" = user ] || more="$more,\"projectPath\":\"/x/project\""
        enabled=true; [ -e "$S/f/disabled-$id" ] && enabled=false
        printf ',{"id":"%s","version":"0.2.0","scope":"%s","enabled":%s%s}' "$id" "$(cat "$p")" $enabled "$more"
      done; echo ']';;
    configure*)
      from=$(cat "$S/m/${2#*@}" 2>/dev/null)
      gone=; case $2 in *-sandbox) [ -d "$from" ] || gone=1;; esac
      if [ "$(cat "$S/p/$2" 2>/dev/null)" != user ] || [ -n "$gone" ]; then echo "No installed plugin has the id \"$2\"." >&2; exit 1; fi
      schema=; inputs=; set=; unset=
      for o in $(declared "$2"); do
        schema="$schema,\"$o\":{\"type\":\"string\"}"
        default=false; [ $o = container_service ] && default=refuse
        v=$(cat "$S/o/$2/$o" 2>/dev/null)
        # A value that it does not take is printed as the default, and named in both lists.
        case $v in "") unset="$unset,\"$o\"";; true|false|refuse|start) default=$v; set="$set,\"$o\"";; *) set="$set,\"$o\""; unset="$unset,\"$o\"";; esac
        inputs="$inputs,\"$o\":\"$default\""
      done
      printf '{"pluginId":"%s","schema":{%s},"inputs":{%s},"choices":{},"configured":[%s],"unconfigured":[%s]}\n' "$2" "${schema#,}" "${inputs#,}" "${set#,}" "${unset#,}";;
    install*)
      while [ -e "$S/f/wait-install" ]; do sleep 0.05; done
      id=$2; shift 2; mkdir -p "$S/o/$id"; applied=
      echo user > "$S/p/$id"; rm -f "$S/f/disabled-$id"
      while [ $# -gt 0 ]; do
        if [ "$1" = --config ]; then
          if [ -e "$S/f/not-applied" ]; then applied=',"configApplied":false'; else
            applied=',"configApplied":true'; v=${2#*=}; [ -e "$S/f/other-value" ] && v=false
            [ -e "$S/f/other-once" ] && v=false && rm "$S/f/other-once"
            printf %s "$v" > "$S/o/$id/${2%%=*}"; fi
        fi; shift
      done
      say ok "Successfully installed" "$applied";;
    disable*)
      : > "$S/f/disabled-$2"; say ok "Successfully disabled";;
    uninstall*)
      [ -e "$S/f/uninstall" ] && say failed "it is held"
      rm -rf "$S/p/$2" "$S/o/$2"; say ok "Successfully uninstalled";;
    *) exit 9;;
    esac
    """#
}

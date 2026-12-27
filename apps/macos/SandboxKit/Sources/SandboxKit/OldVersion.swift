// SPDX-License-Identifier: Apache-2.0
import Foundation

/// A rule in the user's settings of Claude Code that names a tool of the version before the app, and so does nothing now.
public struct OldRule: Equatable, Sendable {
  public enum Kind: Equatable, Sendable {
    case deny, ask, allow
    /// The matcher of a hook on this event.
    case hook(String)
  }

  public let kind: Kind
  public let text: String
  /// The rule with the tool's new name; nothing when it names the tool by a part of the name.
  public let new: String?

  private static let oldName = "mcp__plugin_explosive-sandbox_explosive-sandbox"
  private static let newName = "mcp__explosive-sandbox"

  init?(_ kind: Kind, _ text: String) {
    guard text.contains("mcp__plugin_explosive-sandbox") else { return nil }
    self.kind = kind
    self.text = text
    let new = text.replacingOccurrences(of: Self.oldName, with: Self.newName)
    self.new = new.contains("mcp__plugin_explosive-sandbox") ? nil : new
  }

  /// Those of the settings file at `path`, `deny` first: it no longer stops what it was to stop. None when there is no
  /// file, and nothing when it cannot be read.
  static func all(in path: String) -> [OldRule]? {
    guard FileManager.default.fileExists(atPath: path) else { return [] }
    guard let data = FileManager.default.contents(atPath: path),
      let settings = JSON(text: String(decoding: data, as: UTF8.self)), case .object = settings
    else { return nil }
    var rules: [OldRule] = []
    for (kind, key) in [(Kind.deny, "deny"), (.ask, "ask"), (.allow, "allow")] {
      rules += (settings[["permissions", key]]?.words ?? []).compactMap { OldRule(kind, $0.text) }
    }
    if case .object(let events)? = settings[["hooks"]] {
      for (event, hooks) in events.sorted(by: { $0.key < $1.key }) {
        guard case .array(let hooks) = hooks else { continue }
        rules += hooks.compactMap { $0[["matcher"]]?.word.flatMap { OldRule(.hook(event), $0.text) } }
      }
    }
    return rules
  }
}

/// The processes of version 0.2.0, whose program is under `release/` of the data directory. A session of it has one.
enum OldSessions {
  static func count(dataDir: String) -> Int {
    guard let folder = realPath("\(dataDir)/release") else { return 0 }
    return userProcesses().count { program(of: $0)?.hasPrefix(folder + "/") == true }
  }

  private static func userProcesses() -> [pid_t] {
    let size = MemoryLayout<pid_t>.size
    // One that starts between the two calls can be missed, so there is room for more.
    var pids = [pid_t](repeating: 0, count: Int(proc_listpids(UInt32(PROC_UID_ONLY), geteuid(), nil, 0)) / size + 64)
    let bytes = proc_listpids(UInt32(PROC_UID_ONLY), geteuid(), &pids, Int32(pids.count * size))
    return pids.prefix(max(0, Int(bytes) / size)).filter { $0 > 0 }
  }

  private static func program(of pid: pid_t) -> String? {
    var path = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
    return proc_pidpath(pid, &path, UInt32(path.count)) > 0 ? String(cString: path) : nil
  }
}

/// `path` with its links resolved, as the kernel names a file; nothing when it does not exist.
func realPath(_ path: String) -> String? {
  guard let resolved = realpath(path, nil) else { return nil }
  defer { free(resolved) }
  return String(cString: resolved)
}

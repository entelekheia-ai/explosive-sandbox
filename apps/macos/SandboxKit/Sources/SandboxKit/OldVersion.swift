// SPDX-License-Identifier: Apache-2.0
import Foundation

/// A rule in the user's settings of Claude Code that reached a tool of the version before the app and does not reach the tool that
/// took its place.
public struct OldRule: Equatable, Sendable {
  public enum Kind: Equatable, Sendable {
    case deny, ask, allow
    /// The matcher of a hook on this event.
    case hook(String)
  }

  public let kind: Kind
  public let text: String
  /// The rule with the new names; nothing when that does not reach the new tools, as with a pattern of another part of
  /// the name.
  public let new: String?

  private static let oldName = "mcp__plugin_explosive-sandbox_explosive-sandbox"
  private static let newName = "mcp__explosive-sandbox"
  private static let tools = ["sandbox_run", "sandbox_validate", "sandbox_status"]

  /// Nothing when the rule reaches no old tool, or each new one whose old one it reaches.
  init?(_ kind: Kind, _ text: String) {
    let readings: [Reading]
    if case .hook = kind { readings = Reading.matcher(text) } else { readings = [Reading.rule(text)] }
    // Which of two readings Claude Code takes is not known here, so one that loses a tool is enough.
    guard readings.contains(where: { $0.loses(Self.tools) }) else { return nil }
    self.kind = kind
    self.text = text
    let new = text.replacingOccurrences(of: Self.oldName, with: Self.newName)
    let after: [Reading]
    if case .hook = kind { after = Reading.matcher(new) } else { after = [Reading.rule(new)] }
    self.new = new != text && after.contains { $0.reachesNew(Self.tools) } ? new : nil
  }

  /// One way to tell which names a text is about; nothing for a text that is no valid pattern.
  private struct Reading {
    let reaches: ((String) -> Bool)?
    /// Whether a text that cannot be read as a pattern is about tools of this kind at all.
    var isAboutTools = false

    func loses(_ tools: [String]) -> Bool {
      guard let reaches else { return isAboutTools }
      return tools.contains { reaches("\(oldName)__\($0)") && !reaches("\(newName)__\($0)") }
    }

    func reachesNew(_ tools: [String]) -> Bool { reaches.map { reaches in tools.contains { reaches("\(newName)__\($0)") } } ?? false }

    /// A rule of `permissions`: a name, a server's, or either with `*` for a part of it.
    static func rule(_ text: String) -> Reading {
      // What it says of the arguments does not change which tool it is about.
      let text = text.prefix { $0 != "(" }
      let pattern = text.split(separator: "*", omittingEmptySubsequences: false).map {
        NSRegularExpression.escapedPattern(for: String($0))
      }.joined(separator: ".*")
      return Reading(reaches: { $0.range(of: "^(?:\(pattern))(?:__.*)?$", options: .regularExpression) != nil })
    }

    /// The matcher of a hook: everything when it is empty or `*`, else a pattern found anywhere in the name; one with nothing
    /// but names can also be a list of them.
    static func matcher(_ text: String) -> [Reading] {
      if text.isEmpty || text == "*" { return [Reading(reaches: { _ in true })] }
      let isAboutTools = text.contains("mcp__") || text.contains("sandbox")
      let pattern = try? NSRegularExpression(pattern: text)
      let anywhere = Reading(
        reaches: pattern.map { pattern in
          { name in pattern.firstMatch(in: name, range: NSRange(name.startIndex..., in: name)) != nil }
        }, isAboutTools: isAboutTools)
      guard text.range(of: "^[A-Za-z0-9_|, -]+$", options: .regularExpression) != nil else { return [anywhere] }
      let names = Set(text.split { $0 == "|" || $0 == "," }.map { $0.trimmingCharacters(in: .whitespaces) })
      return [Reading(reaches: { names.contains($0) }), anywhere]
    }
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

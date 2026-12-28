// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// One thing a policy allows and the one before it did not. A usual value that is higher is none: a run could have
/// asked for it.
public enum PolicyLoosening: Equatable, Sendable {
  case more(PolicyNumber, from: UInt64, to: UInt64)
  /// More runs at once; nothing is as many as the machine has room for.
  case moreAtOnce(from: UInt64, to: UInt64?)
  case added(PolicyList, [Exact])
  /// Files that were left out of every run and no longer are.
  case unmasked([Exact])
  case startsContainers
  /// A person may be asked to let a run start the container system, where nobody was.
  case asksToStart
  /// A comparison with the published packages may ask the public registries where it did not, after a person's yes when an
  /// agent wants it.
  case asksRegistry
  /// The same with no question.
  case usesRegistry
  /// The limit of the disk need no longer be a strict one.
  case softDisk
  /// A run that names no backend goes to this one, which isolates less.
  case usualBackend(Exact)
  /// Folders whose projects `macos-native` could not run and now can, whichever keys that took.
  case opensNative([Exact])

  /// All that `after` allows more than `before`, both with every key. It asks the disk where the folders are, and
  /// blocks for that long.
  static func all(from before: JSON, to after: JSON) -> [PolicyLoosening] {
    func words(_ policy: JSON, _ list: PolicyList) -> [Exact] { policy[list.path]?.words ?? [] }
    func word(_ policy: JSON, _ choice: PolicyChoice) -> Exact? { policy[choice.path]?.word }
    var all: [PolicyLoosening] = []
    for number in PolicyNumber.Limit.allCases.map(PolicyNumber.most) + [.budget] {
      if let old = before[number.path]?.whole, let new = after[number.path]?.whole, new > old {
        all.append(.more(number, from: old, to: new))
      }
    }
    let atOnce = ["queue", "maxConcurrent"]
    // The core lets no more in, whatever the number, and that many where there is none.
    let limit = UInt64(mostAtOnce())
    func most(_ policy: JSON) -> UInt64 { min(policy[atOnce]?.whole ?? limit, limit) }
    if let old = before[atOnce]?.whole, most(after) > most(before) {
      all.append(.moreAtOnce(from: old, to: after[atOnce]?.whole))
    }
    for list in [PolicyList.backends, .networks, .images, .projectPaths, .nativePaths] {
      let old = Set(words(before, list))
      let new = words(after, list).filter { !old.contains($0) }
      if !new.isEmpty { all.append(.added(list, new)) }
    }
    let masks = Set(words(after, .masks))
    let unmasked = words(before, .masks).filter { !masks.contains($0) }
    if !unmasked.isEmpty { all.append(.unmasked(unmasked)) }
    switch (word(before, .containerService), word(after, .containerService)) {
    case ("start"?, _): break
    case (_, "start"?): all.append(.startsContainers)
    case ("never"?, let word) where word != "never": all.append(.asksToStart)
    default: break
    }
    if word(before, .disk) == "hard", word(after, .disk) != "hard" { all.append(.softDisk) }
    // The core leaves this key out when it is "ask", and a file can leave it out as well.
    func asks(_ policy: JSON) -> Int { ["never", "ask"].firstIndex(of: policy[["verifyNetwork"]]?.word ?? "ask") ?? 2 }
    if asks(after) > asks(before) { all.append(asks(after) == 1 ? .asksRegistry : .usesRegistry) }
    let native: Exact = "macos-native"
    if word(after, .backend) == native, word(before, .backend) != native { all.append(.usualBackend(native)) }
    // The core gives `macos-native` a project that is under one of both lists, and none under a strict disk.
    func reach(_ policy: JSON) -> [Exact] {
      guard words(policy, .backends).contains(native), word(policy, .disk) != "hard" else { return [] }
      let projects = words(policy, .projectPaths).map(\.resolved)
      return words(policy, .nativePaths).map(\.resolved).flatMap { native in
        projects.compactMap { project in
          native.isIn(project) ? native : project.isIn(native) ? project : nil
        }
      }
    }
    let old = reach(before)
    let opened = reach(after).filter { folder in !old.contains { folder.isIn($0) } }
    if !opened.isEmpty { all.append(.opensNative(opened)) }
    return all
  }
}

extension Exact {
  /// The folder this path leads to, as the core compares it: with no link in it, and each name as the disk has it.
  /// One that does not exist stays as it is, since it can come to exist.
  fileprivate var resolved: Exact {
    guard let real = realpath(text, nil) else { return self }
    defer { free(real) }
    return Exact(String(cString: real))
  }

  /// Whether this path is `folder` or in it, by their names alone.
  fileprivate func isIn(_ folder: Exact) -> Bool {
    func parts(_ path: Exact) -> [Substring.UTF8View] { path.text.utf8.split(separator: UInt8(ascii: "/")).map { Substring($0).utf8 } }
    let (inner, outer) = (parts(self), parts(folder))
    return inner.count >= outer.count && zip(inner, outer).allSatisfy { $0.elementsEqual($1) }
  }
}

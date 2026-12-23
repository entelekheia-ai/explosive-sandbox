// SPDX-License-Identifier: Apache-2.0
import Foundation

/// One thing a policy allows and the one before it did not. A value a run merely gets when it asks for nothing is
/// none: it could have asked.
public enum PolicyLoosening: Equatable, Sendable {
  case more(PolicyNumber, from: UInt64, to: UInt64)
  /// More runs at once; nothing is no limit of their count.
  case moreAtOnce(from: UInt64, to: UInt64?)
  case added(PolicyList, [String])
  /// Files that were left out of every run and no longer are.
  case unmasked([String])
  case startsContainers
  /// The limit of the disk need no longer be a strict one.
  case softDisk

  /// All that `after` allows more than `before`, both with every key.
  static func all(from before: JSON, to after: JSON) -> [PolicyLoosening] {
    func words(_ policy: JSON, _ list: PolicyList) -> [String] { policy[list.path]?.words ?? [] }
    func word(_ policy: JSON, _ choice: PolicyChoice) -> String? { policy[choice.path]?.word }
    var all: [PolicyLoosening] = []
    for number in PolicyNumber.Limit.allCases.map(PolicyNumber.most) + [.budget] {
      if let old = before[number.path]?.whole, let new = after[number.path]?.whole, new > old {
        all.append(.more(number, from: old, to: new))
      }
    }
    let atOnce = ["queue", "maxConcurrent"]
    if let old = before[atOnce]?.whole, after[atOnce]?.whole.map({ $0 > old }) ?? true {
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
    if word(after, .containerService) == "start", word(before, .containerService) != "start" {
      all.append(.startsContainers)
    }
    if word(before, .disk) == "hard", word(after, .disk) != "hard" { all.append(.softDisk) }
    return all
  }
}

// SPDX-License-Identifier: Apache-2.0
import Foundation

/// A number of the policy, shown in a unit of its own.
public enum PolicyNumber: Hashable, Sendable {
  /// What a run may ask for, up to a most.
  public enum Limit: String, CaseIterable, Sendable {
    case memory = "memoryMiB"
    case time = "timeoutMs"
    case disk = "diskMiB"
    case cpus
    case pids
    case output = "outputBytes"
  }

  /// What a run gets when it asks for nothing.
  case usual(Limit)
  case most(Limit)
  /// The memory of all runs together.
  case budget

  var path: [String] {
    switch self {
    case .usual(let limit): return [limit.rawValue, "default"]
    case .most(let limit): return [limit.rawValue, "max"]
    case .budget: return ["queue", "memoryBudgetMiB"]
    }
  }

  /// How many of the file's units one of the shown ones is: time is shown in seconds and output in MiB.
  private var scale: Decimal {
    switch self {
    case .usual(.time), .most(.time): return 1000
    case .usual(.output), .most(.output): return 1_048_576
    default: return 1
    }
  }

  /// `value`, which is in the file's unit, in the shown one. Exact, whatever the value.
  public func text(of value: UInt64) -> String {
    NSDecimalNumber(decimal: Decimal(value) / scale).description(withLocale: Locale(identifier: "en_US_POSIX"))
  }

  /// What `text` says, in the file's unit; nothing when it is not a plain number or not a whole one there.
  func value(of text: String) -> UInt64? {
    let text = text.trimmingCharacters(in: .whitespaces)
    guard text.count <= 40, text.range(of: #"^[0-9]+(\.[0-9]+)?$"#, options: .regularExpression) != nil,
      let number = Decimal(string: text, locale: Locale(identifier: "en_US_POSIX"))
    else { return nil }
    let scaled = NSDecimalNumber(decimal: number * scale).stringValue
    return UInt64(scaled)
  }
}

/// A list of words in the policy.
public enum PolicyList: Equatable, Sendable {
  case backends, images, networks, projectPaths, nativePaths, masks

  var path: [String] {
    switch self {
    case .backends: return ["backends", "allowed"]
    case .images: return ["images", "allowed"]
    case .networks: return ["networks"]
    case .projectPaths: return ["projectPaths"]
    case .nativePaths: return ["nativePaths"]
    case .masks: return ["masks"]
    }
  }
}

/// A choice in the policy.
public enum PolicyChoice: Sendable {
  case backend, image, containerService, disk

  var path: [String] {
    switch self {
    case .backend: return ["backends", "default"]
    case .image: return ["images", "default"]
    case .containerService: return ["containerService"]
    case .disk: return ["disk"]
    }
  }
}

/// A policy file as it was opened, and the edits made to it since.
///
/// Only what is edited changes: a key the file leaves out stays out, and one not known here stays as it is. A value
/// the file leaves out reads as the one that applies without it.
public struct PolicyDraft: Equatable, Sendable {
  /// Whether a run could work in a container before the edits.
  public var usesContainers: Bool { applied[PolicyList.backends.path]?.words?.contains("apple-container") == true }

  /// The text that was opened.
  let opened: Exact
  private let before: JSON
  /// The policy the core read from `opened`, with every key.
  let applied: JSON
  private var now: JSON
  /// What is in a field that was typed in.
  private var typed: [PolicyNumber: String] = [:]

  /// The draft of `opened`, for which `check_policy` answered `applied`. Nothing when either is not a JSON object.
  init?(opened: String, applied: String) {
    guard let before = JSON(text: opened), let applied = JSON(text: applied), case .object = before else { return nil }
    self.opened = Exact(opened)
    self.before = before
    self.applied = applied
    now = before
  }

  public var isEdited: Bool { now != before || !unreadable.isEmpty }

  /// The fields whose text is not a number.
  public var unreadable: Set<PolicyNumber> { Set(typed.filter { $0.key.value(of: $0.value) == nil }.keys) }

  /// The text to write: `opened` itself while nothing is edited.
  var text: String { now == before ? opened.text : now.text }

  /// What the field of `number` holds.
  public func text(of number: PolicyNumber) -> String {
    if let text = typed[number] { return text }
    return self[number.path]?.whole.map(number.text) ?? ""
  }

  /// What the field already holds is no edit: a field also gives it when it only gets the keyboard.
  public mutating func type(_ text: String, for number: PolicyNumber) {
    guard Exact(text) != Exact(self.text(of: number)) else { return }
    typed[number] = text
    if let value = number.value(of: text) { set(.unsigned(value), at: number.path) }
  }

  public func words(of list: PolicyList) -> [Exact] { self[list.path]?.words ?? [] }

  public mutating func set(_ list: PolicyList, to words: [Exact]) { set(.array(words.map(JSON.string)), at: list.path) }

  public func word(of choice: PolicyChoice) -> Exact? { self[choice.path]?.word }

  public mutating func set(_ choice: PolicyChoice, to word: Exact) { set(.string(word), at: choice.path) }

  private subscript(path: [String]) -> JSON? { now[path] ?? applied[path] }

  private mutating func set(_ value: JSON, at path: [String]) {
    // The core wants an object whole: one the file leaves out comes in with what applies for its other keys.
    if path.count > 1, now[[path[0]]] == nil, let whole = applied[[path[0]]] { now[[path[0]]] = whole }
    now[path] = value
  }
}

/// A JSON value that keeps what it does not understand, and every whole number a policy can hold.
enum JSON: Equatable, Sendable {
  case null
  case bool(Bool)
  case unsigned(UInt64)
  case signed(Int64)
  case real(Double)
  case string(Exact)
  case array([JSON])
  case object([String: JSON])

  init?(text: String) {
    guard let value = try? JSONDecoder().decode(JSON.self, from: Data(text.utf8)) else { return nil }
    self = value
  }

  var text: String {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
    // Only a number that is not finite fails, and no text holds one.
    guard let data = try? encoder.encode(self) else { return "" }
    return String(decoding: data, as: UTF8.self) + "\n"
  }

  var whole: UInt64? { if case .unsigned(let value) = self { return value } else { return nil } }

  var word: Exact? { if case .string(let word) = self { return word } else { return nil } }

  var words: [Exact]? { if case .array(let items) = self { return items.compactMap(\.word) } else { return nil } }

  /// What is at `path`; setting it makes no object on the way.
  subscript(path: [String]) -> JSON? {
    get {
      guard let key = path.first else { return self }
      guard case .object(let members) = self else { return nil }
      return members[key]?[Array(path.dropFirst())]
    }
    set {
      guard let key = path.first else {
        if let newValue { self = newValue }
        return
      }
      guard case .object(var members) = self else { return }
      if path.count == 1 { members[key] = newValue } else { members[key]?[Array(path.dropFirst())] = newValue }
      self = .object(members)
    }
  }
}

extension JSON: Codable {
  init(from decoder: any Decoder) throws {
    let value = try decoder.singleValueContainer()
    if value.decodeNil() {
      self = .null
    } else if let bool = try? value.decode(Bool.self) {
      self = .bool(bool)
    } else if let number = try? value.decode(UInt64.self) {
      self = .unsigned(number)
    } else if let number = try? value.decode(Int64.self) {
      self = .signed(number)
    } else if let number = try? value.decode(Double.self) {
      self = .real(number)
    } else if let string = try? value.decode(String.self) {
      self = .string(Exact(string))
    } else if let items = try? value.decode([JSON].self) {
      self = .array(items)
    } else {
      self = .object(try value.decode([String: JSON].self))
    }
  }

  func encode(to encoder: any Encoder) throws {
    var value = encoder.singleValueContainer()
    switch self {
    case .null: try value.encodeNil()
    case .bool(let bool): try value.encode(bool)
    case .unsigned(let number): try value.encode(number)
    case .signed(let number): try value.encode(number)
    case .real(let number): try value.encode(number)
    case .string(let string): try value.encode(string.text)
    case .array(let items): try value.encode(items)
    case .object(let members): try value.encode(members)
    }
  }
}

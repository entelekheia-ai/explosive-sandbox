// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// The policy file, as the editor has it. Every reason is text to show through `Shown.plain`.
public enum PolicyState: Equatable, Sendable {
  case reading
  /// There is no file, or the core does not read it.
  case refused(key: String?, reason: String)
  /// The file is not a valid policy. It gets no form: one could change what it does not show.
  case invalid(reason: String)
  case open(PolicyDraft)
}

/// The one owner of the edits to a policy file.
///
/// The core's calls block, so they run one at a time on a thread that is not the main one.
@MainActor public final class PolicyModel: ObservableObject {
  /// The core's calls over one file.
  struct Core: Sendable {
    var read: @Sendable () throws -> PolicyText
    /// The policy a text holds, with every key.
    var check: @Sendable (_ text: String) throws -> String
    var write: @Sendable (_ text: String) throws -> Void
  }

  @Published public private(set) var state: PolicyState = .reading
  /// Why the draft cannot be saved, or was not.
  @Published public private(set) var refusal: String?
  @Published public private(set) var isSaving = false
  /// Whether the file was changed elsewhere since it was opened, so that a save waits for `overwrite` or `reopen`.
  @Published public private(set) var isChangedElsewhere = false

  /// The text the question of `isChangedElsewhere` is about.
  private var found: String?
  /// The draft the core last accepted.
  private var accepted: PolicyDraft?
  private var isOpening = false
  private let core: Core
  private let queue = DispatchQueue(label: "explosive-sandbox.policy", qos: .userInitiated)

  init(_ core: Core) { self.core = core }

  /// The policy of the data directory at the absolute path `dataDir`.
  public convenience init(dataDir: String) {
    let path = "\(dataDir)/policy.json"
    self.init(
      Core(
        read: { try readPolicy(path: path) }, check: { try checkPolicy(text: $0) },
        write: { try writePolicy(path: path, text: $0) }))
  }

  /// The policy of this process's data directory. When there is none, reading is refused for that reason.
  public convenience init() {
    switch Result(catching: { try dataDir() }) {
    case .success(let path): self.init(dataDir: path)
    case .failure(let error):
      self.init(Core(read: { throw error }, check: { _ in throw error }, write: { _ in throw error }))
    }
  }

  public var isEdited: Bool {
    if case .open(let draft) = state { return draft.isEdited } else { return false }
  }

  /// Whether the draft has edits and the core accepts it.
  public var canSave: Bool {
    guard case .open(let draft) = state else { return false }
    return draft.isEdited && draft.unreadable.isEmpty && accepted == draft && !isSaving && !isChangedElsewhere
  }

  /// Reads the file, unless there are edits, which this never loses.
  public func refresh() async {
    guard !isEdited, !isSaving else { return }
    await open(over: false)
  }

  /// Reads the file and lets go of the edits.
  public func reopen() async {
    guard !isSaving else { return }
    await open(over: true)
  }

  private func open(over edits: Bool) async {
    guard edits || !isOpening else { return }
    isOpening = true
    defer { isOpening = false }
    let core = core
    let answer = await run { try Self.open(core) }
    // Something was typed, or saved, while the file was read.
    guard !isSaving, edits || !isEdited else { return }
    show(answer)
  }

  private func show(_ answer: Result<PolicyState, any Error>) {
    refusal = nil
    found = nil
    isChangedElsewhere = false
    accepted = nil
    switch answer {
    case .success(let opened):
      if state != opened { state = opened }
    case .failure(let error):
      let (key, reason) = Self.words(error)
      state = .refused(key: key, reason: reason)
    }
  }

  /// Changes the draft, and asks the core what it says of it. Does nothing with no draft, or during a save.
  public func edit(_ change: (inout PolicyDraft) -> Void) {
    guard case .open(let old) = state, !isSaving else { return }
    var edited = old
    change(&edited)
    let draft = edited
    guard draft != old else { return }
    state = .open(draft)
    guard draft.isEdited, draft.unreadable.isEmpty else {
      refusal = nil
      return
    }
    Task { [core] in
      let answer = await run { try core.check(draft.text) }
      // Only the last edit's answer is about what is shown.
      guard state == .open(draft) else { return }
      switch answer {
      case .success:
        accepted = draft
        refusal = nil
      case .failure(let error): refusal = Self.words(error).reason
      }
    }
  }

  /// Writes the draft, unless the file is not the one that was opened: `isChangedElsewhere` then asks.
  public func save() async {
    guard canSave, case .open(let draft) = state else { return }
    await write(draft, over: draft.opened)
  }

  /// Writes the draft over what was found in the file. It asks again when that changed meanwhile.
  public func overwrite() async {
    guard isChangedElsewhere, !isSaving, let found, case .open(let draft) = state else { return }
    await write(draft, over: found)
  }

  /// Goes back to the draft, which is kept, with nothing written.
  public func keepEditing() {
    found = nil
    isChangedElsewhere = false
  }

  private func write(_ draft: PolicyDraft, over expected: String) async {
    isSaving = true
    refusal = nil
    let core = core
    let text = draft.text
    let answer = await run { () throws -> (found: String?, state: PolicyState?) in
      let there = try core.read().text
      guard there == expected else { return (there, nil) }
      try core.write(text)
      return (nil, try Self.open(core))
    }
    isSaving = false
    switch answer {
    case .success((let there?, _)):
      found = there
      isChangedElsewhere = true
    case .success((_, let saved?)): show(.success(saved))
    case .success: break
    case .failure(let error):
      keepEditing()
      refusal = Self.words(error).reason
    }
  }

  nonisolated private static func open(_ core: Core) throws -> PolicyState {
    let file = try core.read()
    if let refusal = file.refusal { return .invalid(reason: refusal.reason) }
    guard let draft = PolicyDraft(opened: file.text, applied: try core.check(file.text)) else {
      return .invalid(reason: "The file is not a JSON object.")
    }
    return .open(draft)
  }

  nonisolated private static func words(_ error: any Error) -> (key: String?, reason: String) {
    if case CoreError.Refused(let key, let reason) = error { return (key, reason) }
    return (nil, "\(error)")
  }

  private func run<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async -> Result<T, any Error> {
    await withCheckedContinuation { done in queue.async { done.resume(returning: Result(catching: work)) } }
  }
}

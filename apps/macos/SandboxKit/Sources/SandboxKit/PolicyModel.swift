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

/// Why a save waits for a person's word.
public enum PolicyQuestion: Equatable, Sendable {
  /// The file is not the one that was opened. A yes writes over it.
  case changedElsewhere
  /// The draft allows more than the file does: each run on this Mac could use it.
  case loosens([PolicyLoosening])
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
  /// What a save waits for: `confirm`, `keepEditing` or `reopen`.
  @Published public private(set) var question: PolicyQuestion?

  /// The text of the file the question is about.
  private var found: String?
  /// The draft the core last accepted.
  private var accepted: PolicyDraft?
  private var isOpening = false
  private let core: Core
  /// The absolute path of the file, when there is a data directory.
  public let path: String?
  private let queue = DispatchQueue(label: "explosive-sandbox.policy", qos: .userInitiated)

  init(_ core: Core, path: String? = nil) {
    self.core = core
    self.path = path
  }

  /// The policy of the data directory at the absolute path `dataDir`.
  public convenience init(dataDir: String) {
    let path = "\(dataDir)/policy.json"
    self.init(
      Core(
        read: { try readPolicy(path: path) }, check: { try checkPolicy(text: $0) },
        write: { try writePolicy(path: path, text: $0) }), path: path)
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

  /// Whether a run may work in a container, by the file as it was read.
  public var usesContainers: Bool {
    if case .open(let draft) = state { return draft.usesContainers } else { return false }
  }

  /// Whether the draft has edits and the core accepts it.
  public var canSave: Bool {
    guard case .open(let draft) = state else { return false }
    return draft.isEdited && draft.unreadable.isEmpty && accepted == draft && !isSaving && question == nil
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
    question = nil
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
    guard case .open(let old) = state, !isSaving, question == nil else { return }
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

  /// Writes the draft, or asks a `question` first and writes nothing.
  public func save() async {
    guard canSave, case .open(let draft) = state else { return }
    await write(draft, over: draft.opened, allowing: [])
  }

  /// A yes to `question`, and to nothing else: another one can follow, as when the file changed meanwhile.
  public func confirm() async {
    guard let question, !isSaving, let found, case .open(let draft) = state else { return }
    if case .loosens(let more) = question {
      await write(draft, over: found, allowing: more)
    } else {
      await write(draft, over: found, allowing: [])
    }
  }

  /// Goes back to the draft, which is kept, with nothing written.
  public func keepEditing() {
    guard !isSaving else { return }
    found = nil
    question = nil
  }

  private enum Written: Sendable {
    case asks(PolicyQuestion, about: String)
    case saved(PolicyState)
  }

  private func write(_ draft: PolicyDraft, over expected: String, allowing allowed: [PolicyLoosening]) async {
    isSaving = true
    refusal = nil
    let core = core
    let answer = await run { () throws -> Written in
      let there = try core.read().text
      guard there == expected else { return .asks(.changedElsewhere, about: there) }
      let more = try Self.loosened(from: there, by: draft, core)
      guard more.isEmpty || more == allowed else { return .asks(.loosens(more), about: there) }
      try core.write(draft.text)
      return .saved(try Self.open(core))
    }
    isSaving = false
    switch answer {
    case .success(.asks(let asked, let there)):
      found = there
      question = asked
    case .success(.saved(let saved)): show(.success(saved))
    case .failure(let error):
      keepEditing()
      refusal = Self.words(error).reason
    }
  }

  /// What `draft` allows more than the file's text `there`, or than what was opened when that is not a valid policy.
  nonisolated private static func loosened(
    from there: String, by draft: PolicyDraft, _ core: Core
  ) throws -> [PolicyLoosening] {
    let before = (try? core.check(there)).flatMap(JSON.init(text:)) ?? draft.applied
    guard let after = JSON(text: try core.check(draft.text)) else { return [] }
    return PolicyLoosening.all(from: before, to: after)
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

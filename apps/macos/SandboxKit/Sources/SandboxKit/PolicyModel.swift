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
public struct PolicyQuestion: Equatable, Sendable {
  public enum Kind: Equatable, Sendable {
    /// The file is not the one that was opened. A yes writes over it.
    case changedElsewhere
    /// The draft allows more than the file does: each run on this Mac could use it.
    case loosens([PolicyLoosening])
    /// This many open sessions of version 0.2.0 refuse every run once it is written. The draft may allow more too, which
    /// is then in the list: a save asks one question.
    case locksOut(sessions: Int, and: [PolicyLoosening])
  }

  public let kind: Kind
  /// The text of the file it is about, so that the same words about another text are another question.
  let about: Exact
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
    /// How many sessions of version 0.2.0 are open.
    var oldSessions: @Sendable () -> Int = { 0 }
  }

  @Published public private(set) var state: PolicyState = .reading
  /// Why the draft cannot be saved, or was not.
  @Published public private(set) var refusal: String?
  @Published public private(set) var isSaving = false
  /// What a save waits for: `confirm`, `keepEditing` or `reopen`.
  @Published public private(set) var question: PolicyQuestion?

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
    var core = Self.core(path)
    core.oldSessions = { OldSessions.count(dataDir: dataDir) }
    self.init(core, path: path)
  }

  nonisolated static func core(_ path: String) -> Core {
    Core(
      read: { try readPolicy(path: path) }, check: { try checkPolicy(text: $0) },
      write: {
        removeLeftovers(of: path)
        try writePolicy(path: path, text: $0)
      })
  }

  /// Removes what a process that was killed while it wrote the policy at `path` left beside it: `.policy.json.<pid>.<nanos>`, of
  /// a process that is no more.
  nonisolated private static func removeLeftovers(of path: String) {
    let folder = (path as NSString).deletingLastPathComponent
    for name in (try? FileManager.default.contentsOfDirectory(atPath: folder)) ?? [] {
      guard let match = name.wholeMatch(of: #/\.policy\.json\.([0-9]+)\.[0-9]+/#), let pid = pid_t(match.1), pid > 0,
        kill(pid, 0) != 0, errno == ESRCH
      else { continue }
      // A folder of that name is none, and a link is not followed.
      unlink("\(folder)/\(name)")
    }
  }

  /// Whether the file lets a run start the container system; no when there is no file. Fails when that cannot be read.
  nonisolated static func startsContainers(_ core: Core) throws -> Bool {
    try startingDraft(core) != nil
  }

  /// Takes from the file that a run may start the container system, and changes nothing else in it. It is for a caller
  /// with no draft: what an open editor holds is neither read nor saved, and its next save finds the file changed.
  nonisolated static func refuseStartingContainers(_ core: Core) throws {
    guard var draft = try startingDraft(core) else { return }
    draft.set(.containerService, to: "refuse")
    try core.write(draft.text)
  }

  /// The file as a draft when it lets a run start the container system.
  nonisolated private static func startingDraft(_ core: Core) throws -> PolicyDraft? {
    do {
      switch try open(core) {
      case .open(let draft): return draft.word(of: .containerService) == "start" ? draft : nil
      case .invalid(let reason): throw Unreadable(reason: reason)
      case .reading, .refused: return nil
      }
    } catch CoreError.Refused(key: "setup", _) {
      return nil
    }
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

  /// Whether the file keeps every check of packages offline, as it was read.
  public var asksNoRegistry: Bool {
    if case .open(let draft) = state { return draft.asksNoRegistry } else { return false }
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

  /// Writes the draft, or asks a `question` first and writes nothing. A file that is no longer a valid policy is not
  /// written over.
  public func save() async {
    guard canSave, case .open(let draft) = state else { return }
    await write(draft, over: draft.opened, after: nil)
  }

  /// A yes to `asked`, the question that was shown. Does nothing when another one stands by now. Another one can
  /// follow, as when the file changed meanwhile.
  public func confirm(_ asked: PolicyQuestion) async {
    guard asked == question, !isSaving, case .open(let draft) = state else { return }
    await write(draft, over: asked.about, after: asked.kind)
  }

  /// Goes back to the draft, which is kept, with nothing written.
  public func keepEditing() {
    guard !isSaving else { return }
    question = nil
  }

  /// The file was changed elsewhere into one that is not a valid policy to this version.
  private struct Unreadable: Error {
    let reason: String
  }

  private enum Written: Sendable {
    case asks(PolicyQuestion)
    /// Written; what is in the file now, or why that cannot be read.
    case saved(Result<PolicyState, any Error>)
  }

  /// `yes` is the question that was answered with one.
  private func write(_ draft: PolicyDraft, over expected: Exact, after yes: PolicyQuestion.Kind?) async {
    isSaving = true
    refusal = nil
    let core = core
    let answer = await run { () throws -> Written in
      let file = try core.read()
      let there = Exact(file.text)
      // As one with a key of a newer version, which writing over it would take out.
      if let refusal = file.refusal { throw Unreadable(reason: refusal.reason) }
      guard there == expected else { return .asks(PolicyQuestion(kind: .changedElsewhere, about: there)) }
      let more = try Self.loosened(from: there.text, by: draft, core)
      let old = OldPolicy.refuses(draft.text) && !OldPolicy.refuses(there.text) ? core.oldSessions() : 0
      var kind: PolicyQuestion.Kind?
      switch yes {
      // One more session, or one less, is no other question.
      case .locksOut(_, let allowed)? where allowed == more: break
      case .loosens(let allowed)? where allowed == more && old == 0: break
      default: kind = old > 0 ? .locksOut(sessions: old, and: more) : more.isEmpty ? nil : .loosens(more)
      }
      if let kind { return .asks(PolicyQuestion(kind: kind, about: there)) }
      try core.write(draft.text)
      return .saved(Result { try Self.open(core) })
    }
    isSaving = false
    switch answer {
    case .success(.asks(let asked)): question = asked
    case .success(.saved(let saved)): show(saved)
    case .failure(let error):
      keepEditing()
      refusal = Self.words(error).reason
    }
  }

  /// What `draft` allows more than the file's text `there`.
  nonisolated private static func loosened(
    from there: String, by draft: PolicyDraft, _ core: Core
  ) throws -> [PolicyLoosening] {
    guard let before = JSON(text: try core.check(there)), let after = JSON(text: try core.check(draft.text)) else {
      throw Unreadable(reason: "it is not a JSON object")
    }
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
    if let error = error as? Unreadable {
      return (nil, "Not saved: the file was changed elsewhere, and this version of the app cannot read it: \(error.reason)")
    }
    return (nil, "\(error)")
  }

  private func run<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async -> Result<T, any Error> {
    await withCheckedContinuation { done in queue.async { done.resume(returning: Result(catching: work)) } }
  }
}

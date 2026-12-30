// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// One run with its texts made ready to draw as plain text.
public struct ShownRun: Equatable, Sendable {
  /// A text a run printed or left in a file, through `Shown.visible`.
  public struct Text: Equatable, Sendable {
    public let text: String
    /// Whether nothing is known to be missing.
    public let isWhole: Bool
  }

  /// A file the run changed.
  public struct File: Equatable, Identifiable, Sendable {
    /// Its place among the run's files.
    public let id: Int
    /// Its path on one line; empty when it was not stored.
    public let path: String
    /// Absent for a binary file.
    public let content: Text?
  }

  public private(set) var run: Run
  /// What ran, in words; absent while the run has not ended.
  public private(set) var whatRan: ShownWhatRan?
  /// The command as `Shown.command` writes it, through `Shown.visible`; absent when it was not stored.
  public let command: String?
  /// Absent while the run has not ended, and when it was never stored.
  public let stdout: Text?
  public let stderr: Text?
  public let files: [File]

  /// Whether the run waits or holds a slot.
  public var isLive: Bool { run.isLive }

  /// Takes time in proportion to the run's texts, which can be some megabytes.
  public init(_ run: Run) {
    self.run = run
    whatRan = ShownWhatRan(run)
    command = run.argv.map { Shown.visible(Shown.command($0)) }
    stdout = run.stdout.map { Text(text: Shown.visible($0.text), isWhole: $0.whole) }
    stderr = run.stderr.map { Text(text: Shown.visible($0.text), isWhole: $0.whole) }
    files = run.changedFiles.enumerated().map { at, file in
      File(
        id: at, path: Shown.plain(file.path, max: 1000),
        content: file.content.map { Text(text: Shown.visible($0), isWhole: file.whole) })
    }
  }

  /// The same run with `answers` in the place of those it was read with.
  func with(_ answers: Answers) -> ShownRun {
    var next = self
    next.run.answers = answers
    next.whatRan = ShownWhatRan(next.run)
    return next
  }
}

/// What is known of the run that was chosen.
public enum RunState: Equatable, Sendable {
  /// No run was chosen.
  case none
  /// The first read of it has not ended.
  case loading
  case found(ShownRun)
  /// The read has not ended, as when another process holds the queue's lock: whether the run still lives is not
  /// known. The next state comes when it does.
  case unanswered
  /// Neither the queue nor the journal has it. `wasLive` says that one of them had it before.
  case notFound(wasLive: Bool)
  /// The core refused to read it. Both are text to show through `Shown.plain`.
  case refused(key: String?, reason: String)
}

/// The one owner of the run that was chosen. Reads block, so they run off the main thread, one at a time.
@MainActor public final class RunModel: ObservableObject {
  struct Times: Sendable {
    /// How long a run that was live may be in neither place before it is said to be gone: the core lets go of a
    /// run's slot before it records it.
    var grace: TimeInterval = 2
    /// How long to wait before asking for it again.
    var pause: TimeInterval = 0.25
    /// How long a read may take before the state says that it does not answer, as in `QueueModel`.
    var patience: TimeInterval = 4
  }

  typealias Read = @Sendable (_ localName: String) throws -> Run?
  /// The answers kept about the run with this identifier.
  typealias Ask = @Sendable (_ id: String) throws -> Answers

  /// The `localName` of the run that was chosen.
  @Published public private(set) var selection: String?
  @Published public private(set) var state: RunState = .none

  private let read: Read
  private let ask: Ask
  private let times: Times
  private let queue = DispatchQueue(label: "explosive-sandbox.run", qos: .userInitiated)
  private var isReading = false
  private var isReadDue = false
  private var isAsking = false
  private var isAskDue = false
  private var isLive = false
  private var missingSince: Date?
  private var retry: Task<Void, Never>?
  private var patience: Task<Void, Never>?

  init(
    read: @escaping Read, ask: @escaping Ask = { _ in throw CancellationError() }, times: Times = Times()
  ) {
    self.read = read
    self.ask = ask
    self.times = times
  }

  /// A model of the runs of this process's data directory. When the environment names none, or one that is refused,
  /// every read is refused for that reason.
  public convenience init() {
    let path = Result { try dataDir() }
    self.init(
      read: { try ExplosiveSandboxCore.run(dataDir: path.get(), localName: $0) },
      ask: { try answers(dataDir: path.get(), id: $0) })
  }

  deinit {
    retry?.cancel()
    patience?.cancel()
  }

  /// Shows the run `localName`. `isLive` says that the queue was just seen to have it, so that it is not taken for
  /// one that does not exist when it ends at this moment. Choosing the run that is shown does nothing, but one that
  /// was refused, did not answer or was not found is read again.
  public func select(_ localName: String, isLive: Bool = false) {
    if localName == selection {
      switch state {
      case .found, .loading: return
      case .none, .notFound, .refused, .unanswered: break
      }
    }
    selection = localName
    state = .loading
    self.isLive = isLive
    missingSince = nil
    // Its own time, though the read before it may be the one that does not answer.
    waitForAnswer()
    refresh()
  }

  /// Lets go of the run and its texts: none is chosen.
  public func clear() {
    selection = nil
    state = .none
    retry?.cancel()
    patience?.cancel()
  }

  /// Reads the run that is shown again, as after something was written of it.
  public func readAgain() { refresh() }

  /// Asks again what is answered about the run that is shown, when it has ended. Its texts are not read again, and an
  /// answer that cannot be read now changes nothing.
  public func askAgain() {
    guard case .found(let run) = state, !run.isLive, let id = run.run.entry.id else { return }
    guard !isAsking else {
      isAskDue = true
      return
    }
    isAsking = true
    queue.async { [weak self, ask] in
      let answers = try? ask(id)
      Task { @MainActor in self?.asked(answers, about: id) }
    }
  }

  private func asked(_ answers: Answers?, about id: String) {
    isAsking = false
    // Not over another run that was chosen meanwhile.
    if let answers, case .found(let run) = state, run.run.entry.id == id, run.run.answers != answers {
      state = .found(run.with(answers))
    }
    guard isAskDue else { return }
    isAskDue = false
    askAgain()
  }

  /// Says that the queue or the journal was read, which gave `queue`. The run is read again when that can change
  /// what is shown of it, one that ended is asked about again, and a live one is not shown as live while the queue does not answer.
  public func stateChanged(_ queue: QueueState) {
    let isAnswered: Bool
    if case .unanswered = queue { isAnswered = false } else { isAnswered = true }
    switch state {
    case .found(let run) where run.isLive:
      if !isAnswered { state = .unanswered }
      refresh()
    case .found: if isAnswered { askAgain() }
    case .refused, .unanswered: refresh()
    case .notFound:
      // It was looked for before it was recorded, or before it waited.
      guard case .current(let status) = queue,
        (status.holders + status.waiters + status.recent).contains(where: { $0.localName == selection })
      else { return }
      refresh()
    default: break
    }
  }

  private func waitForAnswer() {
    patience?.cancel()
    patience = Task { [weak self, patience = times.patience] in
      guard (try? await Task.sleep(nanoseconds: UInt64(patience * 1e9))) != nil, !Task.isCancelled else { return }
      self?.state = .unanswered
    }
  }

  private func refresh() {
    guard let selection else { return }
    guard !isReading else {
      isReadDue = true
      return
    }
    isReading = true
    retry?.cancel()
    waitForAnswer()
    queue.async { [weak self, read] in
      let answer = Result { try read(selection).map(ShownRun.init) }
      Task { @MainActor in self?.finished(answer, of: selection) }
    }
  }

  private func finished(_ answer: Result<ShownRun?, any Error>, of localName: String) {
    isReading = false
    if localName == selection {
      patience?.cancel()
      show(answer)
      // Nothing about it changes any more, and a second read could meet a lock and hide it.
      if case .found(let run) = state, !run.isLive { isReadDue = false }
    }
    if isReadDue || localName != selection {
      isReadDue = false
      refresh()
    }
  }

  private func show(_ answer: Result<ShownRun?, any Error>) {
    let next: RunState
    switch answer {
    case .success(let run?):
      missingSince = nil
      isLive = run.isLive
      next = .found(run)
    case .success(nil):
      let since = missingSince ?? Date()
      missingSince = since
      if isLive, Date().timeIntervalSince(since) < times.grace {
        retry = Task { [weak self, pause = times.pause] in
          guard (try? await Task.sleep(nanoseconds: UInt64(pause * 1e9))) != nil, !Task.isCancelled else { return }
          self?.refresh()
        }
        return
      }
      next = .notFound(wasLive: isLive)
    case .failure(CoreError.Refused(let key, let reason)): next = .refused(key: key, reason: reason)
    case .failure(let error): next = .refused(key: nil, reason: "\(error)")
    }
    if next != state { state = next }
  }
}

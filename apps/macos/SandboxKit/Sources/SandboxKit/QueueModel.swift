// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// What is known of the queue and the last runs. Only `current` holds a status: once a read is refused or does not
/// answer, the last good one is not kept, since it would be taken for what is.
public enum QueueState: Equatable, Sendable {
  /// The first read has not ended.
  case reading
  /// The last read gave this.
  case current(Status)
  /// The core refused the last read, for this reason, which is about the policy key `key`, or `policy` or `setup`
  /// when it is. Both are text to show through `Shown.plain`.
  case refused(key: String?, reason: String)
  /// The read that began at `since` has not ended, as when another process holds the queue's lock. The next state
  /// comes when it does.
  case unanswered(since: Date)
}

/// The one owner of the state of a data directory.
///
/// It reads when something under `queue/` or `journal/` changes, and every two seconds while a surface of the app
/// can be seen. The core's calls block, so they run on one thread that is not the main one, and one at a time: what
/// comes during a read causes one more read after it.
@MainActor public final class QueueModel: ObservableObject {
  /// A part of the app that shows the state.
  public enum Surface: Hashable, Sendable {
    case menu, history
  }

  struct Times: Sendable {
    /// How often to read while a surface is open.
    var floor: TimeInterval = 2
    /// How long a read may take before the state says that it does not answer. The core itself waits two seconds
    /// for the journal and then refuses, which says more.
    var patience: TimeInterval = 4
  }

  typealias Read = @Sendable (_ recent: UInt32) throws -> Status
  /// Calls `onChange` on every change until what it returned is let go of.
  typealias Watch = @MainActor (_ onChange: @escaping @Sendable () -> Void) -> AnyObject?

  /// The state as last read.
  @Published public private(set) var state: QueueState = .reading

  private let read: Read
  private let watch: Watch
  private let times: Times
  private let queue = DispatchQueue(label: "explosive-sandbox.core", qos: .userInitiated)
  private var watcher: AnyObject?
  private var isStarted = false
  private var open: Set<Surface> = []
  private var covered: Set<Surface> = []
  private var clock: Task<Void, Never>?
  private var isReading = false
  private var isReadDue = false
  private var patience: Task<Void, Never>?

  init(read: @escaping Read, watch: @escaping Watch, times: Times = Times()) {
    self.read = read
    self.watch = watch
    self.times = times
  }

  /// A model of the data directory at the absolute path `dataDir`, which need not exist.
  public convenience init(dataDir: String) {
    self.init(
      read: { try ExplosiveSandboxCore.status(dataDir: dataDir, recent: $0) }, watch: Self.watch(dataDir: dataDir))
  }

  /// A model of this process's data directory. When the environment names none, or one that is refused, every read
  /// is refused for that reason.
  public convenience init() {
    switch Result(catching: { try dataDir() }) {
    case .success(let path): self.init(dataDir: path)
    case .failure(let error): self.init(read: { _ in throw error }, watch: { _ in nil })
    }
  }

  static func watch(dataDir: String) -> Watch {
    { FileWatcher(paths: ["queue", "journal"].map { "\(dataDir)/\($0)" }, onChange: $0) }
  }

  deinit {
    clock?.cancel()
    patience?.cancel()
  }

  /// Starts watching, and reads once. Does nothing the second time.
  public func start() {
    guard !isStarted else { return }
    isStarted = true
    // Before the read, so that a change during it is not missed.
    watcher = watch { [weak self] in Task { @MainActor in self?.refresh() } }
    refresh()
  }

  /// Says that `surface` is or is not open. One that opens causes a read at once. While the history is open a read
  /// gives its 250 runs, and otherwise 100, for the menu's timeline and so that many runs that end at once do not
  /// hide a long one from its notice.
  public func setOpen(_ surface: Surface, _ isOpen: Bool) {
    guard open.contains(surface) != isOpen else { return }
    if isOpen { open.insert(surface) } else { open.remove(surface) }
    keepTime()
    if isOpen { refresh() }
  }

  /// Says that nothing of `surface` can be seen although it is open, as behind another window. It then does not
  /// keep the clock going, and a read gives as many runs as before. One seen again causes a read at once.
  public func setCovered(_ surface: Surface, _ isCovered: Bool) {
    guard covered.contains(surface) != isCovered else { return }
    if isCovered { covered.insert(surface) } else { covered.remove(surface) }
    keepTime()
    if !isCovered, open.contains(surface) { refresh() }
  }

  private func keepTime() {
    if open.subtracting(covered).isEmpty {
      clock?.cancel()
      clock = nil
    } else if clock == nil {
      clock = Task { [weak self, floor = times.floor] in
        while (try? await Task.sleep(nanoseconds: UInt64(floor * 1e9))) != nil { self?.tick() }
      }
    }
  }

  /// The turn of the clock. A read at work is as good as the one it would cause.
  private func tick() {
    if !isReading { refresh() }
  }

  private func refresh() {
    guard !isReading else {
      isReadDue = true
      return
    }
    isReading = true
    let since = Date()
    patience = Task { [weak self, patience = times.patience] in
      // Cancelled is asked too: the sleep can have ended, and this wait for the main thread behind the answer.
      guard (try? await Task.sleep(nanoseconds: UInt64(patience * 1e9))) != nil, !Task.isCancelled else { return }
      self?.state = .unanswered(since: since)
    }
    let recent: UInt32 = open.contains(.history) ? 250 : 100
    queue.async { [weak self, read] in
      let answer = Result { try read(recent) }
      Task { @MainActor in self?.finished(answer) }
    }
  }

  private func finished(_ answer: Result<Status, any Error>) {
    patience?.cancel()
    isReading = false
    switch answer {
    case .success(let status): state = .current(status)
    case .failure(CoreError.Refused(let key, let reason)): state = .refused(key: key, reason: reason)
    case .failure(let error): state = .refused(key: nil, reason: "\(error)")
    }
    if isReadDue {
      isReadDue = false
      refresh()
    }
  }
}

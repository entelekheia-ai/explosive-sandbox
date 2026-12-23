// SPDX-License-Identifier: Apache-2.0
import AppKit
import ExplosiveSandboxCore

/// When "Open in Orchard" is offered for a run, and the address it opens. Orchard shows Apple's containers; given
/// the name of one that is gone it reports nothing and selects another.
///
/// `container` is asked off the main thread and once at a time, however many ask here.
@MainActor public final class Orchard {
  /// What a click gives.
  public enum Answer: Equatable, Sendable {
    /// The run's container is there: open this.
    case address(URL)
    /// The container is gone: open nothing, and say so.
    case gone
    /// Orchard is not installed, the run has no container, or `container` did not say what is running: open nothing.
    case unavailable
  }

  private let hasApplication: @MainActor () -> Bool
  private let running: @Sendable () -> Set<String>?
  private let queue = DispatchQueue(label: "explosive-sandbox.container-list", qos: .userInitiated)
  /// The question `offered` is waiting on, shared by all who ask meanwhile.
  private var asking: Task<Set<String>?, Never>?

  /// Asks macOS which application opens the links, and the `container` program which containers run.
  public convenience init() {
    self.init(
      hasApplication: {
        NSWorkspace.shared.urlForApplication(toOpen: URL(string: "orchard://container/")!) != nil
      }, running: { ContainerProgram.running() })
  }

  /// `running` may block. It gives nothing when it cannot tell.
  init(
    hasApplication: @escaping @MainActor () -> Bool, running: @escaping @Sendable () -> Set<String>?
  ) {
    self.hasApplication = hasApplication
    self.running = running
  }

  /// The `localName` of each of `entries` whose container runs and can be opened now.
  public func offered(among entries: [Entry]) async -> Set<String> {
    let candidates = entries.filter { container(of: $0) != nil }
    guard !candidates.isEmpty, hasApplication() else { return [] }
    let question = asking ?? Task { await ask() }
    asking = question
    let names = await question.value
    if asking == question { asking = nil }
    guard let names else { return [] }
    return Set(candidates.filter { names.contains(container(of: $0)!) }.compactMap(\.localName))
  }

  /// Asks again for one run, at the click.
  public func answer(for entry: Entry) async -> Answer {
    guard let name = container(of: entry), hasApplication(), let names = await ask(),
      let address = URL(string: "orchard://container/\(name)")
    else { return .unavailable }
    return names.contains(name) ? .address(address) : .gone
  }

  private func ask() async -> Set<String>? {
    await withCheckedContinuation { continuation in
      queue.async { [running] in continuation.resume(returning: running()) }
    }
  }

  /// The run's container, only when the run's name has its form: the entry is a file other processes write, and
  /// the name goes into a link.
  private func container(of entry: Entry) -> String? {
    guard entry.backend == "apple-container", let name = entry.localName, isRunName(name: name) else { return nil }
    return entry.containerName
  }
}

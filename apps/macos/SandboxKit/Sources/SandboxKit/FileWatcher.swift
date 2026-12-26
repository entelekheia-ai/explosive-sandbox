// SPDX-License-Identifier: Apache-2.0
import CoreServices
import Foundation

/// Tells when another process changed something under given directories, through FSEvents, until it is let go of.
///
/// A file written in place is told of when it is closed, not at each write, and a lock let go of is not told of.
/// What this process writes is not told of.
final class FileWatcher {
  /// What FSEvents holds for its callback.
  private final class Listener: Sendable {
    let onChange: @Sendable () -> Void
    init(_ onChange: @escaping @Sendable () -> Void) { self.onChange = onChange }
  }

  /// How long changes are gathered after the first one, which is told of at once.
  private static let latency: CFTimeInterval = 0.2

  private let stream: FSEventStreamRef
  private let listener: Listener
  private let queue = DispatchQueue(label: "explosive-sandbox.file-watcher")

  /// Watches the absolute `paths`, which need not exist yet; a directory made and left empty is not told of. `onChange` is called on a queue of its own, once for
  /// many changes. Nothing when macOS refuses the watch.
  init?(paths: [String], onChange: @escaping @Sendable () -> Void) {
    let listener = Listener(onChange)
    var context = FSEventStreamContext()
    context.info = Unmanaged.passUnretained(listener).toOpaque()
    let created = FSEventStreamCreate(
      nil,
      { _, info, _, _, _, _ in Unmanaged<Listener>.fromOpaque(info!).takeUnretainedValue().onChange() },
      &context, paths.map(Self.resolved) as CFArray, FSEventStreamEventId(kFSEventStreamEventIdSinceNow),
      Self.latency,
      // The core makes the queue's lock file when it is missing: a read would hear of itself.
      FSEventStreamCreateFlags(kFSEventStreamCreateFlagNoDefer | kFSEventStreamCreateFlagIgnoreSelf))
    guard let created else { return nil }
    FSEventStreamSetDispatchQueue(created, queue)
    guard FSEventStreamStart(created) else {
      FSEventStreamInvalidate(created)
      FSEventStreamRelease(created)
      return nil
    }
    stream = created
    self.listener = listener
  }

  deinit {
    FSEventStreamStop(stream)
    FSEventStreamInvalidate(stream)
    FSEventStreamRelease(stream)
    // Kept until after a callback that may be at work on the queue; none comes later.
    queue.async { [listener] in withExtendedLifetime(listener) {} }
  }

  /// `path` with the links of the part of it that exists resolved: FSEvents never tells of a path with a link in it.
  static func resolved(_ path: String) -> String {
    var existing = path
    var rest: [String] = []
    while existing != "/", !existing.isEmpty {
      if let real = realpath(existing, nil) {
        defer { free(real) }
        return ([String(cString: real)] + rest.reversed()).joined(separator: "/")
      }
      rest.append((existing as NSString).lastPathComponent)
      existing = (existing as NSString).deletingLastPathComponent
    }
    return path
  }
}

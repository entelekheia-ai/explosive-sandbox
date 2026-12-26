// SPDX-License-Identifier: Apache-2.0
import Foundation

/// The images Apple's `container` has on this Mac, the only ones a run can use: none is ever downloaded for it.
public struct ImageList: Equatable, Sendable {
  /// As `container image list --quiet` names them, each with its tag.
  private let names: [Exact]

  init(names: [Exact]) { self.names = names }

  /// Those a policy could name, by the shortest name each is found by.
  public var choices: [Exact] {
    names.filter { !$0.text.hasPrefix("ghcr.io/apple/containerization/") && has($0) }.map { name in
      name.text.hasSuffix(":latest") ? Exact(String(name.text.dropLast(":latest".count))) : name
    }
  }

  /// Whether a run that asks for `image` finds it, by the rule of the binary (`image_listed` in
  /// `src/backend/container.rs`): the tag is `latest` when there is none, and a digest is never found.
  public func has(_ image: Exact) -> Bool {
    var name = image.text[...]
    for prefix in ["docker.io/library/", "docker.io/"] where name.hasPrefix(prefix) {
      name = name.dropFirst(prefix.count)
      break
    }
    let last = name.split(separator: "/", omittingEmptySubsequences: false).last ?? ""
    return !name.contains("@") && names.contains(Exact(last.contains(":") ? String(name) : "\(name):latest"))
  }
}

/// The one owner of the list of images.
@MainActor public final class LocalImages: ObservableObject {
  /// Nothing before the first answer, and when `container` does not give one, as while its system is stopped.
  @Published public private(set) var list: ImageList?

  private var isAsking = false
  private let read: @Sendable () -> ImageList?
  private let queue = DispatchQueue(label: "explosive-sandbox.images", qos: .userInitiated)

  init(read: @escaping @Sendable () -> ImageList?) { self.read = read }

  public convenience init() { self.init(read: { ContainerProgram.images() }) }

  /// Asks for the images again. Does nothing while it is asking.
  public func ask() async {
    guard !isAsking else { return }
    isAsking = true
    let list = await withCheckedContinuation { done in
      queue.async { [read] in done.resume(returning: read()) }
    }
    isAsking = false
    if self.list != list { self.list = list }
  }
}

extension ContainerProgram {
  static func images() -> ImageList? { images(of: find(path: ProcessInfo.processInfo.environment["PATH"])) }

  static func images(of program: String?, within seconds: TimeInterval = 20) -> ImageList? {
    guard let program, let output = output(of: program, ["image", "list", "--quiet"], within: seconds) else { return nil }
    return ImageList(
      names: String(decoding: output, as: UTF8.self).split(separator: "\n").map { Exact(String($0)) })
  }
}

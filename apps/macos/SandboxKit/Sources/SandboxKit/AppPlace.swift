// SPDX-License-Identifier: Apache-2.0
import CryptoKit
import DiskArbitration
import Foundation
import Security

/// The app's bundle: where it is, what is in it, and whether it can be registered.
struct AppPlace: Equatable, Sendable {
  /// The absolute path of the bundle.
  let bundle: String

  var command: String { "\(bundle)/Contents/MacOS/explosive-sandbox" }
  var marketplace: String { "\(bundle)/Contents/Resources/marketplace" }

  /// Which launchers it holds, so that those of another version are signed again. They come from the same build as the
  /// rest, and are small.
  var launchers: String {
    let folder = "\(bundle)/Contents/Helpers/launchers"
    var hash = SHA256()
    for name in ((try? FileManager.default.contentsOfDirectory(atPath: folder)) ?? []).sorted() {
      hash.update(data: Data(name.utf8))
      hash.update(data: FileManager.default.contents(atPath: "\(folder)/\(name)") ?? Data())
    }
    return hash.finalize().map { String(format: "%02x", $0) }.joined()
  }

  /// Why the bundle's path will not last; nothing when it will.
  func willGo() -> String? {
    let place: String
    var volume = statfs()
    // macOS starts an app that came with a quarantine from a folder it makes for that start.
    if bundle.contains("/AppTranslocation/") {
      place = "macOS started the app from a temporary place"
    } else if statfs(bundle, &volume) != 0 {
      place = "The app is no longer where it was started from"
    } else if volume.f_flags & UInt32(MNT_RDONLY) != 0 || Self.isDiskImage(volume) {
      place = "The app is on a disk image or a disk that cannot be written"
    } else {
      return nil
    }
    return "\(place), and Claude Code needs it to stay. Move it to the Applications folder and open it there."
  }

  private static func isDiskImage(_ volume: statfs) -> Bool {
    let device = withUnsafeBytes(of: volume.f_mntfromname) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
    guard let session = DASessionCreate(nil), let disk = DADiskCreateFromBSDName(nil, session, device),
      let description = DADiskCopyDescription(disk) as? [String: Any]
    else { return false }
    return description[kDADiskDescriptionDeviceModelKey as String] as? String == "Disk Image"
  }

  /// Why `codesign --verify --deep --strict` does not accept the bundle; nothing when it does.
  func signatureProblem() -> String? {
    let answer = Program.ask(
      "/usr/bin/codesign", ["--verify", "--deep", "--strict", bundle], environment: [:], within: 60,
      errors: .apart)
    guard answer?.status != 0 else { return nil }
    let why = answer.map { String(decoding: $0.errors, as: UTF8.self) } ?? "codesign did not answer"
    return "The signature of the app is not valid, so it was changed after it was made. Install it again. \(why)"
  }

  /// Why the bundle on the disk is not the app that is open, as when another took its place; nothing when it is.
  ///
  /// The process that is open says what the bundle has to be, never the bundle itself. An app signed with a certificate asks
  /// for its signer and its identifier, so a new version of it passes. One signed ad hoc asks for its own build alone, unless
  /// whoever signed it wrote a weaker requirement in it.
  func signerProblem() -> String? {
    var own: SecCode?
    var requirement: SecRequirement?
    var code: SecStaticCode?
    var running: SecStaticCode?
    guard SecCodeCopySelf([], &own) == errSecSuccess, let own,
      // First: what is read of a process whose file is gone can be another file's.
      SecCodeCheckValidity(own, [], nil) == errSecSuccess,
      SecCodeCopyStaticCode(own, [], &running) == errSecSuccess, let running,
      SecCodeCopyDesignatedRequirement(running, [], &requirement) == errSecSuccess, let requirement,
      SecCodeCheckValidity(own, [], requirement) == errSecSuccess,
      SecStaticCodeCreateWithPath(URL(fileURLWithPath: bundle) as CFURL, [], &code) == errSecSuccess, let code,
      SecStaticCodeCheckValidity(code, [], requirement) == errSecSuccess
    else { return "The app on the disk is not the one that is open. Quit this one, and open it again." }
    return nil
  }
}

/// The link that makes the command one of the terminal's.
struct CommandLink: Equatable, Sendable {
  enum State: Equatable, Sendable {
    case absent
    case ours
    /// A link to the command in an app at another place, which may be there no longer.
    case toAnother(String)
    /// Something else, which is left as it is.
    case foreign
  }

  let path: String
  /// The command in this app.
  let command: String

  init(home: String, command: String) {
    path = "\(home)/.local/bin/explosive-sandbox"
    self.command = command
  }

  func state() -> State {
    var info = stat()
    guard lstat(path, &info) == 0 else { return errno == ENOENT ? .absent : .foreign }
    guard info.st_mode & S_IFMT == S_IFLNK,
      let target = try? FileManager.default.destinationOfSymbolicLink(atPath: path)
    else { return .foreign }
    if target == command { return .ours }
    return target.hasPrefix("/") && target.hasSuffix(".app/Contents/MacOS/explosive-sandbox")
      ? .toAnother(target) : .foreign
  }

  /// Makes the link, or points it here. Leaves what is not a link to the command as it is.
  func make() throws {
    let files = FileManager.default
    switch state() {
    case .ours, .foreign: return
    case .toAnother: try files.removeItem(atPath: path)
    case .absent:
      try files.createDirectory(
        atPath: (path as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
    }
    // It fails when something came to be there meanwhile.
    try files.createSymbolicLink(atPath: path, withDestinationPath: command)
  }
}

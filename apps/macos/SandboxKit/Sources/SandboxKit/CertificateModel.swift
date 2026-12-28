// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// The two public texts of a certificate, as the person types them.
public struct CertificateTexts: Equatable, Sendable {
  public static let mostAbout = 200
  public static let mostReading = 1000

  public var about = ""
  public var reading = ""

  public init(about: String = "", reading: String = "") {
    self.about = about
    self.reading = reading
  }

  /// Why the command would refuse them; nothing when it takes them.
  public var problem: String? {
    do {
      try checkCertificateTexts(about: about, reading: reading)
      return nil
    } catch CoreError.Refused(_, let reason) {
      return reason
    } catch {
      return "\(error)"
    }
  }
}

/// The one owner of saving certificates of runs, by the command `certificate save`. The app writes no file itself.
@MainActor public final class CertificateModel: ObservableObject {
  public enum State: Equatable, Sendable {
    /// The texts are being typed. `refusal` is why the last save did not work: text to show through `Shown.plain`.
    case editing(refusal: String?)
    case saving
    /// The absolute path of the file, and why the page beside it could not be written.
    case saved(file: String, page: String?)
  }

  enum Outcome: Equatable, Sendable {
    case saved(file: String, page: String?)
    case refused(String)
  }

  /// What a save is of. `folder` is where to, when that is not the run's repository.
  struct Request: Equatable, Sendable {
    let target: RunFolder
    let texts: CertificateTexts
    let folder: String?
    let isOffline: Bool
  }

  /// By the name of the run.
  @Published public private(set) var states: [String: State] = [:]
  /// What was typed for each run, kept until it is saved.
  @Published public private(set) var texts: [String: CertificateTexts] = [:]

  private let save: @Sendable (Request) -> Outcome

  init(save: @escaping @Sendable (Request) -> Outcome) { self.save = save }

  /// Through the command in this app, over this process's data directory.
  public convenience init() {
    let command = AppPlace(bundle: Bundle.main.bundlePath).command
    let data = Result { try dataDir() }
    self.init { request in
      do {
        return Self.save(request, command, dataDir: try data.get())
      } catch CoreError.Refused(_, let reason) {
        return .refused(reason)
      } catch {
        return .refused("\(error)")
      }
    }
  }

  /// Why `run`, one that ended, gets no certificate; nothing when the command would make one. The command decides again.
  public static func obstacle(_ run: ShownRun) -> String? {
    guard let ran = run.whatRan else { return "The run has not ended." }
    if let cannot = ran.cannot { return cannot }
    let entry = run.run.entry
    if entry.verdict != "ok" || entry.exitCode != 0 { return "The command did not end with exit code 0." }
    if !ran.isVerified { return "Only a run that a check found to be its own commit's gets one." }
    return RunFolder(run) == nil ? "The record does not name the run." : nil
  }

  /// Opens the form for `target`. Does nothing while it is being saved.
  public func open(_ target: RunFolder) {
    if states[target.run] != .saving { states[target.run] = .editing(refusal: nil) }
  }

  /// Closes the form, or takes what was saved from the screen. What was typed is kept.
  public func close(_ run: String) {
    if states[run] != .saving { states[run] = nil }
  }

  public func edit(_ run: String, _ texts: CertificateTexts) {
    guard case .editing = states[run] else { return }
    self.texts[run] = texts
  }

  /// Saves with what was typed, in the run's repository or in `folder`, and returns when that is done. Does nothing when the form is not open or
  /// the texts are not ones the command takes.
  public func save(_ target: RunFolder, to folder: String?, isOffline: Bool) async {
    let texts = texts[target.run] ?? CertificateTexts()
    guard case .editing = states[target.run], texts.problem == nil else { return }
    states[target.run] = .saving
    let request = Request(target: target, texts: texts, folder: folder, isOffline: isOffline)
    let outcome = await withCheckedContinuation { done in
      DispatchQueue.global(qos: .userInitiated).async { [save] in done.resume(returning: save(request)) }
    }
    switch outcome {
    case .saved(let file, let page):
      states[target.run] = .saved(file: file, page: page)
      self.texts[target.run] = nil
    case .refused(let why): states[target.run] = .editing(refusal: why)
    }
  }

  private struct Said: Decodable {
    struct Certificate: Decodable {
      let file: String?
      let page: String?
      let none: String?
    }
    let certificate: Certificate
  }

  /// `within` is as for a check, which the command makes when it has to.
  nonisolated static func save(
    _ request: Request, _ command: String, dataDir: String, within seconds: TimeInterval = 1800
  ) -> Outcome {
    let (target, texts) = (request.target, request.texts)
    // With `=`, so that a text that begins with a dash is a text.
    var arguments = [
      "--data", dataDir, "certificate", "save", "--run", target.run, "--repo", target.path, "--about=\(texts.about)",
      "--reading=\(texts.reading)",
    ]
    if let folder = request.folder { arguments.append("--to=\(folder)") }
    if request.isOffline { arguments.append("--offline") }
    let said = Program.ask(command, arguments, environment: Program.environment(home: Program.accountHome()), within: seconds)
    let answer = said.flatMap { try? JSONDecoder().decode(Said.self, from: $0.output) }?.certificate
    if said?.status == 0, let file = answer?.file { return .saved(file: file, page: answer?.page) }
    return .refused(answer?.none ?? "The command did not answer, so it is not known whether a certificate was written.")
  }
}

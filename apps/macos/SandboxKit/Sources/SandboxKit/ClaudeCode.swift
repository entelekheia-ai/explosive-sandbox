// SPDX-License-Identifier: Apache-2.0
import Foundation

/// The `claude` command, asked and told only through its own answers. Every call blocks.
struct ClaudeCode: Sendable {
  /// Why a call gave no answer to go on with. The reason is text to show through `Shown.plain`.
  struct Failure: Error, Equatable { let reason: String }
  /// The version there is older than `least`.
  struct TooOld: Error, Equatable { let reason: String }

  /// The oldest version the app's plugin was tried with.
  static let least = [2, 1, 354]
  /// The marketplace in the app's bundle, and its plugin.
  static let marketplace = "entelekheia-explosive-sandbox"
  static let plugin = "explosive-sandbox@entelekheia-explosive-sandbox"
  /// The plugin of the versions before the app.
  static let oldPlugin = "explosive-sandbox@entelekheia"

  let program: String
  /// The folder it is started in: from a project's, it would also speak of that project's settings.
  let home: String
  /// The folder of its configuration when it is not the usual one.
  var configuration: String? = nil
  var seconds: TimeInterval = 60

  /// The places it is looked for, in order. Never the `PATH`, which can start with a folder of a project.
  static func places(home: String) -> [String] {
    ["\(home)/.local/bin", "/opt/homebrew/bin", "/usr/local/bin", "\(home)/.claude/local"].map { "\($0)/claude" }
  }

  /// `chosen` while it can be started, else the first of `places` that can.
  static func find(chosen: String?, places: [String]) -> String? {
    ([chosen].compactMap { $0 } + places).first(where: isProgram)
  }

  static func isProgram(_ path: String) -> Bool {
    var isFolder: ObjCBool = false
    return FileManager.default.fileExists(atPath: path, isDirectory: &isFolder) && !isFolder.boolValue
      && FileManager.default.isExecutableFile(atPath: path)
  }

  /// Its version, as `2.1.358`. Throws `TooOld` for one older than `least`, and `Failure` when it does not say one.
  func version() throws -> String {
    let said = try ask(["--version"])
    let version = said.prefix { $0.isNumber || $0 == "." }
    let numbers = version.split(separator: ".", omittingEmptySubsequences: false).map { Int($0) }
    guard numbers.count == 3, !numbers.contains(nil) else { throw unread(["--version"], said) }
    guard !numbers.compactMap({ $0 }).lexicographicallyPrecedes(Self.least) else {
      throw TooOld(
        reason: "Claude Code is version \(version), and the plugin needs \(Self.words(Self.least)) or later. "
          + "Update it, and try again.")
    }
    return String(version)
  }

  private static func words(_ version: [Int]) -> String { version.map(String.init).joined(separator: ".") }

  struct Marketplace: Decodable, Equatable {
    let name: String
    /// The folder it is read from; absent for one that is read from elsewhere.
    let path: String?
  }

  func marketplaces() throws -> [Marketplace] { try read(["plugin", "marketplace", "list", "--json"]) }

  /// One installation of a plugin.
  struct Installed: Decodable, Equatable {
    let id: String
    let scope: String?
    let enabled: Bool?
    /// The folder it is loaded from, when that is not a copy.
    let readFromFolder: String?
    /// Why it does not load.
    let errors: [String]?
    /// The project it is installed for, when it is for one.
    let projectPath: String?
  }

  func plugins() throws -> [Installed] { try read(["plugin", "list", "--json"]) }

  struct Option: Equatable, Sendable {
    /// What applies: the value that is set, or the default.
    let value: String
    let isSet: Bool
  }

  private struct Configuration: Decodable {
    let inputs: [String: JSON]
    let configured: [String]
    let unconfigured: [String]
  }

  /// The options `names` of the plugin `id`, each with the values it can have.
  ///
  /// Fails when one is not known for certain. `claude` leaves out an option that the installed manifest does not declare,
  /// whether or not it is set, and prints the default for one whose stored value it does not take; that one alone is in
  /// both of its lists.
  func options(of id: String, _ names: [String: [String]]) throws -> [String: Option] {
    let configuration: Configuration = try read(["plugin", "configure", id, "--json"])
    var options: [String: Option] = [:]
    for (name, values) in names {
      let isSet = configuration.configured.contains(name)
      guard isSet != configuration.unconfigured.contains(name),
        let value = configuration.inputs[name]?.word?.text, values.contains(value)
      else {
        throw Failure(
          reason: "The option \(name) of \(id) cannot be read. In Claude Code, `/plugin` shows it and sets it again.")
      }
      options[name] = Option(value: value, isSet: isSet)
    }
    return options
  }

  /// Registers the marketplace in `folder`, in the place of another of its name.
  func addMarketplace(_ folder: String) throws { try tell(["plugin", "marketplace", "add", folder, "--json"]) }

  /// Installs the plugin `id` for the user, or turns it on, and sets `options`.
  func install(_ id: String, options: [String: String]) throws {
    let configs = options.sorted { $0.key < $1.key }.flatMap { ["--config", "\($0.key)=\($0.value)"] }
    let arguments = ["plugin", "install", id, "--scope", "user"] + configs + ["--json"]
    let answer = try tell(arguments)
    // It succeeds also when it does not take the options.
    guard options.isEmpty || answer.configApplied == true else {
      throw Failure(reason: "The plugin was installed without its options: \(answer.message ?? "")")
    }
  }

  func disable(_ id: String) throws { try tell(["plugin", "disable", id, "--scope", "user", "--json"]) }

  func uninstall(_ id: String) throws { try tell(["plugin", "uninstall", id, "--scope", "user", "--json"]) }

  private struct Outcome: Decodable {
    let outcome: String
    let message: String?
    let configApplied: Bool?
  }

  @discardableResult private func tell(_ arguments: [String]) throws -> Outcome {
    let said = try ask(arguments)
    guard let outcome = Self.outcome(said) else { throw unread(arguments, said) }
    guard outcome.outcome == "ok" else { throw failed(arguments, outcome.message ?? said) }
    return outcome
  }

  /// The answer to a command that changes something is its last line.
  private static func outcome(_ said: String) -> Outcome? {
    said.split(whereSeparator: \.isNewline).last.flatMap {
      try? JSONDecoder().decode(Outcome.self, from: Data($0.utf8))
    }
  }

  private func read<T: Decodable>(_ arguments: [String]) throws -> T {
    let said = try ask(arguments)
    guard let answer = try? JSONDecoder().decode(T.self, from: Data(said.utf8)) else { throw unread(arguments, said) }
    return answer
  }

  /// What it prints when it exits with 0.
  private func ask(_ arguments: [String]) throws -> String {
    var environment = Program.environment(home: home)
    // An app has no `PATH` of the user's, and one kind of installation needs a `node` that is in these places.
    environment["PATH"] = "\((program as NSString).deletingLastPathComponent):/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
    if let configuration { environment["CLAUDE_CONFIG_DIR"] = configuration }
    let answer = Program.ask(
      program, arguments, environment: environment, in: home, within: seconds, atMost: 8 << 20, errors: .apart)
    guard let answer else {
      throw failed(arguments, "it did not start, or was not done after \(Int(seconds)) seconds")
    }
    let said = String(decoding: answer.output, as: UTF8.self)
    guard answer.status == 0 else {
      let errors = String(decoding: answer.errors, as: UTF8.self)
      throw failed(arguments, Self.outcome(said)?.message ?? (errors.isEmpty ? said : errors))
    }
    return said
  }

  private func failed(_ arguments: [String], _ why: String) -> Failure {
    Failure(reason: "`claude \(arguments.joined(separator: " "))` failed: \(why)")
  }

  private func unread(_ arguments: [String], _ said: String) -> Failure {
    Failure(reason: "`claude \(arguments.joined(separator: " "))` gave an answer that cannot be read: \(said)")
  }
}

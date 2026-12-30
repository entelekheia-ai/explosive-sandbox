// SPDX-License-Identifier: Apache-2.0
import ExplosiveSandboxCore
import Foundation

/// A step of connecting, in the order they are done.
public enum ConnectStep: CaseIterable, Equatable, Sendable {
  case marketplace, policy, plugin, oldPlugin, setup, link
}

/// Why there is nothing to connect with. Every reason is text to show through `Shown.plain`.
public enum ConnectStop: Error, Equatable, Sendable {
  /// The app cannot be registered from where it is, or as it is.
  case app(String)
  case noClaude
  /// The program that is there did not answer as `claude`.
  case notClaude(String)
  /// The old plugin is installed only for the project at `path`, where alone its options can be read. `scope` is a word of
  /// `claude plugin uninstall`.
  case onlyForProject(path: String, scope: String)
  case failed(String)
}

/// What was found on this Mac, on which the steps depend.
public struct ConnectFindings: Equatable, Sendable {
  /// A folder that Connect works in and that is not where it usually is.
  public struct Folder: Equatable, Sendable {
    public enum Kind: Equatable, Sendable { case configuration, data }
    public let kind: Kind
    public let path: String
  }

  static func unusual(home: String, configuration: String?, dataDir: String) -> [Folder] {
    [
      configuration.map { ($0, "\(home)/.claude", Folder.Kind.configuration) },
      (dataDir, "\(home)/Library/Application Support/explosive-sandbox", .data),
    ].compactMap { $0 }.filter { realPath($0.0) ?? $0.0 != realPath($0.1) ?? $0.1 }.map { Folder(kind: $0.2, path: $0.0) }
  }

  /// The options of the plugin before the app.
  struct Old: Equatable, Sendable {
    let secure: ClaudeCode.Option
    let containerService: ClaudeCode.Option
  }

  enum Registered: Equatable, Sendable {
    case nowhere
    case here
    /// At a folder, or from somewhere that is none.
    case elsewhere(String?)
  }

  enum Plugin: Equatable, Sendable {
    case absent
    /// It is turned off, does not load, or its options cannot be read before its marketplace is there.
    case broken
    case whole(secure: ClaudeCode.Option)
  }

  public let version: String
  /// The folders of Claude Code's configuration and of the data that are not the usual ones.
  public let unusualFolders: [Folder]
  let program: String
  let registered: Registered
  let plugin: Plugin
  /// Nothing when it is not installed for the user.
  let old: Old?
  /// The projects the old plugin is installed for, which stay as they are.
  public let oldProjects: [String]
  /// Whether the policy lets a run start the container system.
  let policyStarts: Bool
  let isSetUp: Bool
  let link: CommandLink.State
  /// Rules that name the old tools; nothing when the settings cannot be read.
  public let oldRules: [OldRule]?

  /// What `secure` is to be: on when either plugin has it on.
  var secure: ClaudeCode.Option? {
    if case .whole(let mine) = plugin { return Self.stricter(old?.secure, mine) }
    return old?.secure
  }

  static func stricter(_ one: ClaudeCode.Option?, _ other: ClaudeCode.Option?) -> ClaudeCode.Option? {
    [one, other].compactMap { $0 }.first { $0.value == "true" } ?? one ?? other
  }

  func needs(_ step: ConnectStep) -> Bool {
    switch step {
    case .marketplace: return registered != .here
    case .plugin:
      // One that loads from another copy of the app is not looked at further.
      guard registered == .here, case .whole(let mine) = plugin else { return true }
      return mine.value != secure?.value
    case .policy: return old?.containerService.value == "refuse" && policyStarts
    case .oldPlugin: return old != nil
    case .setup: return !isSetUp
    case .link: return link != .ours && link != .foreign
    }
  }

  /// What the step will do, or why it has nothing to do.
  func words(_ step: ConnectStep) -> String {
    switch step {
    case .marketplace:
      switch registered {
      case .nowhere: return "It is a folder in the app, so an update of the app updates the plugin."
      case .here: return "Already there."
      case .elsewhere: return "It is registered at another place, and will point to this app."
      }
    case .plugin:
      if !needs(step) { return "Already installed, with secure \(secure?.value == "true" ? "on" : "off")." }
      switch secure?.value {
      case "true"?: return "With secure on, as you have it: no text of a run is kept on the disk."
      case nil where plugin == .broken: return "It is there and does not load. Its options are kept."
      case nil: return "With its default options: commands and what they print are kept in the journal."
      default: return "With secure off, as you have it: commands and what they print are kept in the journal."
      }
    case .policy:
      return needs(step)
        ? "Your old plugin does not let a run start the container system, and the policy does. The policy will refuse it too."
        : "Nothing to change."
    case .oldPlugin:
      return old == nil
        ? "There is none." : "After its options were read back from the new one. Other plugins from its marketplace stay."
    case .setup:
      return isSetUp
        ? "Already done."
        : "The data folder, and a policy if there is none. In a data folder that is not the usual one, also the launchers of native runs. Nothing is downloaded."
    case .link:
      switch link {
      case .absent: return "A link at ~/.local/bin/explosive-sandbox."
      case .ours: return "Already there."
      case .toAnother: return "~/.local/bin/explosive-sandbox leads to another place, and will lead to this app."
      case .foreign: return "Something else is at ~/.local/bin/explosive-sandbox. It is left as it is."
      }
    }
  }
}

extension ConnectFindings {
  /// The place that the words of the step speak of: a path that others chose, to be shown apart from the app's own words.
  func path(_ step: ConnectStep) -> String? {
    switch (step, registered, link) {
    case (.marketplace, .elsewhere(let path), _): return path
    case (.link, _, .toAnother(let target)): return target
    default: return nil
    }
  }
}

/// Looks at one Mac, and does the steps on it. Every call blocks.
struct Connector: Sendable {
  let app: AppPlace
  let home: String
  /// The folder of Claude Code's configuration, when it is not the usual one.
  var configuration: String? = nil
  /// The absolute path of the data directory.
  let dataDir: String
  /// Where `claude` is looked for.
  let places: [String]
  /// Why the app cannot be registered from where it is, or as it is.
  let refusal: @Sendable () -> String?

  private var settings: String { "\(configuration ?? "\(home)/.claude")/settings.json" }
  private var policy: PolicyModel.Core { PolicyModel.core("\(dataDir)/policy.json") }
  private var linked: CommandLink { CommandLink(home: home, command: app.command) }

  /// What another harness starts to get the tools over MCP.
  func server() -> [String] { [linked.state() == .ours ? linked.path : app.command, "mcp"] }

  /// The two commands that connect with no `claude` at hand. They carry no option over.
  func byHand() -> [String] {
    [
      ["claude", "plugin", "marketplace", "add", app.marketplace],
      ["claude", "plugin", "install", ClaudeCode.plugin, "--scope", "user"],
    ].map(Shown.command)
  }

  private func claude(_ chosen: String?) throws -> ClaudeCode {
    // From another folder it would be another place for each program that is started.
    if let configuration, !configuration.hasPrefix("/") {
      throw ConnectStop.failed("CLAUDE_CONFIG_DIR, which this app was started with, is not an absolute path.")
    }
    guard let program = ClaudeCode.find(chosen: chosen, places: places) else { throw ConnectStop.noClaude }
    return ClaudeCode(program: program, home: home, configuration: configuration)
  }

  /// What is there. Changes nothing. `setUpWith` are the launchers of the last setup.
  func look(chosen: String?, setUpWith: String?) throws -> ConnectFindings {
    if let refusal = refusal() { throw ConnectStop.app(refusal) }
    let claude = try claude(chosen)
    let version: String
    do {
      version = try claude.version()
    } catch let old as ClaudeCode.TooOld {
      throw ConnectStop.failed(old.reason)
    } catch let failure as ClaudeCode.Failure {
      throw ConnectStop.notClaude(failure.reason)
    }
    let registered = try registered(claude)
    let plugins = try claude.plugins()
    let old = try oldOptions(claude, plugins)
    let projects = plugins.filter { $0.id == ClaudeCode.oldPlugin && $0.scope != "user" }
    let plugin = try plugin(claude, plugins, isHere: registered == .here)
    if old == nil, plugin == .absent, let project = projects.first {
      throw ConnectStop.onlyForProject(
        path: project.projectPath ?? "a project with no path", scope: project.scope == "local" ? "local" : "project")
    }
    return ConnectFindings(
      version: version, unusualFolders: ConnectFindings.unusual(home: home, configuration: configuration, dataDir: dataDir), program: claude.program, registered: registered, plugin: plugin, old: old,
      oldProjects: projects.map { $0.projectPath ?? "another scope" },
      policyStarts: old == nil ? false : try policyStarts(), isSetUp: isSetUp(with: setUpWith), link: linked.state(),
      oldRules: OldRule.all(in: settings))
  }

  /// Where the marketplace of the app's name is registered.
  func registered(chosen: String?) throws -> ConnectFindings.Registered { try registered(try claude(chosen)) }

  private func registered(_ claude: ClaudeCode) throws -> ConnectFindings.Registered {
    guard let there = try claude.marketplaces().first(where: { $0.name == ClaudeCode.marketplace }) else { return .nowhere }
    guard let path = there.path else { return .elsewhere(nil) }
    return isSame(path, app.marketplace) ? .here : .elsewhere(path)
  }

  private func isSame(_ one: String, _ other: String) -> Bool { (realPath(one) ?? one) == (realPath(other) ?? other) }

  private func installed(_ id: String, _ plugins: [ClaudeCode.Installed]) -> ClaudeCode.Installed? {
    plugins.first { $0.id == id && $0.scope == "user" }
  }

  private static let onOrOff = ["true", "false"]

  private func secure(_ claude: ClaudeCode) throws -> ClaudeCode.Option {
    try claude.options(of: ClaudeCode.plugin, ["secure": Self.onOrOff])["secure"]!
  }

  private func oldOptions(_ claude: ClaudeCode, _ plugins: [ClaudeCode.Installed]) throws -> ConnectFindings.Old? {
    guard installed(ClaudeCode.oldPlugin, plugins) != nil else { return nil }
    let options = try claude.options(
      of: ClaudeCode.oldPlugin, ["secure": Self.onOrOff, "container_service": ["refuse", "start"]])
    return .init(secure: options["secure"]!, containerService: options["container_service"]!)
  }

  private func plugin(
    _ claude: ClaudeCode, _ plugins: [ClaudeCode.Installed], isHere: Bool
  ) throws -> ConnectFindings.Plugin {
    guard let installed = installed(ClaudeCode.plugin, plugins) else { return .absent }
    // `claude` knows nothing of its options while it does not find its folder.
    guard isHere else { return (try? secure(claude)).map { .whole(secure: $0) } ?? .broken }
    guard loads(installed) else { return .broken }
    return .whole(secure: try secure(claude))
  }

  private func loads(_ plugin: ClaudeCode.Installed) -> Bool {
    plugin.enabled == true && plugin.errors?.isEmpty != false
      // It says so of each plugin that it does not load from a copy.
      && plugin.readFromFolder.map { isSame($0, "\(app.marketplace)/explosive-sandbox") } == true
  }

  private func policyStarts() throws -> Bool {
    do {
      return try PolicyModel.startsContainers(policy)
    } catch {
      throw ClaudeCode.Failure(reason: "The policy cannot be read, so it is not known what it allows. The Policy settings say why.")
    }
  }

  /// Whether the launchers of the app itself serve the data directory, as `app_serves` in `src/backend/native/launchers.rs` has it: they are signed for the usual
  /// one of the home, and for no place that a link leads to.
  private var hasOwnLaunchers: Bool {
    "\(realPath(home) ?? home)/Library/Application Support/explosive-sandbox" == realPath(dataDir) ?? dataDir
  }

  private func isSetUp(with launchers: String?) -> Bool {
    // There `setup` signs none, and no version of the app needs it again.
    if hasOwnLaunchers { return FileManager.default.fileExists(atPath: "\(dataDir)/policy.json") }
    let signed = "\(app.bundle)/Contents/Helpers/launchers"
    let names = (try? FileManager.default.contentsOfDirectory(atPath: signed)) ?? []
    return launchers == app.launchers
      && (["policy.json"] + names.map { "launchers/\($0)" }).allSatisfy {
        FileManager.default.fileExists(atPath: "\(dataDir)/\($0)")
      }
  }

  /// Does one step from what is there now, reads it back, and gives what is still missing on this Mac for a run. Throws
  /// when it cannot, and what came before stays.
  func take(_ step: ConnectStep, _ program: String) throws -> [String] {
    let claude = ClaudeCode(program: program, home: home, configuration: configuration)
    switch step {
    case .marketplace:
      try claude.addMarketplace(app.marketplace)
      guard try registered(claude) == .here else {
        throw ClaudeCode.Failure(reason: "Claude Code did not keep the folder of the app.")
      }
    case .plugin: try install(claude)
    case .policy:
      try PolicyModel.refuseStartingContainers(policy)
      guard try !policyStarts() else { throw ClaudeCode.Failure(reason: "The policy file is as it was.") }
    case .oldPlugin: try removeOld(claude)
    case .setup: return try setup()
    case .link:
      do { try linked.make() } catch { throw ClaudeCode.Failure(reason: error.localizedDescription) }
    }
    return []
  }

  private func install(_ claude: ClaudeCode) throws {
    let plugins = try claude.plugins()
    let old = try oldOptions(claude, plugins)?.secure
    let before = installed(ClaudeCode.plugin, plugins)
    let mine = before == nil ? nil : try secure(claude)
    let wanted = ConnectFindings.stricter(old, mine)
    let isSaid = old?.isSet == true || mine?.isSet == true
    do {
      try claude.install(ClaudeCode.plugin, options: isSaid ? ["secure": wanted?.value ?? "false"] : [:])
      try check(claude, secure: wanted?.value ?? "false")
    } catch let failure as ClaudeCode.Failure {
      // It can be installed and without its options, and would then write what they keep out.
      let left = mine.map { putBack(claude, secure: $0.value, isOn: before?.enabled == true) } ?? takeOut(claude)
      throw ClaudeCode.Failure(reason: "\(left) \(failure.reason)")
    }
  }

  /// Takes out the plugin that was not there before, and says what there is now.
  private func takeOut(_ claude: ClaudeCode) -> String {
    let isTakenOut = (try? claude.uninstall(ClaudeCode.plugin)) != nil
    guard let plugins = try? claude.plugins() else {
      return "It is not known whether the new plugin is active. Look at it in Claude Code with `/plugin`."
    }
    guard let left = installed(ClaudeCode.plugin, plugins) else {
      return isTakenOut ? "The new plugin was taken out again." : "The new plugin is not installed."
    }
    let secure = (try? secure(claude)).map { "with secure \(Self.word($0.value))" } ?? "and its options cannot be read"
    return "The new plugin could not be taken out again: it is \(left.enabled == false ? "turned off" : "active"), \(secure). "
      + "In Claude Code, `/plugin` turns it off."
  }

  /// Gives the plugin that was there before its `secure` back, turns it off when it was, and says what there is now.
  private func putBack(_ claude: ClaudeCode, secure before: String, isOn: Bool) -> String {
    if (try? secure(claude))?.value != before {
      try? claude.install(ClaudeCode.plugin, options: ["secure": before])
    }
    if !isOn { try? claude.disable(ClaudeCode.plugin) }
    guard let now = try? secure(claude).value, let plugins = try? claude.plugins(),
      let left = installed(ClaudeCode.plugin, plugins)
    else { return "It is not known how the plugin that was there is now. Look at it in Claude Code with `/plugin`." }
    let isAsBefore = (left.enabled == true) == isOn
    let state = "\(left.enabled == true ? "active" : "turned off")\(isAsBefore ? ", as before" : ", and was \(isOn ? "active" : "turned off")")"
    return now == before
      ? "The plugin that was there is \(state), and secure is \(Self.word(now)), as before."
      : "The plugin that was there is \(state), but secure is \(Self.word(now)), and was \(Self.word(before)). "
        + "In Claude Code, `/plugin` sets it."
  }

  private static func word(_ secure: String) -> String { secure == "true" ? "on" : "off" }

  /// Throws unless the plugin is installed, loads from this app and has this `secure`.
  private func check(_ claude: ClaudeCode, secure wanted: String) throws {
    guard let installed = installed(ClaudeCode.plugin, try claude.plugins()) else {
      throw ClaudeCode.Failure(reason: "Claude Code does not list the plugin after installing it.")
    }
    guard loads(installed) else {
      let errors = (installed.errors ?? []).joined(separator: "; ")
      throw ClaudeCode.Failure(reason: "Claude Code does not load the plugin. \(errors)")
    }
    let secure = try secure(claude).value
    guard secure == wanted else {
      throw ClaudeCode.Failure(reason: "The option secure was to be \(wanted), and came back as \(secure).")
    }
  }

  /// Compares once more just before: with the old plugin its options go.
  private func removeOld(_ claude: ClaudeCode) throws {
    guard let old = try oldOptions(claude, try claude.plugins()) else { return }
    let wanted = ConnectFindings.stricter(old.secure, try secure(claude))?.value ?? "false"
    try check(claude, secure: wanted)
    guard try old.containerService.value == "start" || !policyStarts() else {
      throw ClaudeCode.Failure(reason: "The policy lets a run start the container system, and the old plugin does not.")
    }
    try claude.uninstall(ClaudeCode.oldPlugin)
    guard installed(ClaudeCode.oldPlugin, try claude.plugins()) == nil else {
      throw ClaudeCode.Failure(reason: "Claude Code still lists the old plugin.")
    }
    try check(claude, secure: wanted)
  }

  private func setup() throws -> [String] {
    let answer = Program.ask(
      app.command, ["--data", dataDir, "setup"], environment: Program.environment(home: home), in: home, within: 120,
      errors: .apart)
    guard let answer else { throw ClaudeCode.Failure(reason: "The command did not start, or was not done in two minutes.") }
    let lines = String(decoding: answer.output, as: UTF8.self).split(separator: "\n").map(String.init)
    let failed = lines.filter { $0.hasPrefix("FAILED: ") }.map { String($0.dropFirst("FAILED: ".count)) }
    // What it says of the container system is what a run still needs, and no fault of the setup.
    let missing = failed.filter { line in ["container", "init image"].contains { line.hasPrefix($0) } }
    guard answer.status == 0 || !missing.isEmpty, missing.count == failed.count else {
      let errors = String(decoding: answer.errors, as: UTF8.self)
      throw ClaudeCode.Failure(reason: failed.first { !missing.contains($0) } ?? (errors.isEmpty ? "It gave no answer." : errors))
    }
    return missing
  }
}

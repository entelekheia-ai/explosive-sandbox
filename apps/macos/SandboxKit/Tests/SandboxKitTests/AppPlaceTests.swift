// SPDX-License-Identifier: Apache-2.0
import XCTest

@testable import SandboxKit

/// Whether the bundle on the disk is the app that is open, asked by small apps made here from the same source.
final class AppPlaceTests: XCTestCase {
  private var root = ""
  private static let identifier = "test.explosive-sandbox.place"

  override func setUpWithError() throws {
    root = try XCTUnwrap(realPath(FileManager.default.temporaryDirectory.path)) + "/place-\(UUID().uuidString)"
    try FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
  }

  override func tearDown() { try? FileManager.default.removeItem(atPath: root) }

  @discardableResult private func run(_ arguments: [String], within seconds: TimeInterval = 60) -> Program.Answer? {
    Program.ask(
      arguments[0], Array(arguments.dropFirst()), environment: Program.environment(home: NSHomeDirectory()), within: seconds,
      errors: .apart)
  }

  /// Class: who starts the app chooses the home it works in. A process reads the variable once, so another one is asked.
  func testTheHomeIsTheAccountsWhateverTheVariablesSay() throws {
    let program = "\(root)/home"
    try Data("print(Program.accountHome())".utf8).write(to: URL(fileURLWithPath: "\(root)/main.swift"))
    try compile(["Program.swift"], to: program)
    let moved = ["HOME": root, "CFFIXED_USER_HOME": root]
    let said = Program.ask(program, [], environment: moved, within: 20).map { String(decoding: $0.output, as: UTF8.self) }
    XCTAssertEqual(said, String(cString: try XCTUnwrap(getpwuid(geteuid())).pointee.pw_dir) + "\n")
  }

  /// `main.swift` with the named files of the kit.
  private func compile(_ files: [String], to program: String) throws {
    var sources = URL(fileURLWithPath: #filePath)
    for _ in 0..<3 { sources.deleteLastPathComponent() }
    let kit = sources.appendingPathComponent("Sources/SandboxKit").path
    let compiled = run(["/usr/bin/xcrun", "swiftc", "-o", program, "\(root)/main.swift"] + files.map { "\(kit)/\($0)" })
    guard compiled?.status == 0 else {
      throw XCTSkip("needs swiftc: \(String(decoding: compiled?.errors ?? Data(), as: UTF8.self))")
    }
  }

  /// An app that says what it makes of itself, runs the shell script it is given, and says it again.
  private func makeApp() throws -> String {
    let app = "\(root)/A.app"
    try FileManager.default.createDirectory(atPath: "\(app)/Contents/MacOS", withIntermediateDirectories: true)
    let main = """
      import Foundation
      let place = AppPlace(bundle: Bundle.main.bundlePath)
      func say() { print(place.signatureProblem() == nil ? "signed" : "unsigned", place.signerProblem() == nil ? "same" : "other") }
      say()
      let shell = Process()
      shell.executableURL = URL(fileURLWithPath: "/bin/sh")
      shell.arguments = ["-c", CommandLine.arguments[1]]
      try! shell.run()
      shell.waitUntilExit()
      say()
      """
    try Data(main.utf8).write(to: URL(fileURLWithPath: "\(root)/main.swift"))
    try compile(["AppPlace.swift", "Program.swift"], to: "\(app)/Contents/MacOS/A")
    let info = """
      <?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>A</string>
      <key>CFBundleIdentifier</key><string>\(Self.identifier)</string></dict></plist>
      """
    try Data(info.utf8).write(to: URL(fileURLWithPath: "\(app)/Contents/Info.plist"))
    XCTAssertEqual(run(["/usr/bin/codesign", "-f", "-s", "-", app])?.status, 0)
    return app
  }

  /// Another app of the same identifier, which says of itself that the identifier is all it takes.
  private func plant(_ app: String, requirement: String?) throws -> String {
    let planted = "\(root)/planted-\(UUID().uuidString).app"
    try FileManager.default.copyItem(atPath: app, toPath: planted)
    try FileManager.default.createDirectory(atPath: "\(planted)/Contents/Resources", withIntermediateDirectories: true)
    try Data("planted".utf8).write(to: URL(fileURLWithPath: "\(planted)/Contents/Resources/x"))
    XCTAssertEqual(run(["/usr/bin/codesign", "-f", "-s", "-"] + (requirement.map { ["-r=\($0)"] } ?? []) + [planted])?.status, 0)
    return planted
  }

  /// Class: a bundle that is believed for what it says of itself.
  func testOnlyTheAppThatIsOpenIsTakenForIt() throws {
    let app = try makeApp()
    let own = "designated => identifier \"\(Self.identifier)\""
    let swap = { (planted: String) in "mv '\(app)' '\(app).old' && mv '\(planted)' '\(app)'" }
    let back = "rm -rf '\(app)' && mv '\(app).old' '\(app)'"
    for (what, script, says, mend) in [
      ("nothing", "true", "signed same", nil),
      ("one that asks for the identifier alone", swap(try plant(app, requirement: own)), "signed other", back),
      ("one signed as any", swap(try plant(app, requirement: nil)), "signed other", back),
      ("the first deleted before", "cp -R '\(app)' '\(app).old' && rm -rf '\(app)' && mv '\(try plant(app, requirement: own))' '\(app)'", "signed other", nil),
    ] as [(String, String, String, String?)] {
      let said = run(["\(app)/Contents/MacOS/A", script]).map { String(decoding: $0.output, as: UTF8.self) }
      XCTAssertEqual(said, "signed same\n\(says)\n", what)
      if let mend { XCTAssertEqual(run(["/bin/sh", "-c", mend])?.status, 0) }
    }
  }
}

// SPDX-License-Identifier: Apache-2.0
import Foundation
@objc protocol Runner { func run(_ folder: Data, _ argv: [String], _ reply: @escaping (String) -> Void) }
func capture(_ argv: [String]) -> String {
    let p = Process(), pipe = Pipe()
    p.executableURL = URL(fileURLWithPath: argv[0])
    p.arguments = Array(argv.dropFirst())
    p.standardOutput = pipe
    p.standardError = pipe
    do { try p.run() } catch { return "  NOT STARTED: \(error.localizedDescription)" }
    let d = pipe.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    return String(decoding: d, as: UTF8.self) + "  exit \(p.terminationStatus) reason \(p.terminationReason.rawValue)"
}

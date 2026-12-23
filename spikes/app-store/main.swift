// SPDX-License-Identifier: Apache-2.0
// Spike for Plan-005, Track 1. Each line printed is one experiment: "name | result".
//   Spike probe <data-dir> <tcp-port> <unix-socket>   the experiments that need nobody
//   Spike grant <data-dir>                            asks for the folder, keeps a bookmark, reads it
//   Spike hold                                        prints its pid and sleeps, for lookup.py
//   Spike reopen                                      reads through the bookmark kept by `grant`
import AppKit
import Darwin

func say(_ name: String, _ result: String) {
    print("\(name) | \(result.replacingOccurrences(of: "\n", with: " / "))")
    fflush(stdout)
}

func run(_ name: String, _ path: String, _ args: [String]) {
    let p = Process(), pipe = Pipe()
    p.executableURL = URL(fileURLWithPath: path)
    p.arguments = args
    p.standardOutput = pipe
    p.standardError = pipe
    do { try p.run() } catch { return say(name, "NOT STARTED: \(error.localizedDescription)") }
    let out = pipe.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    say(name, "exit \(p.terminationStatus) reason \(p.terminationReason.rawValue): "
        + String(decoding: out.prefix(300), as: UTF8.self))
}

func list(_ name: String, _ dir: String) {
    do { say(name, "read: " + (try FileManager.default.contentsOfDirectory(atPath: dir)).sorted().joined(separator: ",")) }
    catch { say(name, "DENIED: \((error as NSError).userInfo[NSUnderlyingErrorKey] ?? error)") }
}

func talk(_ name: String, _ fd: Int32, _ connected: Int32) {
    guard connected == 0 else { return say(name, "connect failed: \(String(cString: strerror(errno)))") }
    var buf = [UInt8](repeating: 0, count: 64)
    let n = read(fd, &buf, 64)
    say(name, "received: " + String(decoding: buf.prefix(max(n, 0)), as: UTF8.self))
    close(fd)
}

func tcp(_ port: UInt16) {
    let fd = socket(AF_INET, SOCK_STREAM, 0)
    var a = sockaddr_in()
    a.sin_family = sa_family_t(AF_INET)
    a.sin_port = port.bigEndian
    a.sin_addr.s_addr = inet_addr("127.0.0.1")
    let r = withUnsafePointer(to: &a) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size)) }
    }
    talk("client-tcp-loopback", fd, r)
}

func unix(_ path: String) {
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    var a = sockaddr_un()
    a.sun_family = sa_family_t(AF_UNIX)
    withUnsafeMutableBytes(of: &a.sun_path) { d in path.utf8CString.withUnsafeBytes { d.copyMemory(from: $0) } }
    let r = withUnsafePointer(to: &a) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
    }
    talk("client-unix-socket", fd, r)
}

let args = CommandLine.arguments
let key = "folder"
say("home", NSHomeDirectory())
switch args.count > 1 ? args[1] : "" {
case "probe":
    say("uniffi", describe(name: "Swift"))
    run("spawn-codesign-verify", "/usr/bin/codesign", ["--verify", "--verbose", "/bin/ls"])
    let mine = NSTemporaryDirectory() + "signed-tool"
    try? FileManager.default.removeItem(atPath: mine)
    do { try FileManager.default.copyItem(atPath: "/bin/echo", toPath: mine) } catch { say("copy-tool", "\(error)") }
    run("spawn-codesign-sign", "/usr/bin/codesign", ["-s", "-", "-f", mine])
    run("spawn-signed-tool", mine, ["ran"])
    run("spawn-container-version", "/usr/local/bin/container", ["--version"])
    run("spawn-container-status", "/usr/local/bin/container", ["system", "status"])
    run("spawn-container-list", "/usr/local/bin/container", ["list", "--all"])
    list("data-dir-without-grant", args[2])
    tcp(UInt16(args[3])!)
    unix(args[4])
case "grant":
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    app.activate(ignoringOtherApps: true)
    let panel = NSOpenPanel()
    panel.canChooseDirectories = true
    panel.canChooseFiles = false
    panel.directoryURL = URL(fileURLWithPath: args[2])
    panel.message = "Spike: escolha a pasta de dados do explosive-sandbox"
    guard panel.runModal() == .OK, let url = panel.url else { say("grant", "cancelled"); exit(1) }
    list("data-dir-granted", url.path)
    do {
        let b = try url.bookmarkData(options: [.withSecurityScope, .securityScopeAllowOnlyReadAccess])
        UserDefaults.standard.set(b, forKey: key)
        UserDefaults.standard.synchronize()
        say("bookmark", "kept, \(b.count) bytes")
    } catch { say("bookmark", "FAILED: \(error)") }
case "reopen":
    guard let b = UserDefaults.standard.data(forKey: key) else { say("reopen", "no bookmark"); exit(1) }
    var stale = false
    do {
        let url = try URL(resolvingBookmarkData: b, options: .withSecurityScope, bookmarkDataIsStale: &stale)
        list("reopen-before-start", url.path)
        say("start-access", "\(url.startAccessingSecurityScopedResource()) stale \(stale)")
        list("reopen-data-dir", url.path)
        list("reopen-subfolder", url.path + "/release")
        url.stopAccessingSecurityScopedResource()
    } catch { say("reopen", "FAILED: \(error)") }
case "hold":
    say("pid", "\(getpid())")
    sleep(30)
default: say("usage", "probe | grant | reopen")
}

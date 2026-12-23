// SPDX-License-Identifier: Apache-2.0
// Host PORT OUTSIDE-DIR: runs try.sh as a child that inherits this app's sandbox, then in the service.
import Foundation
let a = CommandLine.arguments
let b = Bundle.main.bundleURL.path
let work = NSHomeDirectory() + "/work"
try? FileManager.default.createDirectory(atPath: work, withIntermediateDirectories: true)
let prefs = NSHomeDirectory() + "/Library/Preferences"
let script = b + "/Contents/Resources/try.sh", tool = b + "/Contents/Resources/tool"
// The service cannot read the app's bundle, so the script and the tool travel in the work folder.
for f in ["try.sh", "tool"] {
    try? FileManager.default.removeItem(atPath: work + "/given-" + f)
    try! FileManager.default.copyItem(atPath: b + "/Contents/Resources/" + f, toPath: work + "/given-" + f)
}
func argv(_ w: String) -> [String] { ["/bin/sh", script, w, a[1], prefs, tool, a[2]] }
print("inherit: helper signed with app-sandbox + inherit")
print(capture([b + "/Contents/MacOS/inherit"] + argv(work)))
print("own: helper signed with its own app-sandbox, started by the sandboxed app")
print(capture([b + "/Contents/MacOS/own"] + argv(work)))
print("service: XPC service with its own sandbox, no network, folder passed by bookmark")
let c = NSXPCConnection(serviceName: "local.explosive-sandbox.presigned.runner")
c.remoteObjectInterface = NSXPCInterface(with: Runner.self)
c.resume()
let done = DispatchSemaphore(value: 0)
let s = c.remoteObjectProxyWithErrorHandler { print("  xpc error: \($0)"); done.signal() } as! Runner
s.run(try! URL(fileURLWithPath: work).bookmarkData(), ["/bin/sh", work + "/given-try.sh", "@folder", a[1], prefs, work + "/given-tool", a[2]]) { print($0); done.signal() }
_ = done.wait(timeout: .now() + 20)

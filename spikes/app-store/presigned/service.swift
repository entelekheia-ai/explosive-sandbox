// SPDX-License-Identifier: Apache-2.0
// An XPC service inside the app: its own signature, so its own sandbox, apart from the app's.
import Foundation
final class Service: NSObject, Runner, NSXPCListenerDelegate {
    func listener(_ l: NSXPCListener, shouldAcceptNewConnection c: NSXPCConnection) -> Bool {
        c.exportedInterface = NSXPCInterface(with: Runner.self)
        c.exportedObject = self
        c.resume()
        return true
    }
    func run(_ folder: Data, _ argv: [String], _ reply: @escaping (String) -> Void) {
        var stale = false
        // A plain bookmark made by the app carries its access to this process; resolving it takes it.
        guard let url = try? URL(resolvingBookmarkData: folder, bookmarkDataIsStale: &stale) else { return reply("  bookmark refused") }
        reply(capture(argv.map { $0 == "@folder" ? url.path : $0 }))
    }
}
let service = Service()
let listener = NSXPCListener.service()
listener.delegate = service
listener.resume()

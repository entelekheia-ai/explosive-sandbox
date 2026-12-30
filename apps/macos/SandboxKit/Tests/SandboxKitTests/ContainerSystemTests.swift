// SPDX-License-Identifier: Apache-2.0
import Combine
import XCTest

@testable import SandboxKit

final class ContainerSystemProgramTests: XCTestCase {
  private var root = ""

  override func setUpWithError() throws {
    root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).path
    try FileManager.default.createDirectory(atPath: root, withIntermediateDirectories: true)
  }

  override func tearDown() { try? FileManager.default.removeItem(atPath: root) }

  /// A `container` that runs `script`.
  private func program(_ script: String) -> String {
    let path = "\(root)/\(UUID().uuidString)"
    FileManager.default.createFile(
      atPath: path, contents: Data("#!/bin/sh\n\(script)\n".utf8), attributes: [.posixPermissions: 0o755])
    return path
  }

  func testOnlyWhatSaysThatItRunsRuns() {
    for (script, state) in [
      (#"[ "$*" = "system status" ] && printf 'FIELD   VALUE\nstatus    running\n'"#, ContainerSystem.State.running),
      ("echo 'status  stopped'", .stopped),
      ("echo 'status not running'", .stopped),
      ("echo 'status running'; exit 1", .stopped),
      ("echo 'not registered' >&2; exit 1", .stopped),
      ("kill -9 $$", .unknown),
      ("exec sleep 5", .unknown),
    ] {
      XCTAssertEqual(ContainerProgram.systemState(of: program(script), within: 1), state, script)
    }
    XCTAssertEqual(ContainerProgram.systemState(of: nil), .notInstalled)
  }

  func testAnImageIsFoundAsTheBinaryFindsIt() throws {
    let list = try XCTUnwrap(
      ContainerProgram.images(
        of: program(
          #"[ "$*" = "image list --quiet" ] && printf 'alpine:latest\nnode:alpine\nghcr.io/a/b:1\nghcr.io/apple/containerization/vminit:0.54.0\nx@sha256:abc\n'"#)))
    XCTAssertEqual(list.choices, ["alpine", "node:alpine", "ghcr.io/a/b:1"])
    for image in list.choices { XCTAssertTrue(list.has(image), image.text) }
    // The cases of the binary's own test.
    for image in ["alpine:latest", "docker.io/library/alpine", "docker.io/node:alpine"] {
      XCTAssertTrue(list.has(Exact(image)), image)
    }
    for image in ["alpine:3.20", "node", "alpine@sha256:abc", "ghcr.io/a/b", "localhost:5000/alpine", ""] {
      XCTAssertFalse(list.has(Exact(image)), image)
    }
    // What is not known is not said to be missing.
    XCTAssertNil(ContainerProgram.images(of: program("echo alpine:latest; exit 1")))
    XCTAssertNil(ContainerProgram.images(of: nil))
  }

  func testAStartSaysWhetherAKernelMayBeDownloadedAndWhyItFailed() {
    let start = { (script: String, kernel: Bool) in
      ContainerProgram.startSystem(of: self.program(script), installsKernel: kernel, within: 1)
    }
    XCTAssertNil(start(#"[ "$*" = "system start --enable-kernel-install" ]"#, true))
    XCTAssertNil(start(#"[ "$*" = "system start --disable-kernel-install" ]"#, false))
    XCTAssertEqual(start("echo out; echo why >&2; exit 3", false), "out\nwhy")
    XCTAssertNotNil(start("exit 3", false))
    XCTAssertNotNil(start("exec sleep 5", false))
    // Its own settings and the loader's are not passed on, and the rest is.
    setenv("CONTAINER_ES_TEST", "a", 1)
    setenv("ES_TEST", "b", 1)
    defer { for name in ["CONTAINER_ES_TEST", "ES_TEST"] { unsetenv(name) } }
    XCTAssertEqual(start(#"echo "[$CONTAINER_ES_TEST$ES_TEST]"; exit 1"#, false), "[b]")
    // The progress of a download can be long, and what failed comes last.
    let long = start("head -c 3000000 /dev/zero | tr '\\0' .; echo why >&2; exit 1", true)
    XCTAssertTrue(long?.hasSuffix("why") == true)
    XCTAssertLessThanOrEqual(long?.count ?? .max, 2000)
  }
}

@MainActor final class ContainerSystemTests: XCTestCase {
  func testAStartWorkedOnlyWhenTheSystemRunsWithAKernel() async {
    for (after, kernel, said, fails) in [
      (ContainerSystem.State.running, true, String?.none, false),
      // It said it failed, and runs: what counts is that it runs.
      (.running, true, "late", false),
      (.running, false, nil, true), (.stopped, true, nil, true), (.stopped, true, "why", true),
      (.unknown, true, nil, true),
    ] {
      let started = Locked(false)
      let system = ContainerSystem(
        .init(
          state: { started.now ? after : .stopped },
          start: { _ in
            started.with { $0 = true }
            return said
          }, hasKernel: { kernel }))
      await system.ask()
      XCTAssertEqual(system.state, .stopped)
      XCTAssertNil(system.failure)
      await system.start(installsKernel: false)
      XCTAssertEqual(system.state, after)
      XCTAssertEqual(system.failure != nil, fails, "\(after) \(kernel) \(said ?? "")")
      if after != .running, let said { XCTAssertEqual(system.failure, said) }
      XCTAssertFalse(system.isStarting)
    }
  }

  /// What is asked before a start is answered about a system that is gone.
  func testAnAnswerFromBeforeAStartIsNotShown() async {
    let gate = DispatchSemaphore(value: 0)
    let asks = Locked(0)
    let system = ContainerSystem(
      .init(
        state: {
          guard asks.with({ $0 += 1; return $0 }) == 1 else { return .running }
          gate.wait()
          return .stopped
        }, start: { _ in nil }, hasKernel: { true }))
    var seen: [ContainerSystem.State?] = []
    let watching = system.$state.sink { seen.append($0) }
    let asked = Task { await system.ask() }
    await within(2, for: "the first question") { asks.now == 1 }
    let start = Task { await system.start(installsKernel: false) }
    await within(2, for: "the start") { system.isStarting }
    gate.signal()
    await asked.value
    await start.value
    XCTAssertEqual(seen, [nil, .running])
    watching.cancel()
  }

  func testASecondClickStartsNothing() async {
    let starts = Locked(0)
    let gate = DispatchSemaphore(value: 0)
    let system = ContainerSystem(
      .init(
        state: { .running },
        start: { _ in
          starts.with { $0 += 1 }
          gate.wait()
          return nil
        }, hasKernel: { true }))
    let first = Task { await system.start(installsKernel: true) }
    await within(2, for: "the start") { starts.now == 1 }
    await system.start(installsKernel: true)
    await system.ask()
    XCTAssertNil(system.state, "nothing is asked during a start")
    gate.signal()
    await first.value
    XCTAssertEqual(starts.now, 1)
    XCTAssertEqual(system.state, .running)
  }
}

// SPDX-License-Identifier: Apache-2.0
import SandboxKit
import SwiftUI

/// What is offered about Apple's container system.
public struct StartOffer: Equatable {
  let state: ContainerSystem.State?
  let hasKernel: Bool
  let isStarting: Bool
  let failure: String?

  /// Nothing when there is nothing to offer: the system runs and has a kernel, it is not known whether it runs, or
  /// no run could use it.
  @MainActor public init?(_ system: ContainerSystem, isUsed: Bool) {
    self.init(
      state: system.state, hasKernel: system.hasKernel, isStarting: system.isStarting, failure: system.failure,
      isUsed: isUsed)
  }

  init?(state: ContainerSystem.State?, hasKernel: Bool, isStarting: Bool, failure: String?, isUsed: Bool) {
    let isLacking = state == .stopped || (state == .running && !hasKernel)
    guard isUsed, isStarting || isLacking || failure != nil else { return nil }
    self.state = state
    self.hasKernel = hasKernel
    self.isStarting = isStarting
    self.failure = failure
  }
}

/// Says that the container system is stopped, and starts it with one click. A download of the kernel is a choice of its
/// own, seen beside the button.
public struct StartSystemView: View {
  private let offer: StartOffer
  private let start: (_ installsKernel: Bool) -> Void
  @State private var installsKernel = false

  public init(offer: StartOffer, start: @escaping (_ installsKernel: Bool) -> Void) {
    self.offer = offer
    self.start = start
  }

  public var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      if offer.isStarting {
        HStack(spacing: 8) {
          ProgressView().controlSize(.small)
          Text(verbatim: "Starting the container system…")
        }
        if !offer.hasKernel { Note("A download of the kernel can take some minutes.") }
      } else {
        HStack(alignment: .firstTextBaseline) {
          Message(
            title: title,
            detail: offer.state == .running
              ? "No container can run without one." : "No container can run until it starts.")
          Spacer(minLength: 8)
          Button {
            start(installsKernel && !offer.hasKernel)
            installsKernel = false
          } label: {
            Text(verbatim: "Start")
          }
          .controlSize(.small)
        }
        if !offer.hasKernel {
          Toggle(isOn: $installsKernel) {
            Text(verbatim: "Download the Linux kernel too, about 680 MB").fixedSize(horizontal: false, vertical: true)
          }
          .toggleStyle(.checkbox)
          if offer.state != .running { Note("No kernel is installed, and no container can run without one.") }
        }
        if let failure = offer.failure {
          Message(title: "It could not be started.", detail: Shown.plain(failure, max: 400), isWarning: true)
            .font(.callout)
        }
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  private var title: String {
    switch offer.state {
    case .running: return "The container system has no Linux kernel."
    case .stopped: return "The container system is stopped."
    default: return "The container system does not answer."
    }
  }
}

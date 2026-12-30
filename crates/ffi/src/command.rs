// SPDX-License-Identifier: Apache-2.0
//! The command line for a process that Swift starts. It is not of the binding: its arguments are the process's own, which need not be
//! text, and `include/ExplosiveSandboxCommand.h` declares it.

/// Does what the arguments of this process ask and returns its exit code, which is 101 after a panic, as for any Rust
/// program. Call it once, before anything starts a thread.
#[unsafe(no_mangle)]
pub extern "C" fn explosive_sandbox_command() -> i32 {
    std::panic::catch_unwind(explosive_sandbox::command).map_or(101, i32::from)
}

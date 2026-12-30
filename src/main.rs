// SPDX-License-Identifier: Apache-2.0
//! The command line as a binary of its own, for development and tests. A release has it in the app's executable.

fn main() -> std::process::ExitCode {
    explosive_sandbox::command().into()
}

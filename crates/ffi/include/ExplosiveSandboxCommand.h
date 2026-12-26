// SPDX-License-Identifier: Apache-2.0
#pragma once
#include <stdint.h>

/// Runs the command line over the arguments of this process and returns its exit code. Call it once, before anything
/// starts a thread: a bad argument, `--help` and `--version` end the process inside it.
int32_t explosive_sandbox_command(void);

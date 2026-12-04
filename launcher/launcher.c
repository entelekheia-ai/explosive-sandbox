// SPDX-License-Identifier: Apache-2.0
//
// The App Sandbox launcher: changes into the run's working directory, points HOME and TMPDIR at the
// run's own directories, then replaces itself with the program named by its fourth argument, so the program and every child it spawns inherit this
// binary's sandbox. Built once per network profile, each copy carrying its own embedded Info.plist
// (bundle id), and signed with that profile's entitlements by `explosive-sandbox setup` on the
// user's machine — never at build time.
//
// The working directory is an argument because App Sandbox resets it: a sandboxed process starts
// in its container's Data directory whatever directory it was launched from, so the chdir must
// happen here, after the sandbox applied.
//
// HOME and TMPDIR are arguments for the same reason: the sandbox rewrites both (and CFFIXED_USER_HOME)
// to the container's Data directory when the process starts, which persists between runs. Setting them
// here, after the sandbox applied, sends a tool that honours them to the run's own directories.
//
// All paths must be absolute: the launcher does no PATH lookup, so what runs is exactly what the
// caller resolved.
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
  if (argc < 5 || argv[1][0] != '/' || argv[2][0] != '/' || argv[3][0] != '/' || argv[4][0] != '/') {
    fprintf(stderr,
            "launcher: usage: launcher /absolute/cwd /absolute/home /absolute/tmp /absolute/program "
            "[args...]\n");
    return 126;
  }
  if (setenv("HOME", argv[2], 1) != 0 || setenv("CFFIXED_USER_HOME", argv[2], 1) != 0 ||
      setenv("TMPDIR", argv[3], 1) != 0) {
    fprintf(stderr, "launcher: setenv: %s\n", strerror(errno));
    return 126;
  }
  if (chdir(argv[1]) != 0) {
    fprintf(stderr, "launcher: chdir %s: %s\n", argv[1], strerror(errno));
    return 126;
  }
  execv(argv[4], argv + 4);
  fprintf(stderr, "launcher: execv %s: %s\n", argv[4], strerror(errno));
  return 127;
}

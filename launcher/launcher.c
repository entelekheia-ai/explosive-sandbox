// SPDX-License-Identifier: Apache-2.0
//
// The App Sandbox launcher: changes into the run's working directory, then replaces itself with the
// program named by its second argument, so the program and every child it spawns inherit this
// binary's sandbox. Built once per network profile, each copy carrying its own embedded Info.plist
// (bundle id), and signed with that profile's entitlements by `explosive-sandbox setup` on the
// user's machine — never at build time.
//
// The working directory is an argument because App Sandbox resets it: a sandboxed process starts
// in its container's Data directory whatever directory it was launched from, so the chdir must
// happen here, after the sandbox applied.
//
// Both paths must be absolute: the launcher does no PATH lookup, so what runs is exactly what the
// caller resolved.
#include <errno.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
  if (argc < 3 || argv[1][0] != '/' || argv[2][0] != '/') {
    fprintf(stderr, "launcher: usage: launcher /absolute/cwd /absolute/program [args...]\n");
    return 126;
  }
  if (chdir(argv[1]) != 0) {
    fprintf(stderr, "launcher: chdir %s: %s\n", argv[1], strerror(errno));
    return 126;
  }
  execv(argv[2], argv + 2);
  fprintf(stderr, "launcher: execv %s: %s\n", argv[2], strerror(errno));
  return 127;
}

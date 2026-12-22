// SPDX-License-Identifier: Apache-2.0
// The launcher reduced to its one relevant act: become the given program, inside whatever sandbox
// this binary's signature gives it.
#include <stdio.h>
#include <unistd.h>
int main(int c, char **v) {
  if (c < 2) return 126;
  execv(v[1], v + 1);
  perror("exec");
  return 127;
}

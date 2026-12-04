// SPDX-License-Identifier: Apache-2.0
//
// The App Sandbox launcher: changes into the run's working directory, points HOME and TMPDIR at the
// run's own directories, then replaces itself with the program named by its fifth argument, so the program and every child it spawns inherit this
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
// Its first argument is the host's own pid, which it must find as its parent: see `main`.
//
// All paths must be absolute: the launcher does no PATH lookup, so what runs is exactly what the
// caller resolved.
//
// A host that dies (SIGKILL, a crash) must not leave the program running with no timeout and no
// memory ceiling, so before the exec the launcher forks a watcher. The watcher stays in the
// launcher's sandbox container, waits on the host's exit (kqueue `EVFILT_PROC`), and then kills every
// process of that container — the sweep the host itself runs — until it finds none. It does not exit
// while the host lives; the host's own sweep ends it with the rest of the run. The launcher refuses
// to start the program when the watcher cannot be set up, so no run starts unwatched.
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/event.h>
#include <sys/sysctl.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

typedef int (*container_path_fn)(pid_t, char *, size_t);

// The pids of this user's processes, in a malloc'd array (the caller frees it), or NULL. This is
// sysctl and not proc_listpids because the sandbox refuses the latter.
static pid_t *list_pids(int *count) {
  int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_UID, (int)getuid()};
  for (int attempt = 0; attempt < 5; attempt++) {
    size_t len = 0;
    if (sysctl(mib, 4, NULL, &len, NULL, 0) != 0) return NULL;
    len += len / 4 + 16 * sizeof(struct kinfo_proc);
    struct kinfo_proc *procs = malloc(len);
    if (procs == NULL) return NULL;
    if (sysctl(mib, 4, procs, &len, NULL, 0) != 0) {
      free(procs);
      continue;
    }
    int n = (int)(len / sizeof(struct kinfo_proc));
    pid_t *pids = malloc((size_t)(n > 0 ? n : 1) * sizeof(pid_t));
    if (pids == NULL) {
      free(procs);
      return NULL;
    }
    for (int i = 0; i < n; i++) pids[i] = procs[i].kp_proc.p_pid;
    free(procs);
    *count = n;
    return pids;
  }
  return NULL;
}

// Kills every process of this user in the same sandbox container as the caller, except the caller,
// pass after pass until three passes in a row, over at least 50 ms, find nobody. Falls back to the
// caller's process group when the container or the process list cannot be read.
static void sweep_container(void) {
  container_path_fn path_of = (container_path_fn)dlsym(RTLD_DEFAULT, "sandbox_container_path_for_pid");
  char mine[1024], theirs[1024];
  if (path_of == NULL || path_of(getpid(), mine, sizeof mine) != 0) {
    kill(0, SIGKILL);
    return;
  }
  struct timespec start, now;
  clock_gettime(CLOCK_MONOTONIC, &start);
  int quiet = 0;
  for (;;) {
    int n = 0;
    pid_t *pids = list_pids(&n);
    if (pids == NULL) {
      kill(0, SIGKILL);
      return;
    }
    int found = 0;
    for (int i = 0; i < n; i++) {
      pid_t pid = pids[i];
      if (pid <= 0 || pid == getpid()) continue;
      if (path_of(pid, theirs, sizeof theirs) == 0 && strcmp(theirs, mine) == 0) {
        kill(pid, SIGSTOP);
        kill(pid, SIGKILL);
        found = 1;
      }
    }
    free(pids);
    clock_gettime(CLOCK_MONOTONIC, &now);
    double elapsed = (double)(now.tv_sec - start.tv_sec) + (double)(now.tv_nsec - start.tv_nsec) / 1e9;
    quiet = found ? 0 : quiet + 1;
    if (quiet >= 3 && elapsed >= 0.05) return;
  }
}

// The watcher's body. Reports on `ready` once it is registered: one byte, 1 when it is, 0 when it
// cannot be.
static void watch_host(pid_t host, int ready) {
  int nul = open("/dev/null", O_RDWR);
  if (nul >= 0) {
    dup2(nul, 0);
    dup2(nul, 1);
    dup2(nul, 2);
    if (nul > 2) close(nul);
  }
  int kq = kqueue();
  struct kevent ev;
  EV_SET(&ev, host, EVFILT_PROC, EV_ADD | EV_ONESHOT, NOTE_EXIT, 0, NULL);
  int gone = 0;
  if (kq < 0 || (kevent(kq, &ev, 1, NULL, 0, NULL) < 0 && (gone = (errno == ESRCH)) == 0)) {
    char no = 0;
    (void)!write(ready, &no, 1);
    _exit(1);
  }
  char yes = 1;
  (void)!write(ready, &yes, 1);
  close(ready);
  if (!gone) {
    // A registration made after the host exited reports ESRCH above; one made before reports here.
    while (kevent(kq, NULL, 0, &ev, 1, NULL) < 0 && errno == EINTR) {
    }
  }
  sweep_container();
  _exit(0);
}

// Forks the watcher and waits until it is registered; 0 on success. The watcher is forked twice, and
// the intermediate process exits and is reaped here, so that after the exec the program has no
// watcher among its children: a program that waits for every child must not wait for it, and cannot
// move it to another process group.
static int start_watcher(pid_t host) {
  int fds[2];
  if (pipe(fds) != 0) return -1;
  pid_t pid = fork();
  if (pid < 0) return -1;
  if (pid == 0) {
    close(fds[0]);
    pid_t watcher = fork();
    if (watcher < 0) _exit(1);
    if (watcher == 0) watch_host(host, fds[1]);
    _exit(0);
  }
  close(fds[1]);
  int status;
  while (waitpid(pid, &status, 0) < 0 && errno == EINTR) {
  }
  char ok = 0;
  ssize_t got;
  while ((got = read(fds[0], &ok, 1)) < 0 && errno == EINTR) {
  }
  close(fds[0]);
  return got == 1 && ok == 1 ? 0 : -1;
}

int main(int argc, char **argv) {
  if (argc < 6 || argv[2][0] != '/' || argv[3][0] != '/' || argv[4][0] != '/' || argv[5][0] != '/') {
    fprintf(stderr,
            "launcher: usage: launcher host-pid /absolute/cwd /absolute/home /absolute/tmp "
            "/absolute/program [args...]\n");
    return 126;
  }
  // The host names itself: a launcher whose parent is not that process was orphaned during its start,
  // and getppid() would name init, which never exits.
  char *end = NULL;
  long host = strtol(argv[1], &end, 10);
  if (end == argv[1] || *end != '\0' || host <= 1 || getppid() != (pid_t)host) {
    fprintf(stderr, "launcher: the host process %s is not this process's parent\n", argv[1]);
    return 126;
  }
  argv++;
  if (setenv("HOME", argv[2], 1) != 0 || setenv("CFFIXED_USER_HOME", argv[2], 1) != 0 ||
      setenv("TMPDIR", argv[3], 1) != 0) {
    fprintf(stderr, "launcher: setenv: %s\n", strerror(errno));
    return 126;
  }
  if (chdir(argv[1]) != 0) {
    fprintf(stderr, "launcher: chdir %s: %s\n", argv[1], strerror(errno));
    return 126;
  }
  if (start_watcher((pid_t)host) != 0) {
    fprintf(stderr, "launcher: cannot watch the host process: %s\n", strerror(errno));
    return 126;
  }
  execv(argv[4], argv + 4);
  fprintf(stderr, "launcher: execv %s: %s\n", argv[4], strerror(errno));
  return 127;
}

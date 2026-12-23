# SPDX-License-Identifier: Apache-2.0
"""Asks the kernel whether a process's sandbox lets it look up a Mach service, without calling it, so
the service need not be running. lookup.py PID NAME..."""
import ctypes, sys
lib = ctypes.CDLL("/usr/lib/libSystem.dylib")
check = lib.sandbox_check  # private: int sandbox_check(pid_t, const char *op, int filter, ...)
check.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int]
check.restype = ctypes.c_int
for name in sys.argv[2:]:
    denied = check(int(sys.argv[1]), b"mach-lookup", 2, ctypes.c_char_p(name.encode()))  # 2 = global name
    print(f"mach-lookup {name} | {'DENIED' if denied else 'allowed'}")

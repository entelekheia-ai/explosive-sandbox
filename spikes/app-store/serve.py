# SPDX-License-Identifier: Apache-2.0
"""Stand-in for an explosive-sandbox service: one TCP loopback port, one Unix socket. serve.py PORT SOCKET"""
import os, socket, sys, threading

def loop(s, word):
    while True:
        c, _ = s.accept()
        c.sendall(word)
        c.close()

t = socket.socket(); t.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
t.bind(("127.0.0.1", int(sys.argv[1]))); t.listen()
if os.path.exists(sys.argv[2]):
    os.unlink(sys.argv[2])
u = socket.socket(socket.AF_UNIX); u.bind(sys.argv[2]); u.listen()
threading.Thread(target=loop, args=(t, b"hello-tcp"), daemon=True).start()
loop(u, b"hello-unix")

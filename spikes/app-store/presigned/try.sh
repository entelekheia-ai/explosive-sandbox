# SPDX-License-Identifier: Apache-2.0
# What a command can do from where it runs. $1 work dir, $2 tcp port, $3 the app's Preferences, $4 tool,
# $5 a directory outside every grant
t() { n=$1; shift; if out=$("$@" 2>&1); then echo "  $n: yes ${out:+($(echo "$out" | head -1 | cut -c1-60))}"; else echo "  $n: NO ($(echo "$out" | tail -1 | sed 's/.*line [0-9]*: //; s/.*: \(.*: .*\)/\1/' | cut -c1-110))"; fi; }
w() { echo x > "$1/written"; }
x() { cp "$2" "$1/tool" && "$1/tool"; }
t "write in the work dir" w "$1"
t "run a binary it just wrote there" x "$1" "$4"
t "write outside" w "$5"
t "read the app's own preferences" ls "$3"
t "network to loopback" /usr/bin/nc -w 1 127.0.0.1 "$2"
t "read /opt/homebrew/bin" ls /opt/homebrew/bin

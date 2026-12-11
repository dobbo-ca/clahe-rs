#!/bin/sh
# Compares the C and Rust result dirs of the parity run (docs/parity.md): the same file names,
# the same bytes. Prints the counts per result kind.
set -eu
c=$1 rs=$2
echo "C:    $(ls "$c" | grep -c '\.out$') outputs, $(ls "$c" | grep -c '\.err$') errors"
echo "Rust: $(ls "$rs" | grep -c '\.out$') outputs, $(ls "$rs" | grep -c '\.err$') errors"
for t in "$c"/*.err; do printf '%s\n' "$(cat "$t")"; done | sort | uniq -c
if grep -l crash "$c"/*.err 2>/dev/null; then echo "clahe.c crashed on the inputs above"; exit 1; fi
diff -r "$c" "$rs"
echo "parity: identical"

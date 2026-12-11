#!/bin/sh
# The bench (docs/benchmarks.md): clahe.c (gcc -O2) against the Rust bench example on the same
# images, best of 7 runs each. Prints a Markdown table for the job summary.
set -eu
oracle8 -bench > /tmp/c.txt
oracle16 -bench >> /tmp/c.txt
bench 1 > /tmp/r1.txt
bench > /tmp/rn.txt
for f in /tmp/c.txt /tmp/r1.txt /tmp/rn.txt; do sort -o "$f" "$f"; done
echo "CPU: $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //'), $(nproc) threads"
echo
echo "| image | C ms | Rust 1 thread ms | Rust/C | Rust $(nproc) threads ms |"
echo "|---|---:|---:|---:|---:|"
join /tmp/c.txt /tmp/r1.txt | join - /tmp/rn.txt \
  | awk '{ printf "| %s | %.2f | %.2f | %.2fx | %.2f |\n", $1, $2, $3, $3 / $2, $4 }'

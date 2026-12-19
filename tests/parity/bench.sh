#!/bin/sh
# The bench (docs/benchmarks.md): clahe.c (gcc -O2) against the Rust bench example on the same
# images, and the Rust scalar tier (CLAHE_SIMD=scalar) beside the default. Three rounds, C and
# Rust in turn, each tool best of 7 per round; the table keeps the best of the rounds, so a
# noisy moment on a shared runner hurts both sides alike.
# Prints a Markdown table for the job summary.
set -eu
: > /tmp/c.txt; : > /tmp/r1.txt; : > /tmp/rn.txt; : > /tmp/rs.txt
for round in 1 2 3; do
  oracle8 -bench >> /tmp/c.txt
  oracle16 -bench >> /tmp/c.txt
  bench 1 >> /tmp/r1.txt
  bench >> /tmp/rn.txt
  CLAHE_SIMD=scalar bench 1 >> /tmp/rs.txt
done
for f in /tmp/c.txt /tmp/r1.txt /tmp/rn.txt /tmp/rs.txt; do
  sort -k1,1 -k2,2g "$f" | awk '!seen[$1]++' > "$f.best"
done
echo "CPU: $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //'), $(nproc) threads"
echo
echo "| image | C ms | Rust 1 thread ms | Rust/C | Rust $(nproc) threads ms | Rust scalar 1 thread ms | SIMD/scalar |"
echo "|---|---:|---:|---:|---:|---:|---:|"
join /tmp/c.txt.best /tmp/r1.txt.best | join - /tmp/rn.txt.best | join - /tmp/rs.txt.best \
  | awk '{ printf "| %s | %.2f | %.2f | %.2fx | %.2f | %.2f | %.2fx |\n", $1, $2, $3, $3 / $2, $4, $5, $3 / $5 }'

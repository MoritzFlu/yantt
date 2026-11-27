#!/usr/bin/env python3
"""Formats bench-typing.sh JSON (stdin) as a table."""
import json, sys
print(f"{'config':14} idle95 disp50 disp95 raf1_50 raf1_95 raf2_95  mean ms/update")
for r in json.load(sys.stdin):
    print(f"{r['label']:14} {r['idleRaf']['p95']:6} {r['dispatch']['p50']:6} {r['dispatch']['p95']:6} {r['raf1']['p50']:7} {r['raf1']['p95']:7} {r['raf2']['p95']:7}  {r['meanMs']}")

"""Smoke timing at a realistic size — not the ADR-0011 D9 benchmark.

Builds one Account→Account relationship over N accounts with E random edges,
then times a 2-hop expansion from 100 starts and a `+` reachability from one.
Prints build time, approximate memory, and walk latencies.

    python scripts/smoke_scale.py --accounts 1000000 --edges 10000000
"""

from __future__ import annotations

import argparse
import random
import statistics
import time

from arango_topology import TopologyBuilder, TopologyLimitExceeded

ACCOUNT = "urn:c#Account"
PARENT = "urn:c#parentAccount"


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--accounts", type=int, default=1_000_000)
    parser.add_argument("--edges", type=int, default=10_000_000)
    parser.add_argument("--seed", type=int, default=7)
    args = parser.parse_args()

    rng = random.Random(args.seed)
    keys = [f"acct-{i}" for i in range(args.accounts)]
    pairs = [(keys[rng.randrange(args.accounts)], keys[rng.randrange(args.accounts)])
             for _ in range(args.edges)]

    t0 = time.perf_counter()
    b = TopologyBuilder("sha256:smoke", "2026-10-22T00:00:00Z")
    b.add_class(ACCOUNT, "account", keys)
    b.add_relationship(PARENT, ACCOUNT, ACCOUNT, pairs)
    topology = b.build()
    build_s = time.perf_counter() - t0
    stats = topology.relationship_stats(PARENT)
    print(f"build: {build_s:.1f}s for {stats['edges']:,} edges "
          f"({stats['duplicates_dropped']:,} duplicates dropped); "
          f"~{topology.approx_bytes / 1e6:.0f} MB")

    starts = [keys[rng.randrange(args.accounts)] for _ in range(100)]
    for hops in (1, 2, 3):
        times, rows = [], 0
        for start in starts:
            t = time.perf_counter()
            rows = len(topology.expand(ACCOUNT, [start], [(PARENT, "out", None)] * hops, 10_000_000))
            times.append((time.perf_counter() - t) * 1e3)
        print(f"expand {hops} hop(s), one start: p50 {statistics.median(times):.3f} ms "
              f"(last start: {rows:,} rows)")

    t = time.perf_counter()
    try:
        reached = len(topology.reachable(ACCOUNT, [starts[0]], PARENT, limit=args.accounts))
        print(f"reachable +, one start: {(time.perf_counter() - t) * 1e3:.0f} ms, {reached:,} accounts")
    except TopologyLimitExceeded as exc:
        print(f"reachable +: {exc}")


if __name__ == "__main__":
    main()

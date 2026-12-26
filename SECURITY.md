# Security policy

## Supported versions

ghost-graph is before 1.0. Fixes go into the next release from `main`; there are
no maintenance branches.

## Reporting a vulnerability

Please do not open a public issue. Report it privately through GitHub's
[vulnerability reporting form](https://github.com/arango-solutions-org/ghost-graph/security/advisories/new),
with the impact, a small reproducer and the version you used. We aim to reply
within 7 days.

## Scope

In scope:

- memory unsafety, or a crash of the host process, reachable from the Python or
  Rust API;
- a walk that returns more than its `limit`, or does more work than its
  `max_visits`, without refusing;
- a published wheel that does not match its source.

Out of scope:

- **Access control.** ghost-graph has none: whoever holds a `Topology` can read
  every key in it. Restrict access in the application that holds it.
- **Expensive walks with no `max_visits`.** `limit` bounds what a walk returns,
  not what it reads. Set `max_visits` when callers are not trusted.

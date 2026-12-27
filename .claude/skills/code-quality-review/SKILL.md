---
name: code-quality-review
description: Run the periodic repo-wide quality audit of ghost-graph — duplicate code, hardwired values, security and memory safety, documentation drift from code, duplicated content across documents, and design-doc quality — across the whole tree rather than one diff. Produces a ranked report plus a remediation plan grouped into PR-sized units, and turns every mechanizable finding into a test. Use when asked for a code quality review, a codebase audit, a security review of the whole repo, a documentation audit, or a check for drift, duplication, hardcoded values or doc redundancy; and before a release. NOT for reviewing a single PR or diff — that is the built-in `/code-review`.
---

# Code Quality Review

The periodic whole-repo audit. `/code-review` looks at one change; this looks at the
codebase, in six dimensions, and is meant to be run every few weeks or before a release.

## Invocation

`/code-quality-review` — all six dimensions.
`/code-quality-review security` (or `duplication`, `hardwired`, `docs`,
`docs-duplication`, `design`) — one.

## The rule that makes it worth running

**Verify every finding against the source before reporting it, and say which ones you
executed.** A review that reports plausible findings is worse than no review: it costs a
maintainer the time it takes to discover the claim was inferred. Quote `file:line` you
have actually opened. Where a claim is reproducible, reproduce it and paste the output.
Where it is not, say what you read and what remains assumption.

**Before trusting a Python result, rebuild the extension.** `pytest` tests whichever
`_core` was last built, so a stale one gives a false red or a false green:

```sh
VIRTUAL_ENV=$PWD/.venv .venv/bin/maturin develop --release
.venv/bin/python -m pytest -q -rs tests
```

`-rs` lists skipped tests. A skipped test verified nothing; say so.

## Method

1. Read `AGENTS.md` and `docs/design.md`. They say what is deliberate.
2. Run the checks under "Verify before done" in `AGENTS.md`, so the audit starts from a
   known state.
3. Work through the dimensions. The source is small enough to read in full, so do that
   rather than sampling. If you split the work between subagents, give each one the repo
   context below and verify its headline claims yourself.
4. Rank by consequence, distinguish deliberate design from drift, skip trivia, and state
   what came up clean.

### 1. Duplicate code
Above all, **copies that have already drifted**: a guard present in one and missing in
its twin. Where to look:

- the walks in `src/topology.rs` and the analytics in `src/analytics.rs`: limit checks,
  key-space checks, and the order in which a malformed request and an oversized one are
  refused;
- `src/python.rs`, which wraps each Rust method: argument handling, defaults, and
  whether each long call releases the GIL;
- the signatures in `src/python.rs` against the stubs in `python/ghost_graph/_core.pyi`;
- the check steps in `ci.yml` against those in `publish.yml`.

Rust and Python tests of the same behaviour are deliberate: one covers semantics, the
other that the bindings carry them. So are the reference implementations in the tests.

### 2. Hardwired values
Thresholds, defaults and versions. A named constant with its reason beside it, such as
`COMPACT_AT` in `src/builder.rs`, is fine. The sharpest findings are **drift between a
value and a copy of it**: PageRank's defaults in Rust, the stubs and the README; the
minimum Rust and Python versions in the manifests, docs and workflows; maturin's version
in `pyproject.toml`, the workflows and the docs; the wheel platforms in `publish.yml`,
`scripts/third_party_licenses.py` and the docs.

The exact pins on `graph_builder` and `graph` are deliberate. Do not propose loosening
or forking them.

### 3. Security
`SECURITY.md` defines the scope; use it. In order:

1. **Memory unsafety or a crash of the host process** reachable from Python or Rust.
   Include `unsafe` reached through dependencies, `u32` ids and offsets near their
   limit, recursion whose depth the caller controls, panics, and allocation sized by an
   argument.
2. **A bound that does not hold**: a walk that returns more than `limit` or reads more
   than `max_visits` without refusing. Try the boundary, one below and one above.
3. **A published wheel that does not match its source**: workflow permissions, actions
   pinned by commit, what the `pypi` environment gates, what is tested before upload.
4. **Dependencies**: advisories against `Cargo.lock` (`cargo deny check advisories`, if
   installed). `deny.toml` lists the advisory already accepted.
5. **What is published.** This repository is public. Look for customer names,
   credentials and links to private documents in files, commits, issues and PRs.

Access control, and expensive walks run without `max_visits`, are out of scope by
design. For everything else demand a concrete path (who the attacker is, what they
control, what they get) and label anything without one as hardening.

**Never put an unfixed vulnerability in a public issue, PR, commit or file.** Report it
to the user only, and point to the private form in `SECURITY.md`.

### 4. Documentation consistency
Docs against code: a documented method, argument, default, version, path, command or
guarantee the source no longer matches. `README.md` matters most, because it is also the
PyPI page and users follow it literally. Then `docs/design.md`, `RELEASE.md` (against
`publish.yml`), `CONTRIBUTING.md` (against `ci.yml`), `CHANGELOG.md`, the doc comments
in `src/`, and the docstring in `python/ghost_graph/__init__.py`.

Check the guarantees as claims, not prose: repeatable results, refusal without
truncation, bag and set semantics, scores that sum to 1, and the memory figures.

### 5. Duplicate content across documents
Docs repeating *each other*, which produces dimension-4 drift later. The unit is a
**fact**: a number, a command, a version, a guarantee. Every place it is written is a
place it can rot. `README.md`, `docs/design.md`, `CONTRIBUTING.md`, `AGENTS.md` and the
doc comments overlap by design, since each has its own reader. For each real finding,
name which copy should be canonical and what the others become: a link, a pointer, or a
test that they agree.

`CLAUDE.md` is a symlink to `AGENTS.md`, not a duplicate.

### 6. Design-doc quality
There is no PRD here; `docs/design.md` is the specification. Judge the document itself:

- **Readability.** Can a newcomer find the rule governing one behaviour, and the reason
  for it, without reading the source?
- **Bloat.** Implementation detail that belongs in a doc comment, history that belongs
  in `CHANGELOG.md`, or superseded text left beside its replacement.
- **Traceability, both directions.** Every rule in `docs/design.md` and `AGENTS.md` has
  a test that fails if it is broken, or is named as unguarded. Every behaviour a caller
  relies on is stated somewhere a caller will read.

## Prefer a test over a finding

A finding that can be checked mechanically should become an assertion that fails in CI,
rather than a paragraph someone has to rediscover. **Verify it fails without its fix**:
a guard nobody has watched fail is not yet a guard.

Already guarded, so do not propose again:

- the README's examples run as written (`tests/test_readme.py`);
- `THIRD-PARTY-LICENSES.txt` matches `Cargo.lock`
  (`scripts/third_party_licenses.py --check`, in both workflows);
- the tag, `Cargo.toml` and `pyproject.toml` agree on the version (`publish.yml`);
- the sdist builds and passes the tests before upload (`publish.yml`);
- `_core.pyi` has the same methods, arguments and defaults as the built extension
  (`tests/test_stubs.py`; it does not compare types);
- the crate builds with the `rust-version` in `Cargo.toml`, and the docs state that
  version (`ci.yml`);
- new advisories against `Cargo.lock` are reported (`advisories.yml`);
- building and analytics work in a forked child (`tests/test_fork.py`).

## Repo context

- A Rust library with PyO3 bindings, published to PyPI as abi3 wheels. `src/` is the
  library, `src/python.rs` the bindings, `python/ghost_graph/` the package and stubs,
  `scripts/` two maintenance scripts.
- `AGENTS.md` lists the rules that are easy to break. A change that breaks one is a
  finding; a proposal that would break one is not an improvement.
- A defect in `graph_builder` or `graph` is worked around in ghost-graph's own code.
  Never open an issue, PR or comment on their repository.
- The API is before 1.0, but callers pin it exactly. Say when a fix changes the API or
  an answer.

## Known clean

Nothing recorded yet: no audit has been run with this skill. After a run, propose an
entry here with the date, the commit, and what was verified, so the next run can skip
what has not moved since (`git log <commit>.. -- <path>`). Record only what was checked,
and nothing about an unfixed vulnerability.

## Output

Two parts, and the second is the one that gets acted on.

### The report

Ranked by consequence, most severe first, leading with the single thing to fix today.
Say what is healthy before what is broken: it is context for how much the findings mean.

For each finding: `file:line`, the defect in one sentence, the scenario in which it
bites, the fix, and **whether you verified it by execution or it remains inference**.
Never blur those two.

### The plan

Group the findings into PR-sized units of one concern each: small enough to review in
five minutes, reversible, and passing the suite alone. Then:

- **Order them**, and say why: which must land first, and which are independent.
- **For each unit, say whether it becomes a test or stays a prose finding.**
- **Separate the mechanizable from the judgment calls**, because the second kind needs a
  decision from someone.
- **Say what you are deliberately not proposing**, and why.

Give both in your reply. Do not commit the report. Then offer to open the units as
separate PRs, holding back anything the security section says to keep private.

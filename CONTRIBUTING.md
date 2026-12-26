# Contributing to ghost-graph

Bug reports and pull requests are welcome. ghost-graph is maintained on a
best-effort basis. For anything larger than a fix, open an issue first so we can
agree on the approach.

## Contributor License Agreement

Before we can merge a pull request from outside Arango, you must have signed the
applicable agreement:

- [Individual Contributor License Agreement](https://arango.ai/contributor-license)
- [Corporate Contributor License Agreement](https://arango.ai/corporate-cla), if
  you contribute on behalf of your employer

To sign, fill in the agreement and email a scan of it as a PDF to
[cla@arangodb.com](mailto:cla@arangodb.com), then say in the pull request that
you have sent it.

## Set up

You need Rust 1.86 or later and Python 3.11 or later.

```sh
python3 -m venv .venv
.venv/bin/pip install "maturin>=1.15,<2" "pytest>=8"
VIRTUAL_ENV=$PWD/.venv .venv/bin/maturin develop --release
```

Set `VIRTUAL_ENV` explicitly: `maturin develop` installs into whichever virtual
environment is active, which may be another project's.

## Check your change

```sh
cargo fmt --check
cargo clippy --all-targets --features python -- -D warnings
cargo test
.venv/bin/python -m pytest tests        # after rebuilding with maturin develop
```

`tests/test_readme.py` runs the README's examples. If you change `Cargo.lock`,
run `python3 scripts/third_party_licenses.py` and commit the result.

## What a change must keep

[docs/design.md](docs/design.md) explains why. In short:

- a topology holds keys, edges and class membership, never property values;
- a walk over a limit is refused, never cut short;
- `expand` returns a row per path, and `reachable` each pair once, as SPARQL does;
- the same snapshot and arguments give the same answer in the same order.

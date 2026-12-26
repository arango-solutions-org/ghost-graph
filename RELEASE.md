# Releasing ghost-graph to PyPI

ghost-graph is published to PyPI as prebuilt wheels, so a Python user
installs it with `pip` and needs no Rust toolchain. [`.github/workflows/publish.yml`](.github/workflows/publish.yml)
builds and uploads them through Trusted Publishing (OIDC): there are no API
tokens. It publishes only from `arango-solutions-org/ghost-graph`.

**Wheels:** abi3, so one per platform covers Python 3.11 and later.

| Platform | Built on | Tested before upload |
|---|---|---|
| Linux x86_64 (manylinux) | ubuntu-latest | yes |
| Linux aarch64 (manylinux) | ubuntu-latest, cross-built | no |
| macOS x86_64 | macos-15-intel | yes |
| macOS arm64 | macos-latest | yes |

Any other platform builds from the sdist, which needs Rust 1.90 or later. The
sdist is built, installed and tested on ubuntu-latest before upload.

## One-time setup

> A tag that cannot publish is a version number burned. The Trusted Publisher
> binding is owner/repo/workflow/environment-exact, so register exactly the
> values below, and prove them on TestPyPI before the first tag.

1. **PyPI** → *Your account* → *Publishing* → **Add a pending publisher
   (GitHub)**:

   | Field | Value |
   |---|---|
   | PyPI project name | `ghost-graph` |
   | Owner | `arango-solutions-org` |
   | Repository name | `ghost-graph` |
   | Workflow name | `publish.yml` |
   | Environment name | `pypi` |

2. **TestPyPI** (<https://test.pypi.org>): the same pending publisher, with
   Environment `testpypi`.
3. **GitHub** → this repository → *Settings* → *Environments*: create `pypi`
   and `testpypi`. No secrets. Require a reviewer on `pypi`, and protect `v*`
   tags with a ruleset, so a pushed tag alone cannot publish.

## Cut a release

1. Set the version in `Cargo.toml` **and** `pyproject.toml` (the workflow
   refuses a tag that differs from either), run `cargo build` so `Cargo.lock`
   follows, move `CHANGELOG.md`'s *Unreleased* entries under the version, and
   merge. If a dependency changed, run `python3 scripts/third_party_licenses.py`.
2. **Dry run on TestPyPI.** *Actions* → *Publish to PyPI* → *Run workflow* →
   `target: testpypi`. A green run that uploads to
   <https://test.pypi.org/project/ghost-graph/> proves the publisher. A red
   `invalid-publisher` means the PyPI entry does not match: fix it and run
   again; no tag has been burned.
3. Tag the merge commit and push the tag:
   ```sh
   git tag -a v<version> -m "Release <version>" && git push origin v<version>
   ```
   The workflow checks the version, runs the format, lint, notice and test
   checks, and builds and tests the wheels and the sdist. It then waits for a
   reviewer to approve the `pypi` environment, and uploads.
4. Verify in a clean virtual environment:
   `pip install ghost-graph==<version>` and
   `python -c "import ghost_graph; print(ghost_graph.Topology)"`.
5. Projects that pin ghost-graph exactly move their own pin.

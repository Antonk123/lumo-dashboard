# Contributing to Lumo

Thanks for trying Lumo. Bug reports, questions and ideas are welcome as issues. Pull requests are welcome too; for anything larger than a small fix, open an issue first so the direction is agreed before you write code.

Lumo is a hobby project maintained in spare time. There is no guaranteed response time for issues or pull requests, and only the latest release receives fixes. The [support policy](README.md#support) has the details.

## Set up

For the [local image](README.md#run-this-checkout), Docker with Compose is enough. Run `bash native/check.sh` from a Git checkout to build and test the Rust workspace, release API, rollback and browser workflows in Docker.

To develop on Unix without Docker, follow the [Rust and wasm-bindgen setup](native/README.md#build-and-test) or use the [dev container](.devcontainer/devcontainer.json). The npm shortcuts require Node 22.18+ and npm.

```sh
npm run build        # bundle WebAssembly and compile the Rust server
npm test             # Rust workspace tests
npm start            # http://127.0.0.1:8080, data in ./data
```

Rebuild after changing source or assets. For local browser tests install the drivers with `npm ci --ignore-scripts` and `npx playwright install chromium`, then run `npm run test:ui`. The full `npm run check` wraps the Docker check above.

The Python tools need Python 3.11+ and urllib3 2.x for the collector.

```sh
python3 -B tools/test_reconcile.py
python3 tools/test_collector.py
python3 -B -m unittest discover -s tools -p test_hermes_handoff.py
```

Every test creates its own temporary data directory. `CLAUDE.md` describes the architecture and applies to human contributors as well.

## Branches and releases

- Open pull requests against `dev`. The `check` job reports the `image` and `unit` jobs, which run in parallel, and it has to pass before a pull request is merged.
- The maintainer may push directly to `dev`. The same tests then run on the pushed commit, and nothing is published unless they pass.
- A merge or push to `dev` runs the fast tests and publishes an amd64 development image tagged `edge`. A pull request runs every test. A change that touches only the documentation listed in `ci/docs-only.sh` builds nothing. `edge` is the last successfully verified build of a commit that was the tip of `dev` when it was promoted. A merge that is already superseded when its build would start is not built.
- When a development build is accepted, `dev` is merged to `main` through a pull request. That publishes the image tagged `latest`, which is what installations should run.
- After a release, `main` is merged back into `dev` so the two branches share history.

## Keep private things private

This repository is public, including pull request text and workflow logs.

- Use fictional names such as `photos.example.test` in code, tests, docs, commit messages and screenshots.
- Never include real hostnames, addresses, tokens, setup codes or dashboards from your own installation.
- Provider credentials do not belong in Lumo at all. They stay with the separate collector described in [docs/DISCOVERY.md](docs/DISCOVERY.md).

## Style

- The interface is in English.
- Keep the runtime self-contained. Check the Docker allowlist when adding source directories, shared modules or assets.
- The Dockerfile compiles third-party crates from the manifests and empty crates. A new workspace crate or Cargo target needs a matching line there.
- Changes to the dashboard storage shape must keep the previous image working on the same data volume. See [docs/DELIVERY.md](docs/DELIVERY.md).

By contributing you agree that your contribution is released under the [MIT License](LICENSE).

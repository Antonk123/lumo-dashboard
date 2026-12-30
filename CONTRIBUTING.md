# Contributing to Lumo

Thanks for trying Lumo. Bug reports, questions and ideas are welcome as issues. Pull requests are welcome too; for anything larger than a small fix, open an issue first so the direction is agreed before you write code.

## Set up

For the [local image](README.md#run-this-checkout), Docker with Compose is enough. Run `bash native/check.sh` from a Git checkout to build and test the Rust workspace, release API, rollback and browser workflows in Docker.

To develop on Unix without Docker, follow the [Rust and wasm-bindgen setup](native/README.md#build-and-test) or use the [dev container](.devcontainer/devcontainer.json). The npm shortcuts require Node 22.18+ and npm.

```sh
npm run build        # bundle WebAssembly and compile the Rust server
npm test             # Rust workspace tests
npm start            # http://127.0.0.1:8080, data in ./data
```

Rebuild after changing source or assets. For local browser tests install the drivers with `npm ci --ignore-scripts` and `npx playwright install chromium`, then run `npm run test:ui`. The full `npm run check` wraps the Docker check above.

The original Node and React app is available through `npm run check:reference` and `npm run start:reference` after installing npm dependencies. Run `npm run ui:driver` after the reference build with `LUMO_RUST_BIN` and `LUMO_NATIVE_UI` unset for its browser tests. Its image builds with `docker build --build-arg REVISION=local -f rust/node.Dockerfile .`. For the Rust server with React, see [the second reference build](rust/README.md). Use separate test data for each server.

The Python tools need Python 3.11+ and urllib3 2.x for the collector.

```sh
python3 -B tools/test_reconcile.py
python3 tools/test_collector.py
python3 -B -m unittest discover -s tools -p test_hermes_handoff.py
```

Every test creates its own temporary data directory. `CLAUDE.md` describes the architecture and applies to human contributors as well.

## Branches and releases

- Open pull requests against `dev`. The `check` job must pass.
- A merge to `dev` publishes a development image tagged `edge`.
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
- Changes to the dashboard storage shape must keep the previous image working on the same data volume. See [docs/DELIVERY.md](docs/DELIVERY.md).

By contributing you agree that your contribution is released under the [MIT License](LICENSE).

# Contributing to Lumo

Thanks for trying Lumo. Bug reports, questions and ideas are welcome as issues. Pull requests are welcome too; for anything larger than a small fix, open an issue first so the direction is agreed before you write code.

## Set up

You need Node 22.18+ or 24 and npm. Nothing else: no Docker, VPN, registry login or home network. A [dev container](.devcontainer/devcontainer.json) is included, so GitHub Codespaces or any other cloud workspace works out of the box.

```sh
npm ci --ignore-scripts
npm run check        # type check, build, server tests
npm start            # http://127.0.0.1:8080, data in ./data
```

Browser tests need Chromium: `npx playwright install chromium`, then `npm run test:ui`. The Python tools need Python 3.11+:

```sh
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
- Runtime dependencies must be pure JavaScript; the image build fails on native modules.
- A new server module must be added to both `Dockerfile` and `.dockerignore`.
- Changes to the dashboard storage shape must keep the previous image working on the same data volume. See [docs/DELIVERY.md](docs/DELIVERY.md).

By contributing you agree that your contribution is released under the [MIT License](LICENSE).

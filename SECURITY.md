# Security

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use **Security → Report a vulnerability** on this repository to send a private report. Include what you did, what happened, and the Lumo version and revision from `/healthz`. Leave out real hostnames, addresses and credentials.

You should get a reply within a week. Fixes land on `dev` first and reach `latest` with the next release.

## Supported versions

Lumo is in development. Only the current `latest` image receives fixes.

## Deployment assumptions

Lumo is built for a private network. Run it behind an HTTPS reverse proxy, keep the container port on loopback, and do not expose it to the internet. There is no second factor. A sign-in lasts 30 days and is renewed on use. The server sets no upper limit, and the browser drops the cookie 400 days after signing in; signing out, changing or resetting the password, or **Settings → Account → Sign out other browsers** ends sessions. Anyone who can run commands in the container can [reset any password](native/README.md#reset-a-forgotten-password). The optional discovery feed and the Hermes handoff are operated outside the web container and are the installation owner's responsibility; see [docs/DISCOVERY.md](docs/DISCOVERY.md) and [docs/HERMES-HANDOFF.md](docs/HERMES-HANDOFF.md).

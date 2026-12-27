# Milestone 0: delivery contract

- Untrusted PRs run checks on hosted workers without publish rights. Only trusted `main` runs may publish. Review workflow changes before merging, protect main before accepting outside contributions, and keep the repository and package private during development.
- GitHub Actions builds `linux/amd64` and `linux/arm64`. The commit tag is a candidate until the published image passes checks. The x86 test performs a clean install and a forced replacement with a different seed. The ARM check is an emulated runtime and revision check, not physical hardware validation.
- `edge` is for development only. Never deploy arbitrary PR images. For managed installations, update a protected deployment reference with the exact verified digest, not a floating tag. No home credentials, SSH connections, Docker sockets, self-hosted CI runners or public Portainer webhooks in this repository. Local pull and health reporting belong to the installation owner.
- A green workflow does not imply a deployed instance. Read back the target digest, `/healthz` revision and persisted display setting. The optional offline artifact contains an amd64 image only, never runtime data. It expires after one day.
- Rollback: redeploy the previous verified digest using the same volume; verify health and display setting. No schema migrations in M0. Before future incompatible migrations require a tested restore, not just an old image.
- Keep port 3187 on localhost. No authentication is provided by this delivery probe. No production deployment is implied.

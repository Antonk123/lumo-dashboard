# Lumo Rust experiment

This branch tests the cost of serving one standard user's dashboard with Rust, Axum and SQLite. The Rust executable embeds the exact React build from the Node image. No Rust toolchain is needed on the host. The original Dockerfile, client, server and deployment workflow stay unchanged.

## Run locally

From the repository root with Docker running, Bash, Git and OpenSSL installed:

```sh
bash rust/compare.sh
```

This builds two local images, runs the Rust unit tests and performs three rounds. For the five-round measurement below use `ROUNDS=5 bash rust/compare.sh`. With both images already built, `SKIP_BUILD=1 bash rust/compare.sh` repeats the test without rebuilding. Only use this option with a matching pair. The script removes its containers and anonymous volumes after each run. It leaves `lumo:bench-node` and `lumo:bench-rust` for retries.

To try the same React UI after a build, start a disposable local instance:

```sh
docker run --rm -d --name lumo-rust-preview --read-only -v /lab \
  -p 127.0.0.1:18080:8080 lumo:bench-rust
```

Open [the preview](http://127.0.0.1:18080/). The unchanged setup screen says “administrator” but this experiment creates **one standard user**. Use a throwaway password. The single-use setup code lives in `/lab/setup-code` inside the container. On macOS, copy it directly to the clipboard with `docker exec lumo-rust-preview cat /lab/setup-code | pbcopy`. Stop with `docker stop lumo-rust-preview` to discard the preview and its anonymous volume.

Use only disposable data. Keep the port on loopback. Never mount an existing Lumo data volume. This build uses its own `prototype.sqlite`, cookie and session table. It cannot replace a deployed image.

## Measured results

Local Docker on Linux arm64, Node 26.15.1 at `525b3ca`, Rust 1.101.0 release build, Alpine 3.25.1. Each value is the median of [five runs per server](results.csv), with the order alternating each round.

| Measurement | Node | Rust |
| --- | ---: | ---: |
| Local Docker image size, decimal MB | 277.0 | 24.0 |
| Server RSS after restart and health check, MiB | 90.59 | 3.57 |
| Server RSS after warm-up, MiB | 98.81 | 3.82 |
| Peak server RSS including login, MiB | 122.50 | 35.49 |
| Login, ms | 273 | 265 |
| Dashboard GET p50, ms | 0.304 | 0.178 |
| Dashboard GET p95, ms | 0.778 | 0.553 |
| Dashboard GET per second, 8 clients | 3,217 | 8,406 |
| Server CPU ms per 1,000 concurrent reads | 227 | 97 |
| Dashboard PUT p50, ms | 6.27 | 5.20 |

The Rust binary including UI assets was 6.11 MB. Image size comes from Docker's local `.Size` field, which depends on the image store and does not measure network transfer. RSS and the high-water mark are Linux process measurements from `/proc/1/status`. They exclude the load generator and Docker VM. Password verification uses the same scrypt cost parameters on both servers. Budget for peak memory, including authentication.

## What the benchmark covers

[compare.sh](compare.sh) gives each server a new anonymous volume, an isolated network namespace and a read-only root. The [driver](bench.mjs) runs in a separate container on the same loopback interface and reads the server's process counters. It creates a standard user, verifies logout and restarts the server before measuring. It checks login, disk metrics, dashboard persistence, malformed favorites and stale ETags.

Each user has 64 fictional apps, eight favorites, eight groups and three cards. After 500 warm-up reads, the client times 1,000 sequential authenticated GETs and drains each response. Eight concurrent loops then make 10,000 GETs total. CPU is the change in server user and system ticks during those reads. Finally, 100 sequential saves alternate the theme using the previous ETag. Measurements exclude browser rendering, asset downloads, proxies and real telemetry. They are local observations rather than capacity guarantees.

## Interpretation and boundaries

The lower memory footprint is the strongest result. The median read saves about 0.13 ms. A user is unlikely to notice that alone. The p95 varied across runs, and the same client can limit both throughput measurements.

There are two reasons to avoid attributing the entire difference to Rust:

- The Rust server validates a standard user's layout 3 on write, stores one normalized JSON document and hashes and serves that document on read. Node reconstructs the dashboard from multiple tables and maintains older layouts for rollback.
- This is a smaller application. It has one account, a single serialized database connection and a shared login throttle. It supports sessions, apps, favorites, groups, themes, base widgets and disk metrics. It omits admin accounts, integration widgets, the discovery feed, Watchlist, Hermes, backup and restore, and legacy clients. It has no production migration path.

For a closer comparison, implement the existing layout reconciliation and rollback contract in Rust or measure the same single-document design in Node. Keep the current database isolated until compatibility has been proven.

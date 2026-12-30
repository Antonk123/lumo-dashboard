# Lumo after the switch to Rust and WebAssembly

The checkout was `7599a93`. Its only change since `5023177` is a discovery test. The Linux/arm64 runtime executable was identical in the two builds. The tests used fresh containers from the local release image (`5023177`, image ID `2aaa09838eb9`) and the same two `5747ba6` references as the [previous comparison](../../README.md#three-way-comparison). Image IDs for Node and Rust with React were `812fb35e3423` and `62e1a87ab0ee`. No installation data was used.

| Median across five rounds | Node + React | Rust + React | Rust + WASM |
| --- | ---: | ---: | ---: |
| Local Docker image (MB) | 276.98 | 26.30 | 38.63 |
| Server RSS after restart (MiB) | 90.62 | 4.76 | 6.86 |
| Server RSS after warm-up (MiB) | 109.43 | 4.96 | 7.42 |
| Peak server RSS including login (MiB) | 122.47 | 36.64 | 38.62 |
| Login (ms) | 269.34 | 266.26 | 269.85 |
| Unchanged dashboard GET p50 (ms) | 0.325 | 0.413 | 0.139 |
| Unchanged dashboard GET p95 (ms) | 0.821 | 0.645 | 0.369 |
| GET/s with eight clients | 3,339 | 3,178 | 8,366 |
| Server CPU per 1,000 concurrent reads (ms) | 217 | 328 | 102 |
| Dashboard PUT p50 (ms) | 5.657 | 6.278 | 6.542 |
| First GET after PUT p50 (ms) | 0.494 | 0.541 | 0.535 |
| Second GET after PUT p50 (ms) | 0.413 | 0.487 | 0.294 |
| Browser readiness, empty cache (ms) | 110 | 116 | 105 |
| Browser readiness, reload (ms) | 96 | 79 | 62 |
| Encoded CSS, JS and WASM, empty cache (kB) | 126.4 | 126.4 | 591.3 |

## Interpretation

The Rust and WebAssembly build served 2.51 times as many unchanged dashboard reads as Node at 93% lower warm server RSS. Rust with React had the smallest image and lowest RSS. The first read after a write was fastest on Node. Save timings overlapped across runs. For example, per-round PUT medians ranged from 4.68 to 7.23 ms on Node and 5.34 to 8.44 ms with WebAssembly.

The server checks SQLite's data version and reuses a serialized response for an unchanged dashboard. That cache explains why repeated reads and the first read after a write behave differently. The browser downloaded 4.68 times as much code and CSS on first use. Empty-cache readiness differed by only 5 ms from Node on loopback, with overlapping ranges. This test excludes browser memory and real mobile network conditions.

## Method

- [Server measurements](results.csv) use the [unchanged driver](../../../rust/bench.mjs) and rotating order over five rounds. Each member has 64 apps, eight favorites and eight groups. After 500 warm-up reads, each server handled 1,000 sequential GETs, 10,000 GETs across eight clients and 100 alternating theme updates. No explicit container limits were set. Image sizes are from Docker inspect. RSS and CPU are for the server process.
- [Reads after writes](after-write.csv) use a separate run with identical setup and warm-up. Replace the timed loops with 100 alternating theme PUTs. Follow each PUT with two sequential GETs, checking both ETags against that PUT and consuming both responses. Report the lower median of each 100-sample series, then the median across five runs.
- [Browser measurements](client-results.csv) use the [browser driver](../../client.mjs) with the native image set to the local release. Headless Edge 159.0.4402.72 on macOS, Playwright 1.66.1, 1440 × 930, authenticated member over loopback. Round zero is excluded. Readiness means eight favorite links have layout outside the inert subtree. Encoded resource sizes exclude HTML, fonts, artwork and API data.

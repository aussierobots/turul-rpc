# Applications on turul-rt and turul-http

`turul-rpc` names no runtime and no transport. These programs supply both, the way an application or a framework
would. The [workload guide](../docs/workloads.md) explains them.

| Program | Shows |
|---|---|
| [`rpc-on-rt`](src/bin/rpc-on-rt.rs) | Unary, concurrent, notification, batch, streaming, cancellation and computing calls, in process |
| [`rpc-over-http`](src/bin/rpc-over-http.rs) | The same service behind `POST /rpc`, with server-sent events and a client that leaves |
| [`src/lib.rs`](src/lib.rs) | The service both share, and the small framework layer that classifies operations at dispatch |

They are a separate workspace, never published, because `turul-rt` and `turul-http` are not on crates.io. Clone both
beside this repository. You need Rust 1.94 or later.

```bash
git clone https://github.com/aussierobots/turul-rpc
git clone https://github.com/aussierobots/turul-rt
git clone https://github.com/aussierobots/turul-http
cd turul-rpc/examples
cargo run --bin rpc-on-rt
cargo run --bin rpc-over-http
```

On Tokio instead of Turul Native:

```bash
TURUL_BACKEND=tokio cargo run --features tokio --bin rpc-over-http
```

To serve until interrupted, give an address:

```bash
cargo run --bin rpc-over-http -- 127.0.0.1:8080
curl -d '{"jsonrpc":"2.0","id":1,"method":"primes","params":{"below":100}}' http://127.0.0.1:8080/rpc
curl -N -d '{"jsonrpc":"2.0","id":2,"method":"countdown","params":{"from":3}}' http://127.0.0.1:8080/rpc
```

`cargo test --features tokio` runs both programs on both backends, and compiles and runs the guide's Rust snippets.
Each program checks its own results and exits with an error if one is wrong.

[CI](../.github/workflows/examples.yml) does the same with turul-http at the revision in
[`ci/turul-http.rev`](../ci/turul-http.rev), and turul-rt at the revision that turul-http itself is pinned to. If the
examples do not build against newer checkouts, those two are known to work. To move the pin, change that file and commit
the `Cargo.lock` that results.

There is no example of blocking calls: turul-rt has no blocking pool yet. The
[guide](../docs/workloads.md#blocking-calls) says what to do until it does.

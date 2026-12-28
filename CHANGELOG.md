# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.6] - 2026-12-28

Patch bump of `turul-rpc`, `turul-rpc-core`, `turul-rpc-jsonrpc` and `turul-rpc-server` (0.2.5 to 0.2.6). Additions only:
no existing item changes.

### Changed

- The crates now require each other at 0.2.6 and not any 0.2, so that updating `turul-rpc` alone cannot leave it with a
  `turul-rpc-server` that lacks `typed`.

### Added

- `turul_rpc::prelude` now has everything a handler needs: `ToJsonRpcError`, `JsonRpcErrorObject` and, with the `streams`
  feature, `JsonRpcFrame`, `StreamingJsonRpcDispatcher` and `StreamingJsonRpcHandler`. These are also reachable through
  the prelude of the `turul-mcp-json-rpc-server` shim (ADR-003).
- `SessionContext::new(session_id)`, with everything else empty and `timestamp` set to now. As a method of a re-exported
  type it is also reachable through the `turul-mcp-json-rpc-server` shim (ADR-003).
- `typed(function)`, a handler from an async function whose parameters and result are the application's own `serde` types.
  Parameters that do not fit are answered with `-32602` and a result that cannot be written as JSON with `-32603`. Its
  error type is `TypedError<E>`, so the application's error needs no conversions. The handler trait and the dispatchers
  are unchanged ([ADR-006](docs/adr/006-handler-ergonomics.md)). Both names are in the prelude, and so reachable through
  the `turul-mcp-json-rpc-server` shim (ADR-003). The example `handler_styles` has a function beside a trait handler.
- `turul_rpc::batch`, the batch parser, from the facade. The shim does not re-export it.
- CI for the workspace, and for the facade under each feature set, natively and compiled for WebAssembly.
- [Workload guide](docs/workloads.md), linked from the README, and `examples/`: a separate, unpublished workspace that
  runs `turul-rpc` on turul-rt and over turul-http.
- A blocking call in `examples/` and the guide, on turul-rt's bounded threads and owned by its request.
- CI that tests `examples/` on the native and Tokio backends against pinned turul-rt and turul-http revisions.
- [ADR-005](docs/adr/005-bounded-concurrent-batch.md), a proposal for bounded concurrent batch dispatch. Not implemented.

## [0.2.5] - 2026-11-11

Patch bump of `turul-rpc`, `turul-rpc-core`, `turul-rpc-jsonrpc` and
`turul-rpc-server` (0.2.4 to 0.2.5).

### Changed

- Rewrote the crate-level docs (docs.rs front pages) with a compiling example, feature tables and links. Refreshed `Cargo.lock`. No API or behaviour change.
- Point package homepages and project links to Aussie Robots; add explicit API documentation links and review discovery metadata.

## [0.2.4] - 2026-10-20

### Changed

- Refreshed `Cargo.lock` to latest dependency patch versions. No API or
  behaviour change.

## [0.2.3] - 2026-06-21

### Changed

- Parser no longer deep-clones the `serde_json::Value` tree on the request
  path. `parse_json_rpc_value` hoists the cheap id extraction
  (`String | i64 | Null`) ahead of the `from_value` move, so a well-formed
  request is parsed without duplicating its method/params subtree. Internal
  to `turul-rpc-jsonrpc`; no public type, signature, or shim surface changes.
  Behaviour is unchanged — the invalid-request error arm still echoes the
  same id (guarded by the `spec_conformance` id-echo tests).

## [0.2.2] - 2026-05-25

### Added

- `JsonRpcWireMessage` — the bidirectional wire-message union
  (`Request | Notification | Response`), i.e. the JSON-RPC 2.0 / MCP schema
  `JSONRPCMessage`: any single message a peer reads off the wire without
  knowing direction. Superset of the inbound `JsonRpcMessage`
  (request | notification); the `Response` arm carries the §5
  `JsonRpcResponse` union (success or error). For clients and bidirectional
  peers that need to parse responses.
- `parse_json_rpc_wire_message` — validating parser for the above. Classifies
  by validated structure (version check, fractional-id rejection) rather than
  a naive `#[serde(untagged)]` derive, which would silently misclassify a
  malformed-id request as a notification. Lives in `turul-rpc-jsonrpc::frame`
  and is re-exported at the `turul-rpc` facade root; it is **not** surfaced
  through the `turul-mcp-json-rpc-server` shim. See ADR-003, ADR-004.

## [0.2.1] - 2026-05-24

### Added

- `From<i32>` and `From<u32>` for `RequestId`, removing the `_i64` suffix /
  explicit cast burden on consumers constructing numeric ids. Both widen
  losslessly into the existing `Number(i64)` variant. The wire-level id
  contract (accepted/rejected ids) is unchanged; see ADR-002.

## [0.2.0] - 2026-05-24

### Changed (breaking)

- `JsonRpcResponse` is now the JSON-RPC 2.0 §5 Response object **union**
  (`Success(JsonRpcSuccessResponse) | Error(JsonRpcError)`). The previous
  success-only struct is renamed `JsonRpcSuccessResponse`. `JsonRpcError`
  and `JsonRpcErrorObject` are unchanged; parser types `JsonRpcMessage`
  and `JsonRpcMessageResult` are unchanged.
- `RequestId` gains a `Null` variant. This is breaking for exhaustive
  `match` on `RequestId`.

### Fixed

- Incoming `"id": null` requests are now accepted per JSON-RPC 2.0 §4.2
  (previously rejected as Invalid Request — the ADR-002 strict-id
  departure). Fractional numeric ids remain rejected. See ADR-002.

### Migration

- `JsonRpcResponse { .. }` struct literals → `JsonRpcSuccessResponse { .. }`;
  the `JsonRpcResponse::success`/`null` struct constructors are now on
  `JsonRpcSuccessResponse`. The union `JsonRpcResponse` exposes
  `success(..)`, `error(..)`, `is_error()`, `id()` and variants
  `Success`/`Error`.
- Add a `RequestId::Null` arm to exhaustive matches on `RequestId`.

## [0.1.0] - 2026-05-10

### Added

- Initial release. Generic JSON-RPC 2.0 framework extracted from
  `turul-mcp-json-rpc-server` (turul-mcp-framework 0.3.x).
- Four crates published from this workspace:
  - `turul-rpc-core` — JSON-RPC 2.0 wire types (`JsonRpcRequest`,
    `JsonRpcResponse`, `JsonRpcNotification`, `JsonRpcMessage`, `JsonRpcError`,
    `JsonRpcErrorCode`, `JsonRpcErrorObject`, `RequestId`, `JsonRpcVersion`,
    `RequestParams`, `ResponseResult`, `error_codes::*`, `JSONRPC_VERSION`).
  - `turul-rpc-jsonrpc` — codec/parser including JSON-RPC 2.0 batch support.
  - `turul-rpc-server` — async `JsonRpcDispatcher<E>`, `JsonRpcHandler` trait,
    `ToJsonRpcError`, `SessionContext`, optional streaming dispatcher.
  - `turul-rpc` — facade re-exporting the three above under stable paths.
- JSON-RPC 2.0 batch processing (`JsonRpcDispatcher::handle_batch`).
- Spec conformance test suite covering parse errors, invalid request, method
  not found, invalid params, internal error, server error range, batch
  ordering/notification suppression, id type variants, notification
  no-response semantics.

### Compatibility

- `turul-mcp-json-rpc-server 0.3.39` (in turul-mcp-framework 0.3.39 and later
  0.3.x patches) re-exports this crate. All existing imports continue to
  resolve at the same nominal types. See [ADR-003].

[ADR-003]: docs/adr/003-compatibility-with-turul-mcp-json-rpc-server.md

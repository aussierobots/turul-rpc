# ADR-005: Bounded concurrent batch dispatch

**Status**: Proposed. Nothing here is implemented.
**Date**: 2026-12-28

## Context

`JsonRpcDispatcher::handle_batch` runs a batch's members one after another in the caller's task. JSON-RPC 2.0 §6 lets a
server run them in any order and at any width, and ADR-002 left room for that. A batch of calls that wait on I/O takes
the sum of their times.

A caller can already do better. `parse_json_rpc_batch` is public, so a framework can spawn each member itself, as
`Rpc::answer` in [`examples/src/lib.rs`](../../examples/src/lib.rs) does in about thirty lines. The question is whether
the library should offer a bounded version.

**What breaks today without it: nothing.** No consumer has asked. MCP removed batching in its 2025-06-18 revision, so
turul-mcp-framework is an unlikely one.

## Proposal

1. **Do not build it yet.** Keep `handle_batch` as it is and leave concurrency to callers. Accept this ADR when a
   consumer needs batches to be concurrent and cannot spawn, or when a second one writes the same thirty lines.
2. **If accepted, build this shape**: one free function, opt-in, with a limit the caller has to give.

```rust,ignore
// turul_rpc_server::batch, feature `async`
pub async fn handle_batch_concurrent<E: ToJsonRpcError>(
    dispatcher: &JsonRpcDispatcher<E>,
    body: &str,
    session: Option<SessionContext>,
    max_concurrent: NonZeroUsize,
) -> Option<String>;
```

It polls up to `max_concurrent` members at once inside the caller's future, with `futures`' `buffered`. `futures` is
already a dependency of the `async` feature. It spawns nothing and names no runtime, so ADR-001's boundaries hold.

It is a free function in a new module and not a method, because a method on `JsonRpcDispatcher` would appear through the
`turul-mcp-json-rpc-server` shim (ADR-003).

### What stays the same

| | `handle_batch` today | Proposed function |
|---|---|---|
| Behaviour of `handle_batch` | | unchanged, still sequential |
| Single message, `[]`, parse error | ADR-002 | the same replies |
| Reply order | request order | request order, held by `buffered` |
| A notification's entry in the reply | none | none |
| A batch of notifications alone | `None`, once all have run | the same |
| A notification handler's error | discarded | discarded |
| Dropping the future | drops the running member and the rest never start | drops up to `max_concurrent` running members and the rest never start |

A notification takes one of the places while it runs, and the reply waits for it, as now. Sending the reply first would
need a task to outlive the call, which this crate cannot own.

### What changes for a caller that opts in

- Members no longer run in sequence. A client that sends a write and then a read of it in one batch may read first.
- Handlers must tolerate running beside each other, as they already must for separate requests.

### Limits of this shape

- **Concurrent, not parallel.** Every member shares one task. One that computes or blocks holds up the others, so this
  suits handlers that wait.
- **One class for the batch.** A runtime sees a single task, so members cannot be classified separately. A framework that
  classifies at dispatch still has to spawn each member.
- **A panic loses the batch**, as it does today.
- **It limits width, not size.** The body and the number of members remain the caller's to limit.
- **The limit is for each batch.** Several batches at once multiply it.

## Alternatives considered

1. **Change `handle_batch`.** Rejected: it would reorder side effects for existing callers and reach them through the
   shim.
2. **Take a spawner, or define a runtime trait.** This would give parallel members, separate classes and panic isolation.
   Rejected: it puts a runtime abstraction in a library that has none, and duplicates turul-rt's contract. A caller with
   a spawner can do this today with `parse_json_rpc_batch`.
3. **No limit, or a default one.** Rejected: a small body could start any number of calls, and no default suits every
   handler.
4. **Replies in completion order.** Allowed by §6. Rejected: it gains nothing, since the array is sent only when all
   members are done.

## Evidence

A throwaway prototype of this function over the published API ran nine calls whose later members finish first, a
notification whose handler fails, and one invalid member, with a limit of three. Replies came back in request order, at
most three calls ran at once, the notification ran and had no entry, and a batch of notifications alone returned `None`.
Dropping the future with three calls running left none running. No performance was measured.

## Acceptance criteria

If this is accepted, the implementing change carries tests for every row of the table above, for the limit, and for
cancellation; updates the [workload guide](../workloads.md) and `examples/`; and lists the new function in the changelog.

## Revision log

- 2026-12-28: Proposed.

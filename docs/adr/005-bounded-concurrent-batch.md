# ADR-005: Batch dispatch and concurrency ownership

**Status**: Accepted
**Date**: 2026-12-28

## Context

JSON-RPC 2.0 [§6](https://www.jsonrpc.org/specification#batch) lets a server run a batch's members in any order and at
any width. It does not require concurrency. `JsonRpcDispatcher::handle_batch` runs them one after another in the
caller's task, so a batch of calls that wait on I/O takes the sum of their times.

Running members at once well needs what only the caller knows: what kind of work each one is, how much the process may
run, and what cancels it. `turul-rpc` has no runtime, no limits and no scheduling (ADR-001).

Few consumers have batches at all: MCP
[removed them in 2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/changelog).

## Decision

1. **`handle_batch` is sequential**, and stays the default.
2. **Concurrency belongs to the calling framework**, with admission, limits, workload classification and cancellation.
3. **The library gives it the parts**: `turul_rpc::batch::parse_json_rpc_batch` parses a body once into its members, and
   `handle_request` and `handle_notification` run one each. `Rpc::answer` in
   [`examples/src/lib.rs`](../../examples/src/lib.rs) spawns every member with its own class, on the request's scope.

### Two limits, not one

A framework that runs members at once needs both:

| Limit | What it bounds | In the example |
|---|---|---|
| Batch size | the members one body may hold | `MAX_BATCH`, 32 |
| Concurrent execution | the calls in progress at once, over all batches and requests | none of its own |

The example starts every member of an accepted batch at once. Its size limit therefore also caps what one batch has in
progress, but nothing caps the total: ten such batches can have 320 calls in progress. A transport's limit on requests
counts a batch as one.

## Consequences

- Existing callers keep the order they have: a write and then a read of it in one batch run in that order.
- A framework that wants members to run at once writes that loop itself, and chooses its limits.
- `turul-rpc` gains no public API, dependency or runtime abstraction.

## Alternatives considered

1. **`handle_batch_concurrent` in the library.** Rejected. A free function, polling up to a given number of members at
   once inside the caller's future with `futures`' `buffered`:

   ```rust,ignore
   pub async fn handle_batch_concurrent<E: ToJsonRpcError>(
       dispatcher: &JsonRpcDispatcher<E>,
       body: &str,
       session: Option<SessionContext>,
       max_concurrent: NonZeroUsize,
   ) -> Option<String>;
   ```

   It would keep reply order and notification semantics, but it cannot do what a framework needs:
   - Members share one task, so one that computes or blocks holds up the others, and a panic loses the batch.
   - A runtime sees one task, so members cannot be classified separately.
   - Its limit is for each batch. Several batches at once multiply it.

   **Reconsider it when** a consumer needs concurrent batches and cannot spawn tasks, or when a second consumer writes
   the same loop as the example and needs neither classes nor a shared limit. It would then stay opt-in, with a limit the
   caller must give, and outside the types the `turul-mcp-json-rpc-server` shim re-exports (ADR-003).
2. **Make `handle_batch` concurrent.** Rejected: it would reorder side effects for existing callers and reach them
   through the shim.
3. **Take a spawner, or define a runtime trait.** Rejected: it puts a runtime abstraction in a library that has none, and
   duplicates turul-rt's contract.
4. **No limit, or a default one.** Rejected: a small body could start any number of calls, and no
   default suits every handler.
5. **Replies in completion order.** Allowed by §6. Rejected: it gains nothing, since the array is sent only
   when all members are done.

## Evidence

A throwaway prototype of `handle_batch_concurrent` over the published API ran nine calls whose later members finish first, a
notification whose handler fails, and one invalid member, with a limit of three. Replies came back in request order, at
most three calls ran at once, the notification ran and had no entry, and a batch of notifications alone returned `None`.
Dropping the future with three calls running left none running. No performance was measured.

## Revision log

- 2026-12-28: Proposed, as "Bounded concurrent batch dispatch".
- 2026-12-29: Accepted and renamed. The decision is who owns concurrency; the library function is a rejected
  alternative, with conditions for reconsidering it. The file keeps its name, which the changelog links to.

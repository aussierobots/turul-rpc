# ADR-006: Less to write for a first handler

**Status**: Accepted. Macros are deferred.
**Date**: 2026-12-28

## Context

A first server should be short, with more available when it is needed. With the handler trait alone, a method that divides
two numbers needs an error type, a mapping to a JSON-RPC error, a handler type, a trait implementation with three
parameters it mostly ignores, and parameters taken out of a map by hand.

| What is repeated | Who has to say it |
|---|---|
| `Display` and `Error` for the error type | nobody: `thiserror` derives both |
| `ToJsonRpcError` | the application: only it knows which code an error has |
| The five fields of `SessionContext` | nobody |
| `#[async_trait] impl JsonRpcHandler`, with `method` and `session` unused | nobody, for a method that is one function |
| Reading and checking parameters | nobody: `serde` knows the type |
| The method's name | the application |
| Parsing and dispatch | nobody: `handle_batch` takes the raw body |
| How the work should be scheduled | the application, only if it computes or blocks, and to its framework |

## Decision

### 1. `SessionContext::new(session_id)`

The other fields start empty and `timestamp` is the current time, as its documentation has always said. In a browser
(`wasm32-unknown-unknown`) the standard library has no clock, and `timestamp` is `0`. All fields stay public, so anything
can be set afterwards. There is no `Default`: a context without a session id should be a choice.

### 2. `typed(function)`: a handler from an async function

```rust,ignore
#[derive(Deserialize)]
struct Operands {
    a: f64,
    b: f64,
}

async fn divide(args: Operands) -> Result<f64, CalcError> {
    if args.b == 0.0 {
        return Err(CalcError::DivisionByZero);
    }
    Ok(args.a / args.b)
}

dispatcher.register_method("divide".into(), typed(divide));
```

The owner is `turul_rpc_server::typed`, re-exported by the facade and its prelude. The function takes any
`DeserializeOwned` type and returns any `Serialize` type, the application's own structs included. The trait, the
dispatchers and their signatures do not change: `typed` returns an ordinary `JsonRpcHandler`.

**Parameters**

- By name or by position, as `serde` reads a struct from an object or an array.
- No parameters may arrive as no `params` at all, as `{}` or as `[]`. All three suit a function of `()`, an `Option`, or a
  struct whose fields all have defaults.

**Errors**

| What went wrong | Reply | `TypedError` |
|---|---|---|
| The parameters are not what the function takes. It is not called | `-32602`, with `serde`'s description | `InvalidParams` |
| The function returned an error | whatever its `ToJsonRpcError` says | `Application` |
| The result could not be written as JSON | `-32603`, without the cause, which is the server's own business | `Encoding` |

**Notifications** do nothing, as with any handler that does not implement `handle_notification`. The function is not
called. A method that takes notifications, or needs the session, implements the trait.

**The error type.** A handler has one error type, and it is the dispatcher's. A dispatcher with typed functions on it is
therefore a `JsonRpcDispatcher<TypedError<CalcError>>`. The compiler infers this; it shows only where the type is written
down. A trait handler beside them has `type Error = TypedError<CalcError>`, and `?` converts a `CalcError`. That is the
price of the choice. The alternatives cost more:

| Alternative | Why not |
|---|---|
| The application's error implements `From<serde_json::Error>` | Every application writes a variant and a mapping for a failure that is not its own, and each could answer with another code |
| A new method on `JsonRpcHandler` that can return a JSON-RPC error, which the dispatchers call instead of `handle` | `handle` would still have to exist for a typed function, with no error it could return. A wrapper that calls `handle`, the only way there is today, would panic on a client's bad parameters |
| Registration methods of their own on the dispatchers | `JsonRpcDispatcher` has only public fields, so it cannot gain a private one without breaking code that builds it (ADR-003) |

A dispatcher whose error type is fixed elsewhere, such as a framework's `JsonRpcDispatcher<McpError>`, cannot take a typed
function as it is. No such framework has asked for it.

`FunctionHandler` was meant for this. It takes boxed futures and raw parameters, and its notification type cannot be
inferred when there is no notification handler. It is a public item of the original crate, so it stays until a release
that may remove those (ADR-004).

### 3. Macros: deferred

What a macro would add to the form above, as a sketch that has not been compiled:

```rust,ignore
#[rpc_method(name = "divide")]
async fn divide(args: Operands) -> Result<f64, CalcError> { /* the same body */ }

rpc_methods!(dispatcher, [divide]);
```

It saves the method's name at registration and nothing else. Against that: a procedural-macro crate, which ADR-004
leaves out, slower builds, and errors that point into generated code. Reconsider when a framework that uses typed
functions shows what else a macro would save.

### 4. Scheduling stays out of `turul-rpc`

A macro or a registration here could carry a workload hint. It should not:

- turul-rt's `TaskClass` is the one vocabulary for this. A second one would drift from it, and using that one would make
  a runtime a dependency.
- The framework classifies, at dispatch (turul-rt ADR-002 D9). Its own registration is where an application says that a
  method computes, as `computing_method` does in [`examples/src/lib.rs`](../../examples/src/lib.rs).

A framework's macro, such as turul-mcp-framework's for tools, is where such an attribute would belong.

## Consequences

- The trait stays the full interface. A typed function is a shorter way in, on the same dispatcher.
- The shim shows `typed` and `TypedError` through the prelude (ADR-003).
- turul-http's examples can drop the `SessionContext` literal once they use a release with `new`.

## Revision log

- 2026-12-28: Proposed. `SessionContext::new` implemented.
- 2026-12-28: Accepted with the typed-function adapter. The prototype needed `Into<Value>` results and
  `From<serde_json::Error>` on the application's error; both are gone, the second by giving the adapter an error type of
  its own. Macros deferred until framework use shows a need.

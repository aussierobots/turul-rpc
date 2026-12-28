# ADR-006: Less to write for a first handler

**Status**: Proposed. Only `SessionContext::new` is implemented.
**Date**: 2026-12-28

## Context

A first server should be short, with more available when it is needed. Today a method that divides two numbers needs an
error type, a mapping to a JSON-RPC error, a handler type, a trait implementation with three parameters it mostly
ignores, and parameters taken out of a map by hand.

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

### 1. `SessionContext::new(session_id)`: implemented

The other fields start empty and `timestamp` is the current time, as its documentation has always said. In a browser
(`wasm32-unknown-unknown`) the standard library has no clock, and `timestamp` is `0`. All fields stay public, so anything
can be set afterwards. There is no `Default`: a context without a session id should be a choice.

### 2. Handlers from typed functions: proposed

Ordinary Rust removes most of the rest. This runs today, with about thirty lines of adapter in the application
([`handler_styles.rs`](../../crates/turul-rpc/examples/handler_styles.rs)). Its test checks that both styles answer
alike.

Before:

```rust,ignore
struct Divide;

#[async_trait]
impl JsonRpcHandler for Divide {
    type Error = CalcError;

    async fn handle(
        &self,
        _method: &str,
        params: Option<RequestParams>,
        _session: Option<SessionContext>,
    ) -> Result<Value, CalcError> {
        let params = params.map_or(Value::Null, |params| params.to_value());
        let Operands { a, b } = serde_json::from_value(params)?;
        if b == 0.0 {
            return Err(CalcError::DivisionByZero);
        }
        Ok(json!(a / b))
    }
}

dispatcher.register_method("divide".into(), Divide);
```

After:

```rust,ignore
async fn divide(Operands { a, b }: Operands) -> Result<f64, CalcError> {
    if b == 0.0 {
        return Err(CalcError::DivisionByZero);
    }
    Ok(a / b)
}

dispatcher.register_method("divide".into(), typed(divide));
```

The question for the maintainer: **may `turul-rpc` gain a `typed` function that turns an async function with `serde`
parameters into a handler?** Nothing breaks without it; each application writes the adapter or the trait.

If accepted, these are to be settled first:

- State and the session. A closure can capture state. A second form that also takes the session may be enough.
- Results. `Into<Value>` cannot fail but excludes types that only implement `Serialize`.
- Where it lives. A new module of `turul-rpc-server`, so that the shim does not show it (ADR-003).
- `FunctionHandler`, which was meant for this. It takes boxed futures and raw parameters, and its notification type
  cannot be inferred when there is no notification handler. It stays until a release that may remove public items.

### 3. Macros: not now

What a macro would add to the form above, as a sketch that has not been compiled:

```rust,ignore
#[rpc_method(name = "divide")]
async fn divide(params: Operands) -> Result<f64, CalcError> { /* the same body */ }

rpc_methods!(dispatcher, [divide]);
```

It saves the method's name at registration and nothing else. Against that: a procedural-macro crate, which ADR-004
leaves out, slower builds, and errors that point into generated code. Reconsider when typed functions are in use and an
application registers enough methods for the list itself to be a burden.

### 4. Scheduling stays out of `turul-rpc`

A macro or a registration here could carry a workload hint. It should not:

- turul-rt's `TaskClass` is the one vocabulary for this. A second one would drift from it, and using that one would make
  a runtime a dependency.
- The framework classifies, at dispatch (turul-rt ADR-002 D9). Its own registration is where an application says that a
  method computes, as `computing_method` does in [`examples/src/lib.rs`](../../examples/src/lib.rs).

A framework's macro, such as turul-mcp-framework's for tools, is where such an attribute would belong.

## Consequences

- The trait stays the full interface. Typed functions would be a shorter way in, on the same dispatcher.
- turul-http's examples can drop the `SessionContext` literal once they use a release with `new`. Deriving `Display` and
  `Error` needs only `thiserror`, and no release.

## Revision log

- 2026-12-28: Proposed. `SessionContext::new` implemented.

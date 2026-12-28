//! A small `turul-rpc` server on stdin and stdout, written with async
//! functions, as in the README's quick start.
//!
//! ```text
//! cargo run -p turul-rpc --example simple_calculator
//! ```
//!
//! Then in another terminal:
//!
//! ```text
//! echo '{"jsonrpc":"2.0","method":"add","params":{"a":2,"b":3},"id":1}' \
//!   | cargo run -p turul-rpc --example simple_calculator -- --stdin
//! ```

use std::io::{self, BufRead, Write};

use serde::Deserialize;
use turul_rpc::prelude::*;

#[derive(thiserror::Error, Debug)]
#[error("division by zero")]
struct DivisionByZero;

impl ToJsonRpcError for DivisionByZero {
    fn to_error_object(&self) -> JsonRpcErrorObject {
        JsonRpcErrorObject::server_error(-32000, "division by zero", None)
    }
}

#[derive(Deserialize)]
struct Operands {
    a: f64,
    b: f64,
}

async fn divide(args: Operands) -> Result<f64, DivisionByZero> {
    if args.b == 0.0 {
        return Err(DivisionByZero);
    }
    Ok(args.a / args.b)
}

fn main() -> io::Result<()> {
    let mut dispatcher = JsonRpcDispatcher::<TypedError<DivisionByZero>>::new();
    dispatcher.register_method("add".into(), typed(async |x: Operands| Ok(x.a + x.b)));
    dispatcher.register_method("sub".into(), typed(async |x: Operands| Ok(x.a - x.b)));
    dispatcher.register_method("mul".into(), typed(async |x: Operands| Ok(x.a * x.b)));
    dispatcher.register_method("div".into(), typed(divide));

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    eprintln!(
        "turul-rpc simple_calculator listening on stdin (one JSON request per line; Ctrl-D to exit)"
    );

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let response = runtime.block_on(dispatcher.handle_batch(&line));
        if let Some(s) = response {
            writeln!(out, "{s}")?;
            out.flush()?;
        }
    }
    Ok(())
}

//! An MCP server of the project's own, for tests that start a real one: the
//! test binary in a role ([`crate::role`]), speaking MCP's JSON-RPC over its
//! standard input and output (step 30's seventh part, settled by the
//! maintainers: a test binary, never a hidden subcommand of the product).
//!
//! A test names it as a server's program with [`SERVER`]'s arguments, as
//! any other program: `command = this_binary()`, `args =
//! SERVER.arguments("echo,find")`, one tool for each name. The binary's
//! entry test calls [`serve_if_asked`], which in the child answers
//! `initialize`, `ping`, `tools/list` and `tools/call` (each tool says back
//! its name and the arguments it was given) until its input closes, then
//! ends the process; under the test runner it returns at once.
//!
//! The test runner's own lines before the entry test runs (`running 1
//! test`) reach its output too: the client takes a few lines that are not
//! messages, as it does from any server. It writes `cinmcp: ready` on its
//! standard error, which a test reads back through what the harness keeps
//! of it.

#![allow(
    clippy::disallowed_methods,
    reason = "a child process that reads its standard input and writes its standard output"
)]

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::role::Role;

/// The role: its options are the tools' names, joined by commas.
pub const SERVER: Role = Role::new("cinmcp-server=");

/// What it writes on its standard error once it is up.
pub const READY: &str = "cinmcp: ready";

/// Serves MCP over standard I/O and ends the process, when this process
/// was started in [`SERVER`]'s role; returns at once otherwise.
pub fn serve_if_asked() {
    let Some(options) = SERVER.options() else {
        return;
    };
    let tools: Vec<String> = options
        .split(',')
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    let _ = writeln!(std::io::stderr(), "{READY}");
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    // On a line of its own, whatever the test runner printed before.
    let _ = writeln!(out);
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(reply) = answer(&message, &tools) {
            let _ = writeln!(out, "{reply}");
            let _ = out.flush();
        }
    }
    drop(out);
    #[expect(clippy::exit, reason = "a child process ends when its input closes")]
    std::process::exit(0);
}

/// The reply to `message`, `None` for a notification.
fn answer(message: &Value, tools: &[String]) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let result = match method {
        "initialize" => json!({
            "protocolVersion": message["params"]["protocolVersion"]
                .as_str()
                .unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "cinmcp", "version": "1.0.0"},
        }),
        "ping" => json!({}),
        "tools/list" => json!({
            "tools": tools
                .iter()
                .map(|name| json!({
                    "name": name,
                    "description": format!("Says back `{name}` and its arguments."),
                    "inputSchema": {"type": "object"},
                }))
                .collect::<Vec<_>>(),
        }),
        "tools/call" => {
            let name = message["params"]["name"].as_str().unwrap_or("");
            json!({
                "content": [{
                    "type": "text",
                    "text": format!("{name}: {}", message["params"]["arguments"]),
                }],
                "isError": !tools.iter().any(|tool| tool == name),
            })
        }
        other => {
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": format!("no method `{other}`")},
            }));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_answers_the_handshake_the_list_and_a_call() {
        let tools = ["echo".to_owned()];
        let init = answer(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {"protocolVersion": "2025-03-26"}}),
            &tools,
        )
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(answer(&json!({"method": "notifications/initialized"}), &tools).is_none());
        let listed = answer(&json!({"id": 2, "method": "tools/list"}), &tools).unwrap();
        assert_eq!(listed["result"]["tools"][0]["name"], "echo");
        let called = answer(
            &json!({"id": 3, "method": "tools/call", "params": {"name": "echo", "arguments": {"a": 1}}}),
            &tools,
        )
        .unwrap();
        assert_eq!(called["result"]["content"][0]["text"], "echo: {\"a\":1}");
        let unknown = answer(&json!({"id": 4, "method": "resources/list"}), &tools).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }
}

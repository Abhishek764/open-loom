//! Model Context Protocol over standard input and output: one JSON message per line.
//!
//! Speaks both forms of the protocol: 2026-07-28, where every request stands alone, and the
//! earlier ones that open with `initialize`.

use serde_json::{json, Value};
use std::io::{BufRead, Write};

const STATELESS: &str = "2026-07-28";
const WITH_HANDSHAKE: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
/// The tools only change with the app.
const LIST_LASTS_MS: u32 = 3_600_000;

const PARSE_ERROR: i32 = -32700;
const UNKNOWN_METHOD: i32 = -32601;
const BAD_PARAMS: i32 = -32602;
const UNSUPPORTED_VERSION: i32 = -32022;

/// What a tool answers with.
#[derive(Default)]
pub struct Answer {
    pub text: String,
    /// JPEG bytes.
    pub picture: Option<Vec<u8>>,
}

pub trait Tools {
    /// The tool list, as the protocol describes it.
    fn list(&self) -> Value;
    fn has(&self, name: &str) -> bool;
    /// An `Err` is told to the caller, who can correct the arguments and try again.
    fn call(&mut self, name: &str, arguments: Value) -> Result<Answer, String>;
}

/// Answer requests until the input closes.
pub fn serve(input: impl BufRead, mut output: impl Write, tools: &mut impl Tools) -> std::io::Result<()> {
    for line in input.split(b'\n') {
        let line = line?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        if let Some(reply) = answer(&line, tools) {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

struct Problem {
    code: i32,
    message: String,
    data: Option<Value>,
}

fn problem(code: i32, message: impl Into<String>) -> Problem {
    Problem {
        code,
        message: message.into(),
        data: None,
    }
}

fn answer(line: &[u8], tools: &mut impl Tools) -> Option<Value> {
    let Ok(request) = serde_json::from_slice::<Value>(line) else {
        return Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": PARSE_ERROR, "message": "not JSON"}}));
    };
    // Without an id it is a notification, which gets no answer.
    let id = request.get("id")?.clone();
    let method = request["method"].as_str().unwrap_or_default();
    Some(match result(method, &request["params"], tools) {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(p) => {
            let mut error = json!({"code": p.code, "message": p.message});
            if let Some(data) = p.data {
                error["data"] = data;
            }
            json!({"jsonrpc": "2.0", "id": id, "error": error})
        }
    })
}

fn result(method: &str, params: &Value, tools: &mut impl Tools) -> Result<Value, Problem> {
    let me = json!({"name": "open-loom", "version": env!("CARGO_PKG_VERSION")});
    let version = params["_meta"][VERSION_KEY].as_str();
    if let Some(asked) = version.filter(|v| *v != STATELESS) {
        return Err(Problem {
            data: Some(json!({"supported": [STATELESS], "requested": asked})),
            ..problem(UNSUPPORTED_VERSION, "Unsupported protocol version")
        });
    }
    let mut out = match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or_default();
            let version = WITH_HANDSHAKE.into_iter().find(|v| *v == asked);
            return Ok(json!({
                "protocolVersion": version.unwrap_or(WITH_HANDSHAKE[0]),
                "capabilities": {"tools": {}},
                "serverInfo": me,
            }));
        }
        "ping" => return Ok(json!({})),
        "server/discover" => json!({
            "supportedVersions": [STATELESS],
            "capabilities": {"tools": {}},
            "_meta": {"io.modelcontextprotocol/serverInfo": me},
            "ttlMs": LIST_LASTS_MS,
            "cacheScope": "public",
        }),
        "tools/list" => json!({"tools": tools.list(), "ttlMs": LIST_LASTS_MS, "cacheScope": "public"}),
        "tools/call" => call(params, tools)?,
        _ => return Err(problem(UNKNOWN_METHOD, format!("unknown method {method:?}"))),
    };
    if version.is_some() || method == "server/discover" {
        out["resultType"] = "complete".into();
    }
    Ok(out)
}

fn call(params: &Value, tools: &mut impl Tools) -> Result<Value, Problem> {
    let name = params["name"].as_str().unwrap_or_default();
    if !tools.has(name) {
        return Err(problem(BAD_PARAMS, format!("unknown tool {name:?}")));
    }
    let arguments = match &params["arguments"] {
        Value::Null => json!({}),
        given => given.clone(),
    };
    Ok(match tools.call(name, arguments) {
        Ok(a) => {
            let mut content = vec![json!({"type": "text", "text": a.text})];
            if let Some(jpeg) = a.picture {
                use base64::Engine;
                let data = base64::engine::general_purpose::STANDARD.encode(jpeg);
                content.push(json!({"type": "image", "data": data, "mimeType": "image/jpeg"}));
            }
            json!({"content": content})
        }
        Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    impl Tools for Echo {
        fn list(&self) -> Value {
            json!([{"name": "echo", "inputSchema": {"type": "object"}}])
        }
        fn has(&self, name: &str) -> bool {
            name == "echo"
        }
        fn call(&mut self, _: &str, arguments: Value) -> Result<Answer, String> {
            match arguments["say"].as_str() {
                Some(text) => Ok(Answer {
                    text: text.into(),
                    picture: Some(vec![1, 2, 3]),
                }),
                None => Err("nothing to say".into()),
            }
        }
    }

    fn talk(lines: &[&str]) -> Vec<Value> {
        let mut out = Vec::new();
        serve(lines.join("\n").as_bytes(), &mut out, &mut Echo).unwrap();
        let text = String::from_utf8(out).unwrap();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn a_client_that_opens_with_a_handshake_is_served() {
        let replies = talk(&[
            r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":"two","method":"tools/call","params":{"name":"echo","arguments":{"say":"hi"}}}"#,
        ]);
        assert_eq!(replies.len(), 3, "a notification gets no answer");
        assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(replies[1]["result"]["tools"][0]["name"], "echo");
        assert_eq!(replies[2]["id"], "two");
        assert_eq!(replies[2]["result"]["content"][0]["text"], "hi");
        assert_eq!(replies[2]["result"]["content"][1]["data"], "AQID");
    }

    #[test]
    fn a_client_without_a_handshake_is_served() {
        let meta = r#""_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}"#;
        let replies = talk(&[
            &format!(r#"{{"jsonrpc":"2.0","id":1,"method":"server/discover","params":{{{meta}}}}}"#),
            &format!(
                r#"{{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{{{meta},"name":"echo","arguments":{{"say":"hi"}}}}}}"#
            ),
        ]);
        assert_eq!(replies[0]["result"]["supportedVersions"], json!(["2026-07-28"]));
        assert_eq!(replies[1]["result"]["resultType"], "complete");
    }

    #[test]
    fn an_unknown_version_is_told_which_ones_work() {
        let replies = talk(&[
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"1900-01-01"}}}"#,
        ]);
        assert_eq!(replies[0]["error"]["code"], -32022);
        assert_eq!(replies[0]["error"]["data"]["supported"], json!(["2026-07-28"]));
    }

    #[test]
    fn mistakes_are_answered_and_do_not_end_the_conversation() {
        let replies = talk(&[
            "{oops",
            r#"{"jsonrpc":"2.0","id":1,"method":"resources/list"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"nope"}}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"echo"}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"ping"}"#,
        ]);
        assert_eq!(replies[0]["error"]["code"], -32700);
        assert_eq!(replies[1]["error"]["code"], -32601);
        assert_eq!(replies[2]["error"]["code"], -32602);
        assert_eq!(replies[3]["result"]["isError"], true);
        assert_eq!(replies[4]["result"], json!({}));
    }
}

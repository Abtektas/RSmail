//! End to end: the binary, spoken to over stdio.

mod common;

use common::{WITH_ATTACHMENT, fixture, meta};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
fn initialize_list_and_call_every_tool() {
    let mut f = fixture();
    f.add(f.all, meta(1, 1, "quarterly report"));
    f.body(1, WITH_ATTACHMENT);
    // The app is closed: no writer keeps the database open.
    drop(f.store);

    let mut server = Command::new(env!("CARGO_BIN_EXE_roligmail-mcp"))
        .env("MAILCLIENT_DATA_DIR", f.dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = server.stdin.take().unwrap();
    let mut stdout = BufReader::new(server.stdout.take().unwrap());
    let mut send = |msg: Value| writeln!(stdin, "{msg}").unwrap();
    let mut receive = || {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).expect("one JSON-RPC message per line")
    };

    send(json!({
        "jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "0" }
        }
    }));
    let init = receive();
    assert!(
        init["result"]["capabilities"]["tools"].is_object(),
        "{init}"
    );
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("untrusted")
    );
    send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));

    send(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }));
    let list = receive();
    let tools = list["result"]["tools"].as_array().unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    names.sort_unstable();
    assert_eq!(names, ["list_attachments", "read_thread", "search_mail"]);
    for t in tools {
        assert_eq!(t["annotations"]["readOnlyHint"], true, "{t}");
    }

    let mut call = |id: u32, name: &str, arguments: Value| {
        send(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": name, "arguments": arguments }
        }));
        let reply = receive();
        assert_eq!(reply["id"], id);
        let result = &reply["result"];
        let text = result["content"][0]["text"].as_str().unwrap().to_owned();
        (result["isError"] == true, text)
    };
    let (failed, text) = call(2, "search_mail", json!({ "query": "report" }));
    assert!(!failed, "{text}");
    assert!(text.contains(r#""thread_id":"1""#), "{text}");
    let (failed, text) = call(3, "read_thread", json!({ "thread_id": "1" }));
    assert!(!failed, "{text}");
    assert!(text.contains("The report is attached."), "{text}");
    let (failed, text) = call(4, "list_attachments", json!({ "thread_id": "1" }));
    assert!(!failed, "{text}");
    assert!(text.contains("q3.pdf"), "{text}");
    let (failed, text) = call(5, "read_thread", json!({ "thread_id": "404" }));
    assert!(failed, "{text}");

    drop(stdin);
    let out = server.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "the server logs nothing: {out:?}");
}

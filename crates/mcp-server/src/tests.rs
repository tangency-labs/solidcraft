use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::{
    Cancelled, Contents, Effect, Info, PROTOCOL_VERSION, ProgressReporter, Reference, ResourceError, SUPPORTED_VERSIONS, Server, Tools,
    cancelled_notification, check_arguments, object, progress_notification, progress_token, string, text_result, tool,
};

/// One app's tools: `echo` and `level`, nothing behind them (no engine, no design). `log` records
/// every listing and call in order.
#[derive(Default)]
struct Echo {
    calls: Vec<Value>,
    log: Vec<String>,
}

impl Tools for Echo {
    fn instructions(&self) -> String {
        "Echo test tools.".into()
    }
    fn list(&mut self) -> Vec<Value> {
        self.log.push("list".into());
        vec![
            tool("echo", "Echo", "Say `text` back.", object(json!({"text": string("What to say")}), &["text"]), Effect::ReadOnly),
            tool("level", "Level", "Set the level.", object(json!({"level": {"type": "string", "enum": ["low", "high"]}}), &[]), Effect::Edits),
        ]
    }
    fn call(&mut self, name: &str, args: &Value) -> Value {
        self.log.push(format!("call {name}"));
        self.calls.push(json!({"name": name, "args": args}));
        text_result(args["text"].as_str().unwrap_or_default(), false)
    }
}

fn info() -> Info {
    Info { name: "echo", title: "Echo", version: "1.0.0", max_line: 1 << 16 }
}

fn serve(lines: &[Value]) -> (Server<Echo>, Vec<Value>) {
    serve_with(Echo::default(), lines)
}

fn serve_with<T: Tools>(tools: T, lines: &[Value]) -> (Server<T>, Vec<Value>) {
    let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
    let mut output = Vec::new();
    let mut s = Server::new(info(), tools);
    s.serve(std::io::Cursor::new(input), &mut output).unwrap();
    let replies = String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    (s, replies)
}

/// A registered tool is listed and called over the stdio transport, with no engine behind it.
#[test]
fn a_registered_tool_is_served_over_stdio() {
    let (mut s, replies) = serve(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "echo", "arguments": {"text": "hi"}}}),
    ]);
    assert_eq!(replies.len(), 3, "the notification gets no reply: {replies:?}");
    let init = &replies[0]["result"];
    assert_eq!(init["protocolVersion"], "2025-03-26");
    assert_eq!(init["serverInfo"], json!({"name": "echo", "title": "Echo", "version": "1.0.0"}));
    assert_eq!(init["instructions"], "Echo test tools.");
    assert!(s.is_initialized());
    assert_eq!(replies[1]["result"]["tools"][0]["name"], "echo");
    assert_eq!(replies[1]["result"]["tools"][0]["annotations"]["readOnlyHint"], true);
    assert_eq!(replies[2], json!({"jsonrpc": "2.0", "id": 3, "result": {"content": [{"type": "text", "text": "hi"}]}}));
    assert_eq!(s.tools().calls, vec![json!({"name": "echo", "args": {"text": "hi"}})]);
}

/// Arguments are checked against the tool's schema before the tool runs; unknown tools and
/// methods are JSON-RPC errors.
#[test]
fn arguments_break_the_schema_before_the_tool_runs() {
    let (mut s, replies) = serve(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "echo", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "echo", "arguments": {"text": 3}}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "echo", "arguments": {"text": "a", "loud": true}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "shout", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "nope"}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "resources/read", "params": {"uri": "x://y"}}),
    ]);
    let codes: Vec<&Value> = replies.iter().map(|r| &r["error"]["code"]).collect();
    assert_eq!(codes, [&json!(-32602), &json!(-32602), &json!(-32602), &json!(-32602), &json!(-32601), &json!(-32002)], "{replies:?}");
    assert_eq!(replies[0]["error"]["message"], "echo: missing required argument `text`");
    assert_eq!(replies[2]["error"]["message"], "echo: unknown argument `loud`; its arguments are: text");
    assert!(s.tools().calls.is_empty());
    let defs = s.tools().list();
    assert!(check_arguments(&defs, "echo", &json!({"text": "a"})).is_ok());
    // A misspelt argument names the one it was probably meant to be; a far one only lists them.
    let refused = |key: &str| check_arguments(&defs, "echo", &json!({"text": "a", key: "a"})).unwrap_err();
    assert_eq!(refused("txet"), "echo: unknown argument `txet` (did you mean `text`?); its arguments are: text");
    assert_eq!(refused("Text"), "echo: unknown argument `Text` (did you mean `text`?); its arguments are: text");
    assert_eq!(refused("tx"), "echo: unknown argument `tx`; its arguments are: text");
    assert_eq!(refused(""), "echo: unknown argument ``; its arguments are: text");
    assert!(refused(&"t".repeat(10_000)).ends_with("; its arguments are: text"));
}

/// Hostile framing: oversized lines, bad UTF-8 and bad JSON are answered and the server goes on.
#[test]
fn hostile_lines_are_answered_and_serving_goes_on() {
    let mut input = vec![b'x'; (1 << 16) + 10];
    input.push(b'\n');
    input.extend_from_slice(b"\xff\xfe\n{not json\n[]\n");
    input.extend_from_slice(json!({"jsonrpc": "2.0", "id": 9, "method": "ping"}).to_string().as_bytes());
    let mut output = Vec::new();
    Server::new(info(), Echo::default()).serve(std::io::Cursor::new(input), &mut output).unwrap();
    let replies: Vec<Value> = String::from_utf8(output).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let codes: Vec<&Value> = replies.iter().map(|r| r.get("error").map_or(&r["result"], |e| &e["code"])).collect();
    assert_eq!(codes, [&json!(-32600), &json!(-32700), &json!(-32700), &json!(-32600), &json!({})], "{replies:?}");
}

#[test]
fn base64_matches_rfc4648() {
    for (i, o) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
        assert_eq!(crate::base64(i.as_bytes()), o);
    }
    let r = crate::image_result(b"foo", "image/png", "info");
    assert_eq!(r, json!({"content": [{"type": "image", "data": "Zm9v", "mimeType": "image/png"}, {"type": "text", "text": "info"}]}));
}

fn ping(id: usize) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "ping"})
}

fn notification() -> Value {
    json!({"jsonrpc": "2.0", "method": "notifications/progress"})
}

fn reply<T: Tools>(s: &mut Server<T>, msg: &Value) -> Option<Value> {
    s.handle_line(&msg.to_string()).map(|r| serde_json::from_str(&r).unwrap())
}

/// A batch answers each request in it and none of its notifications; a batch of notifications
/// only gets no reply at all; a batch holds at most 1000 messages.
#[test]
fn batches_answer_their_requests_up_to_the_limit() {
    let mut s = Server::new(info(), Echo::default());
    let mixed =
        json!([ping(1), notification(), {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "echo", "arguments": {"text": "b"}}}]);
    let replies = reply(&mut s, &mixed).unwrap();
    assert_eq!(
        replies,
        json!([{"jsonrpc": "2.0", "id": 1, "result": {}}, {"jsonrpc": "2.0", "id": 2, "result": {"content": [{"type": "text", "text": "b"}]}}])
    );
    assert_eq!(reply(&mut s, &json!([notification(), notification()])), None);
    let full: Vec<Value> = (0..1000).map(ping).collect();
    assert_eq!(reply(&mut s, &Value::Array(full)).unwrap().as_array().map(Vec::len), Some(1000));
    let over: Vec<Value> = (0..1001).map(ping).collect();
    let r = reply(&mut s, &Value::Array(over)).unwrap();
    assert_eq!(r, json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32600, "message": "batch too large"}}));
}

/// We send no requests, so a response is never answered, alone or in a batch; a message with
/// neither a method nor a result, or one that is not an object, is refused; a blank line is skipped.
#[test]
fn a_response_we_never_asked_for_is_ignored() {
    let mut s = Server::new(info(), Echo::default());
    assert_eq!(reply(&mut s, &json!({"jsonrpc": "2.0", "id": 1, "result": {}})), None);
    assert_eq!(reply(&mut s, &json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -1, "message": "no"}})), None);
    assert_eq!(
        reply(&mut s, &json!([{"jsonrpc": "2.0", "id": 3, "result": {}}, ping(4)])).unwrap(),
        json!([{"jsonrpc": "2.0", "id": 4, "result": {}}])
    );
    let r = reply(&mut s, &json!({"jsonrpc": "2.0", "id": 5})).unwrap();
    assert_eq!(r, json!({"jsonrpc": "2.0", "id": 5, "error": {"code": -32600, "message": "missing `method`"}}));
    let r = reply(&mut s, &json!(42)).unwrap();
    assert_eq!(r, json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32600, "message": "message must be an object"}}));
    assert_eq!(s.handle_line("   "), None);
    assert!(s.tools().log.is_empty());
}

/// A request's id is a string or an integer (MCP: never null). One with any other id is refused
/// as an invalid request, with a null id as JSON-RPC answers an id it cannot read, and nothing
/// runs: the client could not tell which request the reply belongs to, nor cancel it.
#[test]
fn a_request_whose_id_is_not_a_string_or_an_integer_is_refused_unrun() {
    let mut s = Server::new(info(), Echo::default());
    let refused = json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32600, "message": "`id` must be a string or an integer"}});
    for id in [json!(null), json!(1.5), json!(true), json!({"n": 1}), json!([1])] {
        let call = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": "echo", "arguments": {"text": "hi"}}});
        assert_eq!(reply(&mut s, &call), Some(refused.clone()), "id {id}");
        let batch = json!([call, ping(7)]);
        assert_eq!(reply(&mut s, &batch), Some(json!([refused, {"jsonrpc": "2.0", "id": 7, "result": {}}])), "id {id} in a batch");
    }
    assert!(s.tools().calls.is_empty(), "{:?}", s.tools().calls);
    for id in [json!("a-1"), json!(0), json!(-3), json!(u64::MAX)] {
        let r = reply(&mut s, &json!({"jsonrpc": "2.0", "id": id, "method": "ping"})).unwrap();
        assert_eq!(r, json!({"jsonrpc": "2.0", "id": id, "result": {}}));
    }
}

/// A version we speak is echoed; one we don't, or none, gets ours.
#[test]
fn an_unknown_protocol_version_gets_ours() {
    let mut s = Server::new(info(), Echo::default());
    let version = |s: &mut Server<Echo>, params: Value| {
        reply(s, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": params})).unwrap()["result"]["protocolVersion"].clone()
    };
    for v in SUPPORTED_VERSIONS {
        assert_eq!(version(&mut s, json!({"protocolVersion": v})), json!(v));
    }
    assert_eq!(version(&mut s, json!({"protocolVersion": "1999-01-01"})), json!(PROTOCOL_VERSION));
    assert_eq!(version(&mut s, json!({"protocolVersion": 7})), json!(PROTOCOL_VERSION));
    assert_eq!(version(&mut s, json!({})), json!(PROTOCOL_VERSION));
    assert!(!s.is_initialized(), "initialized only by the client's notification");
}

/// `arguments: null` is no arguments; a value outside a property's `enum` is refused before the
/// tool runs.
#[test]
fn null_arguments_are_none_and_enums_are_checked() {
    let mut s = Server::new(info(), Echo::default());
    let call = |s: &mut Server<Echo>, id: u64, args: Value| {
        reply(s, &json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": "level", "arguments": args}})).unwrap()
    };
    assert!(call(&mut s, 1, Value::Null).get("result").is_some());
    let none = reply(&mut s, &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "level"}})).unwrap();
    assert!(none.get("result").is_some(), "{none}");
    assert!(call(&mut s, 3, json!({"level": "high"})).get("result").is_some());
    let r = call(&mut s, 4, json!({"level": "loud"}));
    assert_eq!(r["error"], json!({"code": -32602, "message": "level: `level` must be one of [\"low\",\"high\"]"}));
    let r = call(&mut s, 5, json!([]));
    assert_eq!(r["error"], json!({"code": -32602, "message": "level: arguments must be an object"}));
    let args: Vec<&Value> = s.tools().calls.iter().map(|c| &c["args"]).collect();
    assert_eq!(args, [&json!({}), &json!({}), &json!({"level": "high"})]);
}

/// An app that serves no resources, templates or prompts lists none of each, says it serves only
/// tools, and has no prompt to fill in or argument to complete.
#[test]
fn the_default_lists_are_empty() {
    let mut s = Server::new(info(), Echo::default());
    let result = |s: &mut Server<Echo>, method: &str| reply(s, &json!({"jsonrpc": "2.0", "id": 1, "method": method})).unwrap()["result"].clone();
    assert_eq!(result(&mut s, "resources/list"), json!({"resources": []}));
    assert_eq!(result(&mut s, "resources/templates/list"), json!({"resourceTemplates": []}));
    assert_eq!(result(&mut s, "prompts/list"), json!({"prompts": []}));
    assert_eq!(result(&mut s, "initialize")["capabilities"], json!({"tools": {"listChanged": false}}));
    for method in ["prompts/get", "completion/complete"] {
        let r = reply(&mut s, &json!({"jsonrpc": "2.0", "id": 2, "method": method, "params": {"name": "describe"}})).unwrap();
        assert_eq!(r["error"]["code"], -32601, "{method}: {r}");
    }
}

/// An app that serves more than tools: a prompt with a required and an optional argument, a
/// resource template, a Markdown resource and a PNG, and suggestions for any argument. `asked`
/// records every prompt filled in and every completion asked for.
#[derive(Default)]
struct Library {
    asked: Vec<String>,
}

impl Tools for Library {
    fn instructions(&self) -> String {
        "Library test.".into()
    }
    fn list(&mut self) -> Vec<Value> {
        Vec::new()
    }
    fn call(&mut self, name: &str, _: &Value) -> Value {
        text_result(format!("no tool `{name}`"), true)
    }
    fn resources(&self) -> Vec<Value> {
        vec![
            json!({"uri": "lib://readme", "name": "Readme", "mimeType": "text/markdown"}),
            json!({"uri": "lib://logo", "name": "Logo", "mimeType": "image/png"}),
        ]
    }
    fn resource_templates(&self) -> Vec<Value> {
        vec![json!({"uriTemplate": "lib://parts/{name}", "name": "Part", "mimeType": "text/markdown"})]
    }
    fn read_resource(&mut self, uri: &str) -> Option<Result<Contents, String>> {
        let markdown = |text: String| Contents::Text { mime_type: "text/markdown".into(), text };
        Some(Ok(match uri {
            "lib://readme" => markdown("# Parts\n\nA \"quoted\" line.".into()),
            "lib://logo" => Contents::Blob { mime_type: "image/png".into(), data: b"foo".to_vec() },
            "lib://parts/broken" => return Some(Err("the part is being rebuilt".into())),
            _ => markdown(format!("# {}", uri.strip_prefix("lib://parts/")?)),
        }))
    }
    fn prompts(&self) -> Vec<Value> {
        vec![json!({"name": "describe", "title": "Describe a part", "arguments": [{"name": "part", "required": true}, {"name": "tone"}]})]
    }
    fn get_prompt(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.asked.push(format!("{name} {args}"));
        let text = format!("Describe {} in a {} tone.", args["part"].as_str().unwrap_or_default(), args["tone"].as_str().unwrap_or("plain"));
        Ok(json!({"messages": [{"role": "user", "content": {"type": "text", "text": text}}]}))
    }
    fn complete(&mut self, reference: Reference<'_>, argument: &str, value: &str) -> Vec<String> {
        self.asked.push(format!("{reference:?} {argument}={value}"));
        (0..150).map(|i| format!("{value}{i}")).collect()
    }
}

/// The shared crate serves an app's prompt, resource template and Markdown and binary resources,
/// and tells the client at `initialize` that it does (#13336).
#[test]
fn an_app_serves_prompts_templates_and_markdown_or_binary_resources() {
    let request = |id: u64, method: &str, params: Value| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    let (mut s, replies) = serve_with(
        Library::default(),
        &[
            request(1, "initialize", json!({"protocolVersion": PROTOCOL_VERSION})),
            request(2, "prompts/list", json!({})),
            request(3, "prompts/get", json!({"name": "describe", "arguments": {"part": "bracket"}})),
            request(4, "resources/templates/list", json!({})),
            request(5, "resources/read", json!({"uri": "lib://readme"})),
            request(6, "resources/read", json!({"uri": "lib://logo"})),
            request(7, "resources/read", json!({"uri": "lib://parts/bracket"})),
            request(8, "resources/read", json!({"uri": "lib://parts/broken"})),
            request(9, "resources/read", json!({"uri": "lib://nope"})),
        ],
    );
    let result = |i: usize| &replies[i]["result"];
    assert_eq!(
        result(0)["capabilities"],
        json!({"tools": {"listChanged": false}, "resources": {"listChanged": false}, "prompts": {"listChanged": false}, "completions": {}})
    );
    assert_eq!(result(1)["prompts"][0]["name"], "describe");
    assert_eq!(result(2), &json!({"messages": [{"role": "user", "content": {"type": "text", "text": "Describe bracket in a plain tone."}}]}));
    assert_eq!(result(3), &json!({"resourceTemplates": [{"uriTemplate": "lib://parts/{name}", "name": "Part", "mimeType": "text/markdown"}]}));
    // The Markdown goes out as it is, not as a JSON string of it.
    assert_eq!(result(4), &json!({"contents": [{"uri": "lib://readme", "mimeType": "text/markdown", "text": "# Parts\n\nA \"quoted\" line."}]}));
    assert_eq!(result(5), &json!({"contents": [{"uri": "lib://logo", "mimeType": "image/png", "blob": "Zm9v"}]}));
    assert_eq!(result(6), &json!({"contents": [{"uri": "lib://parts/bracket", "mimeType": "text/markdown", "text": "# bracket"}]}));
    assert_eq!(replies[7]["error"], json!({"code": -32603, "message": "the part is being rebuilt"}));
    assert_eq!(replies[8]["error"]["code"], -32002);
    assert_eq!(s.tools().asked, [r#"describe {"part":"bracket"}"#]);
}

#[test]
fn resource_reads_require_a_nonempty_uri() {
    let mut server = Server::new(info(), Library::default());
    for params in [json!({}), json!({"uri": null}), json!({"uri": 42}), json!({"uri": ""}), json!({"uri": "   "})] {
        let response = reply(&mut server, &json!({"jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": params})).unwrap();
        assert_eq!(response["error"]["code"], -32602, "{params}: {response}");
    }
    let missing = reply(&mut server, &json!({"jsonrpc": "2.0", "id": 2, "method": "resources/read", "params": {"uri": "lib://missing"}})).unwrap();
    assert_eq!(missing["error"]["code"], -32002);
    let known = reply(&mut server, &json!({"jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": {"uri": "lib://readme"}})).unwrap();
    assert_eq!(known["result"]["contents"][0]["uri"], "lib://readme");
}

/// A prompt is filled in only with the arguments its listing declares, each a string, the
/// required ones present; anything else is invalid params and the app is never asked.
#[test]
fn prompt_arguments_are_checked_before_the_prompt_is_filled_in() {
    let mut s = Server::new(info(), Library::default());
    let get =
        |s: &mut Server<Library>, params: Value| reply(s, &json!({"jsonrpc": "2.0", "id": 1, "method": "prompts/get", "params": params})).unwrap();
    for (params, message) in [
        (json!({"arguments": {"part": "a"}}), "missing prompt `name`"),
        (json!({"name": "summarise"}), "unknown prompt `summarise`"),
        (json!({"name": "describe"}), "describe: missing required argument `part`"),
        (json!({"name": "describe", "arguments": ["a"]}), "describe: arguments must be an object"),
        (json!({"name": "describe", "arguments": {"part": 3}}), "describe: argument `part` must be a string"),
        (json!({"name": "describe", "arguments": {"part": null}}), "describe: argument `part` must be a string"),
        (json!({"name": "describe", "arguments": {"part": "a", "size": "big"}}), "describe: unknown argument `size`; its arguments are: part, tone"),
    ] {
        assert_eq!(get(&mut s, params.clone())["error"], json!({"code": -32602, "message": message}), "{params}");
    }
    assert!(s.tools().asked.is_empty());
    let filled = get(&mut s, json!({"name": "describe", "arguments": {"part": "hinge", "tone": "dry"}}));
    assert_eq!(filled["result"]["messages"][0]["content"]["text"], "Describe hinge in a dry tone.");
}

/// Completion asks the app about a listed prompt or a resource, and sends the first 100
/// suggestions with how many there are; a bad reference or argument is invalid params.
#[test]
fn completion_suggests_up_to_a_hundred_values() {
    let mut s = Server::new(info(), Library::default());
    let complete = |s: &mut Server<Library>, params: Value| {
        reply(s, &json!({"jsonrpc": "2.0", "id": 1, "method": "completion/complete", "params": params})).unwrap()
    };
    let r = complete(&mut s, json!({"ref": {"type": "ref/prompt", "name": "describe"}, "argument": {"name": "part", "value": "br"}}));
    let completion = &r["result"]["completion"];
    assert_eq!(completion["values"].as_array().map(Vec::len), Some(100), "{r}");
    assert_eq!((&completion["values"][0], &completion["total"], &completion["hasMore"]), (&json!("br0"), &json!(150), &json!(true)));
    let r = complete(&mut s, json!({"ref": {"type": "ref/resource", "uri": "lib://parts/{name}"}, "argument": {"name": "name", "value": ""}}));
    assert_eq!(r["result"]["completion"]["values"][99], "99");
    assert_eq!(s.tools().asked, [r#"Prompt("describe") part=br"#, r#"Resource("lib://parts/{name}") name="#]);
    let bad_ref = "`ref` must be a prompt's {type: ref/prompt, name} or a resource's {type: ref/resource, uri}";
    let bad_argument = "`argument` must have a `name` and a `value`, both strings";
    for (params, message) in [
        (json!({"ref": {"type": "ref/prompt", "name": "summarise"}, "argument": {"name": "a", "value": ""}}), "unknown prompt `summarise`"),
        (json!({"ref": {"type": "ref/tool", "name": "x"}, "argument": {"name": "a", "value": ""}}), bad_ref),
        (json!({"ref": {"type": "ref/resource"}, "argument": {"name": "a", "value": ""}}), bad_ref),
        (json!({"argument": {"name": "a", "value": ""}}), bad_ref),
        (json!({"ref": {"type": "ref/prompt", "name": "describe"}, "argument": {"name": "part"}}), bad_argument),
        (json!({"ref": {"type": "ref/prompt", "name": "describe"}}), bad_argument),
    ] {
        assert_eq!(complete(&mut s, params.clone())["error"], json!({"code": -32602, "message": message}), "{params}");
    }
    assert_eq!(s.tools().asked.len(), 2, "a refused completion never reaches the app");
}

/// `Tools::call` runs right after the listing its arguments were checked against, every time,
/// whatever was listed before it; a refused call is listed and never run.
#[test]
fn every_call_runs_right_after_its_listing() {
    let mut s = Server::new(info(), Echo::default());
    let call = |name: &str, args: Value| json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}});
    reply(&mut s, &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}));
    reply(&mut s, &call("echo", json!({"text": "a"})));
    reply(&mut s, &call("echo", json!({})));
    reply(&mut s, &json!([call("level", json!({})), call("echo", json!({"text": "b"}))]));
    assert_eq!(s.tools().log, ["list", "list", "call echo", "list", "list", "call level", "list", "call echo"]);
}

/// Open schemas forward extra keys, but still check declared properties and required fields.
#[test]
fn additional_properties_are_forwarded_only_when_allowed() {
    let mut schema = object(json!({"theme": {"type": "string"}}), &["theme"]);
    for additional in [None, Some(false), Some(true)] {
        if let Some(allow) = additional {
            schema["additionalProperties"] = json!(allow);
        } else {
            schema.as_object_mut().unwrap().remove("additionalProperties");
        }
        let defs = vec![tool("prefs", "Preferences", "Set preferences", schema.clone(), Effect::Edits)];
        assert_eq!(check_arguments(&defs, "prefs", &json!({"theme": "dark", "other": 1})).is_ok(), additional == Some(true));
        assert!(check_arguments(&defs, "prefs", &json!({"theme": 1})).is_err());
        assert!(check_arguments(&defs, "prefs", &json!({"other": 1})).is_err());
    }
}

/// Standard MCP `notifications/cancelled` parsing accepts string & integer `requestId`s, rejects
/// requests and malformed payloads, and invokes both `Tools::cancel` and `with_on_cancel` hooks
/// without emitting a JSON-RPC reply.
#[test]
fn cancelled_notification_parses_valid_messages_and_invokes_hooks() {
    assert_eq!(
        cancelled_notification(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":42,"reason":"user aborted"}}"#),
        Some(Cancelled { request_id: json!(42), reason: Some("user aborted".into()) })
    );
    assert_eq!(
        cancelled_notification(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"req-7"}}"#),
        Some(Cancelled { request_id: json!("req-7"), reason: None })
    );
    for invalid in [
        r#"{"jsonrpc":"2.0","id":1,"method":"notifications/cancelled","params":{"requestId":42}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":null}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1.5}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":{"id":1}}}"#,
        "not json",
    ] {
        assert_eq!(cancelled_notification(invalid), None, "{invalid}");
    }

    #[derive(Default)]
    struct CancelSpy {
        seen: Vec<(Value, Option<String>)>,
    }
    impl Tools for CancelSpy {
        fn instructions(&self) -> String {
            "spy".into()
        }
        fn list(&mut self) -> Vec<Value> {
            Vec::new()
        }
        fn call(&mut self, _: &str, _: &Value) -> Value {
            text_result("ok", false)
        }
        fn cancel(&mut self, request_id: &Value, reason: Option<&str>) {
            self.seen.push((request_id.clone(), reason.map(str::to_owned)));
        }
    }

    let hook_seen: Arc<Mutex<Vec<(Value, Option<String>)>>> = Arc::new(Mutex::new(Vec::new()));
    let hook_log = Arc::clone(&hook_seen);
    let mut s = Server::new(info(), CancelSpy::default()).with_on_cancel(move |id, reason| {
        hook_log.lock().unwrap().push((id.clone(), reason.map(str::to_owned)));
    });
    assert_eq!(
        reply(&mut s, &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": 11, "reason": "timeout"}})),
        None
    );
    assert_eq!(reply(&mut s, &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": "abc"}})), None);
    assert_eq!(reply(&mut s, &json!({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": null}})), None);

    let expected = vec![(json!(11), Some("timeout".to_string())), (json!("abc"), None)];
    assert_eq!(s.tools().seen, expected);
    assert_eq!(*hook_seen.lock().unwrap(), expected);
}

/// Standard MCP `notifications/progress` serializes string & integer `_meta.progressToken` values,
/// supports thread-safe emission via `ProgressReporter`, and emits nothing when no valid
/// `progressToken` is supplied.
#[test]
fn progress_notifications_serialize_string_and_integer_tokens_and_omit_when_absent() {
    assert_eq!(progress_token(&json!({"_meta": {"progressToken": "tok-1"}})), Some(json!("tok-1")));
    assert_eq!(progress_token(&json!({"_meta": {"progressToken": 99}})), Some(json!(99)));
    assert_eq!(progress_token(&json!({"_meta": {"progressToken": 1.5}})), None);
    assert_eq!(progress_token(&json!({"_meta": {"progressToken": true}})), None);
    assert_eq!(progress_token(&json!({})), None);

    assert_eq!(
        progress_notification(&json!("tok-1"), 1.0, Some(4.0), Some("step 1/4")),
        json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": "tok-1", "progress": 1, "total": 4, "message": "step 1/4"}})
    );
    assert_eq!(
        progress_notification(&json!(7), 0.5, None, Some("")),
        json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": 7, "progress": 0.5}})
    );

    struct Stepper;
    impl Tools for Stepper {
        fn instructions(&self) -> String {
            "stepper".into()
        }
        fn list(&mut self) -> Vec<Value> {
            vec![tool("work", "Work", "Do two steps.", object(json!({}), &[]), Effect::ReadOnly)]
        }
        fn call(&mut self, _: &str, _: &Value) -> Value {
            text_result("done", false)
        }
        fn call_with_progress(&mut self, _: &str, _: &Value, progress: Option<&ProgressReporter>) -> Value {
            if let Some(p) = progress {
                p.report(1.0, Some(2.0), Some("step 1/2"));
                p.report(2.0, Some(2.0), None);
            }
            text_result("done", false)
        }
    }

    let (_, messages) = serve_with(
        Stepper,
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "work", "arguments": {}, "_meta": {"progressToken": "p-str"}}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "work", "arguments": {}, "_meta": {"progressToken": 42}}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "work", "arguments": {}}}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "work", "arguments": {}, "_meta": {"progressToken": true}}}),
        ],
    );
    assert_eq!(
        messages,
        vec![
            json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": "p-str", "progress": 1, "total": 2, "message": "step 1/2"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": "p-str", "progress": 2, "total": 2}}),
            json!({"jsonrpc": "2.0", "id": 1, "result": {"content": [{"type": "text", "text": "done"}]}}),
            json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": 42, "progress": 1, "total": 2, "message": "step 1/2"}}),
            json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": 42, "progress": 2, "total": 2}}),
            json!({"jsonrpc": "2.0", "id": 2, "result": {"content": [{"type": "text", "text": "done"}]}}),
            json!({"jsonrpc": "2.0", "id": 3, "result": {"content": [{"type": "text", "text": "done"}]}}),
            json!({"jsonrpc": "2.0", "id": 4, "result": {"content": [{"type": "text", "text": "done"}]}}),
        ]
    );
}

/// An app that opts into resource subscriptions and `list_changed` notifications advertises both
/// capabilities, validates `resources/subscribe` and `resources/unsubscribe`, and flushes queued
/// notifications over stdio right after the triggering response.
#[test]
fn resource_subscriptions_and_notifications_work_over_stdio() {
    #[derive(Default)]
    struct LiveResources {
        initialized: bool,
        subscribed: std::collections::BTreeSet<String>,
        queued: Vec<Value>,
    }

    impl Tools for LiveResources {
        fn instructions(&self) -> String {
            "Live resource test.".into()
        }
        fn list(&mut self) -> Vec<Value> {
            vec![tool("mutate", "Mutate", "Change state.", object(json!({}), &[]), Effect::Edits)]
        }
        fn call(&mut self, _name: &str, _args: &Value) -> Value {
            self.queued.push(crate::notification("notifications/resources/list_changed", None));
            for uri in &self.subscribed {
                self.queued.push(crate::notification("notifications/resources/updated", Some(json!({"uri": uri}))));
            }
            text_result("ok", false)
        }
        fn resources(&self) -> Vec<Value> {
            vec![json!({"uri": "live://doc", "name": "Doc", "mimeType": "application/json"})]
        }
        fn resource_subscribe(&self) -> bool {
            true
        }
        fn resource_list_changed(&self) -> bool {
            true
        }
        fn subscribe_resource(&mut self, uri: &str) -> Result<(), ResourceError> {
            if uri != "live://doc" {
                return Err(ResourceError::NotFound(format!("unknown resource `{uri}`")));
            }
            self.subscribed.insert(uri.to_owned());
            Ok(())
        }
        fn unsubscribe_resource(&mut self, uri: &str) -> Result<(), ResourceError> {
            if uri != "live://doc" && !self.subscribed.contains(uri) {
                return Err(ResourceError::NotFound(format!("unknown resource `{uri}`")));
            }
            self.subscribed.remove(uri);
            Ok(())
        }
        fn on_initialized(&mut self) {
            self.initialized = true;
        }
        fn take_notifications(&mut self) -> Vec<Value> {
            std::mem::take(&mut self.queued)
        }
    }

    // Default Tools implementations do not expose subscribe/unsubscribe.
    let mut default_server = Server::new(info(), Library::default());
    for method in ["resources/subscribe", "resources/unsubscribe"] {
        let r = reply(&mut default_server, &json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": {"uri": "lib://readme"}})).unwrap();
        assert_eq!(r["error"]["code"], -32601, "{method}: {r}");
    }

    let req = |id: u64, method: &str, params: Value| json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    let (mut s, messages) = serve_with(
        LiveResources::default(),
        &[
            req(1, "initialize", json!({"protocolVersion": PROTOCOL_VERSION})),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            req(2, "resources/subscribe", json!({})),
            req(3, "resources/subscribe", json!({"uri": "   "})),
            req(4, "resources/subscribe", json!({"uri": "live://missing"})),
            req(5, "resources/subscribe", json!({"uri": "live://doc"})),
            req(6, "tools/call", json!({"name": "mutate", "arguments": {}})),
            req(7, "resources/unsubscribe", json!({"uri": "live://doc"})),
            req(8, "tools/call", json!({"name": "mutate", "arguments": {}})),
        ],
    );
    assert!(s.tools().initialized);
    assert_eq!(messages[0]["result"]["capabilities"]["resources"], json!({"subscribe": true, "listChanged": true}), "{}", messages[0]);
    assert_eq!(messages[1]["error"]["code"], -32602);
    assert_eq!(messages[2]["error"]["code"], -32602);
    assert_eq!(messages[3]["error"]["code"], -32002);
    assert_eq!(messages[4], json!({"jsonrpc": "2.0", "id": 5, "result": {}}));
    assert_eq!(messages[5]["id"], 6);
    assert_eq!(messages[6], json!({"jsonrpc": "2.0", "method": "notifications/resources/list_changed"}));
    assert_eq!(messages[7], json!({"jsonrpc": "2.0", "method": "notifications/resources/updated", "params": {"uri": "live://doc"}}));
    assert_eq!(messages[8], json!({"jsonrpc": "2.0", "id": 7, "result": {}}));
    assert_eq!(messages[9]["id"], 8);
    assert_eq!(messages[10], json!({"jsonrpc": "2.0", "method": "notifications/resources/list_changed"}));
    assert_eq!(messages.len(), 11, "{messages:?}");
}

#[test]
fn check_arguments_gives_strict_suggestions_for_common_mismatches() {
    let defs = vec![
        tool("list_commands", "List", "List", object(json!({}), &[]), Effect::ReadOnly),
        tool("describe_command", "Describe", "Describe", object(json!({"id": string("id")}), &["id"]), Effect::ReadOnly),
        tool("execute", "Execute", "Execute", object(json!({"command": string("cmd")}), &["command"]), Effect::Files),
        tool("measure", "Measure", "Measure", object(json!({"body": string("body")}), &[]), Effect::ReadOnly),
        tool("inspect_design", "Inspect", "Inspect", object(json!({"bodies": {"type": "boolean"}}), &[]), Effect::ReadOnly),
    ];
    let e = check_arguments(&defs, "timeline.edit", &json!({})).unwrap_err();
    assert!(e.contains("unknown tool `timeline.edit`") && e.contains("execute") && e.contains("\"command\": \"timeline.edit\""), "{e}");

    let e = check_arguments(&defs, "sketch.rectangle.two_point", &json!({})).unwrap_err();
    assert!(e.contains("\"command\": \"sketch.rectangle.two_point\""), "{e}");

    let e = check_arguments(&defs, "sketch:rectangle:two_point", &json!({})).unwrap_err();
    assert!(e.contains("\"command\": \"sketch.rectangle.two_point\""), "{e}");

    let e = check_arguments(&defs, "timeline_inspect", &json!({})).unwrap_err();
    assert!(e.contains("unknown tool `timeline_inspect`") && e.contains("\"command\": \"timeline.inspect\""), "{e}");

    let e = check_arguments(&defs, "timeline_export_script", &json!({})).unwrap_err();
    assert!(e.contains("\"command\": \"timeline.export_script\""), "{e}");

    // The tool of a plugin turned off or removed says so, and names no command id made up from it.
    let e = check_arguments(&defs, "gears__make", &json!({})).unwrap_err();
    assert!(e.contains("unknown tool `gears__make`") && e.contains("turned off or removed") && !e.contains("gears._make"), "{e}");

    // Misspelled real MCP tools suggest the closest tool (case-insensitively) instead of turning `_` into a fake command id.
    let e = check_arguments(&defs, "list_command", &json!({})).unwrap_err();
    assert!(e.contains("did you mean `list_commands`") && !e.contains("list.command"), "{e}");
    let e = check_arguments(&defs, "LIST_COMMANDS", &json!({})).unwrap_err();
    assert!(e.contains("did you mean `list_commands`"), "{e}");

    // Short 4-char tools require edit distance <= 1 so unrelated words don't get false-positive suggestions.
    let short_defs = vec![
        tool("open", "Open", "Open", object(json!({}), &[]), Effect::ReadOnly),
        tool("save", "Save", "Save", object(json!({}), &[]), Effect::Files),
        tool("undo", "Undo", "Undo", object(json!({}), &[]), Effect::Edits),
        tool("redo", "Redo", "Redo", object(json!({}), &[]), Effect::Edits),
    ];
    for unrelated in ["move", "read", "info", "op", "some_tool"] {
        let e = check_arguments(&short_defs, unrelated, &json!({})).unwrap_err();
        assert_eq!(e, format!("unknown tool `{unrelated}`"), "{e}");
    }
    assert!(check_arguments(&short_defs, "sav", &json!({})).unwrap_err().contains("did you mean `save`"));

    // Core-tools listing (call_command without execute) recommends only call_command; all-tools listing recommends execute.
    let core_defs = vec![tool("call_command", "Call", "Call", object(json!({"id": string("id")}), &["id"]), Effect::Files)];
    let e = check_arguments(&core_defs, "timeline.edit", &json!({})).unwrap_err();
    assert!(e.contains("call_command") && !e.contains("execute"), "{e}");
    let all_defs = vec![tool("execute", "Execute", "Execute", object(json!({"command": string("cmd")}), &["command"]), Effect::Files)];
    let e = check_arguments(&all_defs, "timeline.edit", &json!({})).unwrap_err();
    assert!(e.contains("execute") && !e.contains("call_command"), "{e}");

    // End-to-end through Server::handle (`tools/call`) so unknown tools still receive the full listing for closest_tool.
    let mut s = Server::new(info(), Echo::default());
    let r = reply(&mut s, &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "echoo", "arguments": {}}})).unwrap();
    let msg = r["error"]["message"].as_str().unwrap();
    assert!(msg.contains("did you mean `echo`"), "{msg}");

    let e = check_arguments(&defs, "describe_command", &json!({"command": "solid.box"})).unwrap_err();
    assert!(e.contains("missing required argument `id`") && e.contains("not `command`"), "{e}");

    let e = check_arguments(&defs, "execute", &json!({"id": "solid.box"})).unwrap_err();
    assert!(e.contains("missing required argument `command`") && e.contains("not `id`"), "{e}");

    let e = check_arguments(&defs, "measure", &json!({"bodies": true})).unwrap_err();
    assert!(e.contains("unknown argument `bodies`") && e.contains("measure {}"), "{e}");

    let e = check_arguments(&defs, "inspect_design", &json!({"include": ["bodies"]})).unwrap_err();
    assert!(e.contains("unknown argument `include`") && e.contains("booleans"), "{e}");
}

/// A server whose tools hold work (a design not saved) is counted from its message on, until a
/// message leaves nothing held or the server goes; while one is counted the process doesn't
/// agree to stop. (Other tests' servers hold nothing, so the count moves only with this one.)
#[test]
fn a_server_holding_work_keeps_the_process_from_stopping() {
    struct Holding(Arc<Mutex<bool>>);
    impl Tools for Holding {
        fn instructions(&self) -> String {
            "holding".into()
        }
        fn list(&mut self) -> Vec<Value> {
            Vec::new()
        }
        fn call(&mut self, name: &str, _: &Value) -> Value {
            text_result(format!("no tool `{name}`"), true)
        }
        fn holds_work(&mut self) -> bool {
            *self.0.lock().unwrap()
        }
    }
    let holds = Arc::new(Mutex::new(true));
    let before = crate::servers_holding_work();
    let mut server = Server::new(info(), Holding(Arc::clone(&holds)));
    assert_eq!(crate::servers_holding_work(), before, "counted from its first message");
    server.handle(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
    assert_eq!(crate::servers_holding_work(), before + 1);
    assert!(!crate::stop_when_idle(), "work held: the process goes on");
    *holds.lock().unwrap() = false;
    server.handle(json!({"jsonrpc": "2.0", "id": 2, "method": "ping"}));
    assert_eq!(crate::servers_holding_work(), before);
    *holds.lock().unwrap() = true;
    server.handle(json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}));
    assert_eq!(crate::servers_holding_work(), before + 1);
    drop(server);
    assert_eq!(crate::servers_holding_work(), before, "a server that goes holds nothing");
}

/// Once the process has agreed to stop, no message starts, so none is cut off halfway: a busy or
/// holding process doesn't agree, and an idle one that has agreed refuses what comes after.
#[test]
fn after_agreeing_to_stop_no_message_starts() {
    let mut gate = crate::server::Gate::new();
    assert!(gate.begin(), "a message starts");
    assert!(!gate.stop_when_idle(), "not while one is answered");
    gate.end();
    assert!(gate.stop_when_idle(), "idle: it agrees");
    assert!(!gate.begin(), "a message arriving after the agreement does not start");
    assert!(gate.stop_when_idle(), "the agreement stands");
}

//! `anamaaura-mcp` — the AnamaAura MCP server.
//!
//! Runs on stdio: newline-delimited JSON-RPC in, newline-delimited JSON-RPC
//! out. Logs go to stderr so the protocol stream stays clean.
//!
//! Run it directly to try it:
//!
//! ```text
//! anamaaura-mcp
//! {"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}
//! {"jsonrpc":"2.0","id":2,"method":"tools/list"}
//! {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_system","arguments":{"query":"vscode"}}}
//! ```

use std::io::{BufRead, Write};

use search_daemon::SearchService;
use serde_json::{json, Value};

mod protocol;
mod tools;

use protocol::{Request, RpcError};

use search_daemon::context::Context;
use std::{
    collections::HashMap,
    io::Read,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
const MODERN: &str = "2026-07-28";
const VERSIONS: [&str; 5] = [
    MODERN,
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];
const FRAME: u64 = 65536;

fn reject(id: Value, code: i64, message: &str) -> Value {
    protocol::failure(
        id,
        &RpcError {
            code,
            message: message.into(),
            data: None,
        },
    )
}

pub fn main() -> std::process::ExitCode {
    init_tracing();
    let (tx, rx) = mpsc::sync_channel::<(Request, Arc<AtomicBool>, Instant)>(8);
    let active = Arc::new(Mutex::new(HashMap::<String, Arc<AtomicBool>>::new()));
    let jobs = Arc::clone(&active);
    let worker = std::thread::spawn(move || {
        let mut settings = search_daemon::Settings::load();
        // An MCP client cannot opt into elevated collection or record user preferences.
        settings.index_backend = search_daemon::IndexBackend::Scan;
        settings.usage_ranking = false;
        let service = SearchService::new(settings, search_daemon::UsageIndex::default());
        let mut context = Context::default();
        for (request, cancel, started) in rx {
            let id = request.id.clone().unwrap_or_default();
            let timed_out = || started.elapsed() > Duration::from_secs(10);
            let stop = || cancel.load(Ordering::Relaxed) || timed_out();
            let mut response = if stop() {
                Value::Null
            } else {
                dispatch(&service, &mut context, &request, &stop)
            };
            if timed_out() {
                response = reject(id.clone(), -32001, "Request timed out")
            }
            if let Ok(mut map) = jobs.lock() {
                map.remove(&id.to_string());
            }
            if !cancel.load(Ordering::Relaxed) {
                write_message(&mut std::io::stdout(), &response)
            }
        }
    });
    let mut input = std::io::stdin().lock();
    let mut stdout = std::io::stdout();
    loop {
        let mut bytes = Vec::new();
        match input.by_ref().take(FRAME + 1).read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => break,
            _ => {}
        }
        if bytes.len() as u64 > FRAME {
            while !bytes.ends_with(b"\n") {
                bytes.clear();
                if matches!(
                    input.by_ref().take(FRAME).read_until(b'\n', &mut bytes),
                    Ok(0) | Err(_)
                ) {
                    break;
                }
            }
            write_message(&mut stdout, &reject(Value::Null, -32600, "Frame too large"));
            continue;
        }
        if bytes.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let request: Request = match serde_json::from_slice(&bytes) {
            Ok(r) => r,
            Err(e) => {
                let reply = if e.is_data() {
                    reject(Value::Null, -32600, "Invalid request")
                } else {
                    reject(Value::Null, -32700, "Parse error")
                };
                write_message(&mut stdout, &reply);
                continue;
            }
        };
        let Some(id) = request.id.clone() else {
            if request.jsonrpc == "2.0" && request.method == "notifications/cancelled" {
                if let Some(target) = request.params.as_ref().and_then(|p| p.get("requestId")) {
                    if let Ok(map) = active.lock() {
                        if let Some(flag) = map.get(&target.to_string()) {
                            flag.store(true, Ordering::Relaxed)
                        }
                    }
                }
            }
            continue;
        };
        if request.jsonrpc != "2.0" || !(id.is_i64() || id.is_u64() || id.is_string()) {
            write_message(&mut stdout, &reject(Value::Null, -32600, "Invalid request"));
            continue;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let Ok(mut map) = active.lock() else { break };
        let key = id.to_string();
        if map.contains_key(&key) {
            write_message(&mut stdout, &reject(id, -32600, "Duplicate request ID"));
            continue;
        }
        map.insert(key.clone(), cancel.clone());
        if tx.try_send((request, cancel, Instant::now())).is_err() {
            map.remove(&key);
            write_message(&mut stdout, &reject(id, -32000, "Queue full"))
        }
    }
    drop(tx);
    if worker.join().is_err() {
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

fn dispatch(
    service: &SearchService,
    context: &mut Context,
    r: &Request,
    stop: &dyn Fn() -> bool,
) -> Value {
    let id = r.id.clone().unwrap_or_default();
    let meta = r.params.as_ref().and_then(|p| p.get("_meta"));
    let version = meta.and_then(|m| m.get("io.modelcontextprotocol/protocolVersion"));
    let modern = version.is_some() || r.method == "server/discover";
    if let Some(requested) = version {
        if requested != MODERN {
            return protocol::failure(
                id,
                &RpcError {
                    code: -32022,
                    message: "Unsupported protocol version".into(),
                    data: Some(json!({"supported":VERSIONS,"requested":requested})),
                },
            );
        }
    }
    if modern
        && !meta.is_some_and(|m| {
            version.is_some()
                && m["io.modelcontextprotocol/clientInfo"]["name"].is_string()
                && m["io.modelcontextprotocol/clientInfo"]["version"].is_string()
                && m["io.modelcontextprotocol/clientCapabilities"].is_object()
        })
    {
        return reject(id, -32602, "Missing MCP request metadata");
    }
    let Some(mut result) = route(service, context, r, stop) else {
        return protocol::failure(id, &RpcError::method_not_found(&r.method));
    };
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":protocol::initialize_result()["serverInfo"]});
    }
    protocol::success(id, result)
}

#[cfg(test)]
fn handle(service: &SearchService, r: &Request) -> Option<Value> {
    route(service, &mut Context::default(), r, &|| false)
}
fn route(
    service: &SearchService,
    context: &mut Context,
    request: &Request,
    stop: &dyn Fn() -> bool,
) -> Option<Value> {
    match request.method.as_str() {
        "initialize" => {
            let mut v = protocol::initialize_result();
            if let Some(version) = request
                .params
                .as_ref()
                .and_then(|p| p["protocolVersion"].as_str())
            {
                v["protocolVersion"] = json!(if VERSIONS[1..].contains(&version) {
                    version
                } else {
                    VERSIONS[1]
                });
            }
            Some(v)
        }
        "server/discover" => Some(
            json!({"supportedVersions":VERSIONS,"capabilities":{"tools":{"listChanged":false}},"instructions":protocol::initialize_result()["instructions"]}),
        ),
        "ping" => Some(json!({})),
        "tools/list" => Some(json!({"tools":tools::list()})),
        "tools/call" => Some(handle_tool_call(
            service,
            context,
            request.params.as_ref(),
            stop,
        )),
        "resources/list" => Some(json!({"resources":[]})),
        "prompts/list" => Some(json!({"prompts":[]})),
        _ => None,
    }
}
fn handle_tool_call(
    service: &SearchService,
    context: &mut Context,
    params: Option<&Value>,
    stop: &dyn Fn() -> bool,
) -> Value {
    let Some(params) = params else {
        return protocol::tool_error("invalid-params", "Missing params");
    };
    let Some(name) = params["name"].as_str() else {
        return protocol::tool_error("invalid-params", "Missing name");
    };
    let empty = json!({});
    let args = params.get("arguments").unwrap_or(&empty);
    if !tools::valid(name, args) {
        return protocol::tool_error("invalid-params", "Unknown tool or invalid arguments");
    }
    let outcome = match name {
        "search"
        | "search_content"
        | "get_changes_since"
        | "get_related_entities"
        | "get_project_context"
        | "get_entity" => context.query(service, name, args, stop),
        "get_capabilities" => Ok(
            json!({"name":"anamaaura-mcp","protocols":VERSIONS,"readOnly":true,"semantic":false,"contentRoots":service.settings().content_roots.len(),"maxFrameBytes":FRAME,"queue":8,"history":4,"content":"session only","network":false}),
        ),
        "explain_query" => {
            let q = service.compile(args["query"].as_str().unwrap_or_default());
            Ok(
                json!({"compiled":q.to_dsl(),"source":q.source.as_str(),"notes":q.notes,"file_plan":service.files().explain(&q.query)}),
            )
        }
        _ => tools::call(service, name, args).map_err(|e| e.code()),
    };
    match outcome {
        Ok(payload) if payload.to_string().len() <= 131072 => protocol::tool_result(&payload),
        Ok(_) => protocol::tool_error("response-too-large", "Reduce limit or narrow your query"),
        Err(code) => {
            protocol::tool_error(code, "Check arguments, local scope and observation cursor")
        }
    }
}

fn write_message(stdout: &mut std::io::Stdout, message: &Value) {
    let encoded = serde_json::to_string(message).unwrap_or_else(|_| "{}".into());
    let mut lock = stdout.lock();
    let _ = writeln!(lock, "{encoded}");
    let _ = lock.flush();
}

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("LCE_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        // stdout is the protocol stream; diagnostics must not touch it.
        .with_writer(std::io::stderr)
        .with_target(false)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;
    use search_daemon::{Settings, UsageIndex};

    fn service() -> SearchService {
        SearchService::new(Settings::default(), UsageIndex::default())
    }

    fn request(method: &str, params: Option<Value>) -> Request {
        Request {
            jsonrpc: "2.0".into(),
            id: Some(json!(1)),
            method: method.into(),
            params,
        }
    }

    #[test]
    fn initialize_is_answered() {
        let result = handle(&service(), &request("initialize", None)).unwrap();
        assert_eq!(result["serverInfo"]["name"], "anamaaura-mcp");
    }

    #[test]
    fn the_initialized_notification_produces_no_response() {
        assert!(handle(&service(), &request("notifications/initialized", None)).is_none());
    }

    #[test]
    fn ping_is_answered() {
        assert_eq!(
            handle(&service(), &request("ping", None)).unwrap(),
            json!({})
        );
    }

    #[test]
    fn tools_list_returns_tools() {
        let result = handle(&service(), &request("tools/list", None)).unwrap();
        assert!(!result["tools"].as_array().unwrap().is_empty());
    }

    #[test]
    fn a_tool_call_is_routed_to_the_service() {
        let params = json!({ "name": "compile_query", "arguments": { "query": "最近的 pdf" } });
        let result = handle(&service(), &request("tools/call", Some(params))).unwrap();
        assert_eq!(result["isError"], false);
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("type:file ext:pdf sort:modified-desc"));
    }

    #[test]
    fn a_failing_tool_call_is_reported_as_content_not_a_transport_error() {
        let params = json!({ "name": "search_system", "arguments": {} });
        let result = handle(&service(), &request("tools/call", Some(params))).unwrap();
        assert_eq!(result["isError"], true);
    }

    #[test]
    fn unknown_methods_return_none_so_the_caller_can_reply_with_an_error() {
        assert!(handle(&service(), &request("does/not/exist", None)).is_none());
    }

    #[test]
    fn missing_tool_arguments_are_reported() {
        let result = handle(&service(), &request("tools/call", Some(json!({})))).unwrap();
        assert_eq!(result["isError"], true);
    }

    #[test]
    fn resources_and_prompts_are_empty_but_valid() {
        assert_eq!(
            handle(&service(), &request("resources/list", None)).unwrap(),
            json!({ "resources": [] })
        );
        assert_eq!(
            handle(&service(), &request("prompts/list", None)).unwrap(),
            json!({ "prompts": [] })
        );
    }

    #[test]
    fn discovery_versions_and_read_only_contract() {
        let service = service();
        let mut ctx = Context::default();
        let mut meta = json!({"io.modelcontextprotocol/clientInfo":{"name":"probe","version":"1"},"io.modelcontextprotocol/clientCapabilities":{},"io.modelcontextprotocol/protocolVersion":MODERN});
        let run = |ctx: &mut Context, meta: &Value| {
            dispatch(
                &service,
                ctx,
                &request("server/discover", Some(json!({"_meta":meta}))),
                &|| false,
            )
        };
        let response = run(&mut ctx, &meta);
        assert_eq!(response["result"]["resultType"], "complete");
        assert_eq!(response["result"]["supportedVersions"][0], MODERN);
        meta["io.modelcontextprotocol/protocolVersion"] = json!("1900-01-01");
        assert_eq!(run(&mut ctx, &meta)["error"]["code"], -32022);
        for version in &VERSIONS[1..] {
            assert_eq!(
                handle(
                    &service,
                    &request("initialize", Some(json!({"protocolVersion":version})))
                )
                .unwrap()["protocolVersion"],
                *version
            );
        }
        for name in [
            "terminate_process",
            "record_selection",
            "shell",
            "search_semantic",
        ] {
            assert!(!tools::list().iter().any(|t| t["name"] == name));
        }
        assert!(tools::valid(
            "search_content",
            &json!({"query":"FileProvider","mode":"literal"})
        ));
        for args in [
            json!({"query":"hi","mode":"regex"}),
            json!({"query":"hi","root":"C:\\"}),
            json!({"query":"hi","limit":0}),
            json!({"query":"hi","limit":101}),
        ] {
            assert!(!tools::valid("search_content", &args))
        }
    }
}

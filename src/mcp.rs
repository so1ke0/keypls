use crate::{
    Res,
    storage::{self, MODES, Request},
    ui,
};
use serde_json::{Value as V, json};
use std::{
    io::{self, BufRead, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

const MODERN: &str = "2026-07-28";
const LEGACY: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
#[cfg(windows)]
const OS: &str = "Prefer windows_credential_manager. Read CRED_TYPE_GENERIC with CredReadW(target), decoding the exact blob as UTF-16LE. Use user_environment for apps using environment lookup by name in a fresh process (restart client if needed).";
#[cfg(target_os = "macos")]
const OS: &str = "Prefer macos_keychain. Read the generic password from the user's Keychain with service KeyPls and account equal to name (UTF-8).";
#[cfg(target_os = "linux")]
const OS: &str = "Prefer linux_secret_service. Use Secret Service with attributes service=KeyPls, username=<name>, target=default (UTF-8). If unavailable, ask before suggesting plaintext storage.";
fn guide() -> String {
    format!(
        "Send only metadata. Never request values in chat or arguments. Use the actual returned storage and target inside application code at runtime. {OS} Use dotenv only for projects expecting .env, with a dotenv loader at the exact target path. Never inspect, print, log, commit, or return values, environment dumps, or .env contents. A gui_unavailable error requires an interactive graphical desktop."
    )
}
fn tools() -> V {
    let guide = guide();
    let name = json!({"type":"string","pattern":"^[A-Za-z_][A-Za-z0-9_]{0,127}$","description":"Variable identifier, never its value"});
    let path = json!({"type":"string","description":"Absolute local path to the existing project directory, required for dotenv"});
    let store = json!({"type":"string","enum":MODES});
    json!({"tools":[
        {"name":"request_secret","description":format!("When a required credential is missing, open a native prompt and wait. The user can change storage or cancel. Respect cancellation. {guide}"),
         "inputSchema":{"type":"object","additionalProperties":false,"properties":{"name":name,"reason":{"type":"string","minLength":1,"maxLength":500,"description":"Briefly explain why this credential is needed, without secrets"},"preferred_storage":store,"project_path":path},"required":["name","reason","preferred_storage","project_path"]}},
        {"name":"has_secret","description":format!("Check existence by name and storage before prompting. Returns exists, never a value. Presence does not imply validity. {guide}"),
         "annotations":{"readOnlyHint":true},"inputSchema":{"type":"object","additionalProperties":false,"properties":{"name":name,"storage":store,"project_path":path},"required":["name","storage"]}}
    ]})
}
fn parse(p: &V, client: &str) -> Res<(Request, bool)> {
    let bad = "invalid_arguments";
    let ask = match p["name"].as_str() {
        Some("request_secret") => true,
        Some("has_secret") => false,
        _ => return Err("unknown_tool"),
    };
    let args = p["arguments"].as_object().ok_or(bad)?;
    let key = if ask { "preferred_storage" } else { "storage" };
    if args
        .keys()
        .any(|k| k != key && k != "project_path" && k != "name" && !(ask && k == "reason"))
    {
        return Err(bad);
    }
    let get = |k: &str| args.get(k).and_then(V::as_str).ok_or(bad);
    let name = get("name")?;
    if !storage::valid_name(name) {
        return Err(bad);
    }
    let preference = get(key)?;
    let mode = MODES
        .iter()
        .copied()
        .find(|&m| m == preference)
        .ok_or(bad)?;
    let project = if ask || mode == "dotenv" || args.contains_key("project_path") {
        storage::project(get("project_path")?)?
    } else {
        Default::default()
    };
    let reason = if ask { get("reason")?.trim() } else { "" };
    if ask && (reason.is_empty() || reason.chars().count() > 500 || reason.contains('\0')) {
        return Err(bad);
    }
    Ok((
        Request {
            name: name.into(),
            mode,
            project,
            reason: display(reason),
            client: display(client),
        },
        ask,
    ))
}
fn display(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect()
}
fn send(v: V) {
    let mut out = io::stdout().lock();
    if writeln!(out, "{v}").and_then(|_| out.flush()).is_err() {
        std::process::exit(0)
    }
}
fn result(id: &V, data: V) {
    send(json!({"jsonrpc":"2.0","id":id,"result":data}))
}
fn error(id: &V, code: i32, message: &str) {
    send(json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}))
}
fn finish(id: &V, r: Res<V>) {
    let (data, failed) = match r {
        Ok(v) => (v, false),
        Err(e) => (
            json!({"success":false,"cancelled":e=="cancelled","error":e}),
            true,
        ),
    };
    result(
        id,
        json!({"content":[{"type":"text","text":data.to_string()}],"structuredContent":data,"isError":failed}),
    )
}

type Pending = Arc<Mutex<Option<(V, Arc<AtomicBool>)>>>;
struct Job {
    req: Request,
    id: V,
    cancelled: Arc<AtomicBool>,
}

pub fn run() {
    let pending: Pending = Arc::default();
    let (tx, rx) = std::sync::mpsc::channel::<Job>();
    let state = pending.clone();
    let reader = thread::spawn(move || read_requests(tx, state));
    // Only this main thread owns winit. eframe reuses its event loop across runs.
    for Job { req, id, cancelled } in rx {
        let r = std::panic::catch_unwind(|| ui::prompt(req, cancelled.clone()))
            .unwrap_or(Err("gui_unavailable"));
        let mut slot = pending.lock().unwrap();
        if !cancelled.load(Ordering::Acquire) {
            finish(&id, r)
        }
        *slot = None;
    }
    let _ = reader.join();
}
fn read_requests(tx: std::sync::mpsc::Sender<Job>, pending: Pending) {
    let mut client = String::new();
    let info = json!({"name":"keypls","version":env!("CARGO_PKG_VERSION")});
    let mut input = io::stdin().lock();
    loop {
        let mut line = Vec::new();
        use std::io::Read;
        match input
            .by_ref()
            .take(1024 * 1024 + 1)
            .read_until(b'\n', &mut line)
        {
            Ok(0) | Err(_) => break,
            _ if line.len() > 1024 * 1024 => break,
            _ => (),
        }
        let Ok(msg) = serde_json::from_slice::<V>(&line) else {
            error(&V::Null, -32700, "Parse error");
            continue;
        };
        let p = &msg["params"];
        let id = &msg["id"];
        let Some(method) = msg["method"].as_str() else {
            if msg.get("result").is_none() && msg.get("error").is_none() {
                error(&V::Null, -32600, "Invalid Request")
            }
            continue;
        };
        if msg["jsonrpc"] != "2.0" {
            error(&V::Null, -32600, "Invalid Request");
            continue;
        }
        if msg.get("id").is_none() {
            if method == "notifications/cancelled"
                && let Some((key, flag)) = &*pending.lock().unwrap()
                && *key == p["requestId"]
            {
                flag.store(true, Ordering::Release)
            }
            continue;
        }
        if !id.is_string() && !id.is_number() {
            error(&V::Null, -32600, "Invalid Request");
            continue;
        }
        let meta = &p["_meta"];
        let version = meta.get("io.modelcontextprotocol/protocolVersion");
        if let Some(v) = version
            && v != MODERN
        {
            send(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32022,"message":"Unsupported protocol version","data":{"supported":[MODERN],"requested":v.as_str().filter(|s|s.len()==10 && s.bytes().all(|c|c.is_ascii_digit()||c==b'-')).unwrap_or("")}}}),
            );
            continue;
        }
        if (version.is_some() || method == "server/discover")
            && (version.is_none()
                || !meta["io.modelcontextprotocol/clientCapabilities"].is_object())
        {
            error(id, -32602, "Invalid params");
            continue;
        }
        match method {
            "initialize" => {
                let Some(ver) = p["protocolVersion"].as_str() else {
                    error(id, -32602, "Invalid params");
                    continue;
                };
                client = p["clientInfo"]["name"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(100)
                    .collect();
                result(
                    id,
                    json!({"protocolVersion":if LEGACY.contains(&ver){ver}else{LEGACY[0]},"capabilities":{"tools":{}},"serverInfo":info,"instructions":guide()}),
                )
            }
            "server/discover" => result(
                id,
                json!({"supportedVersions":[MODERN],"capabilities":{"tools":{}},"_meta":{"io.modelcontextprotocol/serverInfo":info},"instructions":guide()}),
            ),
            "ping" => result(id, json!({})),
            "tools/list" => result(id, tools()),
            "tools/call" => {
                let caller = if version.is_some() {
                    meta["io.modelcontextprotocol/clientInfo"]["name"]
                        .as_str()
                        .unwrap_or("")
                } else {
                    &client
                };
                let parsed = parse(p, &caller.chars().take(100).collect::<String>());
                let (req, ask) = match parsed {
                    Ok(r) => r,
                    Err("invalid_project_path") => {
                        finish(id, Err("invalid_project_path"));
                        continue;
                    }
                    Err(e) => {
                        error(id, -32602, e);
                        continue;
                    }
                };
                if !ask {
                    finish(
                        id,
                        req.exists().map(|exists| {
                            let mut data = req.result();
                            data["exists"] = exists.into();
                            data
                        }),
                    );
                    continue;
                }
                let mut slot = pending.lock().unwrap();
                if slot.is_some() {
                    finish(id, Err("prompt_busy"));
                    continue;
                }
                let cancelled = Arc::new(AtomicBool::new(false));
                *slot = Some((id.clone(), cancelled.clone()));
                if tx
                    .send(Job {
                        req,
                        id: id.clone(),
                        cancelled,
                    })
                    .is_err()
                {
                    break;
                }
            }
            _ => error(id, -32601, "Method not found"),
        }
    }
    if let Some((_, flag)) = &*pending.lock().unwrap() {
        flag.store(true, Ordering::Release)
    }
}

//! The harness against a fake Copilot CLI: a JSON-RPC server over in-memory
//! pipes that answers the way the CLI does, so the whole round trip runs
//! here: the handshake, Workbase's tools registered with the session, a tool
//! call routed to the tool, a permission request routed to the person, and
//! the reply streamed back as events.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::mpsc;
use wb_core::{Approval, Approver, BoxFuture, Event, FnTool, Setup, Toolbox};

const WAIT: Duration = Duration::from_secs(10);

async fn read_frame(reader: &mut ReadHalf<DuplexStream>) -> Option<Value> {
    let mut header = Vec::new();
    while !header.ends_with(b"\r\n\r\n") {
        header.push(reader.read_u8().await.ok()?);
    }
    let header = String::from_utf8(header).ok()?;
    let length: usize = header
        .lines()
        .find_map(|l| l.strip_prefix("Content-Length: "))?
        .trim()
        .parse()
        .ok()?;
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.ok()?;
    serde_json::from_slice(&body).ok()
}

async fn write_frame(writer: &Arc<tokio::sync::Mutex<WriteHalf<DuplexStream>>>, message: Value) {
    let body = serde_json::to_vec(&message).unwrap();
    let mut writer = writer.lock().await;
    writer
        .write_all(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes())
        .await
        .unwrap();
    writer.write_all(&body).await.unwrap();
}

/// What the fake CLI saw.
#[derive(Default)]
struct Seen {
    requests: Vec<Value>,
}

struct Fake {
    seen: Arc<Mutex<Seen>>,
    writer: Arc<tokio::sync::Mutex<WriteHalf<DuplexStream>>>,
    session: Arc<Mutex<String>>,
    requests: mpsc::UnboundedReceiver<Value>,
}

impl Fake {
    async fn event(&self, kind: &str, data: Value) {
        let session = self.session.lock().unwrap().clone();
        write_frame(
            &self.writer,
            json!({
                "jsonrpc": "2.0", "method": "session.event",
                "params": { "sessionId": session, "event": {
                    "id": format!("evt-{kind}-{}", rand()), "timestamp": "2026-12-19T00:00:00Z",
                    "parentId": null, "type": kind, "data": data,
                }},
            }),
        )
        .await;
    }

    /// The next request the harness sent with this method.
    async fn next(&mut self, method: &str) -> Value {
        tokio::time::timeout(WAIT, async {
            loop {
                let request = self.requests.recv().await.expect("the harness hung up");
                if request["method"] == method {
                    return request;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no {method} came"))
    }
}

fn rand() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

/// Starts the fake CLI; returns its ends for the harness, and the fake.
fn fake() -> (ReadHalf<DuplexStream>, WriteHalf<DuplexStream>, Fake) {
    let (harness_side, cli_side) = tokio::io::duplex(1 << 20);
    let (mut cli_read, cli_write) = tokio::io::split(cli_side);
    let (harness_read, harness_write) = tokio::io::split(harness_side);
    let writer = Arc::new(tokio::sync::Mutex::new(cli_write));
    let seen = Arc::new(Mutex::new(Seen::default()));
    let session = Arc::new(Mutex::new(String::new()));
    let (sender, requests) = mpsc::unbounded_channel();
    tokio::spawn({
        let writer = writer.clone();
        let seen = seen.clone();
        let session = session.clone();
        async move {
            while let Some(message) = read_frame(&mut cli_read).await {
                seen.lock().unwrap().requests.push(message.clone());
                let _ = sender.send(message.clone());
                let Some(id) = message.get("id").cloned() else { continue };
                if message.get("method").is_none() {
                    continue; // An answer to a request of ours.
                }
                let method = message["method"].as_str().unwrap_or_default();
                let reply = match method {
                    // A CLI from before `connect`: the SDK falls back to ping.
                    "connect" => {
                        json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "Method not found"}})
                    }
                    "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {"message": "pong", "timestamp": "0"}}),
                    "auth.getStatus" => json!({"jsonrpc": "2.0", "id": id, "result": {"isAuthenticated": true}}),
                    "session.create" => {
                        let requested = message["params"]["sessionId"].as_str().unwrap_or("s1").to_string();
                        *session.lock().unwrap() = requested.clone();
                        json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": requested, "workspacePath": "/tmp/w"}})
                    }
                    "session.send" => json!({"jsonrpc": "2.0", "id": id, "result": {"messageId": "m1"}}),
                    "session.permissions.managedReviewRequired" => json!({"jsonrpc": "2.0", "id": id, "result": false}),
                    _ => json!({"jsonrpc": "2.0", "id": id, "result": null}),
                };
                write_frame(&writer, reply).await;
            }
        }
    });
    (
        harness_read,
        harness_write,
        Fake {
            seen,
            writer,
            session,
            requests,
        },
    )
}

/// Answers every approval with `yes`, and keeps what it was asked.
struct Answer {
    yes: bool,
    asked: Arc<Mutex<Vec<Approval>>>,
}

impl Approver for Answer {
    fn ask(&self, approval: Approval) -> BoxFuture<bool> {
        self.asked.lock().unwrap().push(approval);
        let yes = self.yes;
        Box::pin(async move { yes })
    }
}

fn toolbox(calls: Arc<Mutex<Vec<Value>>>) -> Toolbox {
    let mut tools = Toolbox::new();
    tools.add([FnTool::shared(
        "notes_search",
        "Finds notes by words in them.",
        json!({"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]}),
        move |arguments: Value| -> BoxFuture<Result<String, String>> {
            calls.lock().unwrap().push(arguments.clone());
            Box::pin(async move {
                match arguments["query"].as_str() {
                    Some("boom") => Err("The vault is locked.".into()),
                    Some(q) => Ok(format!("[{{\"title\":\"About {q}\"}}]")),
                    None => Err("`query` is needed".into()),
                }
            })
        },
    )]);
    tools
}

async fn start(
    yes: bool,
) -> (
    Arc<wb_copilot::Talk>,
    Fake,
    mpsc::UnboundedReceiver<Event>,
    Arc<Mutex<Vec<Value>>>,
    Arc<Mutex<Vec<Approval>>>,
) {
    let (read, write, fake) = fake();
    let (events, receiver) = mpsc::unbounded_channel();
    let calls = Arc::new(Mutex::new(vec![]));
    let asked = Arc::new(Mutex::new(vec![]));
    let setup = Setup {
        cwd: std::env::temp_dir(),
        instructions: "You are inside Workbase.".into(),
        tools: toolbox(calls.clone()),
        model: Some("gpt-5.4".into()),
        events,
        approver: Arc::new(Answer {
            yes,
            asked: asked.clone(),
        }),
    };
    let talk = tokio::time::timeout(WAIT, wb_copilot::connect(read, write, setup))
        .await
        .expect("the handshake hung")
        .expect("the harness didn't start");
    (talk, fake, receiver, calls, asked)
}

async fn until(events: &mut mpsc::UnboundedReceiver<Event>, done: impl Fn(&Event) -> bool) -> Vec<Event> {
    let mut seen = vec![];
    tokio::time::timeout(WAIT, async {
        while let Some(event) = events.recv().await {
            let stop = done(&event);
            seen.push(event);
            if stop {
                break;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("waited for an event; saw {seen:?}"));
    seen
}

#[tokio::test]
async fn the_session_gets_workbases_tools_instructions_model_and_folder() {
    let (_talk, fake, _, _, _) = start(true).await;
    let create = fake
        .seen
        .lock()
        .unwrap()
        .requests
        .iter()
        .find(|r| r["method"] == "session.create")
        .cloned()
        .expect("no session.create");
    let params = &create["params"];
    let tools = params["tools"]["definitions"]
        .as_array()
        .unwrap_or_else(|| panic!("{params:#}"));
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "notes_search");
    assert_eq!(tools[0]["description"], "Finds notes by words in them.");
    assert_eq!(tools[0]["parameters"]["required"], json!(["query"]));
    assert_eq!(params["systemMessage"]["mode"], "append");
    assert_eq!(params["systemMessage"]["content"], "You are inside Workbase.");
    assert_eq!(params["model"], "gpt-5.4");
    assert_eq!(params["events"]["streaming"], true);
    assert_eq!(params["permissions"]["request"], true);
    assert_eq!(params["clientName"], "workbase");
    assert!(params["workingDirectory"].as_str().is_some());
}

#[tokio::test]
async fn a_tool_call_runs_the_tool_and_its_answer_goes_back() {
    let (talk, mut fake, _, calls, _) = start(true).await;
    use wb_core::Conversation;
    talk.send("find sync".into()).await.unwrap();
    let send = fake.next("session.send").await;
    assert!(
        send["params"]["prompt"]
            .as_str()
            .unwrap_or_default()
            .contains("find sync"),
        "{send}"
    );
    let session = fake.session.lock().unwrap().clone();
    fake.event(
        "external_tool.requested",
        json!({"requestId": "r1", "sessionId": session, "toolCallId": "t1", "toolName": "notes_search", "arguments": {"query": "sync"}}),
    )
    .await;
    let answer = fake.next("session.tools.handlePendingToolCall").await;
    assert_eq!(answer["params"]["requestId"], "r1");
    assert_eq!(answer["params"]["result"], "[{\"title\":\"About sync\"}]");
    assert_eq!(calls.lock().unwrap().as_slice(), &[json!({"query": "sync"})]);
}

#[tokio::test]
async fn a_failing_tool_tells_the_model_why() {
    let (talk, mut fake, _, _, _) = start(true).await;
    use wb_core::Conversation;
    talk.send("x".into()).await.unwrap();
    let session = fake.session.lock().unwrap().clone();
    fake.event(
        "external_tool.requested",
        json!({"requestId": "r2", "sessionId": session, "toolCallId": "t2", "toolName": "notes_search", "arguments": {"query": "boom"}}),
    )
    .await;
    let answer = fake.next("session.tools.handlePendingToolCall").await;
    let result = &answer["params"]["result"];
    assert_eq!(result["resultType"], "failure", "{answer}");
    assert_eq!(result["textResultForLlm"], "The vault is locked.");
}

#[tokio::test]
async fn the_reply_streams_as_workbase_events() {
    let (talk, fake, mut events, _, _) = start(true).await;
    use wb_core::Conversation;
    talk.send("hello".into()).await.unwrap();
    fake.event("assistant.turn_start", json!({"turnId": "1"})).await;
    fake.event(
        "assistant.message_delta",
        json!({"messageId": "m", "deltaContent": "Hel"}),
    )
    .await;
    fake.event(
        "assistant.message_delta",
        json!({"messageId": "m", "deltaContent": "lo"}),
    )
    .await;
    fake.event(
        "tool.execution_start",
        json!({"toolCallId": "t9", "toolName": "notes_search", "arguments": {"query": "a"}}),
    )
    .await;
    fake.event(
        "tool.execution_complete",
        json!({"toolCallId": "t9", "success": true, "result": {"content": "[]"}}),
    )
    .await;
    fake.event("assistant.message", json!({"messageId": "m", "content": "Hello"}))
        .await;
    fake.event("session.idle", json!({})).await;
    let seen = until(&mut events, |e| *e == Event::Idle).await;
    assert_eq!(
        seen,
        vec![
            Event::Delta("Hel".into()),
            Event::Delta("lo".into()),
            Event::ToolStarted {
                id: "t9".into(),
                name: "notes_search".into(),
                arguments: "{\"query\":\"a\"}".into()
            },
            Event::ToolFinished {
                id: "t9".into(),
                ok: true,
                output: "[]".into()
            },
            Event::Message("Hello".into()),
            Event::Idle,
        ]
    );
}

async fn permission(yes: bool) -> (Value, Vec<Approval>) {
    let (talk, mut fake, _, _, asked) = start(yes).await;
    use wb_core::Conversation;
    talk.send("clean up".into()).await.unwrap();
    let session = fake.session.lock().unwrap().clone();
    fake.event(
        "permission.requested",
        json!({"requestId": "p1", "sessionId": session, "permissionRequest": {
            "kind": "shell", "requestId": "p1", "toolCallId": "t3",
            "fullCommandText": "rm -rf target", "intention": "Remove the build folder",
        }}),
    )
    .await;
    let answer = fake.next("session.permissions.handlePendingPermissionRequest").await;
    let asked = asked.lock().unwrap().clone();
    (answer, asked)
}

#[tokio::test]
async fn a_shell_command_waits_for_the_persons_yes() {
    let (answer, asked) = permission(true).await;
    assert_eq!(
        asked,
        vec![Approval {
            kind: "shell".into(),
            summary: "Remove the build folder".into(),
            detail: "rm -rf target".into()
        }]
    );
    assert_eq!(answer["params"]["requestId"], "p1");
    assert_eq!(answer["params"]["result"]["kind"], "approve-once", "{answer}");
}

#[tokio::test]
async fn a_no_rejects_the_command() {
    let (answer, _) = permission(false).await;
    assert_eq!(answer["params"]["result"]["kind"], "reject", "{answer}");
}

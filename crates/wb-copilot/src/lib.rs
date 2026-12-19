//! A [`Harness`] for GitHub Copilot, built on the Copilot SDK for Rust.
//!
//! The SDK speaks JSON-RPC to the Copilot CLI. Workbase uses the SDK's
//! stream-only build: it starts the `copilot` CLI found on this computer
//! with `--server --stdio` and hands the SDK the child's pipes, so nothing
//! is downloaded at build time and the CLI the person signed in to with
//! `copilot login` (or `GH_TOKEN`) is the one that runs.
//!
//! What this harness adds to Copilot is the custom part:
//!
//! - every Workbase part's tools, registered as the session's own tools;
//! - Workbase's instructions, appended to Copilot's system message;
//! - its permission requests, sent to the person through the
//!   [`Approver`](wb_core::Approver), except for Workbase's own tools and
//!   reading files, which go ahead;
//! - its session events, turned into Workbase's [`Event`]s.
//!
//! Deleting this crate, and the one line in the app that offers it, leaves
//! Workbase with its other harnesses.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use async_trait::async_trait;
use copilot_sdk::handler::{PermissionHandler, PermissionResult};
use copilot_sdk::session::Session;
use copilot_sdk::types::{
    CreateSessionOptions, PermissionRequestData, PermissionRequestKind, RequestId, SessionEvent, SessionId,
    SystemMessageConfig, Tool as SdkTool, ToolInvocation, ToolResult, ToolResultExpanded,
};
use copilot_sdk::{Client, ClientMode, tool::ToolHandler};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::Mutex;
use tokio::sync::mpsc::UnboundedSender;
use wb_core::{Approval, Approver, BoxFuture, Conversation, Event, Harness, Setup, Tool};

/// Where to find the CLI, and how to start it.
#[derive(Clone, Debug, Default)]
pub struct Copilot {
    /// The `copilot` program. With none, [`find`] looks for it.
    pub program: Option<PathBuf>,
}

/// The `copilot` CLI: `WORKBASE_COPILOT`, else the SDK's `COPILOT_CLI_PATH`,
/// else `copilot` on `PATH` or in Homebrew's and npm's usual folders.
pub fn find() -> Option<PathBuf> {
    for key in ["WORKBASE_COPILOT", "COPILOT_CLI_PATH"] {
        if let Some(path) = std::env::var_os(key).filter(|p| !p.is_empty()) {
            return Some(PathBuf::from(path));
        }
    }
    wb_core::program::find("copilot")
}

const NOT_FOUND: &str = "Workbase couldn't find the Copilot CLI. Install it with `npm install -g @github/copilot` \
     (or `brew install copilot-cli`), sign in once with `copilot login`, then start the agent again. \
     WORKBASE_COPILOT can name the program if it lives somewhere else.";

impl Harness for Copilot {
    fn name(&self) -> String {
        "Copilot".into()
    }

    fn start(&self, setup: Setup) -> BoxFuture<Result<Arc<dyn Conversation>, String>> {
        let program = self.program.clone().or_else(find);
        Box::pin(async move {
            let program = program.ok_or_else(|| NOT_FOUND.to_string())?;
            let mut child = tokio::process::Command::new(&program)
                .args(["--server", "--stdio", "--no-auto-update"])
                .current_dir(&setup.cwd)
                // npm's `copilot` is a script that wants `node` on PATH.
                .env("PATH", wb_core::program::path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|e| format!("Couldn't start {}: {e}. {NOT_FOUND}", program.display()))?;
            let stdin = child.stdin.take().ok_or("The Copilot CLI's input wasn't there.")?;
            let stdout = child.stdout.take().ok_or("The Copilot CLI's output wasn't there.")?;
            let conversation = connect(stdout, stdin, setup).await?;
            *conversation.child.lock().await = Some(child);
            let conversation: Arc<dyn Conversation> = conversation;
            Ok(conversation)
        })
    }
}

/// A conversation over streams that speak the Copilot CLI's server
/// protocol: the CLI's pipes, or a fake one in tests.
pub async fn connect(
    reader: impl AsyncRead + Unpin + Send + 'static,
    writer: impl AsyncWrite + Unpin + Send + 'static,
    setup: Setup,
) -> Result<Arc<Talk>, String> {
    let client = Client::from_streams(ClientMode::CodingAgent, reader, writer, setup.cwd.clone())
        .map_err(|e| format!("Couldn't talk to the Copilot CLI: {e}"))?;
    client.verify_protocol_version().await.map_err(|e| {
        format!("This Copilot CLI speaks another version of the protocol ({e}). `copilot update` may help.")
    })?;
    signed_in(&client).await?;
    let session = client
        .create_session(options(&setup))
        .await
        .map_err(|e| format!("Copilot couldn't start a session: {e}"))?;
    let talk = Arc::new(Talk {
        client,
        session: Arc::new(session),
        child: Mutex::new(None),
    });
    forward(&talk.session, setup.events);
    Ok(talk)
}

/// Says how to sign in when the CLI has no account. An answer it can't
/// give is no reason to stop: the session says what's wrong if anything is.
async fn signed_in(client: &Client) -> Result<(), String> {
    match client.get_auth_status().await {
        Ok(status) if !status.is_authenticated && std::env::var_os("WORKBASE_COPILOT_ANY_AUTH").is_none() => Err(
            "The Copilot CLI isn't signed in. Run `copilot login` once in a terminal (or set GH_TOKEN to a token \
             with Copilot access), then start the agent again."
                .into(),
        ),
        _ => Ok(()),
    }
}

fn options(setup: &Setup) -> CreateSessionOptions {
    let tools: Vec<SdkTool> = setup.tools.tools().iter().map(|tool| sdk_tool(tool.clone())).collect();
    let approver = setup.approver.clone();
    let mut options = CreateSessionOptions::default()
        .with_permissions(|group| group.with_on_request(Arc::new(Ask { approver })))
        .with_tools(|group| group.with_definitions(tools));
    options.client_name = Some("workbase".into());
    options.working_directory = Some(setup.cwd.clone());
    options.model = setup.model.clone();
    options.events.streaming = Some(true);
    if !setup.instructions.is_empty() {
        let mut system = SystemMessageConfig::new();
        system.mode = Some("append".into());
        system.content = Some(setup.instructions.clone());
        options.system_message = Some(system);
    }
    options
}

/// One of Workbase's tools, as the SDK registers it.
fn sdk_tool(tool: Arc<dyn Tool>) -> SdkTool {
    let spec = tool.spec();
    SdkTool::new(spec.name)
        .with_description(spec.description)
        .with_parameters(spec.parameters)
        .with_handler(Arc::new(Run { tool }))
}

struct Run {
    tool: Arc<dyn Tool>,
}

#[async_trait]
impl ToolHandler for Run {
    async fn call(&self, invocation: ToolInvocation) -> Result<ToolResult, copilot_sdk::Error> {
        Ok(match self.tool.call(invocation.arguments).await {
            Ok(text) => ToolResult::Text(text),
            // The model reads why, so it can try again another way.
            Err(message) => ToolResult::Expanded(ToolResultExpanded::new(message, "failure")),
        })
    }
}

/// Copilot's permission requests, decided as Workbase decides them.
struct Ask {
    approver: Arc<dyn Approver>,
}

#[async_trait]
impl PermissionHandler for Ask {
    async fn handle(&self, _: SessionId, _: RequestId, data: PermissionRequestData) -> PermissionResult {
        if data.managed_approval_required == Some(true) {
            // An organization's policy decides, through the CLI.
            return PermissionResult::no_result();
        }
        match &data.kind {
            // Workbase's own tools have their own limits, and reading a
            // file changes nothing.
            Some(PermissionRequestKind::CustomTool | PermissionRequestKind::Read) => PermissionResult::approve_once(),
            _ => {
                if self.approver.ask(approval(&data)).await {
                    PermissionResult::approve_once()
                } else {
                    PermissionResult::reject(Some("The person said no.".to_string()))
                }
            }
        }
    }
}

/// What a permission request asks, for the person to read.
pub fn approval(data: &PermissionRequestData) -> Approval {
    let request = data.extra.get("permissionRequest").unwrap_or(&data.extra);
    let pick = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| request.get(*k).and_then(Value::as_str))
            .map(str::to_string)
    };
    let (kind, verb) = match &data.kind {
        Some(PermissionRequestKind::Shell) => ("shell", "Run a command"),
        Some(PermissionRequestKind::Write) => ("write", "Change a file"),
        Some(PermissionRequestKind::Url) => ("url", "Open a web address"),
        Some(PermissionRequestKind::Mcp) => ("mcp", "Use an MCP server's tool"),
        Some(PermissionRequestKind::Memory) => ("memory", "Save to Copilot's memory"),
        Some(PermissionRequestKind::Hook) => ("hook", "Run a hook"),
        Some(PermissionRequestKind::ExtensionLaunch) => ("extension", "Start an extension"),
        _ => ("other", "Do something that needs your yes"),
    };
    let detail = pick(&["fullCommandText", "command", "fileName", "path", "url", "toolName"]).unwrap_or_default();
    let summary = pick(&["intention", "description"]).unwrap_or_else(|| verb.to_string());
    Approval {
        kind: kind.into(),
        summary,
        detail,
    }
}

/// A conversation with Copilot.
pub struct Talk {
    client: Client,
    session: Arc<Session>,
    child: Mutex<Option<tokio::process::Child>>,
}

impl Conversation for Talk {
    fn send(&self, text: String) -> BoxFuture<Result<(), String>> {
        let session = self.session.clone();
        Box::pin(async move {
            session
                .send(text)
                .await
                .map(|_| ())
                .map_err(|e| format!("Copilot didn't take the message: {e}"))
        })
    }

    fn stop(&self) -> BoxFuture<()> {
        let session = self.session.clone();
        Box::pin(async move {
            let _ = session.abort().await;
        })
    }

    fn close(&self) -> BoxFuture<()> {
        let session = self.session.clone();
        let client = self.client.clone();
        let child = self.child.try_lock().ok().and_then(|mut c| c.take());
        Box::pin(async move {
            let _ = session.disconnect().await;
            let _ = client.stop().await;
            if let Some(mut child) = child {
                let _ = child.kill().await;
            }
        })
    }
}

/// Turns the session's events into Workbase's, until it ends.
fn forward(session: &Session, events: UnboundedSender<Event>) {
    let mut subscription = session.subscribe();
    tokio::spawn(async move {
        loop {
            match subscription.recv().await {
                Ok(event) => {
                    // Sub-agents' events stay inside their own tool call.
                    if event.agent_id.is_some() {
                        continue;
                    }
                    if let Some(event) = translate(&event)
                        && events.send(event).is_err()
                    {
                        break;
                    }
                }
                Err(e) if e.to_string().contains("lagged") => continue,
                Err(_) => break,
            }
        }
    });
}

/// One of Copilot's session events as Workbase's, if Workbase shows it.
pub fn translate(event: &SessionEvent) -> Option<Event> {
    let data = &event.data;
    let text = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    Some(match event.event_type.as_str() {
        "assistant.message_delta" => Event::Delta(text("deltaContent")),
        "assistant.message" => {
            let content = text("content");
            // A message that only calls tools has nothing to say.
            if content.trim().is_empty() {
                return None;
            }
            Event::Message(content)
        }
        "tool.execution_start" => Event::ToolStarted {
            id: text("toolCallId"),
            name: text("toolName"),
            arguments: data.get("arguments").map(|a| a.to_string()).unwrap_or_default(),
        },
        "tool.execution_complete" => {
            let ok = data.get("success").and_then(Value::as_bool).unwrap_or(false);
            let output = if ok {
                data.pointer("/result/content")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_default()
            } else {
                data.pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("It failed.")
                    .to_string()
            };
            Event::ToolFinished {
                id: text("toolCallId"),
                ok,
                output,
            }
        }
        "session.idle" => Event::Idle,
        "session.error" => Event::Error(text("message")),
        _ => return None,
    })
}

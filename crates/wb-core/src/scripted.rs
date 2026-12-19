//! A harness with no model: it answers by rule, and calls a tool when a
//! message says `/tool NAME {json}`. For tests, and for trying Workbase
//! without an agent installed. It is also the smallest example of a
//! [`Harness`].

use std::sync::Arc;

use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use crate::{BoxFuture, Conversation, Event, Harness, Setup, Toolbox};

pub struct Scripted;

impl Harness for Scripted {
    fn name(&self) -> String {
        "Offline".into()
    }

    fn start(&self, setup: Setup) -> BoxFuture<Result<Arc<dyn Conversation>, String>> {
        let conversation: Arc<dyn Conversation> = Arc::new(Talk {
            tools: setup.tools,
            events: setup.events,
        });
        Box::pin(async move { Ok(conversation) })
    }
}

struct Talk {
    tools: Toolbox,
    events: UnboundedSender<Event>,
}

impl Conversation for Talk {
    fn send(&self, text: String) -> BoxFuture<Result<(), String>> {
        let tools = self.tools.clone();
        let events = self.events.clone();
        Box::pin(async move {
            let say = |event: Event| {
                let _ = events.send(event);
            };
            let message = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
            if let Some(rest) = message.strip_prefix("/tool ") {
                let (name, json) = rest.split_once(' ').unwrap_or((rest, "{}"));
                let arguments: Value = match serde_json::from_str(json) {
                    Ok(arguments) => arguments,
                    Err(e) => {
                        say(Event::Error(format!("Those arguments aren't JSON: {e}")));
                        return Ok(());
                    }
                };
                let id = format!("call-{name}");
                say(Event::ToolStarted {
                    id: id.clone(),
                    name: name.to_string(),
                    arguments: arguments.to_string(),
                });
                let result = tools.call(name, arguments).await;
                let ok = result.is_ok();
                let output = result.unwrap_or_else(|e| e);
                say(Event::ToolFinished {
                    id,
                    ok,
                    output: output.clone(),
                });
                say(Event::Message(if ok {
                    format!("`{name}` answered; its row above shows what it said.")
                } else {
                    format!("`{name}` failed: {output}")
                }));
            } else {
                let reply = format!(
                    "This is the offline agent: it has no model behind it. Start Workbase with \
                     `--agent copilot` for Copilot. `/tool NAME {{json}}` calls a tool; these are \
                     here: {}.",
                    tools.names().join(", ")
                );
                for word in reply.split_inclusive(' ') {
                    say(Event::Delta(word.to_string()));
                }
                say(Event::Message(reply));
            }
            say(Event::Idle);
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<()> {
        Box::pin(async {})
    }

    fn close(&self) -> BoxFuture<()> {
        Box::pin(async {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DenyAll, FnTool};
    use serde_json::json;

    fn setup(tools: Toolbox) -> (Setup, tokio::sync::mpsc::UnboundedReceiver<Event>) {
        let (events, receiver) = tokio::sync::mpsc::unbounded_channel();
        (
            Setup {
                cwd: std::env::temp_dir(),
                instructions: String::new(),
                tools,
                model: None,
                events,
                approver: Arc::new(DenyAll),
            },
            receiver,
        )
    }

    async fn turn(receiver: &mut tokio::sync::mpsc::UnboundedReceiver<Event>) -> Vec<Event> {
        let mut out = vec![];
        while let Some(event) = receiver.recv().await {
            let done = matches!(event, Event::Idle | Event::Error(_));
            out.push(event);
            if done {
                break;
            }
        }
        out
    }

    #[tokio::test]
    async fn a_tool_line_calls_the_tool_and_reports_it() {
        let mut tools = Toolbox::new();
        tools.add([FnTool::shared(
            "notes_search",
            "Finds notes",
            json!({"type": "object"}),
            |args: Value| -> BoxFuture<Result<String, String>> {
                Box::pin(async move { Ok(format!("found {}", args["query"].as_str().unwrap_or(""))) })
            },
        )]);
        let (setup, mut events) = setup(tools);
        let talk = Scripted.start(setup).await.unwrap();
        talk.send("context\n/tool notes_search {\"query\":\"sync\"}".into())
            .await
            .unwrap();
        let turn = turn(&mut events).await;
        assert_eq!(
            turn[0],
            Event::ToolStarted {
                id: "call-notes_search".into(),
                name: "notes_search".into(),
                arguments: "{\"query\":\"sync\"}".into()
            }
        );
        assert_eq!(
            turn[1],
            Event::ToolFinished {
                id: "call-notes_search".into(),
                ok: true,
                output: "found sync".into()
            }
        );
        assert_eq!(turn.last(), Some(&Event::Idle));
    }

    #[tokio::test]
    async fn an_unknown_tool_is_an_error_the_model_could_read() {
        let (setup, mut events) = setup(Toolbox::new());
        let talk = Scripted.start(setup).await.unwrap();
        talk.send("/tool nope".into()).await.unwrap();
        let turn = turn(&mut events).await;
        assert!(matches!(&turn[1], Event::ToolFinished { ok: false, output, .. } if output.contains("no tool")));
    }

    #[tokio::test]
    async fn a_plain_message_streams_then_says_the_whole_reply() {
        let (setup, mut events) = setup(Toolbox::new());
        let talk = Scripted.start(setup).await.unwrap();
        talk.send("hi".into()).await.unwrap();
        let turn = turn(&mut events).await;
        let streamed: String = turn
            .iter()
            .filter_map(|e| match e {
                Event::Delta(d) => Some(d.as_str()),
                _ => None,
            })
            .collect();
        let whole = turn.iter().find_map(|e| match e {
            Event::Message(m) => Some(m.clone()),
            _ => None,
        });
        assert_eq!(Some(streamed), whole);
    }

    #[test]
    fn a_second_tool_with_a_taken_name_is_left_out() {
        let make = |answer: &'static str| {
            FnTool::shared("same", "", json!({}), move |_| -> BoxFuture<Result<String, String>> {
                Box::pin(async move { Ok(answer.to_string()) })
            })
        };
        let mut tools = Toolbox::new();
        tools.add([make("first"), make("second")]);
        assert_eq!(tools.names(), vec!["same"]);
    }
}

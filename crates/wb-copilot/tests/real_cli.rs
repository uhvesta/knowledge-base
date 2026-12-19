//! The harness against the real Copilot CLI, when one is installed: the
//! handshake, and the session or the sign-in message. CI installs the CLI so
//! a protocol change shows up here first. Skipped where there's no CLI.

use std::sync::Arc;

use wb_core::{DenyAll, Setup, Toolbox};

#[tokio::test]
async fn the_installed_cli_answers_the_handshake() {
    let Some(program) = wb_copilot::find() else {
        if std::env::var_os("WORKBASE_COPILOT_REQUIRED").is_some() {
            panic!("WORKBASE_COPILOT_REQUIRED is set, and there's no Copilot CLI here");
        }
        eprintln!("no Copilot CLI here; skipped");
        return;
    };
    let (events, _receiver) = tokio::sync::mpsc::unbounded_channel();
    let setup = Setup {
        cwd: std::env::temp_dir(),
        instructions: "Workbase test.".into(),
        tools: Toolbox::new(),
        model: None,
        events,
        approver: Arc::new(DenyAll),
    };
    let harness = wb_copilot::Copilot { program: Some(program) };
    use wb_core::Harness;
    match tokio::time::timeout(std::time::Duration::from_secs(60), harness.start(setup))
        .await
        .expect("the CLI didn't answer in a minute")
    {
        Ok(talk) => talk.close().await,
        // Signed out is an answer too: the handshake worked.
        Err(message) => assert!(message.contains("isn't signed in"), "{message}"),
    }
}

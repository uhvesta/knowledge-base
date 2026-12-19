# Workbase

Workbase is the third app in this repository. It puts Knowledge Base's notes and rb's reviews in one window, with a coding agent beside them that can use both. The agent runs through a custom harness built on the [GitHub Copilot SDK for Rust](https://github.com/github/copilot-sdk).

## Run it

```sh
npm install -g @github/copilot     # or: brew install copilot-cli
copilot login                      # once
brew install uhvesta/tap/rb        # for the reviews, if rb isn't here yet

workbase ~/notes                   # the vault, as Knowledge Base opens it
workbase --check                   # says whether Copilot and rb web are ready, and quits
workbase --demo                    # a sample vault and review, with the offline agent
```

On a Mac, `brew install --cask uhvesta/tap/workbase` installs Workbase.app. The downloads on each release carry it too: `Workbase-<version>-macos.zip`, and `Workbase-<version>-<target>` for Linux and Windows. From this repository, `cargo run -p workbase -- --demo`. `--check` and `--version` print in a terminal on a Mac or Linux; the Windows build is window-only and prints nothing.

| Option | What it does |
|---|---|
| `[VAULT]` | The vault's folder. Without it: `KB_VAULT`, the vault this folder is in, or the one Knowledge Base had open last. |
| `--agent copilot\|offline` | The harness (`WORKBASE_AGENT`). `offline` has no model: it calls a tool when a message says `/tool NAME {json}`. |
| `--model NAME` | The model to ask Copilot for (`WORKBASE_MODEL`). |
| `--workdir DIR` | The folder the agent works in, for its own file and shell tools. The current folder by default. |
| `--rb-url URL` | An `rb web` that's already running (`WORKBASE_RB_URL`). Without it Workbase starts its own, on a free port, and stops it on quit. |
| `--rb PATH` | The `rb` program (`WORKBASE_RB`), when it isn't on `PATH` or in Homebrew's folder. |
| `--no-notes`, `--no-reviews` | Leave a part out of this run. |
| `--check` | Start the agent and rb web, say how each went, and quit. |

`WORKBASE_COPILOT` names the `copilot` program when it isn't on `PATH` or in Homebrew's or npm's usual folders.

In the window, ⌘1 and ⌘2 (Ctrl off a Mac) pick Notes or Reviews, and ⌘J shows or hides the agent and puts the cursor in its field. Enter sends; whatever note or review is open goes along, so "this note" means the open one.

## What the agent can do

Workbase's harness gives Copilot these tools, besides Copilot's own:

- **Notes:** `notes_list`, `notes_search`, `notes_read`, `notes_create`, `notes_append`, `notes_set_status`, `notes_comment`, `notes_add_todo`. They write through Knowledge Base's own backend as an agent (`agent:copilot` in each commit's `Actor:` trailer), so every change is a commit you can undo, and the vault's agent limits (`.kb/agents.yaml`) apply.
- **Reviews:** `reviews_list`, `review_read`, `review_file`, `review_comment`, `review_reply`. Comments and replies are from "Copilot", not from you.

Copilot asks before it runs a shell command, changes a file, opens a web address or uses an MCP server: a card in the panel waits for **Allow** or **Don't allow**. Workbase's own tools and reading files go ahead without asking. An organization's Copilot policy, when there is one, still decides through the CLI.

## How it fits together

```mermaid
flowchart LR
  W[Workbase window] --> P1[Notes part]
  W --> P2[Reviews part]
  W --> A[Agent panel]
  P1 --> KB[kb-app window + Backend]
  P2 --> RB[rb-app window + Transport]
  RB --> RW[rb web, over HTTP]
  A --> H{Harness}
  H --> C[Copilot: copilot-sdk + copilot CLI]
  H --> O[Offline]
  P1 -. tools .-> A
  P2 -. tools .-> A
```

Three seams, each one small interface, so any part can be swapped or deleted on its own:

| Seam | Interface | Lives in | Implementations |
|---|---|---|---|
| What fills the window | `Part` (`id`, `name`, `icon`, `view`, `tools`, `instructions`, `context`) | `crates/wb-app/src/part.rs` | `parts/notes.rs`, `parts/reviews/` |
| What runs the agent | `Harness`, `Conversation`, `Event`, `Approver` | `crates/wb-core` | `workbase-copilot` (`Copilot`), `wb_core::scripted::Scripted` (offline) |
| What the agent may do | `Tool` (a name, a description, a JSON schema, a call) | `crates/wb-core/src/tool.rs` | each part's `tools()` |

The parts reuse the two apps' windows as they are. Notes is Knowledge Base's `Shell` over its `Backend` trait (`LocalBackend` on disk; `RemoteBackend` would put it over `kb serve`). Reviews is rb web's `Workbench` over rb-app's `Transport` (`Http` to an `rb web`, or rb-app's in-memory `Fake`, which the demo and tests use). Nothing in those crates knows Workbase exists; the only change to rb was that `POST /api/comment` takes an `author`, as `/api/reply` already did, so the agent comments as itself.

The harness knows nothing about the parts: it gets a `Setup` (a folder, instructions, a `Toolbox`, a model, where to send events, who to ask) and hands back a `Conversation`. The panel knows nothing about Copilot: it reduces `Event`s into the conversation it shows (`crates/wb-app/src/agent/model.rs`, a tca-rust reducer).

### The Copilot harness

`crates/wb-copilot` uses the SDK's stream-only build (`copilot-sdk` with `default-features = false`), so nothing is downloaded or embedded at build time. It starts the CLI the person already has as `copilot --server --stdio`, hands the SDK the pipes, checks the protocol version and that the CLI is signed in, then creates a session with:

- every part's tools registered as the session's tools, each answer sent back as text, a failure as a `failure` result whose text the model reads;
- Workbase's instructions appended to Copilot's system message (`systemMessage.mode = "append"`);
- streaming on, with `assistant.message_delta`, `assistant.message`, `tool.execution_start`, `tool.execution_complete`, `session.idle` and `session.error` turned into Workbase's `Event`s (sub-agents' own events stay inside their tool call);
- a permission handler that approves Workbase's tools and reads, and asks the person for the rest.

## Swapping or removing a part

Each part and harness is a cargo feature of `workbase`, all on by default:

```sh
cargo build -p workbase --no-default-features --features notes,copilot   # no reviews
cargo build -p workbase --no-default-features --features reviews         # reviews and the offline agent
```

CI builds these combinations, so taking one out keeps working.

- **Remove the notes:** delete `crates/wb-app/src/parts/notes.rs`, its line in `parts/mod.rs`, the `notes` feature and the `kb-core` dependency in `crates/wb-app/Cargo.toml`, and the `notes()` function in `main.rs`.
- **Remove the reviews:** the same for `parts/reviews/`, the `reviews` feature (with `rb-app` and `ureq`) and `reviews()` in `main.rs`. The `rb_app::ui::init` line in `lib.rs` is behind the same feature.
- **Remove Copilot:** delete `crates/wb-copilot`, its line in `harness.rs`, the `copilot` feature, and its workspace entries. The offline harness stays.
- **Add a part:** a module under `parts/` with something that implements `Part`, and a line in `main.rs` that pushes it. Its tools reach the agent and its `context` is sent with each message, with no other change.
- **Add a harness:** a crate that implements `wb_core::Harness` (start an agent with a `Setup`, send messages, emit `Event`s, ask through the `Approver`) and a line in `crates/wb-app/src/harness.rs`. The fake Copilot CLI in `crates/wb-copilot/tests/fake_cli.rs` shows what a harness is expected to do.
- **Swap a backend:** Notes takes any `kb_app::backend::Backend`; Reviews takes any `kb_app::remote::Transport`. Neither the window nor the agent changes.

The window shares Knowledge Base's look (`kb-app`'s fonts, icons and colours), so `kb-app` stays a dependency even without the notes part.

## Tests

- `crates/wb-core`: the offline harness and the toolbox.
- `crates/wb-copilot/tests/fake_cli.rs`: the harness against a fake Copilot CLI over in-memory pipes: the session's tools, instructions, model and folder, a tool call and its answer, a failing tool, streamed events, and a permission request approved and refused.
- `crates/wb-copilot/tests/real_cli.rs`: the handshake with the real Copilot CLI. CI installs `@github/copilot` and runs it, so a protocol change shows up there first.
- `crates/wb-app/tests/agent.rs`: the panel's reducer with TestStore.
- `crates/wb-app/tests/rb_web.rs`: the reviews part against a real `rb web` that Workbase starts: list, read, a file at the base, a comment by Copilot, and the change event.
- `crates/wb-app/tests/window.rs`: the whole window over a real vault and a review in memory, driven with keys and typing, with screenshots compared to `tests/snapshots/` (`WB_UPDATE_SNAPSHOTS=1` accepts new ones).

## Not done yet

- No web build. The harness starts a program on this computer, which a browser page can't; a web Workbase would need a server to run the agent, as `kb serve` and `rb web` do for the other two.
- Conversations aren't kept between runs.
- The Workbase icon is Knowledge Base's.

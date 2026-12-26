---
name: remote-setup
description: >-
  Walk the person through setting up remote mode for review-base (rb) and
  Knowledge Base (kb), one step at a time: a host computer, their main one,
  keeps the reviews and the notes, and Linux or Mac computers reach it over
  an SSH port forward, so the CLI, the MCP server and agents such as Copilot
  there submit pull requests to the host and pull its comments. Checks the
  system first, asks one question at a time and gives one instruction at a
  time. Use when they ask to set up a remote machine, a dev box or a VM for
  rb or kb, to forward ports for rb or kb over SSH, for clustered, host or
  remote mode, or why rb or kb on another computer can't reach the host.
---

# Setting up remote mode, one step at a time

The host is the person's main computer. It runs `rb web` (the reviews) and
`kb serve` (the vault). A remote computer reaches them at
`http://127.0.0.1:PORT`, a port that an SSH connection forwards back to the
host, and brings the host's token. Then every rb and kb command there,
`rb mcp` and `kb mcp` included, works on the host's reviews and notes:
`rb submit` pushes the branch and the host fetches that commit; `rb pull`
brings the host's comments back.

## How to run this

- **Look before you ask.** Run the checks below yourself, on the computer
  you're on, and only ask what they can't tell you.
- **One step per message.** Give one instruction, with the exact command in
  a code block, say what it should print, then stop and wait for the person
  to say it's done or paste what it printed. Check that before the next
  step. Never give a list of steps to do at once.
- **One question per message**, with the likely answer offered, such as
  "Is `devbox` the name you use with ssh?".
- **Run what you can, ask about what you can't.** On the computer you're on,
  run read-only checks yourself. Ask before anything that installs, starts a
  server or changes settings, and leave steps on the other computer to the
  person, since you can't reach it.
- **Never show or ask for the token in the chat.** It moves through a pipe
  (`--token -` reads it from stdin) or through `rb ssh`/`kb ssh`, which carry
  it over SSH themselves. If the person pastes one, tell them to make a new
  one (`rb remote token --new`) once setup is done.
- When something fails, read the message: rb and kb say what to do in it.
  Fix that, then go back to the step that failed.

## 1. Check where you are

Run these and keep the answers:

```sh
uname -sm                       # the system: Linux or Darwin, and the chip
echo "${SSH_CONNECTION:-local}" # set when this shell came in over SSH
command -v git ssh curl rb kb   # what's installed
rb --version; kb --version      # their versions, if installed
rb remote --json                # whether rb here already uses a host
kb vaults ls --json             # the vaults kb here knows
```

From these, tell the person in one line what you found, such as "This is a
Linux arm64 machine reached over SSH, with git and ssh but no rb or kb yet",
and say which side it looks like. Then ask the first question you can't
answer yourself.

## 2. Questions, in this order, each only if the checks didn't answer it

1. Is this computer the host (the main one, with the browser you review in)
   or a remote one?
2. Which tools: rb, kb or both?
3. The other computer's name as the person gives it to ssh (an alias from
   `~/.ssh/config`, `user@host` or an address).
4. Which way SSH works: can the host `ssh` into the remote computer, or only
   the remote into the host? Check from the host with
   `ssh -o BatchMode=yes HOST true` when you're on it.
5. Whether the forward should stay up in the background, or only while a
   shell is open.

## 3a. The host can ssh to the remote: one command each (the easy way)

On the host, one step at a time:

1. Install rb and kb on the host if they're missing:
   `curl -fsSL https://raw.githubusercontent.com/uhvesta/knowledge-base/main/scripts/install.sh | sh`
   (or `brew install uhvesta/tap/rb uhvesta/tap/kb` on a Mac with Homebrew).
2. For rb: `rb ssh HOST --detach`. It puts the same rb on the remote
   computer (downloaded and checked here, so the remote needs no internet),
   starts `rb web` here if it isn't running, gives the remote rb the token
   and keeps the port forwarded in the background. It should end with
   "Connected to HOST in the background".
3. For kb: from the vault's folder, `kb ssh HOST --detach`. Same idea, for
   this vault, which becomes the default vault there.
4. Check from the host: `rb ssh HOST -- remote` should print "rb here uses
   the reviews on the host at http://127.0.0.1:7420". For kb:
   `kb ssh HOST -- vaults ls`.

Without `--detach` they open a shell there instead, with the forward up while
it's open. `rb ssh HOST --stop` and `kb ssh HOST --stop` close the
background connection. Other ports: `--remote-port`, and for rb `--port`
for rb web's port here. SSH options: `--ssh-option "-p 2222"`.

## 3b. Doing it by hand, or when only the remote can reach the host

Give these one at a time, saying which computer each runs on.

1. **Remote: install.** `curl -fsSL https://raw.githubusercontent.com/uhvesta/knowledge-base/main/scripts/install.sh | sh`
   installs rb and kb in `~/.local/bin`, checked against the release's
   SHA256SUMS, and sets them up for the agents it finds (`rb install`,
   `kb install-skills`). `sh -s -- rb` installs only rb; `SETUP=0` skips the
   agent setup. If it says to add `~/.local/bin` to PATH, that's the next
   step.
2. **Host: start the servers.** `rb web --no-open` (port 7420) in a
   terminal or tmux; for kb, `kb serve start --port 7777` in the vault's
   folder.
3. **The forward.** From the host: `ssh -N -R 127.0.0.1:7420:127.0.0.1:7420 -R 127.0.0.1:7787:127.0.0.1:7777 HOST`.
   Or from the remote, when only it can reach the host:
   `ssh -N -L 127.0.0.1:7420:127.0.0.1:7420 -L 127.0.0.1:7787:127.0.0.1:7777 HOST`.
   Add `-f` to keep it in the background. Either way the remote computer
   reaches rb at port 7420 and kb at 7787. To keep it in `~/.ssh/config`,
   add under that host `RemoteForward 127.0.0.1:7420 127.0.0.1:7420` (on the
   host's config) or `LocalForward 127.0.0.1:7420 127.0.0.1:7420` (on the
   remote's).
4. **Point rb at the host, with its token.** If the remote computer can
   ssh to the host: `ssh HOST rb remote token | rb remote set http://127.0.0.1:7420 --token -`.
   If only the host can reach the remote:
   `rb remote token | ssh REMOTE '~/.local/bin/rb remote set http://127.0.0.1:7420 --token -'`,
   run on the host. It should say rb now uses the reviews on the host.
5. **Point kb at the vault.** The token is in the link `kb serve status`
   prints on the host (after `token=`). From the vault's folder on the host:
   `kb serve status --json | sed -n 's/.*token=\([0-9a-f]*\).*/\1/p' | ssh REMOTE '~/.local/bin/kb vaults add http://127.0.0.1:7787 --name main --token - --default'`.
6. **Check.** On the remote: `rb remote` and `kb vaults ls`.

## 4. Try it end to end

On the remote, in a repository whose `origin` the host can fetch too (the
same GitHub repository, or an SSH address the host can reach):

1. `git switch -c try-rb && git commit --allow-empty -m "Try rb" && rb submit -t "Try rb" --no-description`.
   It pushes the branch and prints the review's number and link.
2. On the host, open the link (`http://localhost:7420/pull/N`) and leave a
   comment on a line.
3. On the remote: `rb pull` prints the comment as a prompt. An agent there
   (Copilot, Claude Code, Codex) gets the same through rb's MCP server:
   "pull my review comments".
4. Clean up when the person says so: `rb rm N` and delete the branch.

## When it doesn't work

- "Couldn't reach the host": the forward isn't up, or rb web isn't running
  on the host. `rb ssh HOST --detach` again, or check the `ssh -R` shell.
- "wants its token": the remote's token is missing or old. Repeat step 3b.4,
  or `rb ssh HOST` from the host.
- "The host couldn't fetch": the host can't reach `origin`'s address. Use
  an address both computers can fetch, such as GitHub's, or set up the
  host's credentials for it.
- "isn't on the host yet": that branch was never submitted. `rb submit`.
- Port taken on the remote: pick another with `--remote-port`, and the same
  port in `rb remote set`.
- `RB_REMOTE=off rb ...` runs one command with the remote computer's own
  reviews; `rb remote off` stops using the host altogether.

The runbook with the same steps is `docs/remote.md` in the repository.

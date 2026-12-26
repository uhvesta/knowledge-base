# Remote mode: one host, many computers

Run agents (Copilot, Claude Code, Codex) on a Linux or Mac box, and review
their work from your main computer. The main computer is the **host**: its
`rb web` keeps the reviews and its `kb serve` the vault. Every other computer
is a **remote** one: its `rb` and `kb`, and their MCP servers, talk to the
host over an SSH port forward.

```text
remote computer                         host (your main computer)
rb submit ──push branch──► origin ◄──fetch── rb web :7420 (reviews)
rb / rb mcp ──127.0.0.1:7420──ssh──────────► rb web
kb / kb mcp ──127.0.0.1:7787──ssh──────────► kb serve (the vault)
```

- `rb submit` on the remote computer pushes the branch to `origin`, then
  sends the host the repository, the branch and the commit. The host fetches
  that commit into its own clone, so the review shows the remote's work.
  Submitting again updates the same review and keeps its number.
- `rb pull`, `rb reply`, `rb resolve` and the rest run on the host's review
  of the branch you're on, so an agent on the remote computer gets your
  comments and answers on their lines.
- The host's token travels with every request, so only computers you set up
  can use it. Nothing listens on anything but 127.0.0.1.

An agent can walk you through all of this one step at a time: ask it to
"set up remote mode" or "set up a remote machine for rb". The
`remote-setup` skill, in the `review-base` plugin that
`rb install --mode skills` adds, checks your computer and asks what it needs.

## The quick way: from the host

The host needs SSH access to the remote computer.

```sh
# On the host, once: rb and kb (or brew install uhvesta/tap/rb uhvesta/tap/kb)
curl -fsSL https://raw.githubusercontent.com/uhvesta/knowledge-base/main/scripts/install.sh | sh

rb ssh devbox --detach          # reviews
cd ~/notes && kb ssh devbox --detach   # the vault in this folder
```

Each one puts a matching `rb` or `kb` on `devbox` (downloaded and checked on
the host, so `devbox` needs no internet), starts `rb web` or `kb serve` on
the host if it isn't running, hands over the token through SSH, and keeps
the port forwarded in the background. `rb ssh devbox --stop` and
`kb ssh devbox --stop` close it. Without `--detach` you get a shell on
`devbox` with the forward up while it's open; with a command after the host
(`rb ssh devbox -- remote`) it runs that there.

Options: `--remote-port` for the port on `devbox` (7420 for rb, 7787 for kb),
`--port` for rb web's port on the host, `--ssh-option "-p 2222"` for ssh, and
`--binary` to send a build of your own.

## By hand

**1. Install on the remote computer.** One line, for Linux or macOS on
x86_64 or arm64:

```sh
curl -fsSL https://raw.githubusercontent.com/uhvesta/knowledge-base/main/scripts/install.sh | sh
```

It installs `rb` and `kb` in `~/.local/bin`, checks each download against the
release's SHA256SUMS, and runs `rb install` and `kb install-skills` for the
agents it finds. `| sh -s -- rb` installs only rb, `VERSION=0.3.21` pins a
release, `INSTALL_DIR=~/bin` puts them elsewhere and `SETUP=0` skips the
agent setup.

**2. Start the servers on the host.**

```sh
rb web --no-open                       # port 7420; leave it running, or in tmux
cd ~/notes && kb serve start --port 7777
```

**3. Forward the ports.** From the host:

```sh
ssh -N -f -R 127.0.0.1:7420:127.0.0.1:7420 -R 127.0.0.1:7787:127.0.0.1:7777 devbox
```

Or, when only the remote computer can reach the host, from the remote one:

```sh
ssh -N -f -L 127.0.0.1:7420:127.0.0.1:7420 -L 127.0.0.1:7787:127.0.0.1:7777 host
```

To make it permanent, add the forwards to `~/.ssh/config`:

```text
Host devbox                       # on the host
    RemoteForward 127.0.0.1:7420 127.0.0.1:7420
    RemoteForward 127.0.0.1:7787 127.0.0.1:7777
```

**4. Give the remote computer the tokens.** The token never needs to be
typed or shown: pipe it. On the host, `rb remote token` prints rb's;
`kb serve status` prints the vault's link, whose `token=` is kb's.

```sh
# from the host
rb remote token | ssh devbox '~/.local/bin/rb remote set http://127.0.0.1:7420 --token -'
# or from the remote computer
ssh host rb remote token | rb remote set http://127.0.0.1:7420 --token -

# kb: the token from the vault's link on the host, into kb on the remote one
kb serve status --json | sed -n 's/.*token=\([0-9a-f]*\).*/\1/p' |
  ssh devbox '~/.local/bin/kb vaults add http://127.0.0.1:7787 --name main --token - --default'
```

Run the kb line from the vault's folder on the host.

**5. Check.** On the remote computer, `rb remote` says whether the host
answers, and `kb vaults ls` lists the vault.

## Using it

On the remote computer, in a repository whose `origin` the host can fetch
too:

```sh
git switch -c fix-login
# ... an agent does the work and commits ...
rb submit -t "Login goes back to the page you came from" --what "..." --why "..." --approach "..." --tested "..." --meta session=$SESSION_ID
```

Open the link it prints on the host, review in the browser, VS Code or
Neovim, and leave comments. Then, on the remote computer, `rb pull` (or tell
the agent "pull my review comments") brings them back, and the agent replies
and resolves each with a reason. `rb submit` again after more commits.

`rb install` on the remote computer sets up rb's MCP server for its agents;
in remote mode it proxies to the host, so `submit_pull_request` pushes the
branch first and the other tools work on the host's reviews. kb's MCP server
does the same with the default vault.

## Settings and tokens

- `rb remote` shows the host in use. `rb remote off` goes back to the
  computer's own reviews; `RB_REMOTE=off rb ...` does so for one command.
- `RB_REMOTE` and `RB_REMOTE_TOKEN` override `~/.rb/remote.json`, which
  `rb remote set` writes (mode 0600).
- `rb remote token --new` on the host makes a new token; every remote
  computer needs it again (`rb ssh HOST` does that).
- These stay on the remote computer: `rb pr`, `rb local`, `rb web`,
  `rb install` and `rb path`.

## When something fails

| Message | What to do |
| --- | --- |
| Couldn't reach the host | The forward is down or rb web isn't running there. `rb ssh HOST --detach` again. |
| wants its token | The token is missing or replaced. Repeat step 4. |
| The host couldn't fetch | The host can't reach `origin`'s address. Use one both can fetch, such as GitHub's. |
| isn't on the host yet | That branch was never submitted. `rb submit`, or name one with `--in`. |
| Port already in use | Pick another `--remote-port`, and use it in `rb remote set`. |

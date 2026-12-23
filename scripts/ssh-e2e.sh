#!/usr/bin/env bash
# kb ssh, end to end: this computer's vault, used from a Linux computer
# over OpenSSH. The Linux computer is a container with sshd and one user;
# kb puts itself there, forwards this vault's server and makes it the
# default vault there, so kb on either side reads and writes the same notes.
#
#   scripts/ssh-e2e.sh [path/to/kb]
#
# Needs docker and an ssh client. KB_E2E_BASE picks the container's image
# (default ubuntu:24.04).
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
kb=$(realpath "${1:-$here/../target/debug/kb}")
base=${KB_E2E_BASE:-ubuntu:24.04}
work=$(mktemp -d)
name="kb-ssh-e2e-$$"
opts=""

cleanup() {
    docker rm -f "$name" >/dev/null 2>&1 || true
    KB_HOME="$work/home" "$kb" ssh "dev@127.0.0.1" --stop --ssh-option "$opts" >/dev/null 2>&1 || true
    (cd "$work/vault" 2>/dev/null && KB_HOME="$work/home" "$kb" serve stop >/dev/null 2>&1) || true
    rm -rf -- "$work"
}
trap cleanup EXIT

step() { printf '\n== %s\n' "$*"; }
fail() { printf 'FAILED: %s\n' "$*" >&2; exit 1; }

step "A Linux computer with OpenSSH ($base)"
ssh-keygen -q -t ed25519 -N '' -f "$work/key"
cp "$here/ssh-e2e/Dockerfile" "$work/Dockerfile"
docker build -q --build-arg "BASE=$base" -t kb-ssh-e2e "$work" >/dev/null
docker run -d --name "$name" -p 127.0.0.1::22 kb-ssh-e2e >/dev/null
port=$(docker port "$name" 22/tcp | head -n1 | sed 's/.*://')
opts="-p $port -i $work/key -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR"
host="dev@127.0.0.1"
remote() { ssh $opts "$host" "$@"; }
for _ in $(seq 1 50); do remote true 2>/dev/null && break; sleep 0.2; done
remote true || fail "couldn't sign in to the container"

export KB_HOME="$work/home"
export HOSTNAME=mac
mkdir -p "$work/vault"
cd "$work/vault"
"$kb" init >/dev/null
"$kb" new "From the Mac" --body "Written on this computer." >/dev/null

step "kb ssh installs kb there and runs a command on this vault"
out=$("$kb" ssh "$host" --ssh-option "$opts" ls --json)
echo "$out" | grep -q '"From the Mac"' || fail "the Linux side didn't see this vault: $out"
remote '~/.local/bin/kb --version' | grep -q "kb " || fail "kb isn't installed there"

step "kb there writes to this vault"
"$kb" ssh "$host" --ssh-option "$opts" --agent claude-code new "From Linux" --body "Written over SSH." >/dev/null
[ -f "$work/vault/from-linux.md" ] || fail "the note written there isn't in this vault"
"$kb" log "From Linux" --json | grep -q 'agent:claude-code' || fail "who wrote it was lost"

step "A second run doesn't copy kb again"
second=$("$kb" ssh "$host" --ssh-option "$opts" ls 2>&1 >/dev/null)
if echo "$second" | grep -q "Putting kb"; then fail "it copied kb again: $second"; fi

step "--detach keeps the connection, so any session there uses the vault"
"$kb" ssh "$host" --ssh-option "$opts" --detach
remote 'kb_=~/.local/bin/kb; $kb_ whoami' | grep -q "vault:" || fail "whoami there"
remote '~/.local/bin/kb ls --json' | grep -q '"From Linux"' || fail "a plain ssh session there didn't reach the vault"
remote 'printf "big line\n%.0s" $(seq 1 30000) | ~/.local/bin/kb note append "From the Mac" --section Log --body -' >/dev/null
grep -c "big line" "$work/vault/from-the-mac.md" | grep -q 30000 || fail "the big body didn't arrive whole"
"$kb" ssh "$host" --ssh-option "$opts" --stop >/dev/null
if remote '~/.local/bin/kb ls' >/dev/null 2>&1; then fail "the vault was still reachable after --stop"; fi

step "kb plugin off, on that computer, in one command"
remote 'mkdir -p ~/.claude'
"$kb" ssh "$host" --ssh-option "$opts" install-skills >/dev/null
remote 'test -f ~/.claude/plugins/knowledge-base/skills/kb/SKILL.md' || fail "install-skills there"
"$kb" ssh "$host" --ssh-option "$opts" plugin off >/dev/null
if remote 'test -e ~/.claude/plugins/knowledge-base/skills/kb/SKILL.md'; then fail "plugin off left the skill there"; fi
remote '~/.local/bin/kb plugin --json' | grep -q '"plugin": "off"' || fail "plugin status there"
[ "$("$kb" plugin --json | grep -c '"plugin": "on"')" = 1 ] || fail "plugin off there changed this computer"

printf '\nkb ssh works end to end.\n'

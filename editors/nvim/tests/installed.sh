#!/usr/bin/env bash
# `rb install nvim` puts the plugin where Neovim loads it with no plugin
# manager, and it starts by itself.
set -euo pipefail
rb=${RB:-rb}
home=$(mktemp -d)
trap 'rm -rf "$home"' EXIT
export XDG_DATA_HOME=$home/data XDG_CONFIG_HOME=$home/config XDG_STATE_HOME=$home/state
"$rb" install nvim
out=$(nvim --headless -c 'au VimEnter * lua local rb = require("review-base"); assert(rb.started, "the plugin did not start"); assert(vim.fn.exists(":Rb") == 2, "no :Rb"); io.stdout:write("started\n"); vim.cmd("qa!")' 2>&1)
[ "$out" = started ] || { echo "$out" >&2; exit 1; }
"$rb" uninstall nvim
[ ! -e "$XDG_DATA_HOME/nvim/site/pack/review-base" ]
echo ok

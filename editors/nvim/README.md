# review-base for Neovim

Colours what a review changed in nvim-tree or neo-tree: changed files
yellow, new ones green, deleted ones red and struck through. It points
gitsigns at the review's base, so the gutter shows the pull request's
changes. It needs the `rb` command (see
[review-base](../../crates/rb/README.md)) and Neovim 0.9 or later.

## Install

The easy way, once `rb` is installed:

```sh
rb install nvim
```

That puts the plugin, matching your `rb`, where Neovim loads packages by
itself (`~/.local/share/nvim/site/pack/review-base/start/review-base`). It
starts with the defaults; call `require("review-base").setup({...})` in your
config to change them, or set `vim.g.review_base_manual = true` to start it
yourself. `rb uninstall nvim` takes it out.

Or with lazy.nvim, from `editors/nvim` of this repository:

```lua
{
  "uhvesta/knowledge-base",
  name = "review-base",
  config = function(plugin)
    vim.opt.rtp:append(plugin.dir .. "/editors/nvim")
    vim.cmd("runtime plugin/review-base.lua")
    require("review-base").setup()
  end,
}
```

Then add it to your tree.

nvim-tree, as a decorator:

```lua
require("nvim-tree").setup({
  renderer = {
    decorators = { "Git", "Open", "Hidden", "Modified", "Bookmark",
      "Diagnostics", "Copied", require("review-base.nvim-tree"), "Cut" },
  },
})
```

neo-tree, around its name component:

```lua
require("neo-tree").setup({
  filesystem = { components = { name = require("review-base.neo-tree").name } },
})
```

## Commands

| Command | What it does |
| --- | --- |
| `:Rb pr 12` | Check pull request 12 out and move the tab there |
| `:Rb ls` | Pick a review to open |
| `:Rb status` | The files left to review, in the quickfix list |
| `:Rb clear` | Mark the file (or the tree's file or folder) as seen; `:Rb clear!` marks everything |
| `:Rb undo` | Mark it as not seen again |
| `:Rb diff` | The file's base beside it, as a diff |
| `:Rb local [base]` | Review this repository against a branch |
| `:Rb rm 12` | Remove a review |
| `:Rb comment text` | Comment on the cursor's line |
| `:Rb comments` | Open comments, in the quickfix list |
| `:Rb reply 3 text` | Reply to comment 3 |
| `:Rb ack 3` | Mark thread 3 as read until someone else answers it |
| `:Rb resolve 3` | Resolve comment 3; `:Rb reopen 3` opens it again |
| `:Rb pull` | Copy the open comments as one prompt for an agent |

Open comments, an agent's included, show under their lines with a ◆ in
the sign column, or a ● with "new" when someone else answered since you
last did, until you reply or `:Rb ack` it. They're the same comments as `rb comments` and `rb web`;
`comments = false` in `setup()` hides them.

`require("review-base").status(path)` returns `"modified"`, `"added"`,
`"deleted"`, `"renamed"` or nil, for any other tree or statusline. The
highlight groups are `RbModified`, `RbAdded`, `RbDeleted` and `RbRenamed`.

Options for `setup()`: `rb` (the command), `gitsigns` (default true) and
`interval` (how often to look again, in milliseconds; default 5000).

if vim.g.loaded_review_base then
  return
end
vim.g.loaded_review_base = true

local subcommands =
  { "pr", "local", "status", "clear", "undo", "diff", "ls", "rm", "refresh", "comment", "comments", "reply", "ack", "resolve", "reopen", "accept", "dismiss", "self-review", "pull" }

vim.api.nvim_create_user_command("Rb", function(opts)
  require("review-base").command(opts)
end, {
  nargs = "*",
  bang = true,
  range = true,
  desc = "review-base: :Rb pr 12, :Rb status, :Rb clear, :Rb diff, :Rb ls",
  complete = function(lead, line)
    if #vim.split(line, "%s+") <= 2 then
      return vim.tbl_filter(function(s)
        return vim.startswith(s, lead)
      end, subcommands)
    end
    return vim.fn.getcompletion(lead, "file")
  end,
})

-- Start with the defaults once Neovim is up, unless your config called
-- setup() itself or set vim.g.review_base_manual.
vim.api.nvim_create_autocmd("VimEnter", {
  once = true,
  callback = function()
    local rb = require("review-base")
    if not rb.started and not vim.g.review_base_manual then
      rb.setup()
    end
  end,
})

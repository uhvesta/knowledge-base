if vim.g.loaded_review_base then
  return
end
vim.g.loaded_review_base = true

local subcommands = { "pr", "local", "status", "clear", "undo", "diff", "ls", "rm", "refresh" }

vim.api.nvim_create_user_command("Rb", function(opts)
  require("review-base").command(opts)
end, {
  nargs = "*",
  bang = true,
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

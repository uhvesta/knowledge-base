vim.opt.rtp:prepend(vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h"))
local rb = require("review-base")
vim.cmd("runtime plugin/review-base.lua")
rb.setup({ rb = vim.env.RB or "rb", interval = 0, gitsigns = false })
local root = vim.fs.normalize(vim.fn.getcwd())
local done = false
rb.refresh(function()
  done = true
end)
vim.wait(10000, function()
  return done
end)
local function check(want, got, what)
  if want ~= got then
    io.stderr:write(("FAIL %s: want %s, got %s\n"):format(what, vim.inspect(want), vim.inspect(got)))
    os.exit(1)
  end
end
check(true, done, "rb answered")
check("modified", rb.status(root .. "/src/a.txt"), "a changed file")
check("added", rb.status(root .. "/src/c.txt"), "a new file")
check("modified", rb.status(root .. "/src"), "their folder")
check(nil, rb.status(root .. "/b.txt"), "an unchanged file")

-- :Rb clear on a file marks it as seen.
vim.cmd("edit " .. root .. "/src/a.txt")
vim.cmd("Rb clear")
vim.wait(10000, function()
  return rb.status(root .. "/src/a.txt") == nil
end)
check(nil, rb.status(root .. "/src/a.txt"), "cleared")
check("added", rb.status(root .. "/src"), "the folder keeps the new file's colour")
-- A comment shows under its line, and :Rb comment adds one.
vim.fn.system({ vim.env.RB or "rb", "comment", "src/c.txt:1", "--as", "Claude Code", "Why a new file?" })
local comments
rb.refresh_comments(function(c)
  comments = c
end)
vim.wait(10000, function()
  return comments ~= nil
end)
vim.cmd("edit " .. root .. "/src/c.txt")
local ns = vim.api.nvim_get_namespaces()["review-base-comments"]
local function shown()
  local out = {}
  for _, m in ipairs(vim.api.nvim_buf_get_extmarks(0, ns, 0, -1, { details = true })) do
    for _, line in ipairs(m[4].virt_lines or {}) do
      local text = ""
      for _, chunk in ipairs(line) do
        text = text .. chunk[1]
      end
      table.insert(out, vim.trim(text))
    end
  end
  return out
end
check("#1 Claude Code (new, :Rb ack 1): Why a new file?", shown()[1], "the agent's comment under its line, new to you")
vim.cmd("Rb ack 1")
vim.wait(10000, function()
  return shown()[1] == "#1 Claude Code: Why a new file?"
end)
check("#1 Claude Code: Why a new file?", shown()[1], ":Rb ack")
vim.cmd("Rb comment It holds c.")
vim.wait(10000, function()
  return #shown() == 2
end)
check("#2 Ada: It holds c.", shown()[2], "a comment from :Rb comment")
vim.cmd("Rb reply 1 To split a.")
vim.wait(10000, function()
  return #shown() == 3
end)
check("Ada: To split a.", shown()[2], "a reply")
vim.cmd("Rb resolve 1")
vim.wait(10000, function()
  return #shown() == 1
end)
check("#2 Ada: It holds c.", shown()[1], "a resolved comment is hidden")
local pulled
require("review-base").pull(function(p)
  pulled = p
end)
vim.wait(10000, function()
  return pulled ~= nil
end)
check(pulled and pulled.prompt or "nothing", vim.fn.getreg('"'), ":Rb pull copies the prompt")
check(true, vim.fn.getreg('"'):find("you may resolve it with a short reason", 1, true) ~= nil, "the prompt says when to resolve")
-- An agent's self-review comment waits for :Rb accept or :Rb dismiss.
vim.fn.system({ vim.env.RB or "rb", "comment", "src/c.txt:1", "--self-review", "--as", "Claude Code", "Is c needed?" })
rb.refresh()
vim.wait(10000, function()
  return #shown() == 2
end)
check("#3 Claude Code (self-review, waiting for you, :Rb accept or :Rb dismiss): Is c needed?", shown()[2], "a self-review comment")
vim.cmd("Rb accept 3")
vim.wait(10000, function()
  return shown()[2] == "#3 Claude Code (self-review, accepted): Is c needed?"
end)
check("#3 Claude Code (self-review, accepted): Is c needed?", shown()[2], ":Rb accept")
vim.cmd("Rb dismiss 3")
vim.wait(10000, function()
  return #shown() == 1
end)
check(1, #shown(), ":Rb dismiss folds it away")
print("ok")
os.exit(0)

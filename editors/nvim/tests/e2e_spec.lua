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
print("ok")
os.exit(0)

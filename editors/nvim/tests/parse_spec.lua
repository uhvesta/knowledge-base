-- nvim --headless -u NONE -l editors/nvim/tests/parse_spec.lua
vim.opt.rtp:prepend(vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h"))
local rb = require("review-base")

local failures = 0
local function eq(want, got, what)
  if not vim.deep_equal(want, got) then
    failures = failures + 1
    io.stderr:write(("FAIL %s: want %s, got %s\n"):format(what, vim.inspect(want), vim.inspect(got)))
  end
end

local state = rb.parse({
  review = { name = "acme/widgets#7", path = "/r/pr-7", merge_base = "abc" },
  files = {
    { path = "src/a.rs", status = "modified" },
    { path = "src/b.rs", status = "added" },
    { path = "docs/gone.md", status = "deleted", ghost = true },
    { path = "top.txt", status = "added" },
  },
  seen = 0,
})
rb.state = state
eq("modified", rb.status("/r/pr-7/src/a.rs"), "a file")
eq("modified", rb.status("/r/pr-7/src"), "a folder with mixed changes reads as changed")
eq("deleted", rb.status("/r/pr-7/docs"), "a folder of deletions")
eq(nil, rb.status("/r/pr-7"), "the checkout itself is left alone")
eq(nil, rb.status("/r/pr-7/keep.txt"), "an unchanged file")
eq(true, rb.file("/r/pr-7/docs/gone.md").ghost, "a ghost")
eq(nil, rb.parse({ review = vim.NIL, files = {} }).review, "outside a review")

-- The highlights exist, and deleted files are struck through.
rb.setup({ interval = 0, rb = "rb-not-installed" })
eq(true, vim.api.nvim_get_hl(0, { name = "RbDeleted" }).strikethrough, "deleted is struck through")

if failures > 0 then
  os.exit(1)
end
print("ok")

-- review-base for Neovim: colours the files a review changed in the file
-- tree you already use, points gitsigns' gutter at the review's base, and
-- shows rb's comments under their lines.
--
-- The work is rb's: this asks `rb status --json` what changed and
-- `rb comments --json` what's been said, and shows it.

local M = {}

M.config = {
  -- The rb command.
  rb = "rb",
  -- Point gitsigns at the review's base, so the gutter shows the pull
  -- request's changes and not only yours.
  gitsigns = true,
  -- How often to look again, in milliseconds, besides on save and focus.
  interval = 5000,
  -- Show open comments under their lines.
  comments = true,
}

-- What `rb status --json` last said, for the folder Neovim is in.
-- `files` maps an absolute path to its change; `folders` maps a folder
-- holding changes to the strongest of them.
M.state = { review = nil, files = {}, folders = {}, root = nil }

local listeners = {}
local busy = false
local again = false
local waiting = {}
local timer = nil

local function set_highlights()
  local set = function(name, opts)
    opts.default = true
    vim.api.nvim_set_hl(0, name, opts)
  end
  set("RbModified", { fg = "#e2c08d" })
  set("RbAdded", { fg = "#81b88b" })
  set("RbDeleted", { fg = "#e06c75", strikethrough = true })
  set("RbRenamed", { link = "RbModified" })
  set("RbCommentAuthor", { link = "Title" })
  set("RbComment", { link = "Comment" })
  set("RbCommentNew", { link = "DiagnosticInfo" })
end

M.highlight = {
  modified = "RbModified",
  added = "RbAdded",
  deleted = "RbDeleted",
  renamed = "RbRenamed",
}

M.letter = { modified = "M", added = "A", deleted = "D", renamed = "R" }

-- A folder holding more than one kind of change reads as changed.
local function strongest(a, b)
  if a == nil then
    return b
  end
  if a ~= b then
    return "modified"
  end
  return a
end

local function normalize(path)
  return vim.fs.normalize(path)
end

--- Turns `rb status --json` into lookups by absolute path.
--- @param status table the decoded JSON
--- @return table
function M.parse(status)
  local files, folders = {}, {}
  local review = status and status.review
  if review == vim.NIL then
    review = nil
  end
  if review then
    local root = normalize(review.path)
    for _, file in ipairs(status.files or {}) do
      local path = normalize(root .. "/" .. file.path)
      files[path] = file
      local dir = vim.fs.dirname(path)
      while dir and #dir >= #root and dir ~= root do
        folders[dir] = strongest(folders[dir], file.status)
        local up = vim.fs.dirname(dir)
        if up == dir then
          break
        end
        dir = up
      end
    end
  end
  return { review = review, files = files, folders = folders, root = review and normalize(review.path) }
end

--- The change at a path, or nil.
--- @return table|nil { path, status, from?, ghost? }
function M.file(path)
  return M.state.files[normalize(path)]
end

--- The status a path shows: its own, or for a folder the strongest of what
--- changed inside it.
--- @return string|nil "modified" | "added" | "deleted" | "renamed"
function M.status(path)
  path = normalize(path)
  local file = M.state.files[path]
  if file then
    return file.status
  end
  return M.state.folders[path]
end

--- Calls `fn(state)` after each refresh, for a tree to redraw.
function M.on_change(fn)
  table.insert(listeners, fn)
end

local function changed(new)
  local before = vim.json.encode({ M.state.review and M.state.review.merge_base or "", vim.tbl_keys(M.state.files) })
  local after = vim.json.encode({ new.review and new.review.merge_base or "", vim.tbl_keys(new.files) })
  return before ~= after or vim.json.encode(M.state.files) ~= vim.json.encode(new.files)
end

local function apply(new)
  local base_moved = (M.state.review and M.state.review.merge_base) ~= (new.review and new.review.merge_base)
  local differs = changed(new)
  M.state = new
  if M.config.gitsigns and base_moved then
    local ok, gitsigns = pcall(require, "gitsigns")
    if ok then
      if new.review and new.review.merge_base then
        pcall(gitsigns.change_base, new.review.merge_base, true)
      else
        pcall(gitsigns.reset_base, true)
      end
    end
  end
  if differs then
    for _, fn in ipairs(listeners) do
      pcall(fn, M.state)
    end
  end
end

local uv = vim.uv or vim.loop

-- The review's comments, as `rb comments --all --json` gives them.
M.comments = {}
local said = nil
local ns = vim.api.nvim_create_namespace("review-base-comments")

--- Draws the open comments on a buffer's lines, under each line.
function M.draw(buf)
  if not vim.api.nvim_buf_is_valid(buf) then
    return
  end
  vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  local root = M.state.root
  local name = vim.api.nvim_buf_get_name(buf)
  if not M.config.comments or not root or name == "" then
    return
  end
  name = normalize(name)
  local count = vim.api.nvim_buf_line_count(buf)
  for _, c in ipairs(M.comments) do
    -- A resolved comment stays on its line, marked, with how to open it again.
    if c.side ~= "base" and normalize(root .. "/" .. c.path) == name then
      local lines = {}
      local function add(lead, body)
        for i, text in ipairs(vim.split(body, "\n", { plain = true })) do
          local first = i == 1
          table.insert(lines, {
            { first and ("  " .. lead .. " ") or string.rep(" ", vim.fn.strdisplaywidth(lead) + 3), "RbCommentAuthor" },
            { text, "RbComment" },
          })
        end
      end
      local notes = {}
      local waiting = c.suggested == true and c.verdict == nil
      if c.suggested == true then
        table.insert(notes, "self-review, " .. (c.verdict or "waiting for you, :Rb accept or :Rb dismiss"))
      end
      -- Someone else answered since you last did: new until you answer or ack it.
      if c.new == true and not waiting then
        table.insert(notes, ("new, :Rb ack %d"):format(c.id))
      end
      if c.resolved == true then
        table.insert(notes, ("resolved, :Rb reopen %d"):format(c.id))
      end
      local lead = ("#%d %s:"):format(c.id, c.author)
      if #notes > 0 then
        lead = ("#%d %s (%s):"):format(c.id, c.author, table.concat(notes, ", "))
      end
      add(lead, c.body)
      for _, r in ipairs(c.replies or {}) do
        add("  " .. r.author .. ":", r.body)
      end
      if c.outdated == true then
        table.insert(lines, { { "  (its line has changed)", "RbComment" } })
      end
      pcall(vim.api.nvim_buf_set_extmark, buf, ns, math.max(0, math.min(c.line, count) - 1), 0, {
        virt_lines = lines,
        sign_text = c.new == true and "●" or "◆",
        sign_hl_group = c.new == true and "RbCommentNew" or "RbCommentAuthor",
      })
    end
  end
end

local function draw_all()
  for _, buf in ipairs(vim.api.nvim_list_bufs()) do
    if vim.api.nvim_buf_is_loaded(buf) then
      M.draw(buf)
    end
  end
end

-- vim.system on Neovim 0.10 and later, jobstart before it.
local function spawn(cmd, cwd, done)
  if vim.system then
    return vim.system(cmd, { cwd = cwd, text = true }, done)
  end
  local stdout, stderr = {}, {}
  local job = vim.fn.jobstart(cmd, {
    cwd = cwd,
    stdout_buffered = true,
    stderr_buffered = true,
    on_stdout = function(_, data)
      stdout = data
    end,
    on_stderr = function(_, data)
      stderr = data
    end,
    on_exit = function(_, code)
      done({ code = code, stdout = table.concat(stdout, "\n"), stderr = table.concat(stderr, "\n") })
    end,
  })
  if job <= 0 then
    error("couldn't run " .. cmd[1])
  end
end

local function rb(args, cwd, done)
  local cmd = { M.config.rb }
  vim.list_extend(cmd, args)
  local ok, err = pcall(spawn, cmd, cwd, function(out)
    vim.schedule(function()
      done(out)
    end)
  end)
  if not ok then
    vim.schedule(function()
      done({ code = 127, stdout = "", stderr = tostring(err) })
    end)
  end
end

--- Asks rb again what changed, for the current folder.
function M.refresh(callback)
  if callback then
    table.insert(waiting, callback)
  end
  if busy then
    again = true
    return
  end
  busy = true
  rb({ "status", "--json" }, vim.fn.getcwd(), function(out)
    busy = false
    if out.code == 0 then
      local ok, status = pcall(vim.json.decode, out.stdout)
      if ok then
        apply(M.parse(status))
      end
    end
    M.refresh_comments()
    -- Something changed while rb was answering: ask once more before
    -- telling anyone, so they see the newest.
    if again then
      again = false
      return M.refresh()
    end
    local calls = waiting
    waiting = {}
    for _, fn in ipairs(calls) do
      fn(M.state)
    end
  end)
end

--- Asks rb again for the review's comments, and redraws them.
function M.refresh_comments(callback)
  local root = M.state.root
  if not root then
    M.comments, said = {}, nil
    draw_all()
    return callback and callback(M.comments)
  end
  rb({ "comments", "--all", "--json" }, root, function(out)
    local text = out.code == 0 and out.stdout or ""
    if text ~= said then
      said = text
      local ok, value = pcall(vim.json.decode, text)
      M.comments = ok and value.comments or {}
      draw_all()
    end
    if callback then
      callback(M.comments)
    end
  end)
end

local function notify(text, level)
  vim.notify(text, level or vim.log.levels.INFO, { title = "review-base" })
end

local function run(args, then_)
  rb(args, vim.fn.getcwd(), function(out)
    if out.code ~= 0 then
      notify(vim.trim(out.stderr ~= "" and out.stderr or out.stdout), vim.log.levels.ERROR)
      return
    end
    if then_ then
      then_(out.stdout)
    end
    M.refresh()
  end)
end

--- Copies the open comments as one prompt for an agent, as `rb pull`
--- prints them, to the clipboard and the unnamed register.
function M.pull(callback)
  run({ "pull", "--json" }, function(stdout)
    local ok, pulled = pcall(vim.json.decode, stdout)
    if not ok then
      return notify("rb pull didn't answer: " .. vim.trim(stdout), vim.log.levels.ERROR)
    end
    local count = #pulled.comments
    if count == 0 then
      notify(pulled.review .. " has no open comments.")
    else
      vim.fn.setreg('"', pulled.prompt)
      local where = "the \" register"
      if vim.fn.has("clipboard") == 1 and pcall(vim.fn.setreg, "+", pulled.prompt) then
        where = "the clipboard"
      end
      notify(("Copied %d comment%s as a prompt to %s. Paste it into your agent."):format(
        count,
        count == 1 and "" or "s",
        where
      ))
    end
    if callback then
      callback(pulled)
    end
  end)
end

--- Fills the quickfix list with what's left to review.
function M.quickfix()
  M.refresh(function(state)
    local items = {}
    for path, file in pairs(state.files) do
      local text = M.letter[file.status] or "?"
      if file.from then
        text = text .. " from " .. file.from
      end
      table.insert(items, { filename = path, lnum = 1, text = text })
    end
    table.sort(items, function(a, b)
      return a.filename < b.filename
    end)
    local title = state.review and (state.review.name .. (state.review.title and (": " .. state.review.title) or ""))
      or "Not in a review"
    vim.fn.setqflist({}, " ", { title = title, items = items })
    vim.cmd("copen")
  end)
end

--- Opens the base of the current file beside it, as a diff.
function M.diff()
  local path = vim.api.nvim_buf_get_name(0)
  if path == "" then
    return notify("This buffer isn't a file.", vim.log.levels.WARN)
  end
  rb({ "base", path }, vim.fs.dirname(path), function(out)
    if out.code ~= 0 then
      return notify(vim.trim(out.stderr), vim.log.levels.WARN)
    end
    local ft = vim.bo.filetype
    vim.cmd("diffthis")
    vim.cmd("leftabove vnew")
    local buf = vim.api.nvim_get_current_buf()
    vim.api.nvim_buf_set_lines(buf, 0, -1, false, vim.split(out.stdout:gsub("\n$", ""), "\n", { plain = true }))
    vim.bo[buf].buftype = "nofile"
    vim.bo[buf].bufhidden = "wipe"
    vim.bo[buf].modifiable = false
    vim.bo[buf].filetype = ft
    pcall(vim.api.nvim_buf_set_name, buf, "rb-base://" .. path)
    vim.cmd("diffthis")
    vim.cmd("wincmd p")
  end)
end

--- Lists the reviews and moves this tab into the one picked.
function M.pick()
  rb({ "ls", "--json" }, vim.fn.getcwd(), function(out)
    if out.code ~= 0 then
      return notify(vim.trim(out.stderr), vim.log.levels.ERROR)
    end
    local reviews = vim.json.decode(out.stdout).reviews or {}
    if #reviews == 0 then
      return notify("No reviews. :Rb pr 12 checks pull request 12 out.")
    end
    vim.ui.select(reviews, {
      prompt = "Review",
      format_item = function(r)
        local title = (r.title ~= vim.NIL and r.title) and ("  " .. r.title) or ""
        local open = (r.open ~= vim.NIL and r.open) and ("  (" .. r.open .. " to review)") or ""
        return r.name .. title .. open
      end,
    }, function(review)
      if review then
        M.open(review.path)
      end
    end)
  end)
end

function M.open(path)
  vim.cmd("tcd " .. vim.fn.fnameescape(path))
  M.refresh()
  pcall(function()
    require("nvim-tree.api").tree.change_root(path)
  end)
end

local function arg_paths(args)
  local paths = {}
  for _, a in ipairs(args) do
    table.insert(paths, vim.fn.fnamemodify(vim.fn.expand(a), ":p"))
  end
  return paths
end

--- `:Rb {pr|local|status|clear|undo|diff|ls|rm|refresh|ack} ...`
function M.command(opts)
  local args = vim.deepcopy(opts.fargs)
  local sub = table.remove(args, 1) or "status"
  if sub == "pr" then
    if #args == 0 then
      return notify("Which pull request? :Rb pr 12", vim.log.levels.WARN)
    end
    notify("Checking out " .. args[1] .. "…")
    run(vim.list_extend({ "pr" }, args), function(stdout)
      M.open(vim.trim(stdout))
    end)
  elseif sub == "local" then
    local cmd = { "local" }
    if args[1] then
      vim.list_extend(cmd, { "--base", args[1] })
    end
    run(cmd, function(stdout)
      notify(vim.trim(stdout))
    end)
  elseif sub == "status" then
    M.quickfix()
  elseif sub == "clear" or sub == "undo" then
    local cmd = { "clear" }
    if sub == "undo" then
      table.insert(cmd, "--undo")
    end
    if opts.bang and #args == 0 then
      -- Every file.
    elseif #args > 0 then
      vim.list_extend(cmd, arg_paths(args))
    else
      local name = vim.api.nvim_buf_get_name(0)
      local tree = M.tree_node_path()
      table.insert(cmd, tree or name)
    end
    run(cmd)
  elseif sub == "diff" then
    M.diff()
  elseif sub == "ls" then
    M.pick()
  elseif sub == "rm" then
    run(vim.list_extend({ "rm" }, args), function(stdout)
      notify(vim.trim(stdout))
    end)
  elseif sub == "refresh" then
    M.refresh()
  elseif sub == "comment" then
    local path = vim.api.nvim_buf_get_name(0)
    if path == "" or #args == 0 then
      return notify("On a file's line, or lines in visual mode: :Rb comment what to say", vim.log.levels.WARN)
    end
    local at = path .. ":" .. vim.api.nvim_win_get_cursor(0)[1]
    if opts.range and opts.range > 0 and opts.line2 > opts.line1 then
      at = path .. ":" .. opts.line1 .. "-" .. opts.line2
    end
    run({ "comment", at, "--", table.concat(args, " ") })
  elseif sub == "reply" then
    if #args < 2 then
      return notify("Which comment? :Rb reply 3 what to say", vim.log.levels.WARN)
    end
    local id = table.remove(args, 1)
    run({ "reply", id, "--", table.concat(args, " ") })
  elseif sub == "resolve" or sub == "reopen" then
    if #args == 0 then
      return notify("Which comment? :Rb " .. sub .. " 3", vim.log.levels.WARN)
    end
    -- The reviewer resolving their own thread needn't say why; agents do.
    local cmd = { "resolve", "--reviewer" }
    if sub == "reopen" then
      table.insert(cmd, "--undo")
    end
    run(vim.list_extend(cmd, args))
  elseif sub == "ack" then
    if #args == 0 then
      return notify("Which comment? :Rb ack 3", vim.log.levels.WARN)
    end
    run(vim.list_extend({ "ack" }, args))
  elseif sub == "accept" or sub == "dismiss" then
    if #args == 0 then
      return notify("Which comment? :Rb " .. sub .. " 3", vim.log.levels.WARN)
    end
    run(vim.list_extend({ sub }, args))
  elseif sub == "self-review" then
    run({ "review", "--self" }, function(stdout)
      vim.fn.setreg('"', stdout)
      local where = "the \" register"
      if vim.fn.has("clipboard") == 1 and pcall(vim.fn.setreg, "+", stdout) then
        where = "the clipboard"
      end
      notify("Copied the self-review prompt to " .. where .. ". Paste it into your agent.")
    end)
  elseif sub == "pull" then
    M.pull()
  elseif sub == "comments" then
    M.refresh_comments(function(comments)
      local items = {}
      for _, c in ipairs(comments) do
        if c.resolved ~= true then
          local text = ("#%d %s%s: %s"):format(c.id, c.author, c.new == true and " (new)" or "", (c.body:gsub("\n.*", " …")))
          if c.side == "base" then
            text = text .. " (on the base)"
          end
          table.insert(items, { filename = M.state.root .. "/" .. c.path, lnum = c.line, text = text })
        end
      end
      vim.fn.setqflist({}, " ", { title = "Comments", items = items })
      vim.cmd("copen")
    end)
  else
    notify(
      "Rb doesn't know " .. sub .. ". Try pr, local, status, clear, undo, diff, ls, rm, comment, comments, reply, ack, resolve, accept, dismiss, self-review, pull.",
      vim.log.levels.WARN
    )
  end
end

--- The path under the cursor in nvim-tree or neo-tree, so `:Rb clear`
--- there clears that file or folder.
function M.tree_node_path()
  local ft = vim.bo.filetype
  if ft == "NvimTree" then
    local ok, node = pcall(function()
      return require("nvim-tree.api").tree.get_node_under_cursor()
    end)
    return ok and node and node.absolute_path or nil
  elseif ft == "neo-tree" then
    local ok, path = pcall(function()
      local state = require("neo-tree.sources.manager").get_state("filesystem")
      return state.tree:get_node():get_id()
    end)
    return ok and path or nil
  end
  return nil
end

function M.setup(opts)
  M.started = true
  M.config = vim.tbl_deep_extend("force", M.config, opts or {})
  set_highlights()
  local group = vim.api.nvim_create_augroup("review-base", { clear = true })
  vim.api.nvim_create_autocmd("ColorScheme", { group = group, callback = set_highlights })
  vim.api.nvim_create_autocmd("BufWinEnter", {
    group = group,
    callback = function(ev)
      M.draw(ev.buf)
    end,
  })
  vim.api.nvim_create_autocmd({ "VimEnter", "DirChanged", "FocusGained", "BufWritePost" }, {
    group = group,
    callback = function()
      M.refresh()
    end,
  })
  if timer then
    timer:stop()
  end
  if M.config.interval and M.config.interval > 0 then
    timer = uv.new_timer()
    timer:start(M.config.interval, M.config.interval, function()
      vim.schedule(function()
        M.refresh()
      end)
    end)
  end
  -- Redraw whichever trees are installed.
  M.on_change(function()
    pcall(function()
      require("nvim-tree.api").tree.reload()
    end)
    pcall(function()
      require("neo-tree.sources.manager").refresh("filesystem")
    end)
  end)
  M.refresh()
end

return M

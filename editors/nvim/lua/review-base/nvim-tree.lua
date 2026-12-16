-- A decorator for nvim-tree: changed files yellow, new green, deleted red
-- and struck through, with a letter after the name. Add it to nvim-tree's
-- decorators:
--
--   require("nvim-tree").setup({
--     renderer = { decorators = { "Git", "Open", "Hidden", "Modified", "Bookmark",
--       "Diagnostics", "Copied", require("review-base.nvim-tree"), "Cut" } },
--   })

local rb = require("review-base")
local api = require("nvim-tree.api")
local Base = api.Decorator or (api.decorator and api.decorator.UserDecorator)

local Decorator = Base:extend()

function Decorator:new()
  self.enabled = true
  self.highlight_range = "name"
  self.icon_placement = "after"
end

function Decorator:highlight_group(node)
  local status = rb.status(node.absolute_path)
  return status and rb.highlight[status] or nil
end

function Decorator:icons(node)
  local file = rb.file(node.absolute_path)
  if not file then
    return nil
  end
  return { { str = rb.letter[file.status], hl = { rb.highlight[file.status] } } }
end

return Decorator

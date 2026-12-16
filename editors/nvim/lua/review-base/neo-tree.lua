-- Colours for neo-tree. Wrap its name component with this one:
--
--   require("neo-tree").setup({
--     filesystem = { components = { name = require("review-base.neo-tree").name } },
--   })

local rb = require("review-base")

local M = {}

function M.name(config, node, state)
  local common = require("neo-tree.sources.common.components")
  local shown = common.name(config, node, state)
  local status = node.path and rb.status(node.path)
  if status and type(shown) == "table" then
    shown.highlight = rb.highlight[status]
    local file = rb.file(node.path)
    if file then
      shown.text = shown.text .. " " .. rb.letter[file.status]
    end
  end
  return shown
end

return M

-- Scaffolding for custom writers: a callable `Writer` table that looks up a
-- render function for every element and handles metadata and templates.
local pandoc = ...
local layout = pandoc.layout

--- Turns the result of a render function into a Doc.
local function to_doc(value, what, tag)
  local kind = pandoc.utils.type(value)
  if kind == 'Doc' then return value end
  if kind == 'string' or kind == 'number' then return layout.literal(tostring(value)) end
  if type(value) == 'table' then
    local docs = {}
    for i = 1, #value do docs[i] = to_doc(value[i], what, tag) end
    return layout.concat(docs)
  end
  error(('Doc expected, got %s\n\twhile rendering %s `%s`'):format(kind, what, tag), 0)
end

local Writer = {}
-- Options of the running conversion, for renderers called without options.
local current

local function dispatcher(what, coerce)
  local fallback = {}
  local function render(renderers, element, opts)
    element = coerce(element)
    local tag = element.tag
    local renderer = renderers[tag]
    if renderer == nil then
      error(("No render function for %s value '%s';\ndefine a function `Writer.%s.%s` that returns a string or Doc.")
        :format(what, tag, what, tag), 0)
    end
    local mt = getmetatable(renderer)
    if type(renderer) == 'function' or type(mt) == 'table' and mt.__call then
      renderer = renderer(element, opts or current)
    end
    return to_doc(renderer, what, tag)
  end
  return setmetatable({}, {__index = fallback, __call = render})
end

Writer.Block = dispatcher('Block', function(b) return pandoc.Blocks(b)[1] end)
Writer.Inline = dispatcher('Inline', function(i) return pandoc.Inlines{i}[1] end)

function Writer.Blocks(blocks, sep)
  local docs = {}
  for i, b in ipairs(blocks) do docs[i] = Writer.Block(b) end
  return layout.concat(docs, sep or layout.blankline)
end

function Writer.Inlines(inlines)
  local docs = {}
  for i, x in ipairs(inlines) do docs[i] = Writer.Inline(x) end
  return layout.concat(docs)
end

function Writer.Pandoc(doc, opts)
  current = opts or current
  return Writer.Blocks(doc.blocks, layout.blankline)
end

setmetatable(Writer, {
  __index = function(_, key)
    for what, list in pairs{Block = pandoc.Block.constructor, Inline = pandoc.Inline.constructor} do
      if list[key] then
        error(("No render function for %s value '%s';\ndefine a function `Writer.%s.%s` that returns a string or Doc.")
          :format(what, key, what, key), 0)
      end
    end
  end,
  __call = function(_, doc, opts)
    current = opts
    local body = Writer.Pandoc(doc, opts)
    local width = opts.wrap_text == 'wrap-auto' and opts.columns or nil
    if not opts.template then return body:render(width) end
    local context = opts.variables
      .. pandoc.template.meta_to_context(doc.meta, Writer.Blocks, Writer.Inlines)
    context.body = body
    return pandoc.template.apply(opts.template, context):render(width)
  end,
})
return Writer

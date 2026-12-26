-- Parhelion's keys on macOS, for Hammerspoon (https://www.hammerspoon.org).
-- `make keys` in the Parhelion repo sets it up. By hand: load it from ~/.hammerspoon/init.lua
-- and reload Hammerspoon.
--   dofile("/path/to/parhelion/contrib/hammerspoon/init.lua")
--
-- While Parhelion has focus, the top row sends F1-F12 instead of its media and system actions,
-- and the Cmd keys below go to Parhelion instead of the terminal. Everywhere else, and in every
-- other app, nothing changes.
--
-- To change the keys, don't edit this file: put yours in ~/.config/parhelion/hammerspoon.lua.
-- contrib/hammerspoon/keys.example.lua shows how.
--
-- How it knows that Parhelion has focus:
--   * In a terminal without Zellij, Parhelion keeps a file in ~/.cache/helix-ide/focus/ while its
--     window has focus, named after the terminal app and its own process. Keys go to it through a
--     socket in ~/.cache/helix-ide/keys/.
--   * In Zellij, the window's title contains the session's name, and `zellij action list-clients`
--     says what runs in the focused pane. Keys are written into that pane.
--
-- If a key does nothing in Parhelion, set `fkeys.debug = true` in the Hammerspoon console and
-- press it: the console shows what macOS sent.

local HOME = os.getenv("HOME")
local CONFIG = (os.getenv("XDG_CONFIG_HOME") or HOME .. "/.config") .. "/parhelion/hammerspoon.lua"
local SHARED = (os.getenv("XDG_CACHE_HOME") or HOME .. "/.cache") .. "/helix-ide/"

-- The keys sent to Parhelion: what you press = what it gets. What it then does with a key is set
-- in Parhelion's own config.toml.
local KEYS = {
  ["cmd k"] = "cmd k", -- commit
  ["cmd shift k"] = "cmd shift k", -- push
  ["cmd t"] = "cmd t", -- pull
  ["cmd shift a"] = "cmd shift a", -- Find Action
  ["cmd /"] = "cmd /", -- comment line
  ["cmd shift t"] = "cmd shift t", -- new terminal
  ["cmd d"] = "cmd d", -- duplicate line; in the terminal, split to the right
  ["cmd alt l"] = "cmd alt l", -- reformat
  -- Taken from the terminal's tab switch while Parhelion has focus; Cmd+1-9 still switch tabs.
  ["cmd shift ]"] = "cmd shift ]", -- focus the next panel
  ["cmd shift ["] = "cmd shift [", -- focus the previous panel
  ["cmd s"] = "cmd s", -- save
  ["cmd w"] = "cmd w", -- close file; in the terminal, close it
  ["cmd f"] = "cmd f", -- find in file
  -- These take the terminal's font zoom while Parhelion has focus.
  ["cmd -"] = "cmd -", -- fold the block at the cursor
  ["cmd ="] = "cmd =", -- expand it
  ["cmd shift -"] = "cmd shift -", -- fold all
  ["cmd shift ="] = "cmd shift =", -- expand all
  ["alt shift up"] = "alt shift up", -- move line up
  ["alt shift down"] = "alt shift down", -- move line down
  ["cmd ["] = "cmd [", -- previous file, or terminal
  ["cmd ]"] = "cmd ]", -- next file, or terminal
  ["cmd shift d"] = "cmd shift d", -- in Parhelion's terminal: split downwards
}
-- Sent only while Parhelion has put up a flag file: as long as it runs, or while its terminal has
-- focus. Otherwise the terminal or Zellij keeps the key.
local FLAGS = {
  ["cmd ["] = "panel-focus",
  ["cmd ]"] = "panel-focus",
  ["cmd shift d"] = "terminal-focus",
}

-- Apps in which to look for Zellij. Without Zellij, Parhelion says itself which app it is in.
local TERMINALS = {
  ["com.mitchellh.ghostty"] = true,
  ["net.kovidgoyal.kitty"] = true,
  ["com.googlecode.iterm2"] = true,
  ["com.github.wez.wezterm"] = true,
  ["org.alacritty"] = true,
  ["com.apple.Terminal"] = true,
  ["dev.warp.Warp-Stable"] = true,
  ["dev.zellij.Zellij"] = true,
}

local types = hs.eventtap.event.types

-- Top-row keys that arrive as system-defined (media) events.
local SYSTEM_KEYS = {
  BRIGHTNESS_DOWN = "f1", BRIGHTNESS_UP = "f2",
  PREVIOUS = "f7", REWIND = "f7",
  PLAY = "f8",
  NEXT = "f9", FAST = "f9",
  MUTE = "f10", SOUND_DOWN = "f11", SOUND_UP = "f12",
}

-- Top-row keys that arrive as ordinary key codes on Apple Silicon Macs.
local KEYCODES = {
  [145] = "f1", -- Brightness down
  [144] = "f2", -- Brightness up
  [160] = "f3", -- Mission Control
  [131] = "f4", [177] = "f4", -- Launchpad / Spotlight
  [176] = "f5", -- Dictation
  [178] = "f6", -- Do Not Disturb
}

-- "shift cmd K" and "cmd shift k" are the same key.
local MODIFIERS = { "ctrl", "cmd", "alt", "shift" }
local function normalize(combo)
  local has, key = {}, nil
  for word in combo:lower():gmatch("%S+") do
    local part = (word == "option" or word == "opt") and "alt" or word
    if part == "ctrl" or part == "cmd" or part == "alt" or part == "shift" then
      has[part] = true
    elseif key then
      return nil
    else
      key = part
    end
  end
  if not key then return nil end
  local parts = {}
  for _, m in ipairs(MODIFIERS) do
    if has[m] then parts[#parts + 1] = m end
  end
  parts[#parts + 1] = key
  return table.concat(parts, " "), key, has
end

local SHIFTED = {
  ["["] = "{", ["]"] = "}", ["-"] = "_", ["="] = "+", ["/"] = "?", ["\\"] = "|",
  [";"] = ":", ["'"] = '"', [","] = "<", ["."] = ">", ["`"] = "~",
  ["1"] = "!", ["2"] = "@", ["3"] = "#", ["4"] = "$", ["5"] = "%",
  ["6"] = "^", ["7"] = "&", ["8"] = "*", ["9"] = "(", ["0"] = ")",
}
-- Keys without a character: how a terminal writes them, as a number and a final letter.
local NAMED = {
  up = { 1, "A" }, down = { 1, "B" }, right = { 1, "C" }, left = { 1, "D" },
  f1 = { 1, "P" }, f2 = { 1, "Q" }, f3 = { 13, "~" }, f4 = { 1, "S" },
  f5 = { 15, "~" }, f6 = { 17, "~" }, f7 = { 18, "~" }, f8 = { 19, "~" },
  f9 = { 20, "~" }, f10 = { 21, "~" }, f11 = { 23, "~" }, f12 = { 24, "~" },
}

-- What to send for a key: `pane` is a kitty-protocol escape (ESC [ codepoint ; modifiers u), for
-- Zellij; `name` is the key as Parhelion's config writes it, for the socket.
local function encode(combo)
  local _, key, has = normalize(combo)
  if not key then return nil end
  local mods = 1 + (has.shift and 1 or 0) + (has.alt and 2 or 0) + (has.ctrl and 4 or 0) + (has.cmd and 8 or 0)
  local prefix = (has.cmd and "Cmd-" or "") .. (has.ctrl and "C-" or "") .. (has.alt and "A-" or "")
  local named = NAMED[key]
  if named then
    return {
      pane = "\27[" .. named[1] .. ";" .. mods .. named[2],
      name = prefix .. (has.shift and "S-" or "") .. (key:match("^f%d+$") and key:upper() or key),
    }
  end
  if #key ~= 1 then return nil end
  -- With Shift, Parhelion goes by the character: Cmd+Shift+K is "Cmd-K".
  if has.shift then key = SHIFTED[key] or key:upper() end
  return {
    pane = "\27[" .. key:byte() .. ";" .. mods .. "u",
    name = prefix .. (key == "-" and "minus" or key),
  }
end

fkeys = { debug = false }

-- Your own keys, from CONFIG. A mistake in there shows in Hammerspoon's console and leaves the
-- defaults in place.
local topRow = true
local routes = {}
local function route(from, to, flag)
  local combo = normalize(from)
  if not combo then
    hs.printf("Parhelion: %q is not a key", tostring(from))
  elseif to == false then
    routes[combo] = nil
  else
    local sent = type(to) == "string" and encode(to)
    if sent then
      sent.flag = flag
      routes[combo] = sent
    else
      hs.printf("Parhelion: %s can't be sent as %s", from, tostring(to))
    end
  end
end
for from, to in pairs(KEYS) do route(from, to, FLAGS[from]) end
if hs.fs.attributes(CONFIG) then
  local ok, own = pcall(dofile, CONFIG)
  if ok and type(own) == "table" then
    if own.top_row == false then topRow = false end
    for _, id in ipairs(own.terminals or {}) do TERMINALS[id] = true end
    for from, to in pairs(own.keys or {}) do route(from, to) end
  else
    hs.printf("Parhelion: %s has a mistake, so the default keys apply: %s", CONFIG, tostring(own))
    hs.alert.show("Parhelion's own keys have a mistake: see the Hammerspoon console", 6)
  end
end

local function shellQuote(s)
  return "'" .. (s:gsub("'", "'\\''")) .. "'"
end

local ZELLIJ = nil
for _, path in ipairs({ HOME .. "/.local/bin/zellij", HOME .. "/.cargo/bin/zellij", "/opt/homebrew/bin/zellij", "/usr/local/bin/zellij" }) do
  if hs.fs.attributes(path) then
    ZELLIJ = shellQuote(path)
    break
  end
end

-- The session whose name appears in the window title. The longest match wins, so
-- a session named "dev" does not claim a window of "dev-2".
local function sessionOf(win)
  local title = win and win:title() or ""
  if title == "" then return "" end
  local out, ok = hs.execute(ZELLIJ .. " list-sessions -n -s")
  if not ok then return "" end
  local best = ""
  for name in out:gmatch("[^\n]+") do
    if #name > #best and title:find(name, 1, true) then best = name end
  end
  if fkeys.debug then hs.printf("window %q -> session %q", title, best) end
  return best
end

-- The Zellij session and focused pane ("terminal_7") when that pane runs ph or hx.
local function inZellij(app)
  if not ZELLIJ or not TERMINALS[app:bundleID() or ""] then return nil end
  local session = sessionOf(app:focusedWindow())
  if session == "" then return nil end
  local out, ok = hs.execute(ZELLIJ .. " -s " .. shellQuote(session) .. " action list-clients")
  if not ok then return nil end
  if fkeys.debug then hs.printf("list-clients:\n%s", out) end
  for line in out:gmatch("[^\n]+") do
    local pane, cmd = line:match("^%d+%s+(%S+)%s+(%S+)")
    if cmd and (cmd == "hx" or cmd == "ph" or cmd:match("/hx$") or cmd:match("/ph$")) then
      return { name = session .. "." .. pane, session = session, pane = pane }
    end
  end
  return nil
end

-- The Parhelion in this app that says its window has focus.
local function outsideZellij(app)
  local id = app:bundleID()
  if not id or not hs.fs.attributes(SHARED .. "focus") then return nil end
  for name in hs.fs.dir(SHARED .. "focus") do
    local pid = name:sub(1, #id + 1) == id .. "." and name:sub(#id + 2):match("^%d+$")
    if pid then
      -- A ph that crashed can't take its file away.
      local _, alive = hs.execute("kill -0 " .. pid)
      -- Apple's Terminal may not tell ph about focus, but its title names what runs in it.
      local win = id == "com.apple.Terminal" and app:focusedWindow()
      local here = not win or (" " .. (win:title() or "") .. " "):find("%Wph%W")
      if alive and here then return { name = name } end
    end
  end
  return nil
end

local function focusedParhelion()
  local app = hs.application.frontmostApplication()
  if not app then return nil end
  return outsideZellij(app) or inZellij(app)
end

local function parhelionFocused()
  return focusedParhelion() ~= nil
end

-- Keys remapped on key-down, so the matching key-up is remapped too.
local held = {}

local function send(fkey, down)
  hs.eventtap.event.newKeyEvent(fkey, down):post()
end

local function handle(id, fkey, down)
  if down then
    if held[id] or parhelionFocused() then
      held[id] = true
      send(fkey, true)
      return true
    end
    return false
  end
  if held[id] then
    held[id] = nil
    send(fkey, false)
    return true
  end
  return false
end

fkeys.tap = hs.eventtap.new({ types.systemDefined, types.keyDown, types.keyUp }, function(event)
  if event:getType() == types.systemDefined then
    local key = event:systemKey()
    if not key.key then return false end
    if fkeys.debug then hs.printf("system key %s down=%s", key.key, tostring(key.down)) end
    local fkey = SYSTEM_KEYS[key.key]
    if not fkey then return false end
    return handle("sys:" .. key.key, fkey, key.down)
  end
  local code = event:getKeyCode()
  local fkey = KEYCODES[code]
  if fkeys.debug then hs.printf("key code %d", code) end
  if not fkey then return false end
  return handle("code:" .. code, fkey, event:getType() == types.keyDown)
end)
if topRow then fkeys.tap:start() end

local function comboOf(event)
  local key = hs.keycodes.map[event:getKeyCode()]
  if not key then return nil end
  local f = event:getFlags()
  local parts = {}
  for _, m in ipairs(MODIFIERS) do
    if f[m] then parts[#parts + 1] = m end
  end
  parts[#parts + 1] = key
  return table.concat(parts, " ")
end

local function deliver(place, sent)
  if place.pane then
    local bytes = {}
    for i = 1, #sent.pane do bytes[#bytes + 1] = tostring(sent.pane:byte(i)) end
    hs.execute(ZELLIJ .. " -s " .. shellQuote(place.session) .. " action write -p " .. shellQuote(place.pane)
      .. " " .. table.concat(bytes, " "))
  else
    hs.execute("printf '%s\\n' " .. shellQuote(sent.name) .. " | /usr/bin/nc -w 1 -U "
      .. shellQuote(SHARED .. "keys/" .. place.name .. ".sock"))
  end
end

-- Key codes whose key-down was routed, so their key-up is swallowed too.
local routed = {}

cmdkeys = {}
cmdkeys.tap = hs.eventtap.new({ types.keyDown, types.keyUp }, function(event)
  local code = event:getKeyCode()
  if event:getType() == types.keyUp then
    if routed[code] then
      routed[code] = nil
      return true
    end
    return false
  end
  local combo = comboOf(event)
  local sent = combo and routes[combo]
  if not sent then return false end
  local place = focusedParhelion()
  if not place then return false end
  if sent.flag and not hs.fs.attributes(SHARED .. sent.flag .. "/" .. place.name) then return false end
  if fkeys.debug then hs.printf("%s -> %s as %s", combo, place.name, sent.name) end
  deliver(place, sent)
  routed[code] = true
  return true
end)
cmdkeys.tap:start()

-- macOS disables an event tap that is slow to answer. Turn it back on.
fkeys.watchdog = hs.timer.doEvery(5, function()
  if topRow and not fkeys.tap:isEnabled() then fkeys.tap:start() end
  if not cmdkeys.tap:isEnabled() then cmdkeys.tap:start() end
end)

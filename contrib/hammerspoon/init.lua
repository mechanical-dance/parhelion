-- Parhelion's keys on macOS, for Hammerspoon (https://www.hammerspoon.org) and Zellij.
-- To use it, load it from ~/.hammerspoon/init.lua and reload Hammerspoon:
--   dofile("/path/to/parhelion/contrib/hammerspoon/init.lua")
-- or, if you have no other Hammerspoon config, link ~/.hammerspoon/init.lua to it.
--
-- The top row sends F1-F12 only while Parhelion has focus: the front window is Zellij
-- and the focused pane of that window's session is running ph (or hx, its alias). Everywhere else the
-- keys keep their media and system actions.
--
-- A Zellij window's title contains its session name, and `zellij action
-- list-clients` reports the command running in each client's focused pane.
--
-- The same goes for the Cmd keys Parhelion binds: while it has focus they are written
-- into its pane as kitty-protocol escapes, which it reads as Cmd-<key>. Cmd+1-9
-- always stay with Zellij. Cmd+[ / Cmd+] go to Parhelion only while a flag file named
-- after the session and pane exists, which it keeps for as long as it runs.
--
-- If a key does nothing in Parhelion, set `fkeys.debug = true` in the Hammerspoon
-- console and press it: the console shows what macOS sent.

local ZELLIJ_BUNDLE = "dev.zellij.Zellij"
local HOME = os.getenv("HOME")
local ZELLIJ = HOME .. "/.local/bin/zellij"
if not hs.fs.attributes(ZELLIJ) then ZELLIJ = "/opt/homebrew/bin/zellij" end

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

fkeys = { debug = false }

local function shellQuote(s)
  return "'" .. (s:gsub("'", "'\\''")) .. "'"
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
local function focusedParhelion()
  local app = hs.application.frontmostApplication()
  if not app or app:bundleID() ~= ZELLIJ_BUNDLE then return nil end
  local session = sessionOf(app:focusedWindow())
  if session == "" then return nil end
  local out, ok = hs.execute(ZELLIJ .. " -s " .. shellQuote(session) .. " action list-clients")
  if not ok then return nil end
  if fkeys.debug then hs.printf("list-clients:\n%s", out) end
  for line in out:gmatch("[^\n]+") do
    local pane, cmd = line:match("^%d+%s+(%S+)%s+(%S+)")
    if cmd and (cmd == "hx" or cmd == "ph" or cmd:match("/hx$") or cmd:match("/ph$")) then return session, pane end
  end
  return nil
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
fkeys.tap:start()

-- Cmd keys routed to Parhelion: modifiers .. key name -> kitty escape
-- (ESC [ codepoint ; 1 + shift 1 + alt 2 + cmd 8 u). Shifted letters use the
-- capital's codepoint, which is how Parhelion matches "Cmd-K".
local ESC = "\27["
local CMD_KEYS = {
  ["cmd k"] = ESC .. "107;9u", -- commit
  ["cmd shift k"] = ESC .. "75;10u", -- push
  ["cmd t"] = ESC .. "116;9u", -- pull
  ["cmd shift a"] = ESC .. "65;10u", -- Find Action
  ["cmd /"] = ESC .. "47;9u", -- comment line
  ["cmd shift t"] = ESC .. "84;10u", -- new terminal
  ["cmd d"] = ESC .. "100;9u", -- duplicate line; in the terminal, split to the right
  ["cmd alt l"] = ESC .. "108;11u", -- reformat
  -- Taken from Zellij's tab switch while Parhelion has focus; Cmd+1-9 still switch tabs.
  ["cmd shift ]"] = ESC .. "125;10u", -- focus the next panel
  ["cmd shift ["] = ESC .. "123;10u", -- focus the previous panel
  ["cmd s"] = ESC .. "115;9u", -- save
  ["cmd w"] = ESC .. "119;9u", -- close file; in the terminal, close it
  ["cmd f"] = ESC .. "102;9u", -- find in file
  -- These take the terminal's font zoom while Parhelion has focus.
  ["cmd -"] = ESC .. "45;9u", -- fold the block at the cursor
  ["cmd ="] = ESC .. "61;9u", -- expand it
  ["cmd shift -"] = ESC .. "95;10u", -- fold all
  ["cmd shift ="] = ESC .. "43;10u", -- expand all
  ["alt shift up"] = ESC .. "1;4A", -- move line up
  ["alt shift down"] = ESC .. "1;4B", -- move line down
}
-- Only while ph's terminal has focus. Elsewhere it is Zellij's split.
local TERMINAL_KEYS = {
  ["cmd shift d"] = ESC .. "68;10u", -- split downwards
}
-- Only while the flag file exists: the previous and the next file, or terminal.
local PANEL_KEYS = {
  ["cmd ["] = ESC .. "91;9u",
  ["cmd ]"] = ESC .. "93;9u",
}

local function comboOf(event)
  local f = event:getFlags()
  if f.ctrl then return nil end
  local key = hs.keycodes.map[event:getKeyCode()]
  if not key then return nil end
  local parts = {}
  if f.cmd then parts[#parts + 1] = "cmd" end
  if f.alt then parts[#parts + 1] = "alt" end
  if f.shift then parts[#parts + 1] = "shift" end
  parts[#parts + 1] = key
  return table.concat(parts, " ")
end

-- Whether ph has put up a flag: "panel-focus" or "terminal-focus".
local function flagged(name, session, pane)
  local flag = HOME .. "/.cache/helix-ide/" .. name .. "/" .. session .. "." .. pane
  return hs.fs.attributes(flag) ~= nil
end

local function writeToPane(session, pane, text)
  local bytes = {}
  for i = 1, #text do bytes[#bytes + 1] = tostring(text:byte(i)) end
  hs.execute(ZELLIJ .. " -s " .. shellQuote(session) .. " action write -p " .. shellQuote(pane)
    .. " " .. table.concat(bytes, " "))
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
  if not combo then return false end
  local seq = CMD_KEYS[combo]
  local flag = nil
  if not seq then
    flag = PANEL_KEYS[combo] and "panel-focus" or "terminal-focus"
    seq = PANEL_KEYS[combo] or TERMINAL_KEYS[combo]
  end
  if not seq then return false end
  local session, pane = focusedParhelion()
  if not session then return false end
  if flag and not flagged(flag, session, pane) then return false end
  if fkeys.debug then hs.printf("%s -> %s %s", combo, session, pane) end
  writeToPane(session, pane, seq)
  routed[code] = true
  return true
end)
cmdkeys.tap:start()

-- macOS disables an event tap that is slow to answer. Turn it back on.
fkeys.watchdog = hs.timer.doEvery(5, function()
  if not fkeys.tap:isEnabled() then fkeys.tap:start() end
  if not cmdkeys.tap:isEnabled() then cmdkeys.tap:start() end
end)

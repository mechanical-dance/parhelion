-- Tests init.lua against a stand-in for Hammerspoon: lua contrib/hammerspoon/test.lua
local here = arg[0]:match("^(.*)/") or "."
local tmp = os.tmpname()
os.remove(tmp)

local world -- app, title, files, sessions, clients, alive
local ran, logged, taps

local codes = { k = 40, s = 1, t = 17, ["["] = 33, ["]"] = 30, d = 2, ["-"] = 27, up = 126, g = 5, ["1"] = 18, x = 7 }
local function start(new, config)
  world, ran, logged, taps = new, {}, {}, {}
  local map = {}
  for name, code in pairs(codes) do map[code] = name end
  hs = {
    printf = function(f, ...) logged[#logged + 1] = f:format(...) end,
    alert = { show = function() end },
    keycodes = { map = map },
    timer = { doEvery = function() end },
    application = { frontmostApplication = function()
      return {
        bundleID = function() return world.app end,
        focusedWindow = function() return { title = function() return world.title end } end,
      }
    end },
    fs = {
      attributes = function(path)
        if path:match("hammerspoon%.lua$") then return config and {} end
        if path:match("/focus$") then return {} end
        if path:match("zellij$") then return path:match("^/opt") and {} end
        return world.files[path:match("helix%-ide/(.*)")] and {}
      end,
      dir = function()
        local names = { ".", ".." }
        for f in pairs(world.files) do names[#names + 1] = f:match("^focus/(.*)") end
        local i = 0
        return function() i = i + 1; return names[i] end
      end,
    },
    execute = function(cmd)
      if cmd:find("list-sessions", 1, true) then return world.sessions or "", true end
      if cmd:find("list-clients", 1, true) then return world.clients or "", true end
      if cmd:find("^kill") then return "", world.alive ~= false end
      ran[#ran + 1] = cmd
      return "", true
    end,
    eventtap = {
      event = {
        types = { systemDefined = 14, keyDown = 10, keyUp = 11 },
        newKeyEvent = function(key, down) return { post = function() ran[#ran + 1] = key .. tostring(down) end } end,
      },
      new = function(_, fn)
        local tap = { fn = fn, start = function(self) self.on = true end, isEnabled = function() return true end }
        taps[#taps + 1] = tap
        return tap
      end,
    },
  }
  local real = dofile
  dofile = function(path) if path:match("hammerspoon%.lua$") then return load(config)() end return real(path) end
  real(here .. "/init.lua")
  dofile = real
end

local function press(combo, up)
  local flags, code = {}, nil
  for part in combo:gmatch("%S+") do if codes[part] then code = codes[part] else flags[part] = true end end
  return taps[2].fn({
    getType = function() return up and 11 or 10 end,
    getKeyCode = function() return code end,
    getFlags = function() return flags end,
  })
end
local function top(key)
  return taps[1].fn({ getType = function() return 14 end, systemKey = function() return { key = key, down = true } end })
end
local function is(got, want, what)
  if got ~= want then error(("%s: got %s, want %s"):format(what, tostring(got), tostring(want)), 2) end
end
local function sent(text) return ran[#ran] and ran[#ran]:find(text, 1, true) ~= nil end

local GHOSTTY = "com.mitchellh.ghostty"
local function direct(more)
  local w = { app = GHOSTTY, title = "x", files = { ["focus/" .. GHOSTTY .. ".42"] = true } }
  for k, v in pairs(more or {}) do w[k] = v end
  return w
end
local function zellij(more)
  local w = { app = GHOSTTY, title = "dev | ph", files = {}, sessions = "dev\nde", clients = "CLIENT_ID ZELLIJ_PANE_ID RUNNING_COMMAND\n1 terminal_7 /x/ph ." }
  for k, v in pairs(more or {}) do w[k] = v end
  return w
end

-- Without Zellij: through the socket, in any app that Parhelion names.
start(direct())
is(press("cmd k"), true, "Cmd+K is taken")
is(sent("'Cmd-k'") and sent("keys/" .. GHOSTTY .. ".42.sock"), true, "Cmd+K goes to the socket")
is(press("cmd k", true), true, "its key-up is taken too")
press("cmd shift k") is(sent("'Cmd-K'"), true, "Cmd+Shift+K")
press("cmd shift ]") is(sent("'Cmd-}'"), true, "Cmd+Shift+]")
press("cmd -") is(sent("'Cmd-minus'"), true, "Cmd+-")
press("alt shift up") is(sent("'A-S-up'"), true, "Alt+Shift+Up")
is(top("BRIGHTNESS_DOWN"), true, "the top row") is(ran[#ran], "f1true", "sends F1")
is(press("cmd ctrl k"), false, "another combination is left alone")
is(press("cmd ["), false, "Cmd+[ needs its flag")
world.files["panel-focus/" .. GHOSTTY .. ".42"] = true
is(press("cmd ["), true, "and has it")
is(press("cmd shift d"), false, "Cmd+Shift+D is the terminal's")
world.app = "com.apple.Safari"
is(press("cmd s"), false, "other apps are left alone") is(top("BRIGHTNESS_UP"), false, "with their top row")

start(direct({ alive = false })) is(press("cmd s"), false, "a ph that crashed gets nothing")
start(direct({ app = "com.apple.Terminal", title = "zsh", files = { ["focus/com.apple.Terminal.9"] = true } }))
is(press("cmd s"), false, "Terminal with something else in front")
world.title = "me — ph — 80×24" is(press("cmd s"), true, "Terminal with ph in front")

-- In Zellij: written into the pane.
start(zellij())
is(press("cmd k"), true, "Cmd+K in Zellij")
is(sent("-s 'dev' action write -p 'terminal_7' 27 91 49 48 55 59 57 117"), true, "as an escape")
press("cmd shift ]") is(sent("27 91 49 50 53 59 49 48 117"), true, "Cmd+Shift+] in Zellij")
press("alt shift up") is(sent("27 91 49 59 52 65"), true, "Alt+Shift+Up in Zellij")
world.clients = "1 terminal_7 zsh" is(press("cmd k"), false, "a shell keeps its keys")

-- Your own keys.
start(direct(), 'return { keys = { ["Alt ctrl g"] = "cmd k", ["cmd 1"] = "f1", ["cmd t"] = false, ["cmd x"] = "nope" }, top_row = false }')
is(press("ctrl alt g"), true, "an own key") is(sent("'Cmd-k'"), true, "sends what it says")
press("cmd 1") is(sent("'Cmd-F1'"), false, "Cmd+1 has no Cmd left") is(sent("'F1'"), true, "but is F1")
is(press("cmd t"), false, "a key given back")
is(press("cmd x"), false, "a mistake is not taken") is(#logged, 1, "but told")
is(taps[1].on, nil, "the top row can be left alone")
start(direct(), "return 3") is(press("cmd k"), true, "a broken file leaves the defaults") is(#logged, 1, "and is told")

print("all Hammerspoon tests pass")

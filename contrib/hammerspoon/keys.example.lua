-- Your own keys for Parhelion's Hammerspoon script. `make keys` puts a copy of this file at
-- ~/.config/parhelion/hammerspoon.lua. Reload Hammerspoon after changing it.
--
-- Parhelion's own keys are already set up, so this file only holds what you want different.
-- They apply only while Parhelion has focus.

return {
  -- What you press = what Parhelion gets. `false` gives a key back to your terminal.
  -- Modifiers: ctrl, cmd, alt, shift. Keys: a character, up, down, left, right, f1 to f12.
  keys = {
    -- ["cmd 1"] = "f1",            -- Files on Cmd+1
    -- ["ctrl alt g"] = "cmd k",    -- commit on Ctrl+Option+G
    -- ["cmd t"] = false,           -- keep Cmd+T for a new terminal tab
  },

  -- The top row sends F1-F12 in Parhelion. `false` keeps the media keys (then hold fn).
  top_row = true,

  -- Only for Zellij in a terminal the script doesn't know: its bundle ID, which
  -- `osascript -e 'id of app "Name"'` prints.
  terminals = {},
}

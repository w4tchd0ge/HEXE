-- HEXE's WezTerm settings (`hexe launch`). Option names checked against the
-- WezTerm documentation; one option per line so a correction is one line.
--
-- `--config-file` replaces WezTerm's own lookup, so the user's wezterm.lua
-- is loaded here first (unless --no-user-style), HEXE's settings go over it
-- and wezterm.local.lua next to HEXE's config.toml goes last.
local wezterm = require 'wezterm'

local user_config = __HEXE_USER_CONFIG__
local local_config = __HEXE_LOCAL_CONFIG__

local config = {}
if user_config then
  local ok, loaded = pcall(dofile, user_config)
  if ok and type(loaded) == 'table' then
    config = loaded
  end
end

config.disable_default_key_bindings = true
config.disable_default_mouse_bindings = true
config.mouse_bindings = {}
config.key_tables = {}
-- Required: WezTerm's default is false.
config.enable_kitty_keyboard = true
config.enable_tab_bar = false
config.send_composed_key_when_left_alt_is_pressed = false
config.send_composed_key_when_right_alt_is_pressed = false
config.audible_bell = 'Disabled'
config.window_close_confirmation = 'NeverPrompt'
-- Paste goes to HEXE as a bracketed paste. Both spellings of the key are
-- listed: WezTerm normalises them, the docs show either.
config.keys = {
  { key = 'V', mods = 'CTRL|SHIFT', action = wezterm.action.PasteFrom 'Clipboard' },
  { key = 'v', mods = 'CTRL|SHIFT', action = wezterm.action.PasteFrom 'Clipboard' },
}

-- `wezterm start` has no title option: the window title is HEXE.
wezterm.on('format-window-title', function()
  return 'HEXE'
end)

-- The user's overrides: a table copied over these settings, or a function
-- given the config to change.
if local_config then
  local ok, loaded = pcall(dofile, local_config)
  if ok and type(loaded) == 'table' then
    for k, v in pairs(loaded) do
      config[k] = v
    end
  elseif ok and type(loaded) == 'function' then
    pcall(loaded, config)
  end
end

return config

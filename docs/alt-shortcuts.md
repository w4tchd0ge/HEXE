# Alt shortcuts in hexe's default keymap

Generated 2026-11-08 from `crates/hexe-tui/assets/keymap.default.toml` (main) and the action titles in `crates/hexe-tui/src`. Input for the no-ALT remap (launch scope).

**68 Alt bindings** on 66 actions. **51 actions have Alt as their only default key** (marked **Alt only**): those lose their shortcut if Alt is removed and need a replacement. The others already have a non-Alt key, so their Alt binding is an alternate for terminals without the kitty keyboard protocol.

Contexts nest: `global` applies everywhere unless a more specific context binds the same key.

## `[global]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+.` | Next tool | `tab.next` | `Ctrl+.`, `Ctrl+PgDn` |  |
| `Alt+,` | Previous tool | `tab.prev` | `Ctrl+,`, `Ctrl+PgUp` |  |
| `Alt+1` | Go to tool 1 (tab bar position) | `tab.select.1` | — | **Alt only** · decided: unbound by default |
| `Alt+2` | Go to tool 2 (tab bar position) | `tab.select.2` | — | **Alt only** · decided: unbound by default |
| `Alt+3` | Go to tool 3 (tab bar position) | `tab.select.3` | — | **Alt only** · decided: unbound by default |
| `Alt+4` | Go to tool 4 (tab bar position) | `tab.select.4` | — | **Alt only** · decided: unbound by default |
| `Alt+5` | Go to tool 5 (tab bar position) | `tab.select.5` | — | **Alt only** · decided: unbound by default |
| `Alt+6` | Go to tool 6 (tab bar position) | `tab.select.6` | — | **Alt only** · decided: unbound by default |
| `Alt+7` | Go to tool 7 (tab bar position) | `tab.select.7` | — | **Alt only** · decided: unbound by default |
| `Alt+8` | Go to tool 8 (tab bar position) | `tab.select.8` | — | **Alt only** · decided: unbound by default |
| `Alt+9` | Go to tool 9 (tab bar position) | `tab.select.9` | — | **Alt only** · decided: unbound by default |
| `Alt+M` | Open context menu | `nav.context_menu` | `Shift+F10`, `Menu` |  |
| `Alt+Shift+R` | Go to Recast | `recast.switch_to` | `Ctrl+Shift+R` |  |
| `Alt+Shift+I` | Go to Proxy intercept | `proxy.show_intercept` | — | **Alt only** |
| `Alt+Shift+H` | Go to Proxy HTTP history | `proxy.show_history` | — | **Alt only** |
| `Alt+Shift+W` | Go to Proxy WebSockets history | `proxy.show_websockets` | — | **Alt only** |
| `Alt+I` | Send to Intruder (selection becomes a payload position) | `intruder.send_to` | `Ctrl+I` |  |
| `Alt+Shift+D` | Send to Transmuter | `transmuter.send_to` | — | **Alt only** |
| `Alt+C` | Copy new Collaborator payload | `oast.copy_payload` | — | **Alt only** |
| `Alt+Shift+C` | Go to Collaborator | `oast.show` | — | **Alt only** |
| `Alt+F` | Create finding from this | `findings.create_from` | — | **Alt only** |
| `Alt+Shift+F` | Go to Findings | `findings.show` | — | **Alt only** |
| `Alt+Shift+J` | Go to Tools | `jobs.show` | — | **Alt only** |
| `Alt+R` | Toggle Raw \| Render | `render.toggle` | — | **Alt only** |
| `Alt+N` | Next renderer (this response) | `render.cycle` | — | **Alt only** |

## `[proxy]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+K` | Fix Content-Length | `editor.fix_content_length` | — | **Alt only** |

## `[recast]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+Shift+.`, `Alt+→` | Next request in history | `recast.history_next` | `Ctrl+Shift+.` |  |
| `Alt+Shift+,`, `Alt+←` | Previous request in history | `recast.history_prev` | `Ctrl+Shift+,` |  |
| `Alt+.` | Next Recast tab | `recast.tab_next` | `Ctrl+.` |  |
| `Alt+,` | Previous Recast tab | `recast.tab_prev` | `Ctrl+,` |  |
| `Alt+W` | Close Recast tab | `recast.tab_close` | `Ctrl+W` |  |
| `Alt+Shift+T` | Reopen closed tab | `recast.tab_reopen` | — | **Alt only** |
| `Alt+K` | Fix Content-Length | `editor.fix_content_length` | — | **Alt only** |

## `[intruder]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+P` | Pause or resume attack | `intruder.pause` | — | **Alt only** |
| `Alt+K` | Cancel attack | `intruder.cancel` | — | **Alt only** |
| `Alt+A` | Add § (selection becomes a position) | `intruder.add_point` | — | **Alt only** |
| `Alt+X` | Clear § (remove every position) | `intruder.clear_points` | — | **Alt only** |
| `Alt+U` | Auto § (mark every parameter) | `intruder.auto_points` | — | **Alt only** |
| `Alt+W` | Close Intruder tab | `intruder.tab_close` | `Ctrl+W` |  |
| `Alt+.` | Next Intruder tab | `intruder.tab_next` | `Ctrl+.` |  |
| `Alt+,` | Previous Intruder tab | `intruder.tab_prev` | `Ctrl+,` |  |
| `Alt+→` | Next Intruder view | `intruder.view_next` | — | **Alt only** |
| `Alt+←` | Previous Intruder view | `intruder.view_prev` | — | **Alt only** |

## `[editor]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+↑` | Expand selection | `editor.expand_selection` | — | **Alt only** |
| `Alt+↓` | Shrink selection | `editor.shrink_selection` | — | **Alt only** |
| `Alt+Z` | Toggle line wrap | `editor.toggle_wrap` | — | **Alt only** |
| `Alt+L` | Toggle line numbers | `editor.toggle_line_numbers` | — | **Alt only** |
| `Alt+C` | Insert Collaborator payload | `oast.insert_payload` | — | **Alt only** |

## `[websockets]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+T` | Toggle WebSocket message hex view | `websockets.hex` | `B` |  |

## `[websocket_message]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+T` | Toggle WebSocket message hex view | `websockets.hex` | — | **Alt only** |

## `[collaborator]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+←` | Show interaction request | `oast.view_prev` | — | **Alt only** |
| `Alt+→` | Show interaction response | `oast.view_next` | — | **Alt only** |

## `[transmuter]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+D` | Decode as | `transmuter.decode_as` | — | **Alt only** |
| `Alt+E` | Encode as | `transmuter.encode_as` | — | **Alt only** |
| `Alt+H` | Hash with | `transmuter.hash` | — | **Alt only** |
| `Alt+S` | Smart decode | `transmuter.smart_decode` | — | **Alt only** |
| `Alt+T` | Switch text, hex and JWT view | `transmuter.view_cycle` | — | **Alt only** |

## `[comparer]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+W` | Compare words | `comparer.words` | — | **Alt only** |
| `Alt+B` | Compare bytes | `comparer.bytes` | — | **Alt only** |
| `Alt+→` | Next difference | `comparer.next_diff` | — | **Alt only** |
| `Alt+←` | Previous difference | `comparer.prev_diff` | — | **Alt only** |
| `Alt+T` | Switch text and hex view | `comparer.view_cycle` | — | **Alt only** |

## `[logger]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+P` | Pause or resume logging | `logger.pause_toggle` | `P` |  |

## `[findings]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+→` | Show evidence response | `findings.view_next` | — | **Alt only** |
| `Alt+←` | Show evidence request | `findings.view_prev` | — | **Alt only** |

## `[jobs]`

| Alt key(s) | Action | Action id | Other keys | |
|---|---|---|---|---|
| `Alt+Z` | Wrap job output | `jobs.toggle_wrap` | — | **Alt only** |


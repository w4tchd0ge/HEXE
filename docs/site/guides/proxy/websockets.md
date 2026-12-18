---
title: Read WebSocket messages
description: Read the WebSocket messages the proxy recorded, filter them and hold them to edit in flight.
sidebar:
  order: 80
---

You will read the messages of the WebSocket connections that went through the proxy, one row per message, and narrow them down to the ones you need.

![Traffic in the sockets view of the example project: the context line shows the filter field and the chips "both ways", "all types", "edited" and "hex" with "0 messages"; the empty list says "No WebSocket messages yet · Open a page that uses WebSockets through 127.0.0.1:8080", with hints for the menu and for HTTP history.](../../assets/shots/proxy-websockets.svg)

*The example project's demo shop opens no WebSocket, so its `sockets` view stays empty.*

## Before you start

- A browser that uses the proxy ([Point a browser at the proxy](/docs/guides/proxy/proxy-setup)) and a page you may test that opens a WebSocket.

## Steps

1. Browse the page. The proxy relays each WebSocket connection frame by frame, unchanged, and records every message. Compressed messages (`permessage-deflate`) are decoded for display only.
2. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>W</kbd> (or <kbd>Alt</kbd>+<kbd>V</kbd>, then `sockets`). The list has one row per message, oldest first, and follows the newest while shown. Columns: `#`, `Conn` (the Traffic number of the request that opened the connection), `Dir` (`→ server` or `← client`), `Type` (`text`, `binary`, `close`, `ping`, `pong`, `cont`, …), `Length` (decoded size), `UTC`, flags and `URL`. On a narrow terminal `UTC`, then `Conn`, then the flags are left out.
3. Read the flags: `E` edited in Held, `D` dropped in Held, `Z` sent compressed, `…` cut, `!` a protocol note.
4. Narrow the list:

   | Key | Chip | Filter |
   |---|---|---|
   | <kbd>t</kbd> | `both ways` | Direction: both ways, `→ server`, `← client`. |
   | <kbd>m</kbd> | `all types` | Type: all types, `data`, `control`. |
   | <kbd>e</kbd> | `edited` | Only messages edited or dropped in Held. |
   | <kbd>/</kbd> | | Text in the payload or URL (placeholder `payload or URL text`), case-insensitive. |
   | <kbd>x</kbd> | `clear` | Clears all filters. |
5. Press <kbd>Enter</kbd> or <kbd>v</kbd> (or double-click) on a row to read the message. The `Message` view shows the payload as text, with bytes that are not UTF-8 escaped; its title reads like `Message #5 → server · text · 25 B · edited`. An edited message also shows `edited · original N B` at the bottom.
6. Press <kbd>b</kbd> or <kbd>Alt</kbd>+<kbd>T</kbd> in the list (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>T</kbd> or <kbd>Alt</kbd>+<kbd>T</kbd> in the message view), or click `hex`, to show the message as hex. Binary messages start in hex.
7. To reuse a payload, select it in the message view and use the context menu, for example to copy it or send the selection to Transmuter.

To hold messages and edit them in flight:

8. Right-click in the list and choose **Intercept messages to the server** and/or **Intercept messages to the client** (palette: **Toggle intercepting WebSocket messages to the server** / **… to the client**). Both are off by default. A toast confirms, for example `WebSocket messages to servers: intercepted`.
9. Press <kbd>Ctrl</kbd>+<kbd>T</kbd> to turn intercept on. Messages now wait in Held, titled like `Intercept · WebSocket message to server 1 of 2`. Edit the text and press <kbd>Ctrl</kbd>+<kbd>F</kbd> to forward it (an edited message is sent as one frame) or <kbd>Ctrl</kbd>+<kbd>D</kbd> to drop it, as in [Hold and edit a request](/docs/guides/proxy/intercept).

## Result

You can follow each connection's conversation and find a message by direction, type or text. Only connections whose opening request is in scope are held. While either direction is armed, new in-scope connections are opened without compression, so their messages stay editable.

Limits: the list holds the newest 5000 matching messages (the title says `newest 5000` when there are older ones); a message over 256 KiB is shown cut, and one over 16 MiB is recorded cut. WebSockets work over HTTP/1.1 only; browsers fall back to it for WebSockets.

## Next

- [Hold and edit a request](/docs/guides/proxy/intercept)
- [Read the Traffic list](/docs/guides/proxy/traffic)

<!-- covers: ws.open, ws.table, ws.flags, ws.filter.*, ws.viewer, ws.hex, ws.row_limit, ws.intercept_toggles, proxy.websocket.relay, held.ws.to_server, held.ws.to_client, held.ws.edit -->

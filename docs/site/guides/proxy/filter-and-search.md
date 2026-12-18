---
title: Filter and search traffic
description: Narrow the Traffic list with text, status, type and scope filters, and search inside bodies.
sidebar:
  order: 40
---

You will cut the Traffic list down to the requests you care about, by text, by status class or by type, and find text that only appears in a body.

![Traffic filtered by the text "users": the context line reads "/ users", "clear" and "5 of 20", and the list shows only rows 7, 8, 9, 15 and 16, all under /api/v1/users.](../../assets/shots/proxy-filter.svg)

## Before you start

- Requests in Traffic: [Read the Traffic list](/docs/guides/proxy/traffic).

## Steps

1. In Traffic, press <kbd>/</kbd> (or <kbd>Space</kbd>, then <kbd>/</kbd>). The filter field opens on the context line with the placeholder `url, host or header text`.
2. Type the text. Case does not matter; it is matched as a plain substring of the URL, the host and the request and response headers. The list updates as you type. Press <kbd>Enter</kbd> to keep the filter, or <kbd>Esc</kbd> to go back to the filter you had before.
3. To look inside bodies too, press <kbd>Space</kbd>, then <kbd>;</kbd> (**Search bodies**). The filter text is then also searched in the raw request and response bodies, binary ones included. This reads every body, so it is slower. It needs filter text.
4. Turn on quick filters. Click a chip on the context line, or run its palette command. Several can be on at once; an active chip shows a `●`.

   | Chip | Palette command | Shows |
   |---|---|---|
   | `2xx` `3xx` `4xx` `5xx` | **Toggle history filter: 2xx responses** (and 3xx, 4xx, 5xx) | Responses of that status class. |
   | `static` | **Toggle history filter: hide static assets** | Hides images, fonts, CSS, scripts and media. Rows without a response stay. |
   | `scope` | **Toggle history filter: only in scope** | In-scope requests only. With no scope rule, every request is in scope. See [Define the scope](/docs/guides/proxy/scope). |
   | `params` | **Toggle history filter: only with parameters** | Requests with query or body parameters. |
   | `mime:<kind>` | **Cycle history MIME filter** | One kind of response. Each run moves on: `all`, `html`, `json`, `script`, `xml`, `css`, `text`, `image`, `binary`. |

   The `params` and `mime:` chips appear on the context line only while they are set; turn them on from the palette. On a narrow terminal some chips are left out; the palette still reaches them.

   ![Traffic with the 4xx chip on: "4 of 20" on the context line and only rows 8 (403), 9 (404), 13 (401) and 17 (404) listed.](../../assets/shots/proxy-chips.svg)

   *The `4xx` chip keeps the client errors.*
5. Press <kbd>x</kbd> (or click the chip `clear`) to clear every filter, the text included.

## Result

The list shows only the matching requests, and the context line counts them (`5 of 20`). Filters change what you see, not what is stored.

:::note
In the `proxy` view, words such as `host:example.com` or `status:404` are searched as plain text. Filter terms like these work in the `all` view: see [Read the Logger](/docs/guides/proxy/logger).
:::

## Next

- [Act on Traffic rows](/docs/guides/proxy/row-actions)
- [Read the Logger](/docs/guides/proxy/logger)

<!-- covers: traffic.filter.text, traffic.filter.bodies, traffic.filter.status, traffic.filter.hide_static, traffic.filter.params, traffic.filter.scope, traffic.filter.mime, traffic.filter.clear, traffic.filter.terms -->

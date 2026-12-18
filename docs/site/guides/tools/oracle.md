---
title: Catch out-of-band callbacks with Oracle
description: Connect Oracle to an interaction server, copy a payload host and read the DNS, HTTP and SMTP callbacks it receives.
sidebar:
  order: 30
---

You will connect Oracle, HEXE's out-of-band interaction client, to a server, copy a fresh payload host name, and read the DNS, HTTP and SMTP callbacks a target makes to it.

![The command palette filtered to "oracle": Copy new Oracle payload (Ctrl+Shift+Y, Alt+C), Go to Oracle (Ctrl+Shift+O), Poll Oracle now (F5 in Oracle), the payload, filter and detail actions with the keys they have in their views, and Start a new Oracle client and Show Oracle status without a key.](../../assets/shots/tools-oracle-palette.svg)

Oracle is off until you configure a server. While it is off, its view (Signals lens › `oracle`) shows one pane, **Oracle is off**, that explains how to turn it on, and no server sees anything. The example project keeps Oracle off: it never leaves your machine, so it refuses payloads with `Oracle is unavailable in the example project`.

## Before you start

- An interaction server that targets can reach and that you are allowed to use. Oracle works with two kinds:
  - A server that speaks the open-source out-of-band polling protocol that many security tools share (HEXE registers an RSA key with it and polls with AES-encrypted requests). Public servers of that kind exist; their operator sees every hit, so self-host one for sensitive work.
  - Your own `hexe-oracle` server. See [Run your own Oracle server](/docs/guides/tools/oracle-server).
- Your own project (not the example project).

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>e</kbd> and choose the **Oracle** section of Settings. It starts with the warning that whoever runs the server sees every hit on your payloads.
2. Set **Backend**. The choices are `none` (the default, Oracle off), the shared-protocol server (the middle choice), and `hexe-oracle` ("Your own hexe-oracle at the server URL").
3. Set **Server URL**, for example `https://oast.example.com`. It has no default. If the server asks for one, set **Token**; it is masked in Settings.
4. Optional: set **Poll interval** (seconds between polls, 1 to 3600, default 5; after a failure HEXE waits longer, up to 60 seconds). Turn on **Invalid certs** only for a self-hosted server with a self-signed certificate; HEXE then warns at startup. It also warns for plain `http://` to a server that is not on your machine.

   The same settings in `config.toml`, for your own server:

   ```toml
   [oracle]
   backend = "hexe-oracle"
   server_url = "https://oast.example.com"
   token = "<your-token>"
   poll_interval_secs = 5
   accept_invalid_certs = false
   ```

5. Restart HEXE. The section is applied at startup.
6. The notice **Turn on Oracle?** appears by itself. It names the server and says who sees the hits. **Keep it off** is selected and the first key you press after it appears is ignored. Press <kbd>Tab</kbd>, then <kbd>Enter</kbd> to turn Oracle on. <kbd>Esc</kbd> keeps it off for this session.
7. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>Y</kbd> (or <kbd>Alt</kbd>+<kbd>c</kbd>) from anywhere. HEXE makes a new payload, a host name under the server's domain, and copies it. The payload bar in Oracle shows the last one in full. For an `http://` URL instead, run **Copy new Oracle payload as URL** from the command palette.
8. Use the payload in your test. To put payloads straight into requests, see [Use Oracle payloads in requests](/docs/guides/tools/oracle-payloads).
9. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>O</kbd> (or <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>s</kbd> for the Signals lens). The **Interactions** view lists every DNS, HTTP and SMTP hit: time, kind, payload, client IP and details, newest last. While you are at the bottom it follows new hits; when you are not, an `N new` badge counts them. <kbd>End</kbd> jumps to the newest.
10. Select a row. The detail below shows the facts and, by kind, the HTTP request and response (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>,</kbd> and <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>.</kbd>, or <kbd>Alt</kbd>+<kbd>Left</kbd> and <kbd>Alt</kbd>+<kbd>Right</kbd>, switch between them), the DNS query as text or hex, or the SMTP transcript. The HTTP detail has the same **Raw** and **Render** chips and mouse selection as other response panes. It is read-only.

To narrow the list:

| Key | What it does |
|---|---|
| <kbd>p</kbd> | Shows only the selected row's payload, or every payload again. |
| <kbd>Shift</kbd>+<kbd>P</kbd> | Opens **Payloads**: every payload you made, its note and its hit count. <kbd>Enter</kbd> shows that payload's interactions, <kbd>Esc</kbd> goes back. |
| <kbd>x</kbd> | Clears every Oracle filter. |
| DNS, HTTP, SMTP chips | Show or hide one kind (click, or the palette actions for each kind). |

## Result

Oracle is on. The status strip at the top of the view shows the server, a check mark and the last poll time (`<host> ✓ <time> [ Poll now ]`), and an indicator in the status bar shows the state: Off, Starting, Ok, Unreachable or Stopped. Press <kbd>F5</kbd> in Oracle, or click **[ Poll now ]**, to poll at once. **Show Oracle status** in the palette, or a click on the indicator, says more.

Your client key, payloads and interactions are kept in the project (`<project>/oast/client.json`, readable only by you, and `<project>/oast/oast.sqlite`). When you reopen the project, the same client continues and picks up hits that arrived while HEXE was closed. A project has one Oracle client; the key is a credential. **Start a new Oracle client** in the palette makes a new key after asking.

Everything a server sends is treated as hostile and shown escaped.

:::caution[Experimental]
The `hexe-oracle` backend is not finished. What works today: HEXE registers with your server, polls it with its key and shows the hits, as described here; it is not signed off yet.
:::

## Next

- [Use Oracle payloads in requests](/docs/guides/tools/oracle-payloads)
- [Run your own Oracle server](/docs/guides/tools/oracle-server)

<!-- covers: oracle.off-state, oracle.backend.*, oracle.config.poll-interval, oracle.config.invalid-certs, oracle.config.token, oracle.consent, oracle.show, oracle.copy-payload, oracle.copy-payload-url, oracle.view.interactions, oracle.view.detail, oracle.view.payloads, oracle.filter.payload, oracle.filter.kind, oracle.filter.clear, oracle.poll-now, oracle.status, oracle.new-client, oracle.persistence, oracle.render -->

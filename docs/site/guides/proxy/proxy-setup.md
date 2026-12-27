---
title: Point a browser at the proxy
description: Find the address HEXE's proxy listens on, set it in your browser and restart the proxy after a change.
sidebar:
  order: 10
---

You will send your browser's traffic through HEXE's intercepting proxy, so that every request shows up in Traffic, and you will know how to change the address and restart the proxy.

![Traffic in a wide terminal. The rail on the left lists the lenses and, at the bottom, the Proxy block: a green dot, the address 127.0.0.1 with its port, and "Intercept off". The list shows the 20 recorded requests of the example project.](../../assets/shots/proxy-setup.svg)

## Before you start

- HEXE is installed and starts: [Install HEXE](/docs/get-started/install).
- A browser you keep for testing, for example a separate Firefox profile.

## Steps

1. Start HEXE. The proxy starts in the background on the address in `[proxy] listen`, by default `127.0.0.1:8080`. It handles plain HTTP, HTTPS through `CONNECT` and HTTP/2 to the browser.
2. Read the address the proxy really listens on. In a terminal at least 150 columns wide, the Proxy block at the bottom of the rail shows it (a green dot while it listens). The Held lens shows it in its title (`Held ▾ proxy 127.0.0.1:8080`), and step 3 of the first-run walkthrough shows it with the browser settings.
3. In the browser, set the HTTP proxy to that address and use the same proxy for HTTPS. In Firefox: Settings › General › Network Settings › Manual proxy configuration, enter the address and port, tick "Also use this proxy for HTTPS". HEXE never changes proxy settings itself.

   ![The first-run walkthrough at step 3 of 4, "Proxy settings": the HTTP proxy address and port, the Firefox menu path, a Chromium command line with its own profile, and the hint to download the CA at http://hexe/cert.](../../assets/shots/proxy-walk-3.svg)

   *Step 3 of the walkthrough lists the proxy address and the browser settings to use.*
4. Install HEXE's CA certificate in that browser so HTTPS can be read: [Install the CA certificate](/docs/guides/proxy/ca-certificate).
5. Browse to a site you are allowed to test. Each request appears as a row in Traffic.

To use another address or port:

6. Press <kbd>Ctrl</kbd>+<kbd>G</kbd>, then <kbd>e</kbd> to open Settings. The Proxy section is first.
7. Select **Listen address**, press <kbd>Enter</kbd>, type the new address as `ip:port` and press <kbd>Enter</kbd> to save. Host names are refused. Port `0` lets the system pick a free port. The section title says `restart`: the new address is not used yet.

   ![Settings with the Proxy section open: Listen address 127.0.0.1:8080, Intercept on start off, Verify upstream TLS off. The help under the list says the default is 127.0.0.1:8080 and that a change needs a restart.](../../assets/shots/proxy-settings.svg)

   *Settings › Proxy holds the three `[proxy]` settings.*
8. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>, type `Restart proxy` and press <kbd>Enter</kbd>. The proxy stops and listens again on the address configured now; a toast says `Restarting the proxy`. You do not need to restart HEXE.

   ![The command palette filtered to "Restart proxy", with the entry "Proxy: Restart proxy" selected.](../../assets/shots/proxy-restart-1.svg)

   *Restart proxy is a palette command; it has no default key.*

:::note
There is no command to stop the proxy. It stops when you quit HEXE or switch project, and when it cannot listen. In the example project (`hexe --example`) the proxy uses the example's own address, not `[proxy] listen`.
:::

## Result

The browser's requests appear in Traffic. If the proxy could not listen, HEXE still starts, and the status bar shows `Proxy stopped (<why>)` in red, for example `Proxy stopped (port in use)`; the empty Traffic list says `Proxy stopped · <why>` and `palette: Restart proxy retries`. The reasons are `port in use`, `permission denied`, `address not available`, `cannot listen` and `CA unavailable`. Pick a free address in Settings › Proxy and run **Restart proxy**.

What the proxy does without any setting:

| Behaviour | Detail |
|---|---|
| HTTP/2 | Offered to the browser on intercepted HTTPS; to the server HTTP/2 is used when the server offers it, else HTTP/1.1. |
| Server certificates | Not checked by default, so servers with self-signed or private-CA certificates work out of the box (while it is off, HEXE accepts any certificate from the servers you test). Tick **Verify upstream TLS** in Settings › Proxy (`[proxy] upstream_tls_verify = true`) to check them against a built-in set of public root certificates (not the system store). |
| Ambiguous requests | A request with ambiguous framing (bare CR or LF, NUL bytes, a space before a colon, folded header lines, conflicting `Content-Length` values, a bad `Transfer-Encoding`) is refused with `400`. A request with both `Transfer-Encoding` and `Content-Length` is relayed, then both connections are closed. Everything else is relayed byte for byte. |
| Size limits | A request head over 256 KiB gets `431`. Bodies up to 64 MiB are buffered; larger ones are streamed and recorded cut. Idle browser connections close after 60 seconds; at most 128 HTTP/2 streams run per connection. None of this is configurable. |
| Slow answers | A request still waiting for the server gets its Traffic row after 300 ms. A row still waiting when you quit is closed as `interrupted: hexe closed before the answer arrived`. |

## Send HEXE's traffic through another proxy

1. Open Settings › Upstream proxy.
2. Set **HTTP targets**, **HTTPS targets** or both, for example `http://127.0.0.1:3128` or `socks5://me@127.0.0.1:1080`.
3. If the address has a user name, select its row under **Passwords** and type the password. It is kept in the system keychain.
4. Use **[ Test the proxies ]**. It connects to the proxies only, never to a target.
5. For hosts that need another way, use **+ add rule**: `*.corp.test direct`, or `10.0.0.0/8 socks5://jump.test:1080`. The first rule that matches wins.
6. If a rule is for an address or a network, decide about names too: HEXE does not look them up, so a name that no rule matches is refused instead of going direct. Add a rule for the name, or `* direct` as the last rule.

The top bar shows `via proxy` while a proxy is set, and `proxy failed` after an attempt that failed. If the proxy fails, the request fails; HEXE never connects directly instead. If the proxy refuses your login, HEXE does not send it again, because repeated wrong logins can lock your account: the browser gets an error page, and a Ritual attack or a scan pauses. Correct the login, then resume the attack; the scan goes on by itself. To try the same login once more, press Test in Settings › Upstream proxy. Oracle, the Apprentice's model, plugins and tools such as nmap and ffuf do not use it. Loopback targets go direct unless a rule matches them.

:::note
The proxy looks up the target's name, so HEXE's browser cannot check which address it leads to and refuses host names. **Allow unchecked names** lets them through.
:::

:::note
An HTTP proxy replaces the `Host` of a plain `http` request. HEXE sends a request with any other `Host` than the target's through a tunnel (`CONNECT`), so the target gets what you see. Some proxies allow tunnels to port 443 only; such a request then fails with an error. SOCKS5 has no such limit.
:::

:::caution
While **Verify upstream TLS** is off (the default), whoever runs the proxy can read your HTTPS traffic. Turn it on in Settings › Proxy if you do not trust the proxy.
:::

## Next

- [Install the CA certificate](/docs/guides/proxy/ca-certificate)
- [Read the Traffic list](/docs/guides/proxy/traffic)
- [Hold and edit a request](/docs/guides/proxy/intercept)

<!-- covers: proxy.listener.mitm, proxy.listen.config, proxy.restart, proxy.status, proxy.tls.upstream_verify, proxy.tls.alpn, proxy.framing_policy, proxy.limits, proxy.pending_rows -->

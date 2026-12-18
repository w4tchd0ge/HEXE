---
title: Install the CA certificate
description: Find HEXE's CA certificate and trust it in your test browser so the proxy can read HTTPS.
sidebar:
  order: 20
---

You will make your test browser trust HEXE's certificate authority (CA), so that HTTPS sites load through the proxy and their requests can be read in Traffic.

![The first-run walkthrough at step 2 of 4, "Trust the CA": the path of the CA file, a warning to trust it only in a test profile, the platform tabs Firefox, Chrome (Linux), Debian/Ubuntu, Fedora/Arch, macOS and Windows, and the Firefox import steps with a certutil command and its undo command.](../../assets/shots/proxy-walk-2.svg)

## Before you start

- The browser already uses the proxy: [Point a browser at the proxy](/docs/guides/proxy/proxy-setup).
- A browser profile kept for testing. Whoever holds HEXE's CA key can read the HTTPS of every browser that trusts the CA.

## Steps

1. Know where the CA lives. HEXE creates it on its first start and keeps it for every project: `ca/hexe-ca-cert.pem` (the certificate) and `ca/hexe-ca-key.pem` (the private key, readable only by you) in the data directory. On Linux that is `~/.local/state/hexe/ca/`; `hexe --data-dir <PATH>` moves it. Never share the key file.
2. Get the certificate file. Either use the file from step 1, or open `http://hexe/cert` in the browser that uses the proxy: it downloads `hexe-ca.pem`. `http://hexe/` shows a page saying the proxy is running, so you can check that the browser reaches it.
3. Press <kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>, type `First-run walkthrough` and press <kbd>Enter</kbd>. The walkthrough also opens by itself once, after you choose your first project.
4. Read step 1, `Authorized use`, and press <kbd>Enter</kbd> (**I understand**).
5. On step 2, `Trust the CA`, press <kbd>Tab</kbd> until the tab of your browser or system is selected (or use <kbd>←</kbd> and <kbd>→</kbd>). The tab shows the full path of the CA file, the trust steps and the command to undo them.

   ![Step 2 of the walkthrough with the Debian/Ubuntu tab selected: two sudo commands that copy the CA file to /usr/local/share/ca-certificates and run update-ca-certificates, and the undo command.](../../assets/shots/proxy-ca-debian.svg)

   *The Debian/Ubuntu tab trusts the CA system-wide, for command-line tools; Firefox and Chrome on Linux do not read that store.*
6. Press <kbd>c</kbd> (or <kbd>Ctrl</kbd>+<kbd>C</kbd>, or click **Copy commands**) to copy the commands, and run them yourself in a shell. HEXE never runs them and never changes a trust store.
7. Press <kbd>Enter</kbd> twice to reach step 4, `Check`, and open an `https://` page in the browser. Keys <kbd>1</kbd> to <kbd>4</kbd> jump to a step; <kbd>Esc</kbd> closes the walkthrough.

## Result

Step 4 of the walkthrough watches the traffic, without sending anything, and ticks each line: the proxy listens, a first request was seen, an HTTPS request was seen. If the browser refused HEXE's certificate, this step says so.

![Step 4 of 4, "Check": Proxy listening on 127.0.0.1 with its port, Browser first request seen, and HTTPS still waiting for an https:// page.](../../assets/shots/proxy-walk-4.svg)

For each site, HEXE makes a certificate signed by its CA, named after the host the browser asked for, valid for 365 days. These certificates are kept in memory only.

## Next

- [Read the Traffic list](/docs/guides/proxy/traffic)
- [Define the scope](/docs/guides/proxy/scope)

<!-- covers: proxy.ca.generate, proxy.ca.download, proxy.ca.walkthrough, proxy.ca.leaf_cache -->

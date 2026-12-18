---
title: Run your own Oracle server
description: Run hexe-oracle, HEXE's self-hosted out-of-band interaction server, and point Oracle at it.
sidebar:
  order: 35
---

You will run `hexe-oracle`, a self-hosted server that answers DNS, HTTP and SMTP for a domain you delegate to it and records every hit on a payload, and connect HEXE's Oracle to it so nobody else sees your callbacks.

![Output of hexe-oracle --help: usage hexe-oracle [--check] --config <path>, then the options --config (the server configuration, TOML), --check (validate the configuration and the certificate, then exit) and --version, and the line "Authorized use only: run it for engagements you are permitted to test."](../../assets/shots/tools-oracle-server-help.svg)

:::caution[Experimental]
This is not finished. What works today: the server builds and runs, answers DNS, HTTP(S) and SMTP(S), records hits, and serves the polling API that HEXE's `hexe-oracle` backend reads. It is not signed off yet, it is not in the release downloads, and **interactions are held in memory only**: they are lost when the server restarts (24 hours of retention by default).
:::

## Before you start

- A machine with a public address that targets can reach, and ports 53 (UDP and TCP), 80, 443, 25 and 465 open for the services you want.
- A domain (or subdomain) whose name server records you can point at that machine, for example `oast.example.com`.
- The Rust toolchain and the HEXE source, to build the server. See [Install](/docs/get-started/install).
- For HTTPS and the polling API: a TLS certificate and key for the domain, in PEM. The server has no built-in certificate client (see step 8).

## Steps

1. Build the server from the HEXE source:

   ```sh
   cargo build --release --locked -p hexe-oracle
   ```

   The binary is `target/release/hexe-oracle`. `hexe-oracle --version` prints its version, `--help` its usage.
2. At your DNS provider, delegate the domain: an `NS` record for `oast.example.com` pointing at a name for your server, and an `A` record for that name with the server's address (for example `203.0.113.10`).
3. Write a first configuration, `oracle.toml`. A minimal one runs DNS and HTTP:

   ```toml
   domain = "oast.example.com"
   public_ipv4 = "203.0.113.10"

   [listen]
   dns = "203.0.113.10:53"
   http = "0.0.0.0:80"
   ```

   Every key is checked: a typo is an error with its line and column. `domain` must be a name, not an address, and a DNS listener needs `public_ipv4` and/or `public_ipv6` (the addresses DNS answers point at). A `[listen]` key you leave out turns that service off.
4. Check it:

   ```sh
   hexe-oracle --check --config oracle.toml
   ```

   ![Output of hexe-oracle --check --config oracle.toml: "hexe-oracle: configuration OK (oast.example.com)".](../../assets/shots/tools-oracle-server-check.svg)

   A problem is reported in one line and the exit code is 2, for example `hexe-oracle: [listen] https / smtps need a [tls] cert and key`.
5. Add the rest. The example configuration shipped with the server, `crates/hexe-oracle/deploy/config.example.toml`, turns on every service:

   ```toml
   domain = "oast.example.com"
   public_ipv4 = "203.0.113.10"
   # public_ipv6 = "2001:db8::10"
   state_dir = "/var/lib/hexe-oracle"
   api_token_file = "/etc/hexe-oracle/token"

   [listen]
   dns = "203.0.113.10:53"   # UDP and TCP; bind the public address, not 0.0.0.0
   # dns_tcp = "203.0.113.10:53"
   http = "0.0.0.0:80"
   https = "0.0.0.0:443"     # also serves the polling API
   smtp = "0.0.0.0:25"       # STARTTLS offered when [tls] is set
   smtps = "0.0.0.0:465"

   [tls]
   cert = "/etc/letsencrypt/live/oast.example.com/fullchain.pem"
   key = "/etc/letsencrypt/live/oast.example.com/privkey.pem"

   [dns]
   ttl = 0                   # payload answers are never cached
   # ns = ["ns1.oast.example.com", "ns2.oast.example.com"]
   # hostmaster = "hostmaster.oast.example.com"
   acme_txt_file = "/var/lib/hexe-oracle/acme-txt"

   [api]
   allow_plain_http = false
   ```

   What each service does:

   | Listener | What it records and answers |
   |---|---|
   | `dns` (and `dns_tcp`) | Authoritative DNS for the domain over UDP and TCP. A, AAAA, TXT, MX, CNAME, NS and SOA answers point at the server; every query is recorded; names outside the zone get REFUSED; UDP answers are capped at 512 bytes. Extra TXT records go in `[[dns.txt]]` (`name` inside the zone, `value` up to 1 KiB). |
   | `http` | Full HTTP requests as received (head up to 64 KiB, body up to the size cap). Every request gets `200` with the body `hexe-oracle`, one request per connection. |
   | `https` | The same over TLS, plus the polling API. Needs `[tls]`. |
   | `smtp` | A capture-only SMTP dialogue (EHLO/HELO, MAIL, RCPT, DATA, RSET, NOOP, VRFY, HELP, QUIT), with STARTTLS when `[tls]` is set. Nothing is relayed or delivered. |
   | `smtps` | SMTP over TLS from the first byte. Needs `[tls]`. |

6. Protect registration: put one line, a token of your choice, in the file named by `api_token_file`. Clients must then send it to register. Without the file, anyone can register a client (each client still reads only its own interactions).
7. Run it:

   ```sh
   hexe-oracle --config /etc/hexe-oracle/config.toml
   ```

   It logs to stderr and stops cleanly on Ctrl+C or SIGTERM. Set the log filter with `HEXE_ORACLE_LOG` (default `info`).
8. Get a certificate. Since the server answers DNS for the domain, it can serve the DNS-01 challenge of a wildcard certificate: it answers `_acme-challenge.<domain>` TXT queries from the file in `[dns] acme_txt_file`, and `crates/hexe-oracle/deploy/acme-auth-hook.sh` and `acme-cleanup-hook.sh` are hook scripts for certbot's manual mode that write and clear that file.
9. Check that it answers. The health endpoint needs no key. On a loopback test server started with this configuration:

   ```toml
   domain = "oast.example.com"
   public_ipv4 = "127.0.0.1"

   [listen]
   dns = "127.0.0.1:15353"
   http = "127.0.0.1:18099"

   [api]
   allow_plain_http = true
   ```

   ```sh
   curl -s http://127.0.0.1:18099/_oracle/v1/health
   ```

   ![Output of curl against the health endpoint of a loopback hexe-oracle: the JSON {"domain":"oast.example.com","service":"hexe-oracle","version":"0.3.0"}.](../../assets/shots/tools-oracle-server-health.svg)

   On the real server, ask `https://oast.example.com/_oracle/v1/health` instead. The API answers over cleartext HTTP only with `allow_plain_http = true` (otherwise `403`); use that only on loopback or behind a TLS-terminating proxy on the same host.
10. In HEXE, set Oracle to your server and restart:

    ```toml
    [oracle]
    backend = "hexe-oracle"
    server_url = "https://oast.example.com"
    token = "<your-token>"
    ```

## Result

HEXE asks **Turn on Oracle?** naming your server, and once on, its payloads are names under your domain. Every DNS query, HTTP request and SMTP session that reaches the server under a payload's label shows in Oracle. The server works out which client a hit belongs to from the payload itself, so payloads need no registration of their own.

How the server stores and limits data:

- Interactions are kept in memory and dropped after `retention_secs`. With `state_dir` set, only the client registrations persist, in `<state_dir>/registrations.json` (readable only by the server's user). Keys are never stored, only values to verify them.
- The polling API lives under `/_oracle/v1/`: `GET health` (no key), `POST register`, `GET poll`, `POST deregister`. A client sends its key as `Authorization: Bearer <key>` and the registration token as `X-Hexe-Oracle-Token`.
- `[limits]` caps everything, with these defaults: `retention_secs = 86400`, `max_interactions_per_client = 1000`, `max_interactions = 100000`, `max_stored_bytes = 268435456`, `max_registrations = 10000`, `registration_ttl_secs = 2592000`, `hits_per_sec_per_ip = 20.0`, `hit_burst_per_ip = 200.0`, `api_per_sec_per_ip = 5.0`, `api_burst_per_ip = 30.0`, `max_connections = 512`, `max_connections_per_ip = 32`, `max_http_request_bytes = 1048576`, `max_smtp_bytes = 262144`, `idle_timeout_secs = 30`, `session_timeout_secs = 120`.

To run it as a service, `crates/hexe-oracle/deploy/` also holds a systemd unit (`hexe-oracle.service`: checks the config before each start, binds the low ports without root, writes only to `/var/lib/hexe-oracle`) and a Dockerfile:

```sh
docker build -f crates/hexe-oracle/deploy/Dockerfile -t hexe-oracle .
```

## Next

- [Catch out-of-band callbacks with Oracle](/docs/guides/tools/oracle)
- [Use Oracle payloads in requests](/docs/guides/tools/oracle-payloads)

<!-- covers: oracle-server.* -->

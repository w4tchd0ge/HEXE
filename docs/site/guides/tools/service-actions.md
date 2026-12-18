---
title: Run an action on a service
description: Pick a ready-made tool run for a service from Run ▸, review the command and get the results attached to the service.
sidebar:
  order: 25
---

You will run a ready-made action (ffuf, sslscan, NetExec, nmap scripts and more) on one service from its **Run ▸** menu, review the command, and find the results attached to that service.

![The Map in the example project with the service menu of 127.0.0.1's http service open and its Run submenu showing two actions, "ffuf: common paths" and "ffuf: raft-small directories", both marked not installed.](../../assets/shots/tools-run-menu.svg)

## Before you start

- Hosts and services in the Map, from an nmap scan or an import. See [Scan your scope with nmap](/docs/guides/tools/scan-services).
- The tool the action needs, installed. A missing tool's rows are shown but disabled, with an install hint.
- Your own project: the example project shows the Run ▸ menu but runs nothing.

## Steps

1. Open the Map (<kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>m</kbd>) and select a service in the tree.
2. Press <kbd>r</kbd>. The service menu opens. (Also: command palette **Run action on service…**, or the Space menu's **run ▸**.)
3. Choose **Run ▸**. The actions that match this service are listed, grouped by class (passive, active, intrusive). An action that cannot run is disabled with the reason, such as `not installed`.
4. Pick an action. The first time you run it in this project, HEXE shows the exact command, in full, with the scope verdict.
5. Optional: choose **Edit command…** to change the arguments, for this run only or for the project. Choose **Wordlist…** to pick another wordlist for an action that uses one.
6. Optional: tick **Don't ask again for this action in this project**. It is never offered for an intrusive action or an out-of-scope run, and a scope override is never remembered.
7. Confirm. The run becomes a job in the Jobs lens, and its results attach to the service when it ends.

The built-in actions (all of class `active`):

| Service | Actions |
|---|---|
| HTTP and HTTPS | `ffuf: common paths`, `ffuf: raft-small directories` (40 threads, at most 100 requests a second, catch-all responses filtered). Hits become the service's discovered URLs. |
| TLS, STARTTLS (SMTP, FTP, LDAP, IMAP, POP3, MySQL, PostgreSQL), RDP | `sslscan: protocols, ciphers, certificate` and its STARTTLS and RDP variants. Results appear as TLS results under the service. |
| SMB (ports 139, 445) | NetExec (`nxc`): host info, signing check, null session, guest session, shares with a null session, a password or an NTLM hash. Credentials come from your stored credentials. |
| SMTP | `swaks: banner and EHLO`, `swaks: STARTTLS`, and `smtp-user-enum` VRFY, EXPN and RCPT TO with a small list. |
| SSH, FTP, LDAP, RDP, MS SQL, MySQL | nmap scripts: SSH algorithms and auth methods, FTP anonymous login, LDAP root DSE, RDP encryption and NTLM info, MS SQL and MySQL info. |

:::caution[Experimental]
The SMTP actions and the nmap script actions ship in the defaults but are not signed off yet. What works today: they run and their output is shown as lines. The SMTP open-relay check is not built.
:::

### Wordlists

HEXE ships no wordlists. It finds SecLists and dirb in their usual install folders by itself. To add your own, open Settings › **Wordlists** and choose **+ add wordlist**, or name it in `config.toml`; an action asks for `{wordlist}` by its name:

```toml
[wordlists]
common = "~/wordlists/common.txt"
raft-small-directories = "~/wordlists/raft-small-directories.txt"
```

### One action on many services

Run the command palette action **Run action on matching services…** (or the menu with nothing selected), or **Run on this host's HTTP services ▸** in a host's menu. One confirmation covers every matching service. Out-of-scope services are skipped and counted (`Skipped: 2 not in scope`); a batch never overrides the scope, and actions that need a credential are never batched. Press <kbd>Shift</kbd>+<kbd>S</kbd> to stop a running batch.

## Result

The job is in the Jobs lens, and its results are on the service: URLs under its `URLs` row, TLS and SMB results on its card. If you ticked **Don't ask again**, the next run of that action on this project starts after the scope check without the command review.

## Next

- [Use tool results](/docs/guides/tools/tool-results)
- [Add your own tool or action](/docs/guides/tools/custom-tools)

<!-- covers: services.run_action, services.action.ffuf, services.action.sslscan, services.action.nxc, services.action.smtp, services.action.nse, services.action.trust, services.action.edit_command, services.wordlists, services.batch -->

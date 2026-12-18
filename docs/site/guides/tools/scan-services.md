---
title: Scan your scope with nmap
description: Scan the hosts in your scope with nmap from the Map and browse the hosts and services it finds.
sidebar:
  order: 20
---

You will scan the hosts in your scope with nmap from the Map, pick a scan profile, and browse the hosts and services the scan found.

![The Scan with nmap dialog over the Map in the example project. The target is 127.0.0.1, taken from the scope's one include rule; four profiles are listed with their nmap options, Quick (top 1000) selected; a line says nmap is not installed and Enter shows how to install it.](../../assets/shots/tools-nmap-scan-1.svg)

## Before you start

- nmap installed on your machine. See [Run an external tool](/docs/guides/tools/run-tools) for what happens when it is not.
- A scope with at least one include rule. See [Set the scope](/docs/guides/proxy/scope).
- Your own project: the example project shows the form but never runs the scan.

## Steps

1. Press <kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>m</kbd>. The Map opens on its `surface` view: a tree of hosts, their services and paths, with a card for the selected row.
2. Press <kbd>n</kbd>. **Scan with nmap** opens. **Target** is filled from your scope's include rules; <kbd>Tab</kbd> moves between the target and the profiles.
3. Press <kbd>Up</kbd> or <kbd>Down</kbd> to pick a profile:

   | Profile | nmap options |
   |---|---|
   | Quick (top 1000) | `-sV -T4 --top-ports 1000` |
   | All TCP ports | `-p- -sV -T4` |
   | Scripts + versions | `-sC -sV` |
   | UDP top 100 (root) | `-sU --top-ports 100` |

   The form warns when the UDP profile would run without root, and when the targets cover more than 4096 addresses.
4. Press <kbd>Enter</kbd>. HEXE shows the exact nmap command and the scope verdict, as for every tool run. If nmap is missing you get **nmap is not installed** instead, with the install command for your system (<kbd>Enter</kbd> copies it).

   ![The "nmap is not installed" dialog: install it, then open this menu again, with the package command for the system and the alternative of setting the tools.nmap binary in config.toml. Buttons Copy command and Close.](../../assets/shots/tools-nmap-scan-2.svg)

5. Confirm. The scan runs as a job in the Jobs lens. When it ends, its hosts and services appear in the Map tree.
6. Select a service. Its card shows what nmap reported: banner, script output, TLS details, observations and the import history.
7. To scan one host again, select the scanned host in the Map and press <kbd>r</kbd>: its menu offers **Rescan host ▸**; pick a profile.

To narrow and act on the list:

| Key or menu | What it does |
|---|---|
| Palette `Toggle services filter: open` (also `closed`, `filtered`), chip `in scope` | Show only services that are open, closed or filtered, or only what is in scope. |
| <kbd>/</kbd> | Filters; `name:` terms match the service name. <kbd>x</kbd> clears every filter. |
| <kbd>a</kbd> / <kbd>e</kbd> | Adds the selected host (every address, never a reverse-DNS name) to the scope, or excludes it. The first include asks once. |
| <kbd>u</kbd> | Undoes the last scope change. |
| Menu: **Copy address**, **Copy address:port**, **Copy name** | Copies the host's address, `address:port` or name (the Map's menu has **Copy address** and **Copy URL**). |

## Result

The Map lists the hosts and services nmap found, each in or out of scope, with nmap's details on its card. A host given only by name was resolved first, and its addresses were checked against the scope before anything ran.

## Next

- [Run an action on a service](/docs/guides/tools/service-actions)
- [Use tool results](/docs/guides/tools/tool-results)

<!-- covers: services.view, services.scan_nmap, services.scan_profiles, services.rescan_host, services.filters, services.scope_host, services.copy -->

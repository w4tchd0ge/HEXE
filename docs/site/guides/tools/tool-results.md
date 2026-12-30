---
title: Use tool results
description: See where HEXE puts what a tool found (hosts, services, URLs) and turn a result into a request.
sidebar:
  order: 15
---

You will find what an external tool discovered (hosts and services from nmap, paths and URLs from ffuf) in the Map, and turn a discovered URL into a request in Recast or Ritual without sending anything.

![The Map lens, surface view, in the example project. The path /backup is selected in the host, service and path tree and marked "unseen · ffuf import 200"; its card says it was found by the ffuf import and is not requested yet, and offers "request it · send to Recast".](../../assets/shots/tools-map-unseen.svg)

## Before you start

- A finished job (see [Run an external tool](/docs/guides/tools/run-tools)) or a scan file to import. The example project already holds one imported ffuf report, so you can follow the Map steps there.

## Steps

1. In the Jobs lens, select a finished job and press <kbd>Enter</kbd>. The output pane shows **Results**: hosts, open ports, URLs, subdomains, TLS and SMB results and notes, as parsed from the tool's output.
2. Press <kbd>s</kbd> on the job to jump to the hosts it found in the Map. A job that imported nothing says `This job imported nothing into Services`. nmap results become hosts and services; ffuf results become URLs of the service they were found on; subfinder results stay in the job's Results.
3. To bring in a scan you ran outside HEXE, open the Map (<kbd>Ctrl</kbd>+<kbd>G</kbd> then <kbd>m</kbd>) and press <kbd>i</kbd>. The **Import scan…** prompt takes an nmap XML file (`-oX`), an nmap grepable file (`-oG`), or an ffuf JSON report (`-of json`); `~` and globs work, <kbd>Tab</kbd> completes, <kbd>Enter</kbd> imports. A file of the wrong type is refused with a line that says what to import instead.

   ![The Import scan dialog over the Map: a File field with the examples ~/scan.xml, scan.gnmap, ffuf.json or ~/scans/*.xml, the line "nmap -oX/-oG/-oA, ffuf -of json · globs ok · ~ is home", and Import and Cancel buttons.](../../assets/shots/tools-import.svg)

4. If an ffuf report names origins that match no known service, HEXE asks whether to add them: **Add as service** or **Skip** for one, or a checklist **Add which origins as services?** for several (<kbd>Space</kbd> toggles a row, <kbd>A</kbd> ticks all).
5. In the Map tree, find the result. A path a tool found but nobody has requested yet is marked `unseen` with its source, for example `/backup  unseen · ffuf import 200`. Select it: the card says where it came from and offers **request it · send to Recast**. Press <kbd>v</kbd> to move to the card, then <kbd>Enter</kbd> on that row. A toast says `Sent to Recast #1`.
6. To see every URL found on a service, select the service in the tree, press <kbd>r</kbd> for its menu and choose **Show discovered URLs** (or press <kbd>Enter</kbd> on the `URLs` row of its card). The table lists status, size, words, lines, type and path.

   ![The discovered-URL table of the example service: one row, status 200, 118 bytes, 12 words, 4 lines, html, /backup. The side card shows the full URL, the import it was found in, and Send to Recast and Show in Site map buttons.](../../assets/shots/tools-service-urls.svg)

7. Work through the table with these keys:

   | Key | What it does |
   |---|---|
   | <kbd>/</kbd> | Filters, for example `status:200,403 size:!1234 words:>10 type:json` or plain text. <kbd>x</kbd> clears. |
   | <kbd>g</kbd> | Groups rows by status and size, so a cluster of identical "not found" pages folds into one row. |
   | <kbd>s</kbd> | Cycles the sort: status, size, path, newest. |
   | <kbd>n</kbd> / <kbd>p</kbd> | Jumps to the next or previous URL that is new in the last run. |
   | <kbd>Enter</kbd> or <kbd>Ctrl</kbd>+<kbd>R</kbd> | Opens the URL in Recast. |
   | <kbd>Ctrl</kbd>+<kbd>I</kbd> | Opens the URL in Ritual. |
   | <kbd>Space</kbd> | Marks rows for **Replay selected URLs…** in the menu (<kbd>Alt</kbd>+<kbd>;</kbd>). |

8. Press <kbd>Enter</kbd> on a URL. Recast opens a new tab with the request preloaded. Nothing is sent until you cast it.

## Result

The URL is a request in Recast, ready to cast. By default it carries your session's headers; set `[target] url_template = "plain"` in `config.toml` to get a bare `GET` instead (`"session"` is the default).

More ways to use results from the same menus:

- **Replay ffuf hits through hexe…** (service menu) or **Replay selected URLs…** (URL table) sends the marked hits through HEXE's own client after a confirmation, so they appear in Traffic.
- **Send example request to Recast** (service menu) opens a `GET /` for the service in Recast; nothing is sent.
- **Create finding from TLS result** and **Create finding from SMB result** turn a weak TLS result (from sslscan) or a risky SMB result (from NetExec) into a finding. See [Findings](/docs/guides/analysis/findings).

## Import an API description

An OpenAPI (3.0, 3.1) or Swagger 2.0 file, in JSON or YAML, puts every operation it names on the Map. Importing sends nothing and adds nothing to the scope.

1. Open the command palette (<kbd>Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>P</kbd>), choose **Import API description…** and type the file's path. If the description is in Traffic already, open the menu of its row (or of the issue **API description exposed**) and choose **Import API description…** there.
2. Check the server address. Descriptions often name a relative or wrong one: pick another with <kbd>↑</kbd> <kbd>↓</kbd>, or type it. The form also says what was left out, such as references to other files, which HEXE does not fetch.
3. Press <kbd>Enter</kbd>. The operations are on the Map as unseen paths with their methods, for example `/orders  POST · API description`.
4. Select one and press <kbd>Ctrl</kbd>+<kbd>R</kbd> for a ready request in Recast, or <kbd>Ctrl</kbd>+<kbd>I</kbd> for Ritual with its values as positions. The values are the file's examples, or made up from its types. A credential is a placeholder such as `TOKEN_HERE`: put your own in.

Importing the same file again changes nothing; a newer version updates its operations.

Scan files and tool output are untrusted: imports are size-capped and every text from them is shown escaped.

## Next

- [Run an action on a service](/docs/guides/tools/service-actions)
- [Recast](/docs/guides/requests/recast)
- [The Map](/docs/guides/analysis/map)

<!-- covers: jobs.results, jobs.show_in_services, services.import, services.import.ffuf_origins, services.urls, services.urls.send, services.urls.replay, services.url_template, services.example_request, services.finding_from_result -->

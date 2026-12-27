# The remote tree (Map sources, `MAP-SRC`)

Engine spec for `hexe_core::rtree`. The Map's view of it (variant D, the file
browser inside a share) is in `docs/ux/map.md`. Design history: glamour rounds
1–3 on branch `proto/map-sources` (never merged), feedback F8–F13 of 2026-12-21.

Status words: **verified** = read in NetExec's source or checked against Python's
own `argparse` / `ntpath`; **not verified live** = no line of nxc output in the
tests came from a real run, because nxc is not installed on the build machine.
The first live `--shares`, `--dir` and `--get-file` run is an open check
(`docs/qa/ISSUES.md`).

## 1. What it is

One model for every tree HEXE learns about a host without owning it.

- A **root** is one browsable tree on a service: an SMB share today; an HTTP
  origin, an FTP root, an NFS export later (`RootKind`).
- A **node** is a directory or file under a root: name, kind, size, mtime, and
  the listings that first and last reported it (tool, account, when).
- A **listing** is what one tool run said about the immediate children of one
  directory. It is the only way the tree changes (`rtree::store::apply`).

The Map draws from the store only: opening a folder that was listed before costs
no request, also after a restart. Metadata only; a file's contents arrive through
an explicit per-file download, kept as evidence.

**No recursive spidering** (user decision F9): no `spider_plus`, no prefetch, no
"list everything below". One press lists one folder.

## 2. Tables

Part of the assets schema (migration v12), so they live in the one engagement DB
and are written on the assets store's connection, inside the transaction that
stores the job that produced them.

| Table | Holds |
|---|---|
| `rt_roots` | service, kind, name (folded key unique per service), share type, remark, first/last seen |
| `rt_access` | per root and identity: read, write, when, which job |
| `rt_listings` | one row per tool run about one directory: tool, identity, job, source (history id, for link extraction), time, outcome (`complete`/`partial`/`denied`/`error`), error, counts |
| `rt_nodes` | root, parent, name, folded key, kind, size, mtime, first/last listing, the listing of its own children, the baseline identity and listing, its time when listed, the last failure, the change mark and the old size/time, interest |
| `rt_downloads` | root, node, path, size, SHA-256, evidence file, identity, job, time |

Each root has one **top** node (no parent, empty name) for its top directory, so
"listed, by whom, failed with what" is kept the same way for a share's top as for
any folder. Deleting a service cascades; the Map's undo (`restore_removed`)
brings the tree back with it.

Caps: 20 000 children per directory, 500 000 nodes per root, 1 024 roots per
service, 64 levels, 1 024 bytes per name, 256 bytes per stored error or remark.
Entries over a cap are refused and counted. Gone and hidden entries are records:
they count for the root's cap, not for the directory's.

## 3. Merge rules (`rtree::merge`)

1. A listing speaks for the immediate children of one directory, nothing else.
2. Without a **baseline** (a complete listing of the directory by the same
   identity) nothing is marked. A listing by another account is a first listing
   too: with access-based enumeration two accounts see different children.
3. With a baseline, the marks of the listing before are replaced: `+` new (or
   back after being gone), `~` size or time differ (old values kept).
4. Only a **complete** listing with nothing refused marks `−`, and only a child
   this identity could be expected to see: one a listing at or after the
   baseline had, or one this identity saw last (in a cut listing, say). What
   only another account ever saw is not `−` for being absent. A partial one (a
   cap cut it, a row was refused, or the producer only proves presence, as links
   and ffuf will) adds and updates and never removes. A denied or failed one
   keeps the children and records the reason on the folder.
5. A `−` node stays, struck, until the next complete re-list of its folder; then
   it is hidden (kept as a record, not drawn). Decision 2 below.
6. A file that became a directory (or the reverse) is `+`, on the word of a
   complete listing only (any other refuses the entry). The old node is set
   aside with everything under it and its downloads: not drawn, not counted,
   never deleted, and back when the name has its old kind again. No listing
   deletes a row.
7. Names compare folded for SMB (lower-case), exactly for the other kinds. Two
   entries with one key: the first is kept, the second refused.
   A listing counts as complete only when the tool ended normally, its output
   was not cut and **every** line of the table was understood. A line break in a
   name leaves a line that is not, or a second row of one name, so a name can
   never make a listing complete or remove another entry.
8. Stale hint without a request: a listed folder whose own mtime (from its
   parent's newer listing) is later than when it was listed shows as changed
   since listed. Both times are the server's clock.
9. No rename detection, no hashing.

Feeding it later (not built): link extraction over bodies already in history
(`tool = "links"`, always `partial`, `source` = the history id), ffuf hits
(`partial`), FTP `LIST` and NFS (`complete`). None needs a schema change:
`AssetStore::rtree_apply` is the way in for a producer that is no job.

## 4. nxc as hostile input

Commands (argument shapes **verified** against Python 3.13 `argparse`; nxc's
option names read in its source, **not verified live**):

- `nxc smb <ip> --port <p> … --shares`: the existing S7 actions. The share table
  of current nxc has a `Type` column between permissions and remark and may
  print `WRITE (ACL)`; `tools/nxc.rs::parse_share` reads both tables
  (`SmbShare::kind`). A share table makes the shares roots, with what the login
  may do on each.
- `nxc smb <ip> --port <p> … --share=<S> --dir=<path>`: one folder
  (`tools/nxc_dir.rs`). Run with `TZ=UTC`, since nxc prints `ctime()` in the
  local zone.
- `nxc smb <ip> --port <p> … --share=<S> --get-file \<path> download.bin`: one
  file, written into the job's private directory.

| Risk | Rule |
|---|---|
| The server shapes every name | only lines with the run's own `SMB <host> <port>` prefix are read; every row belongs to the directory HEXE asked for |
| A name with `\`, a drive letter or a leading `\` makes `ntpath.join` drop the directory | a row whose path is not `<asked dir>\<one segment>` is refused and counted; the listing becomes partial |
| A newline in a name forges a second line | a forged line with another host's prefix is ignored; one with ours can only add a sibling in the directory asked for, and makes the listing partial |
| ANSI and control characters | ANSI removed before parsing; a name with a control character is refused; the UI renders names escaped and marks them untrusted |
| Huge output or directory | 8 MiB, 200 000 lines, 20 000 entries, 1 024 bytes per name; a cut makes the listing partial |
| Duplicate names | the second is refused |
| Empty output | no table and no error line is a failed listing, never an empty folder |
| Argument injection (`--put-file` as a folder name) | `--share=<S>` and `--dir=<path>` are single argv elements; a download's remote path starts with `\`; no shell |
| A name that reads like one of HEXE's own argv placeholders (`{output_file}`) | refused before the command is built |
| Path traversal into the project | the evidence path is rebuilt from sanitised components; see §6 |
| Secrets | as S7: the password or hash by 0600 file in the job's private directory, output scrubbed before parsing |

Every parser has property tests (arbitrary bytes, alone and spliced into a valid
table; round trip of what nxc prints; forged rows through a newline in a name).
Recorded limit: trailing spaces of a name are lost in nxc's padded last column.

## 5. The gate (`rtree::browse`, rules 9 and 10)

`browse::prepare` validates every value, builds the exact argv and says what the
run needs. Nothing is spawned there. In order:

1. **Scope**, always. An excluded host is refused. A host that is not in scope
   needs a per-run override every time, grant or not (as every tool run does).
2. **The browse grant** (`browse::Grants`): listing folders of one share at one
   address and port with one login is confirmed once; after that each folder of
   that share lists without asking, until the grant is dropped. The login is the
   exact one (the guest account and a stored credential named `guest` are two).
   A run counts as confirmed only once it is queued, and not when the Map was
   left meanwhile. In memory only.
3. A **download** is confirmed for every file.

`Prepared::job_request` refuses to produce a job when what the run needs was not
confirmed, and the job manager re-checks scope at submit. The actions that send
traffic (`list`, `relist`, `download`) are never exposed on the tree's agent
surface; reading the store is.

## 6. Evidence (`rtree::evidence`)

A download lands in `<project>/evidence/<host>/<share>/<path…>`. Every component
is rebuilt (`safe_component`): letters, digits, space and `._-+@$()=,` are kept,
anything else becomes `_`; no leading dot, no trailing dot or space, at most 120
bytes. The collector reads the tool's file without following a link, refuses a
destination whose real directory is outside the evidence folder, never
overwrites (`name.1.ext`), stops at the size cap (default 1 GiB) leaving nothing
behind, writes 0600 under 0700 directories, and returns the SHA-256, which is
stored in `rt_downloads` and shown on the file.

**A file that did not arrive whole is not evidence.** It is incomplete when it is
shorter than the listing said (SMB and FTP; an export's sizes are rounded), or
when nxc reported a failed transfer and the size does not prove otherwise. What
arrived is kept as `<name>.incomplete`, the job says so, and the file's row keeps
reading "not downloaded".

**The cap holds while the tool runs.** The server decides how much it sends, so
the job manager looks at the job's directory every 100 ms and kills the tool once
a file in it is over the cap (or the whole directory over the cap plus 16 MiB).
Job directories are made in `<data dir>/jobs` unless `[jobs] temp_dir` says
otherwise, because the system temp dir is often RAM.

## 7. Decisions (coordinator defaults of 2026-12-21, all changeable)

The user did not answer the open questions of the design round; these are the
defaults the build uses (`docs/design/decisions.md`):

1. Change marks (`+ − ~`) always in the gutter.
2. Gone entries stay, struck and dimmed, until the next re-list of their folder.
3. A download asks for every file; evidence goes to the project's evidence
   folder with its SHA-256.
4. The browsing account is picked at the confirm. Confirm once per host and
   share; "leaving" is another host selected or the Map closed.
5. No new default chords: `{action.id}` placeholders, suggestions in
   `docs/ux/keybindings.md` §3.11.

Still open (not blocking): the store's name in the witch vocabulary (working
name `rtree`); a minimum nxc version; moving `discovered_urls` into this store;
an editable interest list; "re-list everything I opened" as one confirmed batch.

## 8. The view's side (`hexe-tui`, MAP-SRC phase 2)

The Map reads the store through `EngineHandle::rtree()` (`engine/rtree.rs`);
every answer is an `EngineNotice::Rtree`. The view (`tools/target/shares.rs`,
spec `docs/ux/map.md` §32) uses:

- `roots(service)` and the surface's `SurfaceExtras.shares` (the roots of every
  service, capped at `surface::MAX_SHARES`) for the share rows. `Root.listed`
  says whether the top folder is in the store, so a share row can show `•` or
  `◌` without a read per row.
- `open(root, path, limit)`: one folder **by path** (the node and its children),
  so the browser keeps a path, not node ids, across re-lists.
- `flat(filter, limit)` for the chips and the find.
- `accounts()`: the stored password and NTLM-hash credentials a browse may run
  as, beside guest and null.
- `prepare(ask)` then `submit(prepared, confirmed)`: the only two calls that
  can start a tool, and `submit` refuses what the gate (§5) wanted confirmed.
- `leave(host)`: drops the grants when another host is selected or the Map is
  left.

Reads never start a tool. The browser's actions are not exposed to agents.

## 9. Sources (`rtree::source`, MAP-SRC2, 2026-12-22)

The user, F14: "Map browser with nxc NFS too? … Yes plus ftp". The store, the merge,
the gate and the view were already generic; the source side was SMB. Now one
interface carries what differs by protocol, and nothing else does.

```text
TreeSource (one per RootKind, in a SourceRegistry)
  kind()      which roots it browses
  proto()     the nxc subcommand; the job's action id is <proto>.nxc.dir / .get
  logins()    the fixed logins (null, guest, anonymous) and credential kinds it takes
  identity()  refuses an account it cannot use; the account's key
  notices()   plain lines for the confirm of a run as this account
  build()     the argv, where the credential file goes, the parser, the file a
              download leaves (and an empty working directory, if it needs one)
```

The four steps of a source and where each lives:

| Step | SMB | NFS | FTP |
|---|---|---|---|
| list roots | catalogue actions `smb.nxc.shares*` | `nfs.nxc.shares` (`nxc nfs <ip> --shares`) | `ftp.nxc.anon`, `ftp.nxc.login.password` (a login that works is the root `/`) |
| list one folder | `--share=<S> --dir=<a\b>` | `--share=<export> --ls=/<a/b>` | `--ls=<a/b>` (`.` for the top) |
| fetch one file | `--get-file \<a\b> download.bin` | `--get-file /<a/b> download.bin` | `--get=<a/b>`, in its own empty directory |
| parse | `tools/nxc.rs`, `nxc_dir.rs` | `tools/nxc_roots.rs`, `nxc_nfs_ls.rs` | `tools/nxc_roots.rs`, `nxc_ftp_ls.rs` |

Roots are listed by ordinary catalogue actions (the user's confirm, as for the
share table); their output is read by the `nxc-text` parser, which now also
reports `Discovery::RemoteRoots` (`rtree::FiledRoots`: host, port, kind,
identity, roots with read/write and a remark). `store::file_roots` files them as
`file_shares` files a share table.

**The gate is shared and unchanged** (§5): `browse::prepare` checks the service,
the root's name (`valid_root`: a share is one segment, an export an absolute
path, the FTP root `/`), scope, the path segments and the placeholders, asks the
source for the identity and the command, and decides what the run needs. Grants
are keyed by host, address, port, **root kind** and name (compared as the kind compares names:
a share case-folded, an export exactly), so a share and an export of the same
name never share a grant. A download asks for every file; evidence goes through
`rtree::evidence` with its SHA-256, for every source.

**The view picks no protocol** (`docs/ux/map.md` §33). A request carries the
root's `RootKind`; the words come from the kind (`RootKind::noun`), the account
picker from `logins()`, the lines of the confirm from `notices()`. Two tests
hold the seam: `rtree::tests::a_fake_source_plugs_into_the_unchanged_gate`
(core) and `surface::tests::shares::sources::a_source_the_view_never_heard_of_shows_up_and_browses`
(view), which also greps the view's files for protocol names.

### 9.1 NFS

- One identity, `nfs`: nxc picks the uid; HEXE drives no login. Guest and stored
  credentials are refused.
- `--share=<export>` is always passed, so the file handle nxc may have got from
  its filesystem-root check is never the one used. `--enum-shares` (recursive,
  F9), `--put-file`, `--chmod` and `--cat` are never built.
- **nxc runs that root check itself on every `nxc nfs` call** when the server
  offers NFSv3 (`enum_host_info`); no flag turns it off. The user's decision (F15,
  2026-12-22): NFS stays on nxc and the confirm says so in one plain line
  (`source_nfs::NFS_NOTICE`); the `nfs.nxc.shares` action says it in its
  label (`nxc checks root escape`).
- **The port.** `nxc nfs --port` is the portmapper's port (default 111) and each
  output line's prefix carries the port nxc ended on. A service row on 2049 is
  run without `--port`, any other row with its own; the listing parser matches
  lines by host only and the listing is filed under the row it was started from
  (`an_nfs_listing_is_filed_whatever_port_nxc_prints`). Exports are filed under
  the row their action ran on whatever port the lines name.
- `--ls` prints uid, `d`/`-` plus `rwx`, a rounded size (`1.5KB`) and the full
  path; no time. Sizes are therefore approximate and there is no modified time;
  uid and mode are read to tell folders from files and not stored (a recorded
  limit: the store has no column for them).

### 9.2 FTP

- One root per service, `/`. Anonymous is the default login (`-u anonymous -p
  ''`); a stored **password** credential logs in like SMB (by 0600 file). A
  stored login's confirm says `FTP is not encrypted: these credentials will
  cross the wire in cleartext.` (`source_ftp::FTP_CLEARTEXT_NOTICE`).
- `--put` is never built. nxc's `--ls` is `cwd` then `LIST -a`: HEXE parses the
  unix and the DOS style and refuses a line that is neither (the listing is then
  partial). No time is kept: the styles disagree too much to read one safely.
- **Download names.** `nxc ftp --get` writes the file under the remote file's
  own basename into its working directory. The job therefore runs in a new,
  empty sub-directory of the job directory (`JobMeta::workdir`, `ftp-download`)
  and the file is collected from there, so a remote file called `output` or
  like the credential file can neither overwrite one of the job's files nor be
  collected in its place (`tests/map_sources.rs::an_ftp_download_cannot_collide_with_the_jobs_own_files`).

### 9.3 Hostile input

As §4, per parser: only lines with the run's own `NFS`/`FTP` prefix and host are
read; a row's name is its last path component and must be one valid segment; a
root must pass `valid_root`; ANSI is removed; output, lines, entries and names
are capped; a listing with no table is a failed listing, never an empty folder.
A row that cannot be read makes the listing partial (nothing is marked gone on
its word); the `.` and `..` rows of FTP's `LIST -a` are skipped, not refused.
Selections are single `--flag=value` argv elements and NFS paths start with `/`,
so a name that starts with `-` is never an option. Property tests feed arbitrary
bytes to `parse_nxc_nfs_ls`, `parse_nxc_ftp_ls` and `parse_nxc_roots`.

**Not verified live** (nxc is not installed on the build machine, QA-3092): every
flag and line format above is from NetExec's source (`nxc/protocols/nfs.py`,
`nfs/proto_args.py`, `ftp.py`, `ftp/proto_args.py`, `main` on 2026-12-21).


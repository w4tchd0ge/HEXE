# Import an API description (OPENAPI)

"Load the spec and you have every endpoint to test." An OpenAPI 3.0, 3.1 or
Swagger 2.0 file (JSON or YAML) becomes entries on the Map: every operation,
marked as named by the description and not yet seen in traffic, each one opening
in Recast as a ready request.

Engine: `hexe_core::apispec` (reads the file), `hexe_core::assets::store::api`
(files it). There is no second endpoint store: a described path is an ordinary
found URL of its service, and one small table adds its methods and example values.

## 1. What the user does

1. **Pick the description.**
   - A file: palette `Import API description…` or the Map's Space menu
     `import API spec…` (`target.import_api`), then its path (`Tab` completes).
   - A response in Traffic that looks like one: its row menu
     `Import API description…` (`target.import_api_response`). The issue
     *API description exposed* in Scans has the same row.
2. **Confirm the server address.** The form (§2) says what the file holds and what
   was left out, and offers the addresses. For a response, the origin that served
   it comes first.
3. **Look at the Map.** The host and service of that address hold the operations as
   unseen paths: `POST · API description`. A path with two or more methods opens
   into one row per method.
4. **Open one.** `Ctrl+R` opens the operation in Recast: method, path, query,
   headers and an example body. `Ctrl+I` opens it in Ritual with its path, query and
   body values as positions. Neither sends anything (rule 9).

## 2. The form

```text
┏ Import API description ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃                                                                     ┃
┃ Shop API 2.1 · OpenAPI 3.0.3 · 42 operations                        ┃
┃ from openapi.yaml                                                   ┃
┃ ! 2 references to other files not fetched                           ┃
┃                                                                     ┃
┃ Server address                                                      ┃
┃ ▸ https://api.shop.example/v2                                       ┃
┃   https://staging.shop.example/v2                                   ┃
┃ Use › https://api.shop.example/v2▏                                  ┃
┃ Adds them to the Map as not seen yet · sends nothing                ┃
┃                                                                     ┃
┃ ↑↓ address · type to change it · Enter imports · Esc cancels        ┃
┃                                                                     ┃
┃                    [ Import 42 ]   [ Cancel ]                       ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- The field holds the address that is used. Picking a row fills it; typing changes
  it (then no row is marked). At most four rows show at once; the window follows.
- **The line under the field** is the problem (danger), a scope warning (warn) or
  what importing does (muted):

  | State | Line |
  |---|---|
  | empty | `Type the server's address` |
  | relative address in the file, no origin known | `The file names no host · add it after https://` |
  | a variable without a default | `Fill in the {variable} of the address` |
  | anything else unusable | `Not a server address · <why>` |
  | out of scope, excluded | `! This address is out of scope · importing does not change that` |
  | usable | `Adds them to the Map as not seen yet · sends nothing` |

  Without a host the caret starts where the host goes; a `{variable}` starts
  selected, so typing replaces it.
  With a problem `[ Import N ]` is drawn disabled and `Enter` does nothing.
- **What was left out** is one line, two at most: references to other files not
  fetched, references that point nowhere, operations over the limit, unusable or
  repeated ones, operations with an address of their own (they use the chosen one),
  paths not read or too long, parameters over the limit, example bodies too long,
  incomplete examples. What a limit cut stands before the rest.
- A file that cannot be read keeps the path prompt open with the reason; a response
  that cannot be read is a toast.

| Do | Keys | Mouse |
|---|---|---|
| Pick an address | `↑` / `↓` | click its row, wheel |
| Change it | type | click in the field |
| Import | `Enter` | `[ Import N ]` |
| Leave | `Esc` | `[ Cancel ]`, click outside |

The answer is a toast: `42 operations on the Map · not seen yet`,
`42 operations · 3 new, 1 changed`, `42 operations · all known already`.

## 3. On the Map

- **Unseen, with methods.** A path that only a description names shows its methods
  and `API description` where a found path shows its tool. The chips `visited` and
  `found` count it as found.
- **No operation is folded away.** A described path is never merged into the one
  row of a single-child folder, and a described path above visited ones lists its
  methods. The `found` chip counts and keeps each path never requested itself; a
  visited path with a method not used yet stays under `visited`.
- **A method not used yet** below a visited path is an unseen method row.
- **Paths with parameters** keep them (`/users/{id}`). When a request in the same
  place filled them in, the row adds `seen as /users/42` and the card has a
  `Seen as` fact. The described row itself stays unseen: it was never requested.
- Remove, restore and scope work on it as on any found path.
- Replay (`Replay ffuf hits…`) leaves described operations out: a `GET` of
  `/users/{id}` is not what the file describes. The dialog says how many.

## 4. The request

- Values come from the file, in this order: `example`, the first of `examples`,
  `default`, the first of `enum`, then the type (a number in its bounds, a date, a
  UUID, …). Optional query parameters are left in: they are what is to be tested.
- `Host` and `Content-Length` are HEXE's; the file cannot name them, or add a line.
- **Credentials are placeholders** (`Authorization: Bearer TOKEN_HERE`). A stored
  credential, a session from Traffic and a project variable are never filled in: a
  `{{name}}` in the file is changed so that a cast cannot replace it.
- Recast's note above the request: `From the API description · example values`
  (`· the credential is a placeholder`).

## 5. Limits

The file is hostile input. At most 16 MiB, 2 million values after YAML aliases,
120 levels, 5,000 operations, 20 addresses, 2,048 bytes of path (what a URL may
have) and 100 parameters per operation. References are followed inside the file
only, each at most once per branch.

A few bytes of a file can be used by every property, parameter, method and path
that refers to them, so what counts is the use, not the file:

- **Work:** one budget for the whole file. Every schema, value, reference and
  parameter looked at is charged each time, also one that is then not taken.
- **Text kept:** 16 MiB for all operations together, 48 KiB for one operation's
  path, query, header and cookie values, 4 KiB for one of them, 16 KiB for a body.

What fits is kept and the form says what was left out (§2). An operation is never
dropped because the examples cost too much. Files, addresses and
schemas elsewhere are never fetched. Importing the same file twice changes nothing.
Its text is escaped everywhere and marked as untrusted in the tree.

## 6. Tree schema (rule 10)

```text
Dialog "Import API description" (value: path)                   #map/modal
└─ Field(Path) "Path" {field.complete}                          …/path

Dialog "Import API description" (value: api)                    #map/modal
├─ Paragraph <title, version, format, count>       (untrusted)  …/description
├─ Paragraph <file name or URL>                    (untrusted)  …/source
├─ Status "2 references to other files not fetched"             …/left-out
├─ ListBox "Server addresses"                                   …/servers
│  └─ ListBoxOption <address> [selected]           (untrusted)  …/server-0
└─ Field(Text) "Server address" [focused, invalid] (untrusted)  …/address
     description: the line under the field

TreeItem <path> (Map row, unseen)                               #map/tree/…
  {recast.send_to} {ritual.send_to}   sends: nothing
```

`target.import_api` and `target.import_api_response` are palette actions; neither
is on a node an agent can run. No new `HitTarget` kind, no default chord
(`keybindings.md` §3.11).

## 7. Not built

- Other importers of checklist item 3.1 (HAR, Postman, httpx and nuclei JSON).
- Descriptions split over several files (the parts are named, not read).
- WSDL and GraphQL schemas, OpenAPI callbacks and webhooks.
- The file's summary of an operation is stored and not shown yet.
- An operation's own server address: all go under the chosen one.

### Tutorial checklist: Import an API description (OPENAPI, 2026-12-30)

- Main tutorial:  none. The Map chapter teaches found paths; described ones are read the same way.
- First visit:    none. The Map tour must read the same on every project.
- Live tip:       none. The issue *API description exposed* and the Traffic row carry the action in their menus, where the need arises.
- Practice:       none.
- Last card/help: none new (the palette lists both actions; there is no chord to list).
- Data and test:  the example project already serves `/api/openapi.json`; `tutorial/headless_tests.rs` green.

---
title: Reveal insertion points
description: Show every place in a request where a value can go, move between them and open a point's menu.
sidebar:
  order: 70
---

You will show every insertion point HEXE finds in a request, step from point to point, and open the menu of one point to run a Cast or a check on it.

![Recast in insertion mode on GET /search?q=hexe&sort=name&page=1. The status line reads "INSERTION 2/20 param.value" with the hints "Tab next · Enter checks · palette › structural · s repeat · m mark · Esc leave", and the pane's legend shows "param.value q=hexe 2/9".](../../assets/shots/req-insertion-2.svg)

## Before you start

- A request in a pane that hosts insertion mode: Recast's Request pane or an opened Traffic exchange. The steps use the example project's `GET /search?q=hexe&sort=name&page=1` (row 6) in Recast.

## Steps

1. Focus the request and press <kbd>F9</kbd> (or <kbd>Alt</kbd>+<kbd>G</kbd>; also the mode menu, <kbd>F8</kbd> then <kbd>i</kbd>). Hovering a point or clicking the pane reveals the points too. The status line says `INSERTION`, and the first point is selected: `1/20 path.segment`, the path segment `search`. The legend under the request counts the value points painted in the text (`1/9`); the status line counts every point, the structural and inside ones below included (`1/20`).

   ![Insertion mode just switched on: the status line reads "INSERTION 1/20 path.segment" and the legend "path.segment path[0]=search 1/9".](../../assets/shots/req-insertion-1.svg)

   *Insertion mode on: 9 value points, the first is the path segment.*

   The mode is read-only: it never changes the bytes, and the editor does not take typing while it is on.
2. Press <kbd>Tab</kbd> (or <kbd>Right</kbd>, <kbd>l</kbd>) for the next point and <kbd>Shift</kbd>+<kbd>Tab</kbd> (or <kbd>Left</kbd>, <kbd>h</kbd>) for the previous one, in document order. <kbd>Down</kbd> / <kbd>j</kbd> and <kbd>Up</kbd> / <kbd>k</kbd> go to the nearest point on the next or previous line. One <kbd>Tab</kbd> selects `param.value q=hexe` (`2/9` in the legend).

   *The q parameter's value is selected (the picture at the top of this page).*

3. Press <kbd>m</kbd> to mark the point; <kbd>x</kbd> clears the marks. The legend counts them.

   ![The legend now reads "param.value q=hexe 2/9 1 marked (no scan-all yet)".](../../assets/shots/req-insertion-3.svg)

   *One point marked.*

   :::caution[Experimental]
   This is not finished. What works today: marking and clearing points. No action scans the marked points yet; the legend says `no scan-all yet`.
   :::

4. Press <kbd>Enter</kbd> (or <kbd>Space</kbd>, or click a point) to open the point's menu. Its title names the point's kind and how many Scanner checks fit it (`param.value · 15 checks match`). It holds the same rows as the [Quick Cast](/docs/guides/requests/quick-cast) menu: `Saved Casts`, `New Cast from file…`, `New Cast…`, `Ask Apprentice…`, `Checks for param.value · 15 ▸` (run one check on this point), and `Checks with recipe ▸` (a quick scan of the point with a saved Transmuter recipe; `none` while you have no saved recipe).

   ![The point menu over Recast, titled "param.value · 15 checks match": Saved Casts with the built-in Casts, New Cast from file…, New Cast…, Ask Apprentice…, Checks for param.value · 12, and Checks with recipe, none.](../../assets/shots/req-insertion-4.svg)

   *The point's menu; Enter on a Cast starts it at once.*

5. Choose a row and press <kbd>Enter</kbd>, or <kbd>Esc</kbd> to close the menu. After you have run a check, <kbd>s</kbd> repeats the last check on the current point.
6. Press <kbd>Esc</kbd> to leave insertion mode.

<video src="/docs/clips/insertion-mode.webm" aria-label="Row 6 of Traffic is opened full width, Alt+G switches insertion mode on, Tab steps through the points of the request one by one, and Esc leaves the mode." autoplay loop muted playsinline></video>

### Structural and inside points

Two strips can appear between the request and the legend while insertion mode is on:

- **Structural** lists points that change the shape of the request rather than a value already there: swap the method, rewrite or extend the path, add a header, a parameter, a JSON member or a form field, attack a name or key. They overlap the value points, so they are not painted in the text; a narrow pane folds the strip to `Structural ▸ N`. The palette's structural actions reach them.
- **Inside** lists fields inside an encoded value, for example `prefs>theme` inside the base64 JSON of the `prefs` cookie, a JWT claim or a GraphQL argument. Selecting one names its decoded path in the legend; the checks offered are those of the value that carries it, and a value put there is encoded back layer by layer.

### Point kinds

HEXE finds these kinds of points. Ritual's position list and Cast Settings use the same names (points are named like `param.value q`).

| Where | Kinds |
|---|---|
| URL | path segment, URL parameter name and value |
| Body | form field name and value, JSON key and value, XML text and attribute, multipart name, file name and type, GraphQL argument |
| Headers | header name and value, `Host`, cookie name and value, JWT claim |
| Your own | a custom selection |

Header values are not points by default; Ritual's `Auto points including headers` adds them. A value put into a point is encoded for its place: none, URL form, URL path, JSON string or cookie. A Cast can choose `context` (this encoding) or `none`.

## Result

You know every place in the request where HEXE can put a value, and you can start a Cast or a Scanner check on any one of them from its menu. Revealing points never sends anything; only a Cast or a check you choose does.

## Next

- [Quick Cast a selection](/docs/guides/requests/quick-cast)
- [Set up and run a Ritual](/docs/guides/requests/ritual)
- [Scanner](/docs/guides/analysis/scanner)

<!-- covers: insertion.toggle, insertion.navigate, insertion.open, insertion.scan, insertion.recipe, insertion.quick_scan, insertion.mark, insertion.leave, insertion.kinds, insertion.encoding -->

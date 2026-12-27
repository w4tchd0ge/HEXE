# Scroll bar

The one scroll bar every scrolling surface draws (playtest A3, 2026-12-13:
"Scroll bars are not draggable. Make them draggable everywhere."). Before it
there was no scroll bar at all: what looked like one was the lens minimap,
whose cells were click targets and dropped a drag.

Code: `crates/hexe-tui/src/ui/kit/scrollbar.rs` (geometry, drawing),
`crates/hexe-tui/src/app_scroll_bar.rs` (the drag), `HitTarget::ScrollBar` in
`crates/hexe-tui/src/hit.rs`.

## 1. Look

```
 12 X-Row-10: value 10                 │
 13 X-Row-11: value 11                 █
 14 X-Row-12: value 12                 █
 15 X-Row-13: value 13                 │
```

| Part | Glyph | Plain (`[ui] glyphs = "plain"`) | Token |
|---|---|---|---|
| track | `│` (`─` lying) | `\|` (`-`) | `border` |
| thumb | `█` | `#` | `text_muted`; `text` in 16 colours |

- **Beside a pane divider** (the Settings Sections pane; the lists left of
  a divider: Findings, Canary, Scanner tasks, Extensions,
  `scrollbar::pane_left`) only the thumb is
  drawn: a track there reads as a second rule (batch 3 fix round). The pane
  draws no `↓ N` cue on its rule any more; the bar is the cue.
- **Editors** draw the track in `text_muted` and the thumb in `text` (bold
  without colour), so the bar shows beside dense text (≥ 3:1 on `bg`); in 16
  colours `text_muted` is bright black, so track and thumb still differ.
- A list that keeps its last cell for the bar cuts its rows one cell early
  so a cut row keeps its `…` (plugin tab lists and tables, Canary hits,
  the Apprentice thread; Findings and Settings rows end in a blank cell).
- The thumb is as long as the part in view (rounded, at least one cell) and
  touches an end of the track only when the view is at that end.
- 16 colours: the muted tokens are all bright black, so the thumb takes the
  text colour (the minimap's rule, shell.md L8). No colour: the glyph alone
  tells thumb from track.
- A bar under the pointer takes the hover style (interaction.md §11).
- The lens lists that have a **minimap** (Traffic, Logger, the Map tree) keep
  it: the minimap *is* their scroll bar, and its in-view cells are the thumb.

## 2. Where it sits (decided once)

1. **Only when the content does not fit.** A list that fits shows no bar.
2. **No reflow.** A pane's bar is drawn over the *last cell* of its rows; a
   framed overlay's bar is drawn on its right border, so it costs nothing.
   Nothing else moves. A list whose last cell holds data keeps that cell
   free while it scrolls: the Jobs, Oracle and WebSocket tables and the
   Held queue narrow their columns by one, so a cut last column keeps its
   `…` (QA-2957).
3. **The editor is the one exception**, because there the bar would hide a
   byte and a wrapped line must not rewrap under a moving thumb: it gives the
   bar a column of its own, right of the text, as soon as its content *may*
   overflow (more lines than rows; with wrap, lines plus bytes ÷ width more
   than rows — a bound, never a count of rows). The column stays, blank,
   when the bound says "may" and everything fits after all. Below 12 text
   cells the editor draws no bar.

## 3. Units, and why nothing is counted

A bar is three numbers in its owner's unit: total, view, offset. Lists and
tables use rows. The editor uses lines without wrap and **estimated rows**
with wrap (QA-2956): a wrapped line can be taller than the pane, and
counting visual rows would lay out the whole message, so the total is the
bound of §2 (every line a row, plus a row per `width` bytes) and the offset
is the byte at the top of the view scaled so that the furthest top is the
end of the track. The thumb keeps one length for the whole message (it is
an honest approximation: never larger than the real share in view) and
moves one way while the view does. Drawing and dragging are arithmetic on
those numbers, so a list of 100 000 rows costs what a list of ten does.

## 4. Mouse

| Gesture | Result |
|---|---|
| press on the thumb, drag | the view follows; the cell grabbed stays under the pointer |
| drag leaves the bar | keeps following by row (column for a lying bar) until release |
| press on the track | one page toward the pointer |
| press on a minimap, off its thumb | the view comes to the pointer, then follows |
| wheel over the bar | scrolls what the bar is on |
| right press on a pane's bar | the pane's context menu |

**Capture.** A drag that began on a bar belongs to it: no overlay, mode, tool
or other hit region sees it, whatever the pointer crosses. Losing the window
focus or a resize lets go.

**Live appends.** The bar is re-read from every frame, and a drag is absolute
(pointer → offset), so rows arriving during a drag move the content under the
thumb, never the thumb away from the pointer.

A pane is scrolled through the same call the wheel uses
(`ToolView::scroll_pane`), so the bar can do nothing the wheel cannot: no
selection moves, no traffic is sent. The palette and the project picker show
the rows that end at the selection, so there the bar moves the selection. A
context menu has a page of its own (`interaction.md` §8 rule 11, QA-MENU-1):
the bar moves the page, and only a highlight that is not on the new page comes
along; a wheel notch moves the highlight, as an arrow key does.

## 5. Keyboard

The bar adds no key and takes no focus. Every surface keeps its scroll keys
(`nav.up`/`nav.down`, `nav.page_up`/`nav.page_down`, `nav.top`/`nav.bottom`,
the wheel's `mouse.scroll`); the bar shows where they put the view.

## 6. Sizes

- 80×24 and wide: the same bar; only the track length differs.
- A track of one cell is all thumb and cannot be dragged (the wheel and the
  keys still scroll).
- Too-small terminal: no panes, no bars.

## 7. Surfaces

Wired (bar drawn, draggable, pages, wheel):

- every embedded message editor and viewer (Recast request and response,
  the Traffic and Logger peek, Held, WebSocket message, Map contents and card
  preview, Ritual template and result, Scanner detail, Findings viewer,
  Oracle detail, Canary detail, Transmuter panels and recipe input/output,
  the Scry tab), and the Scry overlay's two side-by-side editors (recorded
  as parts of the overlay; a drag on one bar brings the other side to the
  same place on its own bar, QA-2955);
- Traffic and Logger lists (the minimap; the plain bar where no minimap is
  drawn), the Map tree (the same);
- the Held queue, the WebSocket message list, the Jobs table, the Oracle
  interactions table;
- the Findings list and detail, the Ritual results table and the Payloads
  and Options forms, the Settings sections and rows, the Canary list and
  hits, the Apprentice thread and detail, the Map card and the Services
  host list, plugin tab lists and tables, the Jobs output without wrap
  (batch 3 integration);
- the help overlay, the command palette, the project picker, context menus
  and their submenus when they are taller than the screen, a review dialog
  whose body scrolls.

- (batch 3 A3 "everywhere", 2026-12-13) the Scanner tasks and issues lists,
  the Extensions list and the Apprentice inbox: their view is the rows
  that end at the selection, so the bar **moves the selection** (as the
  palette's does; `scrollbar::select_for`): a drag to offset *k* selects
  row *k + view − 1*, a selection already shown at the top stays when the
  bar goes back to the top;
- the views that scroll by wrapped row, with the bar in **lines** (in
  results for the Jobs Results view): the Jobs output with wrap on and the
  Jobs Results view, the Extensions detail, plugin text and key/value
  panes, the Render view's text. A drag shows line *k* at the top (its
  first row); the end of the track is the line the last screenful starts
  at. The Jobs views, the Extensions detail and the Render view take a
  column of their own for the bar while their text may overflow (as the
  editor, §2.3); plugin text panes use their right padding cell;
- the scope rule list and the Credentials list (`scroll_pane`, rows);
- the Apprentice Activity, Cage and Memory views (rows);
- overlays (on the frame's right border; `Action::ScrollTo`): the Space,
  navigation and mode menus when taller than the screen (they too show the
  rows that end at the selection, so the bar moves the selection,
  `quick_menu::select_for_view`; a drag runs no row), the findings menu
  (list and detail; the selection comes along into the view), the
  Apprentice window (on its frame) and sheet (in the cell its rows leave
  free while the exchange overflows), the first-start walkthrough body and
  the terminal list (the cursor comes along; it is not a choice), the
  plugin consent dialog's body (it scrolls only; its `↑` / `↓ N more` cues
  keep their cells, and a press on the bar presses no button).

Not wired, and why (the wheel and the keys scroll them as before; QA-2975):

- the Render view's page screenshot: the picture is drawn by the
  terminal's graphics protocol over its cells, so a bar there would be
  covered or would have to shrink the picture by a column (its scaling
  and the pan step change with it); the footer names the position;
- the Extensions detail with no plugin selected (only the activity log,
  as a plain paragraph) and a plugin text line taller than its pane (a bar
  in lines has no line to move to; the wheel scrolls its rows);
- the two forms that scroll to their focus or caret: the scan parameters
  field list (its `▲`/`▼` marks on the frame) and the entity editor's note
  (its `↑ N above` / `↓ N more` line): there the view is where the caret
  is, and a bar would move the caret;
- a horizontal bar: the widget draws and drags one, no pane records one yet
  (the editor without wrap is the first candidate; QA-2954).

Batch 3's new surfaces need none: the Map's `Remove…` form has a fixed
height, the save prompt's completion names sit on its one note row, the
method picker is a context menu (menus have their bar), and Jobs find
marks matches in the output, which has its bar.

## Tree schema

A scroll bar is not a node of its own: it is the **scrollbar part** of the
scrollable node it belongs to (`docs/arch/semantic-tree.md` §9: the layout
map's `(Rect, NodeId, Part)` with `Part::Scrollbar`).

```text
<any scrollable node> value=«offset/total» {ScrollUp, ScrollDown, ScrollIntoView}
   part scrollbar  → drag = SetValue(offset) on the node; track press = ScrollUp/ScrollDown by a page
```

- Roles: none added. Keys: none added.
- Actions on the node: the scroll actions it already has; the bar adds
  `SetValue(offset)`, a `Read` action (it moves the view only), so agents may
  use it.
- Target-controlled text: none (the bar shows numbers, never content).
- Until the tree covers a surface, the part is `HitTarget::ScrollBar`
  (the one hit kind this adds; `Node(NodeId)` + `Part::Scrollbar` replaces it).

## Tutorial checklist

- Main tutorial:  none (scrolling is not a step; the bar is a standard control)
- First visit:    none
- Live tip:       none
- Practice:       none
- Last card/help: the help overlay's Mouse notes gain the row `Scroll with a scroll bar · Drag the thumb / Click the track` (built)
- Data and test:  not needed

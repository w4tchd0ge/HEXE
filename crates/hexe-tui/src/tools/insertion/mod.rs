//! Insertion-reveal mode (M6, `docs/ux/menu-layout.md` §4): the app-level modal
//! that overlays a request's discovered insertion points and opens the
//! checks∩context dropdown on one (built by the shared fuzz-menu builder,
//! [`crate::tools::quick_cast::menu`]). It is not a tool tab; it attaches to whatever
//! request editor is focused (Recast, Proxy detail), so the single [`InsertionView`]
//! lives in `AppState` and is driven through [`Action::Insertion`](crate::action::Action::Insertion).
//!
//! The view is **read-only** for its lifetime (rule 2: entering never alters
//! bytes). It holds the discovered [`InsertionPoint`]s, which one is *hot*
//! (hover / keyboard cursor), which are *marked*, and the last check run (so
//! `s` repeats it). Rendering stays pure: the app paints [`OverlayKind::Candidate`]
//! on the host editor and records one [`HitTarget::Point`] per visible cell-run.
//!
//! SC4: the request's **structural** points (method, whole path, appended
//! header / parameter / member / field, raw JSON value, names and keys) are
//! discovered too but never painted in the text; they live in the
//! [`structural`] strip under it. One index space covers both: `0..n` are
//! the value points, `n..n + m` the structural ones (what
//! [`HitTarget::Point`] carries), so the dropdown, marks and scans act on
//! either the same way.
//!
//! SC7: the **layered** points (inside an encoded value: a JSON field in a
//! base64 cookie, a JWT claim, a GraphQL argument) come after them in the
//! same index space (`n + m..n + m + k`) and live in the [`inside`] strip;
//! their span is the whole carrier, which the hot one lights. Discovery
//! runs every registered detector (hexe's own and the plugins'), so a plugin
//! point is attributed (`ᵖ`, `plugin <id>`).

pub mod actions;
pub mod inside;
pub mod structural;

#[cfg(test)]
mod inside_tests;
#[cfg(test)]
mod structural_tests;
#[cfg(test)]
mod tests;

use hexe_core::http::Span;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};
use hexe_core::plugin::{PluginRegistry, PointSource};

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span as TextSpan};

pub use self::actions::InsertionCmd;
use crate::editor::{Editor, Overlay, OverlayKind};
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::proxy::columns;
use crate::tools::tab::TabId;
use crate::tools::PointsOn;

/// The live insertion-reveal state (one per app, attached to a request pane).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertionView {
    /// The host tool's tab.
    tool: TabId,
    /// The pane index within the host tool.
    pane: usize,
    /// Which of the tool's requests the points are in (none: a view built
    /// by hand, which follows nothing).
    on: Option<PointsOn>,
    /// The request the points were discovered in (their spans index it);
    /// Send to Ritual takes it from here, whatever pane has focus now.
    request: hexe_core::http::HttpMessage,
    /// The discovered points, document order (validated non-overlapping by
    /// discovery).
    points: Vec<InsertionPoint>,
    /// The structural points (SC4), grouped by [`structural::Family`] in
    /// request order; index `points.len() + j` in the shared index space.
    structural: Vec<InsertionPoint>,
    /// The layered points (SC7), request order; index
    /// `points.len() + structural.len() + j` in the shared index space.
    layered: Vec<InsertionPoint>,
    /// Which plugin found a point (none for a built-in one).
    sources: Vec<PointSource>,
    /// A detector stopped at the layered-point cap.
    capped: bool,
    /// Where `insertion.inside` returns to, and the last hot layered point.
    inside_from: usize,
    last_layered: usize,
    /// The request's path (the `path.suffix` legend names it).
    path: String,
    /// The last hot value point and structural point, for
    /// `insertion.structural` jumping back and forth.
    last_value: usize,
    last_structural: usize,
    /// The zero-based line each point starts on (for line-wise nav), in
    /// lock-step with `points`.
    lines: Vec<usize>,
    /// The hot point (hover / keyboard cursor).
    hot: usize,
    /// Points the user marked for a multi-point scan.
    marked: Vec<usize>,
    /// The last check id run from the dropdown (for `s` quick-scan repeat).
    last_check: Option<String>,
    /// The saved recipe armed for the dropdown's quick scans (TX-T9), by
    /// library name.
    recipe: Option<String>,
    /// Why the last quick scan sent nothing, in full (QA-TX9-T1), shown in
    /// the legend until the next scan.
    notice: Option<String>,
}

impl InsertionView {
    /// Discovers the points in `msg` (header values and the structural
    /// points included) and builds a view attached to `tool`/`pane`. `None`
    /// when the request has no insertion points, so the mode never opens
    /// empty.
    #[cfg(test)]
    pub fn discover(tool: TabId, pane: usize, msg: &hexe_core::http::HttpMessage) -> Option<Self> {
        Self::discover_in(tool, pane, msg, None)
    }

    /// [`Self::discover`] with the plugins' detectors of `registry` too
    /// (SC7.a: built-in points win an overlap; layered points apart).
    pub fn discover_in(
        tool: TabId,
        pane: usize,
        msg: &hexe_core::http::HttpMessage,
        registry: Option<&PluginRegistry>,
    ) -> Option<Self> {
        let options = DiscoverOptions {
            headers: true,
            host: true,
            structural: true,
        };
        let found = discover_with(msg, options);
        let all = hexe_core::plugin::discover_all_points_with_builtins(registry, msg, options);
        // A detector's point of a structural family (the XML prolog, SC7
        // review S3) goes on the Structural strip, not among the values.
        let (lifted, points): (Vec<InsertionPoint>, Vec<InsertionPoint>) = all
            .points
            .into_iter()
            .partition(|p| structural::Family::of(&p.context).is_some());
        let layered = all.layered;
        // Grouped by family (stable: instances keep their request order).
        let mut structural: Vec<InsertionPoint> = found
            .structural
            .into_iter()
            .filter(|p| structural::Family::of(&p.context).is_some())
            .collect();
        for p in lifted {
            if !structural
                .iter()
                .any(|s| s.span == p.span && s.context == p.context)
            {
                structural.push(p);
            }
        }
        structural.sort_by_key(|p| structural::Family::of(&p.context));
        if points.is_empty() && structural.is_empty() && layered.is_empty() {
            return None;
        }
        let path = msg
            .request_line()
            .map(|l| String::from_utf8_lossy(msg.span_bytes(l.path)).into_owned())
            .unwrap_or_default();
        let bytes = msg.as_bytes();
        let lines = points
            .iter()
            .map(|p| line_of(bytes, p.span.start))
            .collect();
        Some(Self {
            tool,
            pane,
            on: None,
            request: msg.clone(),
            points,
            structural,
            layered,
            sources: all.sources,
            capped: all.capped,
            inside_from: 0,
            last_layered: 0,
            path,
            last_value: 0,
            last_structural: 0,
            lines,
            hot: 0,
            marked: Vec::new(),
            last_check: None,
            recipe: None,
            notice: None,
        })
    }

    /// The request the points were discovered in.
    pub fn request(&self) -> &hexe_core::http::HttpMessage {
        &self.request
    }

    /// Which of the tool's requests the points are in.
    pub fn on(&self) -> Option<PointsOn> {
        self.on
    }

    /// Ties the view to one of the tool's requests.
    pub fn set_on(&mut self, on: PointsOn) {
        self.on = Some(on);
    }

    /// The host tool's tab.
    pub fn tool(&self) -> TabId {
        self.tool
    }

    /// The host pane index.
    pub fn pane(&self) -> usize {
        self.pane
    }

    /// The discovered points (used by tests and future callers).
    #[allow(dead_code)]
    pub fn points(&self) -> &[InsertionPoint] {
        &self.points
    }

    /// The hot point's index.
    #[allow(dead_code)]
    pub fn hot(&self) -> usize {
        self.hot
    }

    /// The structural points (SC4), grouped by family.
    #[allow(dead_code)]
    pub fn structural(&self) -> &[InsertionPoint] {
        &self.structural
    }

    /// The layered points (SC7), request order.
    pub fn layered(&self) -> &[InsertionPoint] {
        &self.layered
    }

    /// Value, structural and layered points together (the shared index
    /// space).
    pub fn total(&self) -> usize {
        self.points.len() + self.structural.len() + self.layered.len()
    }

    /// Where the layered points start in the shared index space.
    fn layered_base(&self) -> usize {
        self.points.len() + self.structural.len()
    }

    /// The point at `index` of the shared index space.
    pub fn point_at(&self, index: usize) -> Option<&InsertionPoint> {
        let n = self.points.len();
        self.points
            .get(index)
            .or_else(|| self.structural.get(index.checked_sub(n)?))
            .or_else(|| self.layered.get(index.checked_sub(self.layered_base())?))
    }

    /// The hot layered point's index in [`Self::layered`], if the hot
    /// point is a layered one.
    pub fn hot_layered(&self) -> Option<usize> {
        self.hot
            .checked_sub(self.layered_base())
            .filter(|j| *j < self.layered.len())
    }

    /// The plugin that found `point`, `None` for a built-in one.
    pub fn plugin_of(&self, point: &InsertionPoint) -> Option<&str> {
        self.sources
            .iter()
            .find(|s| s.span == point.span && s.name == point.name)
            .map(|s| s.plugin.as_str())
    }

    /// `insertion.inside`: from any other point to the Inside strip (the
    /// last hot layered point, else its first), from the strip back to
    /// where the jump came from. False when there is nowhere to go.
    pub fn jump_inside(&mut self) -> bool {
        if self.layered.is_empty() {
            return false;
        }
        match self.hot_layered() {
            Some(j) => {
                self.last_layered = j;
                if self.inside_from < self.layered_base() {
                    self.hot = self.inside_from;
                    true
                } else {
                    false
                }
            }
            None => {
                self.inside_from = self.hot;
                self.hot = self.layered_base() + self.last_layered.min(self.layered.len() - 1);
                true
            }
        }
    }

    /// The Inside strip's chips (one per layered point, request order).
    pub fn inside_chips(&self) -> Vec<inside::Chip> {
        let base = self.layered_base();
        let hot = self.hot_layered();
        self.layered
            .iter()
            .enumerate()
            .map(|(j, p)| inside::Chip {
                index: j,
                name: p.name.clone(),
                hot: hot == Some(j),
                marked: self.is_marked(base + j),
                plugin: self.plugin_of(p).is_some(),
            })
            .collect()
    }

    /// The hot point, if any.
    pub fn hot_point(&self) -> Option<&InsertionPoint> {
        self.point_at(self.hot)
    }

    /// The hot structural point's index in [`Self::structural`], if the hot
    /// point is a structural one.
    pub fn hot_structural(&self) -> Option<usize> {
        self.hot
            .checked_sub(self.points.len())
            .filter(|j| *j < self.structural.len())
    }

    /// Makes point `index` hot (no-op if out of range).
    pub fn set_hot(&mut self, index: usize) {
        if index < self.total() {
            self.hot = index;
        }
    }

    /// Moves the hot **value** point by `delta`, clamped to the ends (a
    /// structural hot point steps from the last value point). Tests only:
    /// the keys walk every point ([`Self::walk`]).
    #[cfg(test)]
    pub fn step(&mut self, delta: i32) {
        let n = self.points.len();
        if n == 0 {
            return;
        }
        let from = self.hot.min(n - 1);
        let max = (n - 1) as i64;
        let next = i64::from(i32::try_from(from).unwrap_or(i32::MAX)) + i64::from(delta);
        self.hot = next.clamp(0, max) as usize;
    }

    /// `insertion.next` / `prev` (§2 Keyboard): walks **every** point, the
    /// value points first, then the strip's chips left to right (each
    /// family's instances in turn), wrapping at either end.
    pub fn walk(&mut self, forward: bool) {
        let total = self.total();
        if total == 0 {
            return;
        }
        self.hot = if forward {
            (self.hot + 1) % total
        } else {
            (self.hot + total - 1) % total
        };
    }

    /// `insertion.structural`: from a value point to the strip (the last hot
    /// structural point, else its first), from the strip back to the last
    /// hot value point. False when there is nowhere to go.
    pub fn jump_structural(&mut self) -> bool {
        let n = self.points.len();
        match self.hot_structural() {
            Some(j) if n > 0 => {
                self.last_structural = j;
                self.hot = self.last_value.min(n - 1);
                true
            }
            Some(_) => false,
            None if self.structural.is_empty() => false,
            None => {
                self.last_value = self.hot;
                self.hot = n + self.last_structural.min(self.structural.len() - 1);
                true
            }
        }
    }

    /// The strip's chips (one per family present, in request order).
    pub fn chips(&self) -> Vec<structural::Chip> {
        let hot = self.hot_structural();
        let n = self.points.len();
        let mut out: Vec<structural::Chip> = Vec::new();
        for (j, p) in self.structural.iter().enumerate() {
            let Some(family) = structural::Family::of(&p.context) else {
                continue;
            };
            let marked = self.is_marked(n + j);
            match out.last_mut() {
                Some(c) if c.family == family => {
                    c.count += 1;
                    c.hot |= hot == Some(j);
                    c.marked |= marked;
                }
                _ => out.push(structural::Chip {
                    family,
                    start: j,
                    count: 1,
                    hot: hot == Some(j),
                    marked,
                }),
            }
        }
        out
    }

    /// The shared index a click on chip `chip` opens: the family's hot
    /// instance if it has one, else its first.
    pub fn chip_index(&self, chip: &structural::Chip) -> usize {
        let n = self.points.len();
        match self.hot_structural() {
            Some(j) if (chip.start..chip.start + chip.count).contains(&j) => n + j,
            _ => n + chip.start,
        }
    }

    /// Moves the hot point to the nearest point on the next line (`forward`)
    /// or the previous line (`!forward`); a no-op when there is none
    /// (keybindings §3.2, `insertion.line_next`/`line_prev`). "Nearest" is
    /// the closest line in that direction, then the first point on it.
    pub fn step_line(&mut self, forward: bool) {
        let Some(&cur) = self.lines.get(self.hot) else {
            return;
        };
        // The best candidate line in the chosen direction, and the index of
        // its first point (document order).
        let mut best: Option<(usize, usize)> = None;
        for (i, &line) in self.lines.iter().enumerate() {
            let candidate = if forward { line > cur } else { line < cur };
            if !candidate {
                continue;
            }
            // Closer to `cur` wins; ties keep the first point met.
            let closer = match best {
                None => true,
                Some((bl, _)) if forward => line < bl,
                Some((bl, _)) => line > bl,
            };
            if closer {
                best = Some((line, i));
            }
        }
        if let Some((_, i)) = best {
            self.hot = i;
        }
    }

    /// Toggles the hot point's mark.
    pub fn toggle_mark(&mut self) {
        if let Some(pos) = self.marked.iter().position(|m| *m == self.hot) {
            self.marked.remove(pos);
        } else {
            self.marked.push(self.hot);
        }
    }

    /// Clears every mark.
    pub fn clear_marks(&mut self) {
        self.marked.clear();
    }

    /// True if point `index` is marked.
    pub fn is_marked(&self, index: usize) -> bool {
        self.marked.contains(&index)
    }

    /// The last check id run from the dropdown.
    pub fn last_check(&self) -> Option<&str> {
        self.last_check.as_deref()
    }

    /// Remembers the last check run (for `s`).
    pub fn set_last_check(&mut self, id: impl Into<String>) {
        self.last_check = Some(id.into());
    }

    /// The saved recipe armed for quick scans (TX-T9), by library name.
    pub fn recipe(&self) -> Option<&str> {
        self.recipe.as_deref()
    }

    /// Arms (or with `None` disarms) a saved recipe for quick scans.
    pub fn set_recipe(&mut self, recipe: Option<String>) {
        self.recipe = recipe;
        self.notice = None;
    }

    /// Why the last quick scan sent nothing, if it did not.
    #[cfg(test)]
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Sets (or clears) [`Self::notice`].
    pub fn set_notice(&mut self, notice: Option<String>) {
        self.notice = notice;
    }

    /// The byte spans of every point (for the editor's point-cell hit map).
    pub fn spans(&self) -> Vec<Span> {
        self.points.iter().map(|p| p.span).collect()
    }

    /// The candidate overlays to paint on the host editor: every value point
    /// is a [`OverlayKind::Candidate`], the hot one `hot`, marked ones
    /// `marked`. A hot structural point with bytes under it (method, path,
    /// raw value, a name) is lit transiently on top, so exactly one point is
    /// hot on screen; an empty one (an append, the suffix) is named by the
    /// legend instead.
    pub fn overlays(&self) -> Vec<Overlay> {
        let mut out: Vec<Overlay> = self
            .points
            .iter()
            .enumerate()
            .map(|(i, p)| Overlay {
                span: p.span,
                kind: OverlayKind::Candidate {
                    hot: i == self.hot,
                    marked: self.is_marked(i),
                },
            })
            .collect();
        let hot_extra = self
            .hot_structural()
            .and_then(|j| self.structural.get(j))
            .or_else(|| self.hot_layered().and_then(|j| self.layered.get(j)));
        if let Some(p) = hot_extra {
            if !p.span.is_empty() {
                out.push(Overlay {
                    span: p.span,
                    kind: OverlayKind::Candidate {
                        hot: true,
                        marked: self.is_marked(self.hot),
                    },
                });
            }
        }
        out
    }

    /// The legend line under the pane: the hot point's taxonomy label and its
    /// `name=value`, so users learn the vocabulary the checks use (§4.4).
    #[cfg(test)]
    pub fn legend_line(&self, theme: &Theme) -> Line<'static> {
        self.legend_line_fit(theme, u16::MAX)
    }

    /// [`Self::legend_line`] for a row of `width` cells: a structural
    /// point's clause drops first, its label never (§4).
    pub fn legend_line_fit(&self, theme: &Theme, width: u16) -> Line<'static> {
        let Some(point) = self.hot_point() else {
            return Line::from(TextSpan::styled(" no insertion points", theme.muted()));
        };
        if self.hot_structural().is_some() {
            return self.structural_legend(point, theme, width);
        }
        if self.hot_layered().is_some() {
            return self.layered_legend(point, theme, width);
        }
        let value = fit_bytes(&point.base_value, 24);
        // Marking is kept for the future multi-point scan; that runner is not
        // built yet, so the legend says so rather than leaving `m`/`x` feeling
        // like dead keys (QA-1131).
        let plugin_mark = match self.plugin_of(point) {
            None => "",
            Some(_)
                if matches!(
                    theme.depth(),
                    crate::theme::Depth::None | crate::theme::Depth::C16
                ) =>
            {
                " p"
            }
            Some(_) => "ᵖ",
        };
        let marked = if self.marked.is_empty() {
            String::new()
        } else {
            format!("  {} marked (no scan-all yet)", self.marked.len())
        };
        Line::from(vec![
            TextSpan::styled(
                format!(" {}", point.context.taxonomy()),
                theme.accented().add_modifier(Modifier::BOLD),
            ),
            // SC7 §3: a plugin's point carries its mark after the name.
            TextSpan::styled(
                format!("  {}{plugin_mark}={value}", columns::clean(&point.name)),
                theme.muted(),
            ),
            TextSpan::styled(
                format!("   {}/{}{marked}", self.hot + 1, self.points.len()),
                theme.muted(),
            ),
            // U10: `s` repeats the last check with the armed recipe.
            TextSpan::styled(
                self.recipe
                    .as_deref()
                    .map(|r| format!("  · recipe {r}"))
                    .unwrap_or_default(),
                theme.muted(),
            ),
            TextSpan::styled(
                self.plugin_of(point)
                    .map(|id| format!(" · plugin {id}"))
                    .unwrap_or_default(),
                theme.muted(),
            ),
            TextSpan::styled(
                self.notice
                    .as_deref()
                    .map(|n| format!("  ! {n}"))
                    .unwrap_or_default(),
                Style::default().fg(theme.warn),
            ),
        ])
    }

    /// The legend for a hot layered point (§3): `<label> <path>` then the
    /// muted clause, the decoded value and `plugin <id>`; the clause drops
    /// first, then the middle layers collapse to `…`, the label never.
    fn layered_legend(&self, point: &InsertionPoint, theme: &Theme, width: u16) -> Line<'static> {
        let ascii = theme.depth() == crate::theme::Depth::None;
        let label = point.context.taxonomy();
        let Some(path) = inside::path(point) else {
            return Line::from(TextSpan::styled(format!(" {label}"), theme.accented()));
        };
        let w = |s: &str| u16::try_from(TextSpan::raw(s).width()).unwrap_or(u16::MAX);
        // §3: the clause drops first, then the middle layers collapse to
        // `…`; the label never drops (QA-2805).
        let full = format!(" {label} {}", columns::clean(&path.text(ascii)));
        let short = format!(" {label} {}", columns::clean(&path.short(ascii)));
        let clause = format!(" · {}", columns::clean(&inside::clause(point)));
        let fits = |head: &str, tail: &str| w(head).saturating_add(w(tail)) <= width;
        // A collapsed path never keeps the clause (it went first).
        let (head, clause) = if fits(&full, "") {
            (full, clause)
        } else {
            (short, String::new())
        };
        let value = format!("  ={}", fit_bytes(&inside::decoded_value(point), 40));
        let plugin = self
            .plugin_of(point)
            .map(|id| format!(" · plugin {id}"))
            .unwrap_or_default();
        let mut used = w(&head);
        let mut spans = vec![TextSpan::styled(
            head,
            theme.accented().add_modifier(Modifier::BOLD),
        )];
        for extra in [clause, value, plugin] {
            if extra.is_empty() {
                continue;
            }
            if used.saturating_add(w(&extra)) <= width {
                used = used.saturating_add(w(&extra));
                spans.push(TextSpan::styled(extra, theme.muted()));
            }
        }
        if let Some(n) = &self.notice {
            spans.push(TextSpan::styled(
                format!("  ! {n}"),
                Style::default().fg(theme.warn),
            ));
        }
        Line::from(spans)
    }

    /// The legend for a hot structural point: `<label> <subject> · <clause>`
    /// plus the position, the clause dropped first when narrow.
    fn structural_legend(
        &self,
        point: &InsertionPoint,
        theme: &Theme,
        width: u16,
    ) -> Line<'static> {
        let subject = structural::subject(point, &self.path);
        let subject = fit_value(&subject, 24);
        let head = if subject.is_empty() {
            format!(" {}", point.context.taxonomy())
        } else {
            format!(" {} {subject}", point.context.taxonomy())
        };
        let clause = format!(" · {}", structural::clause(point));
        let marked = if self.is_marked(self.hot) { " [+]" } else { "" };
        let pos = format!(
            "   {}/{}{marked}",
            self.hot + 1 - self.points.len(),
            self.structural.len()
        );
        let w = |s: &str| u16::try_from(TextSpan::raw(s).width()).unwrap_or(u16::MAX);
        let mut spans = vec![TextSpan::styled(
            head.clone(),
            theme.accented().add_modifier(Modifier::BOLD),
        )];
        if w(&head).saturating_add(w(&clause)) <= width {
            spans.push(TextSpan::styled(clause.clone(), theme.muted()));
            if w(&head).saturating_add(w(&clause)).saturating_add(w(&pos)) <= width {
                spans.push(TextSpan::styled(pos, theme.muted()));
            }
        }
        if let Some(n) = &self.notice {
            spans.push(TextSpan::styled(
                format!("  ! {n}"),
                Style::default().fg(theme.warn),
            ));
        }
        Line::from(spans)
    }

    /// Draws the Structural strip into `row` (the host editor's reserved
    /// footer) and records its hit targets: each chip a [`HitTarget::Point`]
    /// (hover makes it hot, a click opens its dropdown), the label (or the
    /// compact `Structural ▸ N`) a [`HitTarget::Button`] opening the
    /// families menu. Nothing without structural points.
    pub fn render_strip(
        &self,
        row: ratatui::layout::Rect,
        compact: bool,
        theme: &Theme,
        buf: &mut ratatui::buffer::Buffer,
        hits: &mut HitMap,
    ) {
        let chips = self.chips();
        if chips.is_empty() || row.width == 0 || row.height == 0 {
            return;
        }
        // SC7 §6: with an Inside strip under it, the Structural strip
        // yields first (its compact form keeps the label on screen).
        let compact = compact
            || (!self.layered.is_empty() && !structural::full_fits(&chips, row.width, theme));
        let layout = structural::layout(&chips, row.width, compact, theme);
        let bar = theme.base().bg(theme.surface);
        buf.set_style(row, bar);
        buf.set_line(row.x, row.y, &layout.line, row.width);
        let rect = |x: u16, w: u16| {
            ratatui::layout::Rect::new(row.x.saturating_add(x), row.y, w, 1).intersection(row)
        };
        // The tutorial's anchor: the whole strip, label or not (§2
        // give-way may drop the label first).
        let used = layout
            .chips
            .last()
            .map_or(0, |(x, w, _)| x.saturating_add(*w))
            .max(layout.label.map_or(0, |(x, w)| x.saturating_add(w)));
        hits.name(
            rect(0, used),
            crate::tutorial::anchor::Region::StructuralStrip,
        );
        if let Some((x, w)) = layout.label {
            let r = rect(x, w);
            hits.push(
                r,
                HitTarget::Button(Box::new(crate::action::Action::Insertion(
                    InsertionCmd::Families,
                ))),
            );
        }
        for (x, w, i) in layout.chips {
            let Some(chip) = chips.get(i) else {
                continue;
            };
            hits.push(
                rect(x, w),
                HitTarget::Point {
                    tool: self.tool,
                    pane: self.pane,
                    index: self.chip_index(chip),
                },
            );
        }
    }

    /// Draws the Inside strip into `row` (SC7 §2) and records its hit
    /// targets: each chip a [`HitTarget::Point`], the label, the `+N more`
    /// chip and the compact `Inside ▸ N` a [`HitTarget::Button`] opening the
    /// all-points menu. Nothing without layered points.
    pub fn render_inside_strip(
        &self,
        row: ratatui::layout::Rect,
        compact: bool,
        theme: &Theme,
        buf: &mut ratatui::buffer::Buffer,
        hits: &mut HitMap,
    ) {
        let chips = self.inside_chips();
        if chips.is_empty() || row.width == 0 || row.height == 0 {
            return;
        }
        let layout = inside::layout(&chips, row.width, compact, self.capped, theme);
        let bar = theme.base().bg(theme.surface);
        buf.set_style(row, bar);
        buf.set_line(row.x, row.y, &layout.line, row.width);
        let rect = |x: u16, w: u16| {
            ratatui::layout::Rect::new(row.x.saturating_add(x), row.y, w, 1).intersection(row)
        };
        let used = layout
            .chips
            .iter()
            .map(|(x, w, _)| x.saturating_add(*w))
            .chain(layout.more.map(|(x, w)| x.saturating_add(w)))
            .chain(layout.label.map(|(x, w)| x.saturating_add(w)))
            .max()
            .unwrap_or(0);
        hits.name(rect(0, used), crate::tutorial::anchor::Region::InsideStrip);
        let menu = || {
            HitTarget::Button(Box::new(crate::action::Action::Insertion(
                InsertionCmd::InsidePoints,
            )))
        };
        if let Some((x, w)) = layout.label {
            hits.push(rect(x, w), menu());
        }
        if let Some((x, w)) = layout.more {
            hits.push(rect(x, w), menu());
        }
        let base = self.layered_base();
        for (x, w, i) in layout.chips {
            let Some(chip) = chips.get(i) else {
                continue;
            };
            hits.push(
                rect(x, w),
                HitTarget::Point {
                    tool: self.tool,
                    pane: self.pane,
                    index: base + chip.index,
                },
            );
        }
    }

    /// The menu of every layered point (§2: the Inside label, `+N more`,
    /// the compact strip): rows named by point, the carrier right.
    pub fn inside_menu(&self) -> crate::menu::Menu {
        use crate::menu::{Entry, Item, Menu};
        let base = self.layered_base();
        let entries = self
            .layered
            .iter()
            .enumerate()
            .map(|(j, p)| {
                let mut label = crate::tools::proxy::columns::clean(&p.name);
                if self.plugin_of(p).is_some() {
                    label.push('ᵖ');
                }
                Entry::Item(
                    Item::new(crate::action::Action::InsertionOpenAt(base + j))
                        .label(label)
                        .note(format!(
                            "{} {}",
                            p.context.taxonomy(),
                            inside::carrier_name(p)
                        )),
                )
            })
            .collect();
        let mut menu = Menu::new(entries);
        menu.title = Some(inside::LABEL.to_owned());
        menu
    }

    /// The families menu (§2 give-way: the compact strip's click, or
    /// `insertion.structural` on a compact strip): one row per family, its
    /// instance count right, each opening its first instance's dropdown.
    pub fn families_menu(&self) -> crate::menu::Menu {
        use crate::menu::{Entry, Item, Menu};
        let entries = self
            .chips()
            .iter()
            .map(|c| {
                let mut item =
                    Item::new(crate::action::Action::InsertionOpenAt(self.chip_index(c)))
                        .label(c.family.word());
                if c.count > 1 {
                    item = item.note(format!("×{}", c.count.min(99)));
                }
                Entry::Item(item)
            })
            .collect();
        let mut menu = Menu::new(entries);
        menu.title = Some(structural::LABEL.to_owned());
        menu
    }

    /// Records one [`HitTarget::Point`] per visible cell-run of every point in
    /// `editor` (the host request editor, already rendered this frame).
    pub fn record_hits(&self, editor: &Editor, hits: &mut HitMap) {
        for (index, rect) in editor.point_cells(&self.spans()) {
            hits.push(
                rect,
                HitTarget::Point {
                    tool: self.tool,
                    pane: self.pane,
                    index,
                },
            );
        }
    }
}

/// The zero-based line `offset` falls on in `bytes` (count of newlines
/// before it). Used to group points by line for line-wise navigation.
fn line_of(bytes: &[u8], offset: usize) -> usize {
    bytes
        .get(..offset.min(bytes.len()))
        .unwrap_or(bytes)
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
}

/// Cuts a value preview to `width` characters, one line. Escapes would be
/// noisy here, so control, bidi and zero-width characters become `·`.
fn fit_value(value: &str, width: usize) -> String {
    // One more than fits says whether to cut; a value can be megabytes.
    let head: String = value.chars().take(width.saturating_add(1)).collect();
    let clean = columns::clean(&head);
    if clean.chars().count() <= width {
        clean
    } else {
        let mut s: String = clean.chars().take(width.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

/// [`fit_value`] of raw bytes, reading only as many as can show (this runs
/// every frame).
fn fit_bytes(value: &[u8], width: usize) -> String {
    // A character is at most four bytes; the spare ones keep a character
    // split at the end out of the preview.
    let most = width.saturating_mul(4).saturating_add(8);
    let head = value.get(..most).unwrap_or(value);
    fit_value(&String::from_utf8_lossy(head), width)
}

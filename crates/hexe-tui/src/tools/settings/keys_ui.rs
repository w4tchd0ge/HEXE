//! The keymap editor inside Settings (J2): its actions, the capture and
//! the writes. The pure part is [`super::keys`]; drawing is
//! [`super::keys_render`].
//!
//! Every input arrives as an [`Action`]. While a capture waits for its key
//! the app reads keys raw ([`Modal::captures_keys`](crate::tools::Modal::captures_keys)),
//! so they come as [`Action::CapturedKey`]; Esc and any click cancel it.
//! The review that follows is driven by the ordinary Settings keys
//! (`Enter`, `←` `→`, `Esc`) and its buttons.

use super::keys::{self, Capture, CaptureButton, KeyRow, Review, Slot, Stage};
use super::model::Row;
use super::{
    Also, AppRequest, ConfigFile, Handled, Origin, Settings, SettingsApi, Target, ToolCx, Write,
    FIELDS, SECTIONS,
};
use crate::action::{Action, CapturedKey, SettingsCmd};
use crate::config::edit::KeyEdit;
use crate::config::KeyLabels;
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::{label, Context, KeyChord, Keymap, Mods};
use crate::menu::{Entry, Item, Menu};
use crate::toast::ToastLevel;
use crate::tools::recast::input::{InputOutcome, LineInput};

impl Settings {
    // ---- state read by rendering and tests --------------------------------

    /// The live keymap (defaults plus `keymap.toml`), once loaded.
    pub fn live_keymap(&self) -> Option<&Keymap> {
        self.config.as_ref().map(|c| &c.keymap)
    }

    /// How key labels are written (`[ui] key_labels`).
    pub fn key_labels(&self) -> KeyLabels {
        self.config
            .as_ref()
            .map(|c| c.settings.ui.key_labels)
            .unwrap_or_default()
    }

    /// True while the keymap search field is open.
    pub fn keys_searching(&self) -> bool {
        self.section == super::SectionId::Keymap && self.keys.search.is_some()
    }

    /// The selected binding row.
    pub fn key_row(&self) -> Option<KeyRow> {
        match self.selected()? {
            Row::Binding(i) => self.keys.rows.get(i).cloned(),
            _ => None,
        }
    }

    /// The selected chip of `row`, clamped to its `+ add` chip.
    pub fn key_chip(&self, row: &KeyRow) -> usize {
        let n = self
            .live_keymap()
            .map_or(0, |k| keys::editable_chords(k, row).len());
        self.keys.chip.min(n)
    }

    /// The key a binding row's entry is written under (row errors, `…`).
    pub fn binding_dotted(row: &KeyRow) -> String {
        Self::key_target(row.ctx.name(), row.action.id(), row.action.title()).dotted()
    }

    /// True while a write of `row`'s entry is on its way.
    pub fn binding_pending(&self, row: &KeyRow) -> bool {
        let dotted = Self::binding_dotted(row);
        self.inflight
            .iter()
            .any(|f| f.write.target.dotted() == dotted)
    }

    fn key_target(table: &str, key: &str, title: &str) -> Target {
        Target {
            file: ConfigFile::Keymap,
            path: vec![table.to_owned()],
            key: key.to_owned(),
            setting: None,
            label: title.to_owned(),
        }
    }

    // ---- the keymap changed ---------------------------------------------------

    /// The (context, action id) of the selected binding row, captured so a
    /// reload can keep it selected. Read *before* [`Settings::set_config`]
    /// replaces the config: a migrated legacy entry drops its deprecation-
    /// warning rows, which would otherwise shift `self.row` onto a neighbour
    /// before [`Self::keys_config_changed`] could read it (QA-330).
    pub(super) fn keep_key_selection(&self) -> Option<(Context, &'static str)> {
        (self.section == super::SectionId::Keymap)
            .then(|| self.key_row())
            .flatten()
            .map(|r| (r.ctx, r.action.id()))
    }

    /// A (re)loaded config: rows from the new keymap; a review is judged
    /// again against it. `keep` is the selection captured by
    /// [`Self::keep_key_selection`] before the config changed.
    pub(super) fn keys_config_changed(&mut self, keep: Option<(Context, &'static str)>) {
        let Some(c) = self.config.clone() else { return };
        let chip = self.keys.chip;
        let labels = self.key_labels();
        self.keys
            .rebuild(&c.keymap, c.sources.keymap.as_deref(), labels);
        // The selected action stays selected: a bind can move its row to
        // another group (`Not bound` → `Bound here`).
        if let Some((ctx, id)) = keep {
            let rows = &self.keys.rows;
            let at = self.row_of(|r| {
                matches!(r, Row::Binding(j)
                    if rows.get(*j).is_some_and(|k| k.ctx == ctx && k.action.id() == id))
            });
            if let Some(at) = at {
                self.select_row(at);
                self.keys.chip = chip;
            }
        }
        if let Some(cap) = self.keys.capture.clone() {
            if let Stage::Review(r) = &cap.stage {
                let again = self.build_review(&cap, r.chord, r.raw.clone());
                if let Some(c) = self.keys.capture.as_mut() {
                    c.stage = Stage::Review(Box::new(again));
                }
            }
        }
    }

    fn refilter(&mut self) {
        let Some(c) = self.config.clone() else { return };
        let labels = self.key_labels();
        self.keys.refilter(&c.keymap, labels);
    }

    /// Shows context `ctx` (the context row stays selected).
    fn set_key_context(&mut self, ctx: Context) {
        if self.keys.ctx == ctx {
            return;
        }
        self.keys.ctx = ctx;
        self.keys.chip = 0;
        self.refilter();
        self.scroll = 0;
        if let Some(at) = self.row_of(|r| *r == Row::KeyContext) {
            self.row = at;
        }
        self.clamp_row();
    }

    fn step_key_context(&mut self, forward: bool) {
        let all = Context::ALL;
        let at = all.iter().position(|c| *c == self.keys.ctx).unwrap_or(0);
        let n = all.len();
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        if let Some(c) = all.get(next) {
            self.set_key_context(*c);
        }
    }

    fn row_of(&self, f: impl Fn(&Row) -> bool) -> Option<usize> {
        self.rows(self.section).iter().position(f)
    }

    // ---- actions ---------------------------------------------------------------

    /// The keymap section's handling of `action`; `None` leaves it to the
    /// generic Settings handling (focus, scrolling, Undo, the Sections
    /// pane).
    pub(super) fn keys_action(
        &mut self,
        action: &Action,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Option<Handled> {
        if self.keys.capture.is_some() {
            return self.capture_action(action, api, cx);
        }
        if self.keys.search.is_some() {
            if let Some(h) = self.search_action(action) {
                return Some(h);
            }
        }
        let fields = self.focus() == FIELDS;
        match action {
            Action::Search => {
                self.open_key_search();
                Some(Handled::Yes)
            }
            Action::Settings(cmd) => self.keys_command(*cmd, api, cx),
            Action::Confirm if fields => self.keys_command(SettingsCmd::Edit, api, cx),
            Action::Cancel if fields && !self.keys.query.is_empty() => {
                self.keys.query.clear();
                self.refilter();
                self.clamp_row();
                Some(Handled::Yes)
            }
            Action::Copy if fields => {
                let row = self.key_row()?;
                let keymap = self.live_keymap()?;
                let text: Vec<String> = keys::editable_chords(keymap, &row)
                    .iter()
                    .map(ToString::to_string)
                    .collect();
                cx.request(AppRequest::Copy {
                    text: text.join(", "),
                    what: "keys",
                });
                Some(Handled::Yes)
            }
            Action::DoubleClick(at) => {
                let Some(HitTarget::Row { pane, row, .. }) = at.target.as_ref() else {
                    return None;
                };
                if *pane != FIELDS {
                    return None;
                }
                self.panes.set_focus(FIELDS);
                self.select_row(usize::try_from(*row).ok()?);
                self.keys_command(SettingsCmd::Edit, api, cx)
            }
            _ => None,
        }
    }

    fn keys_command(
        &mut self,
        cmd: SettingsCmd,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Option<Handled> {
        let on_fields = self.focus() == FIELDS;
        let row = self.selected();
        match cmd {
            SettingsCmd::Edit | SettingsCmd::Toggle if !on_fields => None,
            SettingsCmd::Edit | SettingsCmd::Toggle => match row? {
                Row::KeyContext if cmd == SettingsCmd::Toggle => {
                    self.step_key_context(true);
                    Some(Handled::Yes)
                }
                Row::KeyContext => {
                    self.context_list(cx);
                    Some(Handled::Yes)
                }
                Row::KeySearch => {
                    self.open_key_search();
                    Some(Handled::Yes)
                }
                Row::Binding(_) => {
                    let r = self.key_row()?;
                    let chip = self.key_chip(&r);
                    let n = self
                        .live_keymap()
                        .map_or(0, |k| keys::editable_chords(k, &r).len());
                    let slot = if chip < n {
                        Slot::Replace(chip)
                    } else {
                        Slot::Add
                    };
                    self.start_capture(&r, slot, cx);
                    Some(Handled::Yes)
                }
                _ => None,
            },
            SettingsCmd::NextValue
            | SettingsCmd::NextValueBig
            | SettingsCmd::PrevValue
            | SettingsCmd::PrevValueBig => {
                let forward = matches!(cmd, SettingsCmd::NextValue | SettingsCmd::NextValueBig);
                self.panes.set_focus(FIELDS);
                match row? {
                    Row::KeyContext => {
                        self.step_key_context(forward);
                        Some(Handled::Yes)
                    }
                    Row::Binding(_) => {
                        let r = self.key_row()?;
                        let n = self
                            .live_keymap()
                            .map_or(0, |k| keys::editable_chords(k, &r).len());
                        let chip = self.key_chip(&r);
                        if forward {
                            self.keys.chip = (chip + 1).min(n);
                        } else if chip > 0 {
                            self.keys.chip = chip - 1;
                        } else {
                            // `←` on the first key goes back (§3.3).
                            self.panes.set_focus(SECTIONS);
                        }
                        Some(Handled::Yes)
                    }
                    _ if !forward => None,
                    _ => Some(Handled::Yes),
                }
            }
            SettingsCmd::Reset => {
                self.panes.set_focus(FIELDS);
                let Some(r) = self.key_row() else {
                    cx.toast("Select an action first", ToastLevel::Info);
                    return Some(Handled::Yes);
                };
                let n = self
                    .live_keymap()
                    .map_or(0, |k| keys::editable_chords(k, &r).len());
                if self.key_chip(&r) < n {
                    self.remove_key(&r, api, cx);
                } else {
                    self.reset_keys(&r, api, cx);
                }
                Some(Handled::Yes)
            }
            SettingsCmd::KeyAdd | SettingsCmd::KeyRemove | SettingsCmd::KeyReset => {
                self.panes.set_focus(FIELDS);
                let Some(r) = self.key_row() else {
                    cx.toast("Select an action first", ToastLevel::Info);
                    return Some(Handled::Yes);
                };
                match cmd {
                    SettingsCmd::KeyAdd => self.start_capture(&r, Slot::Add, cx),
                    SettingsCmd::KeyRemove => {
                        let n = self
                            .live_keymap()
                            .map_or(0, |k| keys::editable_chords(k, &r).len());
                        if self.key_chip(&r) < n {
                            self.remove_key(&r, api, cx);
                        } else {
                            cx.toast("Select one of its keys first", ToastLevel::Info);
                        }
                    }
                    _ => self.reset_keys(&r, api, cx),
                }
                Some(Handled::Yes)
            }
            SettingsCmd::KeyChip(r, c) | SettingsCmd::KeyCapture(r, c) => {
                self.panes.set_focus(FIELDS);
                self.select_row(r);
                self.keys.chip = c;
                if matches!(cmd, SettingsCmd::KeyCapture(..)) {
                    return self.keys_command(SettingsCmd::Edit, api, cx);
                }
                Some(Handled::Yes)
            }
            SettingsCmd::KeyContext(i) => {
                self.panes.set_focus(FIELDS);
                if let Some(c) = Context::ALL.get(i) {
                    self.set_key_context(*c);
                }
                Some(Handled::Yes)
            }
            SettingsCmd::KeyContextStep(forward) => {
                self.panes.set_focus(FIELDS);
                if let Some(at) = self.row_of(|r| *r == Row::KeyContext) {
                    self.select_row(at);
                }
                self.step_key_context(forward);
                Some(Handled::Yes)
            }
            SettingsCmd::CaptureButton(_) => Some(Handled::Yes),
            SettingsCmd::CopyKey => {
                let r = self.key_row()?;
                cx.request(AppRequest::Copy {
                    text: r.action.id().to_owned(),
                    what: "action id",
                });
                Some(Handled::Yes)
            }
            _ => None,
        }
    }

    /// The contexts as a menu (Enter on the context row).
    fn context_list(&mut self, cx: &mut ToolCx) {
        let entries: Vec<Entry> = Context::ALL
            .iter()
            .enumerate()
            .map(|(i, c)| {
                Item::new(Action::Settings(SettingsCmd::KeyContext(i)))
                    .label(format!("{} · [{}]", c.title(), c.name()))
                    .checked(*c == self.keys.ctx)
                    .into()
            })
            .collect();
        let mut menu = Menu::new(entries);
        menu.select_first();
        if let Some(p) = self.row_cell() {
            menu = menu.at(p);
        }
        cx.request(AppRequest::OpenOverlay(Box::new(
            crate::app::Overlay::Menu(menu),
        )));
    }

    // ---- search ------------------------------------------------------------------

    fn open_key_search(&mut self) {
        self.panes.set_focus(FIELDS);
        self.keys.search = Some(LineInput::new(&self.keys.query));
        if let Some(at) = self.row_of(|r| *r == Row::KeySearch) {
            self.select_row(at);
        }
    }

    /// An action while the search field is open; `None` closes it (the
    /// search stays) and lets the action through.
    fn search_action(&mut self, action: &Action) -> Option<Handled> {
        let line = self.keys.search.as_mut()?;
        match line.handle(action) {
            InputOutcome::Commit => self.commit_search(),
            InputOutcome::Cancel => {
                self.keys.search = None;
                self.keys.query.clear();
                self.refilter();
                self.clamp_row();
            }
            InputOutcome::Edited => {
                let text = line.text().to_owned();
                if text != self.keys.query {
                    self.keys.query = text;
                    self.refilter();
                    self.scroll = 0;
                    if let Some(at) = self.row_of(|r| *r == Row::KeySearch) {
                        self.row = at;
                    }
                }
            }
            InputOutcome::Ignored => {
                if matches!(action, Action::Settings(SettingsCmd::Edit)) {
                    self.commit_search();
                    return Some(Handled::Yes);
                }
                self.keys.search = None;
                return None;
            }
        }
        Some(Handled::Yes)
    }

    /// Closes the search field on the first match.
    fn commit_search(&mut self) {
        self.keys.search = None;
        if let Some(at) = self.row_of(|r| matches!(r, Row::Binding(_))) {
            self.select_row(at);
        }
    }

    // ---- capture -----------------------------------------------------------------

    fn start_capture(&mut self, row: &KeyRow, slot: Slot, cx: &mut ToolCx) {
        if let Some(why) = self.read_only_reason_for(ConfigFile::Keymap) {
            cx.toast(
                crate::ui::ellipsize(&format!("Read-only · {why}"), 44),
                ToastLevel::Info,
            );
            return;
        }
        if self.keymap_busy() {
            cx.toast("Saving the last change · try again", ToastLevel::Info);
            return;
        }
        self.panes.set_focus(FIELDS);
        self.keys.capture = Some(Capture {
            ctx: row.ctx,
            action: row.action.clone(),
            slot,
            stage: Stage::Waiting,
        });
    }

    fn capture_action(
        &mut self,
        action: &Action,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> Option<Handled> {
        let waiting = self.keys.waiting();
        if let Action::Settings(SettingsCmd::CaptureButton(i)) = action {
            self.press_button(*i, api, cx);
            return Some(Handled::Yes);
        }
        if waiting {
            return match action {
                Action::CapturedKey(k) => {
                    self.captured(k);
                    Some(Handled::Yes)
                }
                // A capture reached by the palette or a menu: the next key
                // is raw, so these only come from elsewhere.
                Action::Cancel => {
                    self.keys.capture = None;
                    Some(Handled::Yes)
                }
                _ => {
                    // A click, a tool switch: the capture is dropped.
                    self.keys.capture = None;
                    None
                }
            };
        }
        let n = match self.keys.capture.as_ref().map(|c| &c.stage) {
            Some(Stage::Review(r)) => r.buttons.len(),
            _ => 0,
        };
        match action {
            Action::Settings(SettingsCmd::Edit) | Action::Confirm => {
                let at = self.review().map_or(0, |r| r.selected);
                self.press_button(at, api, cx);
                Some(Handled::Yes)
            }
            Action::Settings(
                SettingsCmd::NextValue | SettingsCmd::NextValueBig | SettingsCmd::Toggle,
            )
            | Action::FocusNext => {
                self.move_button(1, n);
                Some(Handled::Yes)
            }
            Action::Settings(SettingsCmd::PrevValue | SettingsCmd::PrevValueBig)
            | Action::FocusPrev => {
                self.move_button(n.saturating_sub(1), n);
                Some(Handled::Yes)
            }
            Action::Cancel => {
                self.keys.capture = None;
                Some(Handled::Yes)
            }
            Action::Key(_)
            | Action::Paste(_)
            | Action::CapturedKey(_)
            | Action::ScrollUp
            | Action::ScrollDown
            | Action::PageUp
            | Action::PageDown
            | Action::ScrollTop
            | Action::ScrollBottom => Some(Handled::Yes),
            _ => {
                self.keys.capture = None;
                None
            }
        }
    }

    /// The open review.
    pub fn review(&self) -> Option<&Review> {
        match &self.keys.capture.as_ref()?.stage {
            Stage::Review(r) => Some(r),
            Stage::Waiting => None,
        }
    }

    fn move_button(&mut self, by: usize, n: usize) {
        if n == 0 {
            return;
        }
        if let Some(Capture {
            stage: Stage::Review(r),
            ..
        }) = self.keys.capture.as_mut()
        {
            r.selected = (r.selected + by) % n;
        }
    }

    /// The key that arrived while waiting.
    fn captured(&mut self, k: &CapturedKey) {
        let esc = KeyChord::new(Mods::NONE, Key::Esc);
        if k.chord == Some(esc) {
            self.keys.capture = None;
            return;
        }
        let Some(cap) = self.keys.capture.clone() else {
            return;
        };
        let review = self.build_review(&cap, k.chord, k.raw.clone());
        if let Some(c) = self.keys.capture.as_mut() {
            c.stage = Stage::Review(Box::new(review));
        }
    }

    /// The review of `chord` for `cap`: the analysis and each button's
    /// dry run.
    fn build_review(&self, cap: &Capture, chord: Option<KeyChord>, raw: String) -> Review {
        let plain = |raw: String, chord| Review {
            raw,
            chord,
            analysis: None,
            buttons: vec![
                (CaptureButton::Retry, Ok(())),
                (CaptureButton::Cancel, Ok(())),
            ],
            selected: 0,
        };
        let (Some(c), Some(keymap)) = (chord, self.live_keymap()) else {
            return plain(raw, chord);
        };
        let a = keys::analyse(keymap, cap.ctx, &cap.action, c);
        let buttons: Vec<(CaptureButton, Result<(), String>)> = keys::buttons_for(cap.ctx, &a)
            .into_iter()
            .map(|b| {
                let verdict = match keys::button_edits(keymap, &self.keys.user, cap, c, &b) {
                    Some(edits) => self.dry_run_keys(&edits),
                    None => Ok(()),
                };
                (b, verdict)
            })
            .collect();
        // Enter binds when that touches nothing else; a bind that unbinds
        // another action is never the default (a second Enter must not
        // take Quit's key away): `Other key` is.
        // A key that types (a letter, Space, Enter, Tab) may be pasted text
        // in a terminal without bracketed paste, its newline arriving as
        // the next Enter: then Enter cancels, and binding takes `→` and
        // Enter or a click (QA-266).
        let typed = keys::typed(c);
        let selected = buttons
            .iter()
            .position(|(b, v)| !typed && *b == CaptureButton::Bind && v.is_ok())
            .or_else(|| {
                typed
                    .then(|| {
                        buttons
                            .iter()
                            .position(|(b, _)| *b == CaptureButton::Cancel)
                    })
                    .flatten()
            })
            .or_else(|| buttons.iter().position(|(b, _)| *b == CaptureButton::Retry))
            .unwrap_or(0);
        Review {
            raw,
            chord: Some(c),
            analysis: Some(a),
            buttons,
            selected,
        }
    }

    /// True while a keymap write or the reload after a write is on its
    /// way: the keymap shown is about to change, and an edit computed from
    /// it would undo the last one (QA-263).
    fn keymap_busy(&self) -> bool {
        !self.reloads.is_empty()
            || self
                .inflight
                .iter()
                .any(|f| f.write.target.file == ConfigFile::Keymap)
    }

    /// The §5.1 rule for keymap edits, on the text in memory, plus the
    /// way-back rule ([`Self::lockout`]).
    fn dry_run_keys(&self, edits: &[KeyEdit]) -> Result<(), String> {
        let (Some(c), Some(sources)) = (&self.config, self.sources()) else {
            return Err("no config loaded".to_owned());
        };
        let text = c.sources.keymap.clone().unwrap_or_default();
        let next = keys::candidate(&text, edits).map_err(|e| e.to_string())?;
        crate::config::edit::check_candidate_file(&c.dir, &sources, ConfigFile::Keymap, &next)
            .map_err(|e| self.inline_error(&e))?;
        match self.lockout(&next) {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    /// Why `next` (a candidate `keymap.toml`) would lock the keyboard out:
    /// it takes the last key every terminal sends from Quit or the command
    /// palette in Global ([`keys::stranded`], QA-260).
    fn lockout(&self, next: &str) -> Option<String> {
        let c = self.config.as_ref()?;
        let mut sources = self.sources()?;
        sources.keymap = Some(next.to_owned());
        let after = crate::config::from_sources(&c.dir, &sources).ok()?;
        keys::stranded(&c.keymap, &after.keymap)
    }

    /// [`Self::lockout`] of `edits` applied to the text in memory.
    fn lockout_of(&self, edits: &[KeyEdit]) -> Option<String> {
        let text = self.keymap_text().unwrap_or_default();
        let next = keys::candidate(text, edits).ok()?;
        self.lockout(&next)
    }

    fn press_button(&mut self, i: usize, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(cap) = self.keys.capture.clone() else {
            return;
        };
        let Stage::Review(review) = &cap.stage else {
            // The Waiting panel's only button cancels.
            self.keys.capture = None;
            return;
        };
        let Some((button, verdict)) = review.buttons.get(i).cloned() else {
            return;
        };
        match button {
            CaptureButton::Retry => {
                if let Some(c) = self.keys.capture.as_mut() {
                    c.stage = Stage::Waiting;
                }
            }
            CaptureButton::Cancel => self.keys.capture = None,
            CaptureButton::Bind | CaptureButton::BindUnbinding(..) => {
                if let Err(why) = verdict {
                    cx.toast(
                        crate::ui::ellipsize(&format!("Not bound · {why}"), 44),
                        ToastLevel::Warn,
                    );
                    return;
                }
                let (Some(chord), Some(keymap)) = (review.chord, self.live_keymap()) else {
                    return;
                };
                let Some(edits) = keys::button_edits(keymap, &self.keys.user, &cap, chord, &button)
                else {
                    return;
                };
                let say = format!("Bound {}", label::full(&chord, self.key_labels()));
                self.keys.capture = None;
                let _ = self.keys_commit(edits, Origin::OneShot, cap.action.title(), say, api, cx);
            }
        }
    }

    // ---- writes ------------------------------------------------------------------

    /// Removes the selected key of `row`.
    fn remove_key(&mut self, row: &KeyRow, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        let Some(keymap) = self.live_keymap() else {
            return;
        };
        let chords = keys::editable_chords(keymap, row);
        let Some(chord) = chords.get(self.key_chip(row)).copied() else {
            return;
        };
        let rest = keys::without(keymap, row.ctx, &row.action, chord);
        let edits = keys::entry_edits(&self.keys.user, row.ctx, &row.action, &rest);
        let say = format!("Removed {}", label::full(&chord, self.key_labels()));
        if self.keys_commit(edits, Origin::OneShot, row.action.title(), say, api, cx) {
            self.keys.chip = self.keys.chip.saturating_sub(1);
        }
    }

    /// Resets `row`'s action in its context to the default keys.
    fn reset_keys(&mut self, row: &KeyRow, api: Option<&dyn SettingsApi>, cx: &mut ToolCx) {
        if !self.keys.overridden(row.ctx, &row.action) {
            cx.toast(
                crate::ui::ellipsize(
                    &format!("{} already has its default keys", row.action.title()),
                    44,
                ),
                ToastLevel::Info,
            );
            return;
        }
        let edits = keys::reset_edits(&self.keys.user, row.ctx, &row.action);
        let _ = self.keys_commit(
            edits,
            Origin::Reset,
            row.action.title(),
            "Reset to default".to_owned(),
            api,
            cx,
        );
    }

    /// Writes `edits` (the first is the entry the write is about) as one
    /// Settings write: dry-run, queued, undoable.
    fn keys_commit(
        &mut self,
        edits: Vec<KeyEdit>,
        origin: Origin,
        title: &str,
        say: String,
        api: Option<&dyn SettingsApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if self.keymap_busy() {
            cx.toast("Saving the last change · try again", ToastLevel::Info);
            return false;
        }
        if let Some(why) = self.lockout_of(&edits) {
            cx.toast(
                crate::ui::ellipsize(&format!("Not saved · {why}"), 60),
                ToastLevel::Warn,
            );
            return false;
        }
        let mut it = edits.into_iter();
        let Some(main) = it.next() else {
            return false;
        };
        let target_of = |e: &KeyEdit| {
            let table = e.path.first().map_or("", String::as_str);
            Self::key_target(table, &e.key, title)
        };
        let also: Vec<Also> = it
            .map(|e| {
                let target = target_of(&e);
                Also {
                    before: self.expect_of(&target),
                    target,
                    op: e.op,
                }
            })
            .collect();
        let target = target_of(&main);
        let write = Write {
            expect: self.expect_of(&target),
            target,
            op: main.op,
            origin,
            also,
            say: Some(say),
        };
        self.commit(write, api, cx)
    }

    // ---- the menu ----------------------------------------------------------------

    /// The context menu of the keymap section's selected row.
    pub(super) fn keys_menu(&self) -> Menu {
        let row = self.key_row();
        let n = match (&row, self.live_keymap()) {
            (Some(r), Some(k)) => keys::editable_chords(k, r).len(),
            _ => 0,
        };
        let on_key = row.as_ref().is_some_and(|r| self.key_chip(r) < n);
        let set = row
            .as_ref()
            .is_some_and(|r| self.keys.overridden(r.ctx, &r.action));
        let editable = row.is_some() && self.read_only_reason_for(ConfigFile::Keymap).is_none();
        let entries: Vec<Entry> = vec![
            Item::new(Action::Settings(SettingsCmd::Edit))
                .label(if on_key {
                    "Change key…"
                } else {
                    "Add key…"
                })
                .enabled_if(editable, "select an action")
                .into(),
            Item::new(Action::Settings(SettingsCmd::KeyAdd))
                .label("Add key…")
                .enabled_if(editable, "select an action")
                .into(),
            Item::new(Action::Settings(SettingsCmd::KeyRemove))
                .label("Remove key")
                .enabled_if(editable && on_key, "no key selected")
                .into(),
            Item::new(Action::Settings(SettingsCmd::KeyReset))
                .label("Reset to default")
                .enabled_if(editable && set, "not in keymap.toml")
                .into(),
            Entry::Separator,
            Item::new(Action::Copy)
                .label("Copy keys")
                .enabled_if(row.is_some(), "select an action")
                .into(),
            Item::new(Action::Settings(SettingsCmd::CopyKey))
                .label("Copy action id")
                .enabled_if(row.is_some(), "select an action")
                .into(),
            Item::new(Action::Settings(SettingsCmd::OpenFile))
                .label("Copy keymap.toml path")
                .into(),
            Entry::Separator,
            Item::new(Action::Settings(SettingsCmd::Undo))
                .enabled_if(!self.undo.is_empty(), "nothing to undo")
                .into(),
        ];
        let menu = Menu::new(entries);
        match self.row_cell() {
            Some(p) => menu.at(p),
            None => menu,
        }
    }
}

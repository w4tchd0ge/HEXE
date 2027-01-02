//! "New identity" (BK 1.1, `docs/ux/replay-as.md` §4): a name, and which of
//! a request's headers and cookies it sets, those that look like its session
//! ticked. Values are masked and in no node; saving hands an [`Identity`] of
//! the request's origin to the view.

use std::borrow::Cow;

use hexe_core::field::FieldKind;
use hexe_core::http::HttpMessage;
use hexe_core::net::Target;
use hexe_core::replay::{other_hosts, parts_of, Identity, Part, Place};
use hexe_core::tree::{
    ActionKind, ActionName, ContextName, NodeId, NodeKey, NodeSpec, NodeState, Role, TreeText,
};
use hexe_core::vars::target_key;
use ratatui::layout::Rect;

use super::tree::{act, Ids};
use crate::action::{Action, ReplayCmd};
use crate::keymap::chord::Key;
use crate::keymap::{Context, Mods};
use crate::line_input::{InputOutcome, LineInput};
use crate::tools::proxy::columns;
use crate::ui::roles::field::Look as FieldLook;
use crate::ui::roles::form::{Cue, Form as Layout, Look, Tone};
use crate::ui::roles::{Paint, PaintItem};

/// Widest the box gets.
const MAX_W: u16 = 84;
/// Rows of the box besides the parts: origin, blank, name, blank, heading;
/// blank, also, note, blank, buttons, hint.
const FIXED: u16 = 11;
/// The label column of its two text fields.
const LABEL_W: u16 = 13;
const HINT: &str = "Space ticks · Tab next field · Enter saves · Esc cancels";
/// What a key or click led to.
pub(super) enum Outcome {
    /// Still open.
    Open,
    /// Save this.
    Save(Box<Identity>),
    /// Closed.
    Cancel,
}

/// The open form.
pub(super) struct Form {
    origin: String,
    /// The `Host`s of the request that are not the origin's own.
    hosts: Vec<String>,
    name: LineInput,
    /// `session`: ticked.
    parts: Vec<Part>,
    also: LineInput,
    /// 0 the name, then the parts, then `Also remove`, Save, Cancel.
    focus: usize,
    /// Why the last Save did not.
    pub problem: Option<String>,
    /// The identities of the origin.
    known: Vec<Identity>,
}

impl std::fmt::Debug for Form {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityForm")
            .field("parts", &self.parts.len())
            .finish_non_exhaustive()
    }
}

impl Form {
    /// The form over `request` to `target`, `known` being the identities of
    /// that origin.
    pub(super) fn new(request: &HttpMessage, target: &Target, known: &[Identity]) -> Self {
        let mut parts = parts_of(request, known);
        // The proposal first; within it, and after it, the request's order.
        parts.sort_by_key(|p| !p.session);
        Self {
            origin: target_key(target),
            hosts: other_hosts(target, request),
            name: LineInput::new(""),
            parts,
            also: LineInput::new(""),
            focus: 0,
            problem: None,
            known: known.to_vec(),
        }
    }

    fn also_at(&self) -> usize {
        self.parts.len() + 1
    }

    fn save_at(&self) -> usize {
        self.parts.len() + 2
    }

    /// The text field with the keys.
    pub(super) fn input(&mut self) -> Option<&mut LineInput> {
        match self.focus {
            0 => Some(&mut self.name),
            n if n == self.also_at() => Some(&mut self.also),
            _ => None,
        }
    }

    fn step(&mut self, delta: isize) {
        let n = self.parts.len() + 4;
        self.focus = self
            .focus
            .saturating_add(n)
            .saturating_add_signed(delta)
            .checked_rem(n)
            .unwrap_or(0);
    }

    fn identity(&self) -> Identity {
        let of = |place: Place| {
            self.parts
                .iter()
                .filter(|p| p.session && p.place == place)
                .map(|p| (p.name.clone(), p.value.clone()))
                .collect()
        };
        let (mut headers, mut cookies) = (Vec::new(), Vec::new());
        let words = self.also.text().split([' ', ',']);
        for w in words.filter(|w| !w.is_empty()) {
            match w.strip_prefix("cookie:") {
                Some(c) => cookies.push(c.to_owned()),
                None => headers.push(w.to_owned()),
            }
        }
        Identity {
            name: self.name.text().trim().to_owned(),
            origins: vec![self.origin.clone()],
            hosts: self.hosts.clone(),
            headers: of(Place::Header),
            cookies: of(Place::Cookie),
            cookie_paths: Default::default(),
            remove_headers: headers,
            remove_cookies: cookies,
        }
    }

    fn save(&mut self) -> Outcome {
        if self.name.text().trim().is_empty() {
            self.problem = Some("Give it a name · admin, user".to_owned());
            self.focus = 0;
            return Outcome::Open;
        }
        match self.identity().checked() {
            Ok(i) => Outcome::Save(Box::new(i)),
            Err(e) => {
                self.problem = Some(e.to_string());
                Outcome::Open
            }
        }
    }

    fn press(&mut self) -> Outcome {
        if self.focus == self.save_at() + 1 {
            return Outcome::Cancel;
        }
        self.save()
    }

    fn tick(&mut self) {
        if let Some(p) = self
            .focus
            .checked_sub(1)
            .and_then(|i| self.parts.get_mut(i))
        {
            p.session = !p.session;
            self.problem = None;
        }
    }

    /// Handles a key or click while open.
    pub(super) fn handle(&mut self, action: &Action) -> Outcome {
        let plain = |k: Key| matches!(action, Action::Key(c) if c.mods == Mods::NONE && c.key == k);
        match action {
            Action::Cancel => return Outcome::Cancel,
            Action::FocusNext | Action::ScrollDown => self.step(1),
            Action::FocusPrev | Action::ScrollUp => self.step(-1),
            Action::Replay(ReplayCmd::FormSave) => return self.save(),
            Action::Replay(ReplayCmd::FormField(n)) => {
                self.focus = usize::from(*n).min(self.save_at() + 1);
                self.tick();
            }
            _ if plain(Key::Down) => self.step(1),
            _ if plain(Key::Up) => self.step(-1),
            _ => {
                let Some(input) = self.input() else {
                    if plain(Key::Char(' ')) {
                        if self.focus < self.also_at() {
                            self.tick();
                        } else {
                            return self.press();
                        }
                    } else if matches!(action, Action::Confirm) || plain(Key::Enter) {
                        return self.press();
                    } else if plain(Key::Esc) {
                        return Outcome::Cancel;
                    }
                    return Outcome::Open;
                };
                match input.handle(action) {
                    InputOutcome::Commit => return self.save(),
                    InputOutcome::Cancel => return Outcome::Cancel,
                    InputOutcome::Edited => self.problem = None,
                    InputOutcome::Ignored => {}
                }
            }
        }
        Outcome::Open
    }

    /// The line under the fields and whether it is a problem.
    fn note(&self) -> (String, bool) {
        if let Some(p) = &self.problem {
            return (p.clone(), true);
        }
        let name = self.name.text().trim();
        let new = self.identity();
        if self.known.iter().any(|i| i.clashes(&new)) {
            return (format!("Replaces the {name} there is"), false);
        }
        (
            "Kept in the project (0600) · sent to this origin only".to_owned(),
            false,
        )
    }

    /// The parts a window of `rows` rows shows.
    fn window(&self, rows: usize) -> std::ops::Range<usize> {
        let n = self.parts.len();
        let at = self.focus.saturating_sub(1).min(n.saturating_sub(1));
        let top = (at + 1).saturating_sub(rows).min(n.saturating_sub(rows));
        top..n.min(top + rows)
    }

    /// The focus chain: every key reaches the form as typed.
    pub(super) fn chain() -> Vec<Context> {
        vec![Context::TextInput]
    }

    /// `For https://10.0.0.5 · Host shop.test`.
    fn made_for(&self) -> String {
        format!("For {}", place(&self.origin, &self.hosts))
    }

    fn part_text(p: &Part) -> String {
        let kind = if p.place == Place::Cookie {
            "cookie"
        } else {
            "header"
        };
        format!("{kind} {}", columns::clean(&p.name))
    }

    /// The dialog's node.
    pub(super) fn node(&self, resolve: &mut Vec<(NodeId, ActionName, Action)>) -> NodeSpec {
        let id = Ids::form();
        let slot = NodeKey::slot;
        let state = |at: usize| {
            if self.focus == at {
                NodeState::FOCUSABLE | NodeState::FOCUSED
            } else {
                NodeState::FOCUSABLE
            }
        };
        let field = |n: usize| Action::Replay(ReplayCmd::FormField(u16::try_from(n).unwrap_or(0)));
        let text = Role::Field(FieldKind::Text {
            max: 512,
            default: String::new(),
            hint: String::new(),
        });
        let mut input = |key: &'static str, label: &str, value: &str, at: usize| {
            let a = act(
                resolve,
                id.child(&slot(key)),
                field(at),
                ActionKind::Primary,
            );
            NodeSpec::new(slot(key), text.clone(), TreeText::hexe(label))
                .value(TreeText::hexe(columns::clean(value)))
                .state(state(at))
                .action(a)
        };
        let name = input("name", "Name", self.name.text(), 0);
        let also = input("also", "Also remove", self.also.text(), self.also_at());
        let mut d = NodeSpec::new(slot("form"), Role::Dialog, TreeText::hexe("New identity"))
            .state(NodeState::MODAL)
            .context(ContextName::new(Context::TextInput.name()))
            .child(NodeSpec::new(
                slot("origin"),
                Role::Paragraph,
                TreeText::target(self.made_for()),
            ))
            .child(name)
            .child(NodeSpec::new(
                slot("heading"),
                Role::Paragraph,
                TreeText::hexe(if self.parts.is_empty() {
                    "The request has no header or cookie to take"
                } else {
                    "It sends these from the request"
                }),
            ));
        for (i, p) in self.parts.iter().enumerate() {
            let key = part_key(i);
            let a = act(resolve, id.child(&key), field(i + 1), ActionKind::Primary);
            d = d.child(
                NodeSpec::new(key, Role::CheckBox, TreeText::target(Self::part_text(p)))
                    .value(TreeText::hexe(if p.session {
                        "ticked"
                    } else {
                        "not ticked"
                    }))
                    .description(TreeText::hexe(format!("{} B", p.value.expose().len())))
                    .state(state(i + 1))
                    .action(a),
            );
        }
        let (note, bad) = self.note();
        d = d.child(also).child(NodeSpec::new(
            slot("note"),
            if bad { Role::Alert } else { Role::Paragraph },
            TreeText::hexe(note),
        ));
        let bar = id.child(&slot("buttons"));
        let mut row = NodeSpec::new(slot("buttons"), Role::Toolbar, TreeText::hexe("Buttons"));
        for (key, label, action, at) in [
            (
                "save",
                "Save",
                Action::Replay(ReplayCmd::FormSave),
                self.save_at(),
            ),
            ("cancel", "Cancel", Action::Cancel, self.save_at() + 1),
        ] {
            let kind = if key == "save" {
                ActionKind::Primary
            } else {
                ActionKind::Secondary
            };
            let a = act(resolve, bar.child(&slot(key)), action, kind);
            row = row.child(
                NodeSpec::new(slot(key), Role::Button, TreeText::hexe(label))
                    .state(state(at))
                    .action(a),
            );
        }
        d.child(row).child(NodeSpec::new(
            slot("hint"),
            Role::Paragraph,
            TreeText::hexe(HINT),
        ))
    }

    /// Where the form goes in `area`; `reveal` shows the values.
    pub(super) fn layout(&self, area: Rect, reveal: bool) -> Layout {
        let w = area.width.saturating_sub(2).min(MAX_W);
        let parts = u16::try_from(self.parts.len()).unwrap_or(u16::MAX);
        let h = parts.saturating_add(FIXED + 2).min(area.height);
        let mut out = Layout {
            rect: crate::tools::recast::render::place(area, w, h),
            ..Layout::default()
        };
        let inner = out.inner();
        let rows = inner.height.saturating_sub(FIXED);
        if inner.width < 24 {
            return out;
        }
        let id = Ids::form();
        let slot = NodeKey::slot;
        let line = |y: u16| Rect::new(inner.x + 1, inner.y + y, inner.width.saturating_sub(2), 1);
        let room = line(0).width;
        let text = |t: &str, tone: Tone| Look::Row {
            cue: None,
            pieces: vec![(columns::fit(t, room), tone)],
        };
        let input = |on: bool| {
            Look::Field(FieldLook {
                cue: Some(on),
                label: None,
                indent: 0,
                label_w: LABEL_W,
                cells: room.saturating_sub(2 + LABEL_W),
                underline: true,
                problem: None,
            })
        };
        let mut put = |key: NodeKey, y: u16, look: Look| {
            if y < inner.height {
                out.put(id.child(&key), line(y), look);
            }
        };
        let origin = self.made_for();
        put(slot("origin"), 0, text(&origin, Tone::Text));
        put(slot("name"), 2, input(self.focus == 0));
        put(
            slot("heading"),
            4,
            Look::Row {
                cue: None,
                pieces: Vec::new(),
            },
        );
        let mut y = 5;
        for i in self.window(usize::from(rows)) {
            let Some(p) = self.parts.get(i) else { continue };
            let value = p.value.expose();
            let shown = if reveal {
                columns::clean(value)
            } else {
                format!("••• ({} B)", value.len())
            };
            let head = format!(
                "[{}] {}  ",
                if p.session { "x" } else { " " },
                Self::part_text(p)
            );
            let head = columns::fit(&head, room.saturating_sub(2));
            let left = usize::from(room.saturating_sub(2)).saturating_sub(columns::cells(&head));
            let shown = columns::fit(&shown, u16::try_from(left).unwrap_or(0));
            put(
                part_key(i),
                y,
                Look::Row {
                    cue: Some(Cue::focus(self.focus == i + 1)),
                    pieces: vec![(head, Tone::Text), (shown, Tone::Muted)],
                },
            );
            y += 1;
        }
        let (note, bad) = self.note();
        put(slot("also"), y + 1, input(self.focus == self.also_at()));
        let tone = if bad { Tone::Danger } else { Tone::Muted };
        put(slot("note"), y + 2, text(&note, tone));
        put(
            slot("buttons"),
            y + 4,
            Look::Buttons {
                lead: String::new(),
            },
        );
        put(slot("hint"), y + 5, text(HINT, Tone::Muted));
        out
    }

    /// Its two text inputs, for the role to draw.
    pub(super) fn paint<'a>(&'a self, paint: &mut Paint<'a>) {
        let id = Ids::form();
        for (key, input) in [("name", &self.name), ("also", &self.also)] {
            paint.put(id.child(&NodeKey::slot(key)), PaintItem::Input(input));
        }
    }
}

fn part_key(i: usize) -> NodeKey {
    NodeKey::Slot(Cow::Owned(format!("part-{i}")))
}

/// `https://10.0.0.5 · Host shop.test`.
pub(super) fn place(origin: &str, hosts: &[String]) -> String {
    let mut out = columns::clean(origin);
    if !hosts.is_empty() {
        out.push_str(&format!(" · Host {}", columns::clean(&hosts.join(", "))));
    }
    out
}

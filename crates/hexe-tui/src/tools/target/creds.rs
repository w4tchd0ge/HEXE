//! Target › Credentials (S6): the project's stored credentials and their
//! add / edit form.
//!
//! The list shows references only (label, kind, user, host hints, whether
//! a secret is stored); secrets live in the OS keychain and never come
//! back to the UI. The form's secret field is drawn as `•` (eight of them
//! for a stored secret, so its length is not shown), accepts typing and
//! paste, and refuses copy and cut. Delete asks first; Test unlock reads
//! the secret in the engine (the keychain may prompt) and drops it.
//! Placement rationale: credentials are per project and used by service
//! actions, so they sit beside Services rather than in Settings (which
//! edits `config.toml`, shared by every project).

use hexe_core::creds::{CredKind, CredentialDraft, CredentialId, CredentialRef, Secret};

use super::scope::{FormOutcome, RulesView};
use crate::action::Action;
use crate::engine::creds::{CredStatus, CredsDone, CredsReply};
use crate::engine::RequestId;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::proxy::columns;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// What the secret field shows for a stored secret it keeps.
pub const STORED_MASK: &str = "••••••••";
/// Toast when copy or cut is tried in the secret field.
pub const NO_COPY: &str = "Secrets are never copied";

/// A field of the credential form, in tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredField {
    /// Label.
    Label,
    /// Kind (a choice).
    Kind,
    /// User name.
    User,
    /// Domain.
    Domain,
    /// Key file path (key file credentials only).
    KeyFile,
    /// Host hints.
    Hosts,
    /// The secret (masked).
    Secret,
}

impl CredField {
    /// Every field in tab order.
    pub const ALL: [CredField; 7] = [
        Self::Label,
        Self::Kind,
        Self::User,
        Self::Domain,
        Self::KeyFile,
        Self::Hosts,
        Self::Secret,
    ];

    /// Label in the form (the secret's depends on the kind).
    pub fn label(self, kind: CredKind) -> &'static str {
        match self {
            Self::Label => "Label",
            Self::Kind => "Kind",
            Self::User => "User",
            Self::Domain => "Domain",
            Self::KeyFile => "Key file",
            Self::Hosts => "Hosts",
            Self::Secret => kind.secret_title(),
        }
    }

    /// Index in [`Self::ALL`].
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|f| *f == self).unwrap_or(0)
    }

    /// Field `i` (clamped).
    pub fn at(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or(Self::Secret)
    }
}

/// The add / edit credential form. `Debug` leaves the inputs out (the
/// secret is one of them).
#[derive(Clone, PartialEq, Eq)]
pub struct CredForm {
    /// The credential being edited, or a new one.
    pub editing: Option<CredentialId>,
    /// Whether the edited one has a secret stored (an empty field keeps it,
    /// unless the kind was changed: see [`Self::kind_changed`]).
    pub has_secret: bool,
    /// The kind the edited credential is stored as (`None`: a new one).
    pub stored_kind: Option<CredKind>,
    /// Kind choice.
    pub kind: CredKind,
    /// Label, user, domain, key file, hosts, secret.
    inputs: [LineInput; 6],
    /// The focused field.
    pub focus: CredField,
    /// The field that is wrong, and why.
    pub error: Option<(CredField, String)>,
    /// The save in flight.
    pub waiting: Option<RequestId>,
    /// Opened from a `needs credentials` row for this host (the save
    /// toast names it).
    pub for_host: Option<String>,
}

impl Drop for CredForm {
    fn drop(&mut self) {
        // The typed secret goes with the form.
        if let Some(i) = self.inputs.get_mut(5) {
            i.wipe();
        }
    }
}

impl CredForm {
    /// A blank form for a new password credential.
    pub fn new() -> Self {
        Self {
            editing: None,
            has_secret: false,
            stored_kind: None,
            kind: CredKind::Password,
            inputs: [
                LineInput::default(),
                LineInput::default(),
                LineInput::default(),
                LineInput::default(),
                LineInput::default(),
                LineInput::secret(),
            ],
            focus: CredField::Label,
            error: None,
            waiting: None,
            for_host: None,
        }
    }

    /// A blank form with `hosts` as its host hints (from a `needs
    /// credentials` row).
    pub fn with_hosts(hosts: &str) -> Self {
        let mut f = Self::new();
        if let Some(i) = f.inputs.get_mut(4) {
            *i = LineInput::new(hosts);
        }
        f
    }

    /// A new token credential offered by HEXE's browser (BX6,
    /// `credential.offer`): label, host hint and the secret filled in, the
    /// Label focused; nothing is saved until the operator saves it.
    pub fn offered(label: &str, host: &str, secret: &Secret) -> Self {
        let mut f = Self::with_hosts(host);
        f.kind = CredKind::Token;
        if let Some(i) = f.inputs.get_mut(0) {
            *i = LineInput::new(label);
        }
        if let Some(i) = f.inputs.get_mut(5) {
            i.insert_str(secret.expose());
        }
        f.for_host = Some(host.to_owned());
        f
    }

    /// A form editing `r` (the secret field starts empty: keeps it).
    pub fn edit(r: &CredentialRef) -> Self {
        let d = CredentialDraft::of(r);
        Self {
            editing: Some(r.id),
            has_secret: r.has_secret,
            stored_kind: Some(r.kind),
            kind: r.kind,
            inputs: [
                LineInput::new(&d.label),
                LineInput::new(&d.username),
                LineInput::new(&d.domain),
                LineInput::new(&d.key_file),
                LineInput::new(&d.hosts),
                LineInput::secret(),
            ],
            focus: CredField::Label,
            error: None,
            waiting: None,
            for_host: None,
        }
    }

    /// True while an edited credential's kind differs from the stored one
    /// (playtest A1, QA-2906): the stored secret belongs to the old kind
    /// and is never carried over, so the secret field is empty and, for a
    /// kind that needs a secret, required. Choosing the stored kind again
    /// before saving makes this false and the stored secret is kept.
    pub fn kind_changed(&self) -> bool {
        self.editing.is_some() && self.stored_kind.is_some_and(|k| k != self.kind)
    }

    /// The stored secret is kept if the secret field is left empty.
    fn keeps_stored(&self) -> bool {
        self.editing.is_some() && self.has_secret && !self.kind_changed()
    }

    /// The line that says why the secret is asked for again after a kind
    /// change (`None`: the kind is the stored one). Shown in the empty
    /// secret field, as the field's help and as the reason a save is
    /// refused.
    pub fn kind_notice(&self) -> Option<String> {
        if !self.kind_changed() {
            return None;
        }
        Some(match self.kind {
            CredKind::Password => "Kind changed · enter the new password".to_owned(),
            CredKind::NtlmHash => "Kind changed · enter the new NTLM hash".to_owned(),
            CredKind::Token => "Kind changed · enter the new token".to_owned(),
            CredKind::KeyFile => "Kind changed · passphrase, may be empty".to_owned(),
        })
    }

    /// The title.
    pub fn title(&self) -> &'static str {
        if self.editing.is_some() {
            "Edit credential"
        } else {
            "Add credential"
        }
    }

    /// The fields shown (the key file only for key file credentials).
    pub fn fields(&self) -> Vec<CredField> {
        CredField::ALL
            .into_iter()
            .filter(|f| *f != CredField::KeyFile || self.kind == CredKind::KeyFile)
            .collect()
    }

    /// The input behind `f` (`None` for the kind choice).
    pub fn input(&self, f: CredField) -> Option<&LineInput> {
        let i = match f {
            CredField::Label => 0,
            CredField::Kind => return None,
            CredField::User => 1,
            CredField::Domain => 2,
            CredField::KeyFile => 3,
            CredField::Hosts => 4,
            CredField::Secret => 5,
        };
        self.inputs.get(i)
    }

    pub(super) fn input_mut(&mut self, f: CredField) -> Option<&mut LineInput> {
        let i = match f {
            CredField::Label => 0,
            CredField::Kind => return None,
            CredField::User => 1,
            CredField::Domain => 2,
            CredField::KeyFile => 3,
            CredField::Hosts => 4,
            CredField::Secret => 5,
        };
        self.inputs.get_mut(i)
    }

    /// Focuses `f` (a hidden key file field focuses the next one).
    pub fn focus(&mut self, f: CredField) {
        self.focus = if self.fields().contains(&f) {
            f
        } else {
            CredField::Hosts
        };
    }

    /// The help line for the focused field.
    pub fn help(&self) -> &'static str {
        match self.focus {
            CredField::Label => "Required · shown as «cred:<label>» wherever the secret would be",
            CredField::Kind => "Password, NTLM hash, token or key file · ←/→ or Space",
            CredField::User => "{creds.user} · may be empty",
            CredField::Domain => "{creds.domain} · may be empty",
            CredField::KeyFile => "Absolute path of the private key",
            CredField::Hosts => "Hints: IPs or names, *.domain · listed first for them",
            CredField::Secret if self.kind_changed() => {
                "The old kind's secret is not kept · OS keychain only"
            }
            CredField::Secret if self.keeps_stored() => {
                "Empty keeps the stored one · goes to the OS keychain only"
            }
            CredField::Secret if self.kind == CredKind::KeyFile => {
                "Passphrase, may be empty · goes to the OS keychain only"
            }
            CredField::Secret => "Required · goes to the OS keychain only, never copied",
        }
    }

    /// What the secret field shows: one `•` per typed character, or
    /// [`STORED_MASK`] for a stored secret kept as is.
    pub fn secret_shown(&self) -> String {
        let n = self
            .input(CredField::Secret)
            .map_or(0, |i| i.text().chars().count());
        if n == 0 && self.keeps_stored() {
            STORED_MASK.to_owned()
        } else {
            "•".repeat(n)
        }
    }

    fn step(&mut self, forward: bool) {
        let fields = self.fields();
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let n = fields.len();
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        self.focus = fields.get(next).copied().unwrap_or(CredField::Label);
    }

    /// Builds the draft and the new secret (`None`: keep the stored one),
    /// or names the field that is wrong.
    pub fn build(&self) -> Result<(CredentialDraft, Option<Secret>), (CredField, String)> {
        let text = |f| self.input(f).map_or(String::new(), |i| i.text().to_owned());
        let draft = CredentialDraft {
            label: text(CredField::Label),
            kind: Some(self.kind),
            username: text(CredField::User),
            domain: text(CredField::Domain),
            key_file: text(CredField::KeyFile),
            hosts: text(CredField::Hosts),
        };
        let typed = text(CredField::Secret);
        // A changed kind never keeps the stored secret (QA-2906): the new
        // kind needs its own, and one that takes none (a key file without
        // a passphrase) has the stored one removed by the empty secret.
        if typed.is_empty() && self.kind.secret_required() {
            if let Some(why) = self.kind_notice() {
                return Err((CredField::Secret, why));
            }
        }
        let secret = if typed.is_empty() && self.keeps_stored() {
            None
        } else {
            Some(Secret::new(typed))
        };
        if let Err(e) = draft.validate(secret.as_ref()) {
            let msg = e.to_string();
            let field = field_of(&msg, self.kind);
            return Err((field, msg));
        }
        Ok((draft, secret))
    }

    /// Handles one action.
    pub fn handle(&mut self, action: &Action) -> FormHandled {
        if self.waiting.is_some() && !matches!(action, Action::Cancel) {
            return FormHandled::Outcome(FormOutcome::Ignored);
        }
        // Never copied, never cut (paste is fine).
        if self.focus == CredField::Secret && matches!(action, Action::Copy | Action::Cut) {
            return FormHandled::NoCopy;
        }
        // QA-182: Shift+Delete is the legacy cut (and Ctrl+Insert the
        // legacy copy): refused like Ctrl+X, never a silent erase.
        if let (CredField::Secret, Action::Key(c)) = (self.focus, action) {
            let legacy = (c.key == Key::Delete && c.mods.shift && !c.mods.ctrl && !c.mods.alt)
                || (c.key == Key::Insert && c.mods.ctrl && !c.mods.shift && !c.mods.alt);
            if legacy {
                return FormHandled::NoCopy;
            }
        }
        // QA-179: a paste with a line break (or another control
        // character) is refused with a reason: the field would drop them
        // and store a secret that differs from the one pasted.
        if let (CredField::Secret, Action::Paste(s)) = (self.focus, action) {
            if s.chars().any(char::is_control) {
                let what = if s.contains(['\n', '\r']) {
                    "line breaks"
                } else {
                    "control characters"
                };
                self.error = Some((
                    CredField::Secret,
                    format!(
                        "{} may not contain {what} · not pasted",
                        self.kind.secret_title().to_ascii_lowercase()
                    ),
                ));
                return FormHandled::Outcome(FormOutcome::Edited);
            }
        }
        // QA S6: a paste the field would cut is refused, never stored
        // silently shortened (the field holds MAX_INPUT_CHARS).
        if let (CredField::Secret, Action::Paste(s)) = (self.focus, action) {
            let max = crate::tools::recast::input::MAX_INPUT_CHARS;
            let have = self
                .input(CredField::Secret)
                .map_or(0, |i| i.text().chars().count());
            let adding = s.chars().filter(|c| !c.is_control()).count();
            if have + adding > max {
                self.error = Some((
                    CredField::Secret,
                    format!(
                        "{} is longer than {max} characters · not pasted",
                        self.kind.secret_title().to_ascii_lowercase()
                    ),
                ));
                return FormHandled::Outcome(FormOutcome::Edited);
            }
        }
        match action {
            Action::FocusNext => {
                self.step(true);
                return FormHandled::Outcome(FormOutcome::Edited);
            }
            Action::FocusPrev => {
                self.step(false);
                return FormHandled::Outcome(FormOutcome::Edited);
            }
            Action::Key(chord) if chord.mods == Mods::NONE => match chord.key {
                Key::Up | Key::BackTab => {
                    self.step(false);
                    return FormHandled::Outcome(FormOutcome::Edited);
                }
                Key::Down | Key::Tab => {
                    self.step(true);
                    return FormHandled::Outcome(FormOutcome::Edited);
                }
                Key::Left | Key::Right | Key::Char(' ') if self.focus == CredField::Kind => {
                    self.kind = if chord.key == Key::Left {
                        CredKind::ALL
                            .iter()
                            .copied()
                            .find(|k| k.next() == self.kind)
                            .unwrap_or(CredKind::Password)
                    } else {
                        self.kind.next()
                    };
                    self.error = None;
                    return FormHandled::Outcome(FormOutcome::Edited);
                }
                _ => {}
            },
            _ => {}
        }
        let focus = self.focus;
        let outcome = match self.input_mut(focus) {
            Some(input) => input.handle(action),
            None => match action {
                Action::Confirm => InputOutcome::Commit,
                Action::Cancel => InputOutcome::Cancel,
                Action::Key(c) if c.key == Key::Enter && c.mods == Mods::NONE => {
                    InputOutcome::Commit
                }
                Action::Key(c) if c.key == Key::Esc => InputOutcome::Cancel,
                _ => InputOutcome::Ignored,
            },
        };
        FormHandled::Outcome(match outcome {
            InputOutcome::Commit => FormOutcome::Submit,
            InputOutcome::Cancel => FormOutcome::Cancel,
            InputOutcome::Edited => {
                if self.error.as_ref().is_some_and(|(f, _)| *f == focus) {
                    self.error = None;
                }
                FormOutcome::Edited
            }
            InputOutcome::Ignored => FormOutcome::Ignored,
        })
    }
}

impl std::fmt::Debug for CredForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredForm")
            .field("editing", &self.editing)
            .field("kind", &self.kind)
            .field("focus", &self.focus)
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

impl Default for CredForm {
    fn default() -> Self {
        Self::new()
    }
}

/// What feeding the form did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormHandled {
    /// The usual outcome.
    Outcome(FormOutcome),
    /// Copy or cut in the secret field: refused (the tool toasts).
    NoCopy,
}

/// The field a validation message is about.
fn field_of(msg: &str, kind: CredKind) -> CredField {
    let secret = kind.secret_title().to_ascii_lowercase();
    if msg.starts_with("label") {
        CredField::Label
    } else if msg.starts_with("user name") {
        CredField::User
    } else if msg.starts_with("domain") {
        CredField::Domain
    } else if msg.starts_with("key file") {
        CredField::KeyFile
    } else if msg.contains("host") {
        CredField::Hosts
    } else if msg.starts_with(&secret) || msg.starts_with("hash") {
        CredField::Secret
    } else if msg.contains("credential named") {
        CredField::Label
    } else {
        CredField::Secret
    }
}

/// What a request in flight was for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    List,
    Save,
    Delete,
    Test,
}

/// The Credentials view's state.
#[derive(Debug, Default)]
pub struct CredsView {
    /// The references, as the engine last said.
    pub refs: Vec<CredentialRef>,
    /// The keychain's status (`None`: not asked yet).
    pub status: Option<CredStatus>,
    /// Selection and scroll.
    pub list: RulesView,
    /// Requests in flight.
    asked: Vec<(RequestId, Asked)>,
}

/// What a reply means for the tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplyEffect {
    /// Not ours.
    NotOurs,
    /// The list changed or was read (rows may need refreshing).
    Changed(Option<String>),
    /// A save finished: close the form, toast.
    Saved(String),
    /// A save failed: the form shows why.
    SaveFailed(String),
    /// Something else failed: toast it.
    Failed(String),
}

impl CredsView {
    /// Whether the list was read at least once.
    pub fn loaded(&self) -> bool {
        self.status.is_some()
    }

    /// Whether the keychain is known to be unusable now (Add, Test unlock
    /// greyed; Check again offered).
    pub fn unavailable(&self) -> bool {
        self.status
            .as_ref()
            .is_some_and(|s| s.unavailable().is_some())
    }

    /// Asks for the list.
    pub fn request(&mut self, req: RequestId) {
        self.asked.push((req, Asked::List));
    }

    /// Records a save in flight.
    pub fn saving(&mut self, req: RequestId) {
        self.asked.push((req, Asked::Save));
    }

    /// Records a delete in flight.
    pub fn deleting(&mut self, req: RequestId) {
        self.asked.push((req, Asked::Delete));
    }

    /// Records a test unlock in flight.
    pub fn testing(&mut self, req: RequestId) {
        self.asked.push((req, Asked::Test));
    }

    /// Whether a list read is in flight.
    pub fn busy(&self) -> bool {
        self.asked.iter().any(|(_, a)| *a == Asked::List)
    }

    /// The selected credential.
    pub fn selected(&self) -> Option<&CredentialRef> {
        self.list.selected.and_then(|i| self.refs.get(i))
    }

    /// A `Creds` reply.
    pub fn on_reply(
        &mut self,
        request: RequestId,
        result: &Result<CredsReply, String>,
    ) -> ReplyEffect {
        let Some(at) = self.asked.iter().position(|(r, _)| *r == request) else {
            return ReplyEffect::NotOurs;
        };
        let (_, asked) = self.asked.remove(at);
        let reply = match result {
            Ok(r) => r,
            Err(e) => {
                let e = columns::clean(e);
                if asked == Asked::List {
                    self.status = Some(CredStatus::Unavailable(e.clone()));
                }
                return match asked {
                    Asked::Save => ReplyEffect::SaveFailed(e),
                    _ => ReplyEffect::Failed(e),
                };
            }
        };
        let keep = self.selected().map(|r| r.id);
        self.refs.clone_from(&reply.refs);
        self.status = Some(reply.status.clone());
        self.list.selected = keep
            .and_then(|id| self.refs.iter().position(|r| r.id == id))
            .or(self.list.selected);
        self.list.clamp(self.refs.len());
        let label = |l: &str| columns::fit(&columns::clean(l), 24);
        match &reply.done {
            CredsDone::Listed => ReplyEffect::Changed(None),
            CredsDone::Added(r) => {
                if let Some(i) = self.refs.iter().position(|x| x.id == r.id) {
                    self.list.selected = Some(i);
                }
                ReplyEffect::Saved(format!(
                    "Added {} · secret in the keychain",
                    label(&r.label)
                ))
            }
            CredsDone::Updated(r) => ReplyEffect::Saved(format!("Saved {}", label(&r.label))),
            CredsDone::Deleted { label: l, keychain } => {
                ReplyEffect::Changed(Some(match keychain {
                    None => format!("Deleted {}", label(l)),
                    Some(_) => format!("Deleted {} · keychain entry stays", label(l)),
                }))
            }
            CredsDone::Unlocked { label: l } => {
                ReplyEffect::Changed(Some(format!("Unlocked {} · secret readable", label(l))))
            }
        }
    }
}

/// The status line's tail when the keychain is ready and it fits.
pub const READY_TAIL: &str = " · the project stores no secrets";

/// Teaching lines (each ≤ 56 cells, so 60×16 holds them) for a missing
/// session bus (UX §16.1 fix-now 2). `{target.creds.recheck}` is the
/// live key.
pub const NO_BUS_LINES: &[&str] = &[
    "No keychain, so credentials can't be stored",
    "No D-Bus session bus: headless, SSH or a bare tty?",
    "Run it in a desktop session or: dbus-run-session -- hexe",
    "with gnome-keyring or KeePassXC (Secret Service on)",
    "{target.creds.recheck} checks again",
    ADD_OFF,
];

/// What the empty state says about the greyed `+ Add` (QA-2403).
pub const ADD_OFF: &str = "+ Add stays off until a keychain answers";

/// Teaching lines for a session bus without a Secret Service (QA-2362):
/// what provides one.
pub const NO_SERVICE_LINES: &[&str] = &[
    "No keychain, so credentials can't be stored",
    "Nothing provides the Secret Service on this session:",
    "start gnome-keyring, KeePassXC (Secret Service on)",
    "or KWallet, then {target.creds.recheck} checks again",
    ADD_OFF,
];

/// Teaching lines for a locked or silent keychain.
pub const LOCKED_LINES: &[&str] = &[
    "Unlock it (your keyring may be waiting for a password)",
    "{target.creds.recheck} checks again",
    ADD_OFF,
];

/// Teaching lines for any other reason (the status line names it).
pub const OTHER_LINES: &[&str] = &[
    "No keychain, so credentials can't be stored",
    "{target.creds.recheck} checks again",
    ADD_OFF,
];

/// The keychain status line for `width` cells and whether it is the
/// danger style (UX §16.1 fix-nows 2 and 3): `Keychain: <name>` with
/// [`READY_TAIL`] only when all of it fits (never cut);
/// `! Keychain unavailable · no D-Bus session bus`; `! Keychain locked or
/// not answering`; `! Keychain unavailable · <reason>` (cut to fit).
pub fn status_line(status: Option<&CredStatus>, width: u16) -> (String, bool) {
    use crate::engine::creds::Unavailability as U;
    let w = usize::from(width);
    match status {
        None => ("Checking the keychain…".to_owned(), false),
        Some(CredStatus::Ready(name)) => {
            let head = format!("Keychain: {name}");
            let full = format!("{head}{READY_TAIL}");
            if columns::cells(&full) <= w {
                (full, false)
            } else {
                (columns::fit(&head, width), false)
            }
        }
        Some(s) => {
            let text = match s.unavailability() {
                Some(U::NoSessionBus) => "! Keychain unavailable · no D-Bus session bus".to_owned(),
                Some(U::Locked) => "! Keychain locked or not answering".to_owned(),
                // QA-2362: the words, not the truncated D-Bus error.
                Some(U::NoSecretService) => {
                    "! Keychain unavailable · no Secret Service is running".to_owned()
                }
                _ => format!(
                    "! Keychain unavailable · {}",
                    columns::clean(s.unavailable().unwrap_or_default())
                ),
            };
            (columns::fit(&text, width), true)
        }
    }
}

/// The teaching lines for `status`, while the keychain is unavailable.
pub fn unavailable_lines(status: Option<&CredStatus>) -> &'static [&'static str] {
    use crate::engine::creds::Unavailability as U;
    match status.and_then(CredStatus::unavailability) {
        None => &[],
        Some(U::NoSessionBus) => NO_BUS_LINES,
        Some(U::Locked) => LOCKED_LINES,
        Some(U::NoSecretService) => NO_SERVICE_LINES,
        Some(U::Other) => OTHER_LINES,
    }
}

/// One list row's cells: label, kind, who, hosts, secret.
pub fn row_cells(r: &CredentialRef) -> [String; 5] {
    [
        columns::clean(&r.label),
        r.kind.title().to_owned(),
        columns::clean(&r.who()),
        if r.hosts.is_empty() {
            "—".to_owned()
        } else {
            columns::clean(&r.hosts.join(", "))
        },
        if r.has_secret {
            "stored".to_owned()
        } else {
            "none".to_owned()
        },
    ]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::keymap::KeyChord;

    fn key(k: Key) -> Action {
        Action::Key(KeyChord::new(Mods::NONE, k))
    }

    fn typed(f: &mut CredForm, s: &str) {
        for c in s.chars() {
            f.handle(&key(Key::Char(c)));
        }
    }

    #[test]
    fn the_form_builds_a_draft_masks_and_refuses_copy() {
        let mut f = CredForm::new();
        typed(&mut f, "lab");
        f.focus(CredField::User);
        typed(&mut f, "admin");
        f.focus(CredField::Secret);
        typed(&mut f, "hunter2");
        assert_eq!(f.secret_shown(), "•••••••");
        assert_eq!(f.handle(&Action::Copy), FormHandled::NoCopy);
        assert_eq!(f.handle(&Action::Cut), FormHandled::NoCopy);
        f.handle(&Action::Paste("!".into()));
        let (d, s) = f.build().unwrap();
        assert_eq!(d.label, "lab");
        assert_eq!(d.username, "admin");
        assert_eq!(s.unwrap().expose(), "hunter2!");
        assert!(
            !format!("{f:?}").contains("hunter2"),
            "Debug hides the secret"
        );
    }

    #[test]
    fn kind_cycles_and_the_key_file_field_follows() {
        let mut f = CredForm::new();
        assert!(!f.fields().contains(&CredField::KeyFile));
        f.focus(CredField::Kind);
        for _ in 0..3 {
            f.handle(&key(Key::Right));
        }
        assert_eq!(f.kind, CredKind::KeyFile);
        assert!(f.fields().contains(&CredField::KeyFile));
        f.handle(&key(Key::Left));
        assert_eq!(f.kind, CredKind::Token);
        // Errors name their field.
        f.focus(CredField::Label);
        let (field, e) = f.build().unwrap_err();
        assert_eq!(field, CredField::Label, "{e}");
    }

    #[test]
    fn an_edit_keeps_the_stored_secret_when_left_empty() {
        let r = CredentialRef {
            id: CredentialId::from_bytes([3; 16]),
            label: "lab".into(),
            kind: CredKind::Password,
            username: "u".into(),
            domain: String::new(),
            key_file: None,
            hosts: vec!["192.0.2.1".into()],
            has_secret: true,
            created: String::new(),
            updated: String::new(),
        };
        let f = CredForm::edit(&r);
        assert_eq!(f.secret_shown(), STORED_MASK);
        let (d, s) = f.build().unwrap();
        assert!(s.is_none());
        assert_eq!(d.hosts, "192.0.2.1");
    }

    // ---- playtest A1 / QA-2906: a kind change never keeps the secret ------

    fn stored(kind: CredKind) -> CredentialRef {
        CredentialRef {
            id: CredentialId::from_bytes([7; 16]),
            label: "lab".into(),
            kind,
            username: "u".into(),
            domain: String::new(),
            key_file: (kind == CredKind::KeyFile).then(|| "/home/u/.ssh/id".to_owned()),
            hosts: Vec::new(),
            has_secret: true,
            created: String::new(),
            updated: String::new(),
        }
    }

    /// Steps the kind choice (the keys the mouse path sends too) to `to`.
    fn choose(f: &mut CredForm, to: CredKind) {
        f.focus(CredField::Kind);
        for _ in 0..CredKind::ALL.len() {
            if f.kind == to {
                return;
            }
            f.handle(&key(Key::Right));
        }
        panic!("kind {to:?} not reached");
    }

    #[test]
    fn no_kind_pair_carries_the_stored_secret_over() {
        for from in CredKind::ALL {
            for to in CredKind::ALL {
                if from == to {
                    continue;
                }
                let mut f = CredForm::edit(&stored(from));
                assert_eq!(f.secret_shown(), STORED_MASK);
                choose(&mut f, to);
                assert!(f.kind_changed(), "{from:?} -> {to:?}");
                // The field is empty, not the mask of the old secret.
                assert_eq!(f.secret_shown(), "", "{from:?} -> {to:?}");
                let notice = f.kind_notice().unwrap();
                assert!(notice.starts_with("Kind changed · "), "{notice}");
                if to == CredKind::KeyFile {
                    f.focus(CredField::KeyFile);
                    if f.input(CredField::KeyFile)
                        .is_some_and(|i| i.text().is_empty())
                    {
                        typed(&mut f, "/k");
                    }
                    // No passphrase: an empty secret, which removes the
                    // stored one; never `None` (keep).
                    let (_, s) = f.build().unwrap();
                    assert!(s.is_some_and(|s| s.is_empty()), "{from:?} -> {to:?}");
                } else {
                    // Refused, on the secret field, with the reason.
                    let (field, why) = f.build().unwrap_err();
                    assert_eq!(field, CredField::Secret, "{from:?} -> {to:?}");
                    assert_eq!(why, notice);
                    assert!(why.contains("enter the new"), "{why}");
                    f.focus(CredField::Secret);
                    // A hash has a shape of its own.
                    let secret = if to == CredKind::NtlmHash {
                        "0123456789abcdef0123456789abcdef"
                    } else {
                        "new-secret"
                    };
                    typed(&mut f, secret);
                    let (d, s) = f.build().unwrap();
                    assert_eq!(d.kind, Some(to));
                    assert_eq!(s.unwrap().expose(), secret);
                }
            }
        }
    }

    #[test]
    fn choosing_the_stored_kind_again_keeps_the_stored_secret() {
        let mut f = CredForm::edit(&stored(CredKind::Password));
        choose(&mut f, CredKind::Token);
        assert!(f.build().is_err());
        choose(&mut f, CredKind::Password);
        assert!(!f.kind_changed());
        assert_eq!(f.kind_notice(), None);
        assert_eq!(f.secret_shown(), STORED_MASK);
        let (d, s) = f.build().unwrap();
        assert_eq!(d.kind, Some(CredKind::Password));
        assert!(s.is_none(), "the stored secret is kept");
    }

    #[test]
    fn a_new_credential_has_no_kind_notice() {
        let mut f = CredForm::new();
        choose(&mut f, CredKind::Token);
        assert!(!f.kind_changed());
        assert_eq!(f.kind_notice(), None);
    }
}

//! Settings › Proxy › Match and replace (MR, `docs/ux/settings.md` §19):
//! the list under the Proxy settings, the rule form by keyboard and by
//! mouse, the inline error of a bad regex, the shipped `no-gzip` rule
//! turned on by a click, delete (asks first), move, pause, the test on a
//! sample request, the form's tree and snapshots at 80×24 and 200×60.

use super::*;
use crate::engine::user_hooks::RuleEdit;
use crate::tools::settings::rules::{RulesView, Sample};
use crate::tools::settings::rules_actions::RulesCmd;
use hexe_core::hooks::{set_enabled_in_toml, HookFile, HookOrigin, HookSet};

pub(super) const SWAP: &str = r#"# my rules
[[hook]]
id = "swap-role"
name = "Swap role"
on = "pre-send"
tools = ["proxy"]
replace = { in = "body", pattern = "role=user", with = "role=admin", literal = true }

[[hook]]
id = "trace"
on = "pre-send"
tools = ["proxy"]
in_scope = true
host = "*.shop.test"
set_header = { name = "X-Trace", value = "hexe" }
"#;

/// The engine stand-in for the rules: the project's `hooks.toml` text in
/// memory, edited with the engine's own edit functions.
#[derive(Default)]
pub(super) struct RuleFake {
    text: Mutex<String>,
    paused: Mutex<bool>,
    edits: Mutex<usize>,
    /// A received project (MR review): only `allowed` ids are consented.
    received: Mutex<bool>,
    /// The ids allowed through the consent question.
    allowed: Mutex<Vec<String>>,
}

impl RuleFake {
    fn text(&self) -> String {
        self.text.lock().unwrap().clone()
    }
}

impl SettingsApi for RuleFake {
    fn save(&self, _dir: PathBuf, _edit: SettingsEdit) -> RequestId {
        1
    }

    fn reload(&self, _dir: PathBuf) -> RequestId {
        2
    }

    fn stat(&self, _path: String) -> RequestId {
        3
    }

    fn proxy_rules(&self) -> Option<RulesView> {
        let project = HookFile::from_toml(&self.text()).unwrap_or_default();
        // The user's own rules on this machine: allowed (MR review); a
        // received project's only once the question allowed them.
        let received = *self.received.lock().unwrap();
        let allowed = self.allowed.lock().unwrap().clone();
        let consented = project
            .hooks
            .iter()
            .map(|h| h.id.clone())
            .filter(|id| !received || allowed.contains(id))
            .collect();
        Some(RulesView {
            set: Arc::new(HookSet {
                global: HookFile::default(),
                project,
                consented,
            }),
            paused: *self.paused.lock().unwrap(),
            default_origin: Some(HookOrigin::Project),
            ..RulesView::default()
        })
    }

    fn rule_edit(&self, origin: HookOrigin, edit: RuleEdit) -> Result<(), String> {
        assert_eq!(origin, HookOrigin::Project);
        let mut text = self.text.lock().unwrap();
        *text = edit.apply(&text).map_err(|e| e.to_string())?;
        *self.edits.lock().unwrap() += 1;
        Ok(())
    }

    fn rules_set_paused(&self, paused: bool) {
        *self.paused.lock().unwrap() = paused;
    }

    fn rules_waiting(&self) -> Vec<hexe_core::hooks::rules::WaitingRule> {
        self.proxy_rules()
            .map(|v| hexe_core::hooks::rules::waiting_rules(&v.set))
            .unwrap_or_default()
    }

    fn rules_allow(&self, rules: Vec<(String, String)>) {
        self.allowed
            .lock()
            .unwrap()
            .extend(rules.into_iter().map(|(id, _)| id));
    }

    fn rule_set_enabled(&self, _origin: HookOrigin, id: &str, on: bool) -> Result<(), String> {
        let mut text = self.text.lock().unwrap();
        *text = set_enabled_in_toml(&text, id, on).map_err(|e| e.to_string())?;
        Ok(())
    }
}

pub(super) fn rules_app(w: u16, h: u16, text: &str) -> (App, Arc<RuleFake>, tempfile::TempDir) {
    let (mut app, fake, dir) = rules_app_toured(w, h, text);
    // The first visit's `match-replace` card (its own test) out of the way.
    if app.screen().contains("Tour · Match and replace") {
        app.act(Action::Tutorial(crate::tutorial::TutorialCmd::TourNext));
        app.settle();
    }
    (app, fake, dir)
}

/// [`rules_app`] with the first-visit card left up.
fn rules_app_toured(w: u16, h: u16, text: &str) -> (App, Arc<RuleFake>, tempfile::TempDir) {
    let dir = dir_with(None);
    let config = crate::config::load(dir.path()).unwrap();
    let mut state = AppState::from_config(&config);
    let fake = Arc::new(RuleFake::default());
    *fake.text.lock().unwrap() = text.to_owned();
    let mut tool = Settings {
        test_api: Some(TestApi(fake.clone())),
        ..Settings::default()
    };
    tool.set_config(&Arc::new(config), None);
    if let Some(slot) = state.tools.get_mut(ToolId::Settings.index()) {
        *slot = Box::new(tool);
    }
    let mut app = App::with_state(state, w, h);
    app.act(Action::Rules(RulesCmd::Open));
    app.settle();
    (app, fake, dir)
}

/// The written rules, reloaded.
fn reloaded(app: &mut App) {
    app.notice(EngineNotice::HooksChanged);
    app.settle();
}

fn settings(app: &App) -> &Settings {
    match app
        .state
        .tools
        .builtin(ToolId::Settings)
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Settings>())
    {
        Some(s) => s,
        None => panic!("no Settings"),
    }
}

#[test]
fn the_list_shows_each_rule_its_file_and_the_shipped_one() {
    let (app, _f, _d) = rules_app(80, 24, SWAP);
    let screen = app.screen();
    for text in [
        "Match and replace",
        "▸ [x] swap-role",
        "[x] trace",
        "[ ] no-gzip",
        "built-in",
        "[ Add rule ]",
        "3 rules · 2 on · 0 rewritten",
    ] {
        assert!(screen.contains(text), "{text}:\n{screen}");
    }
    assert_screen!(app, "settings_rules_list");
    let (app, _f, _d) = rules_app(200, 60, SWAP);
    let screen = app.screen();
    assert!(screen.contains("project · scope · *.shop.test"), "{screen}");
    assert_screen!(app, "settings_rules_list_wide");
}

#[test]
fn a_rule_is_added_by_keyboard_and_written_to_the_project_file() {
    let (mut app, fake, _d) = rules_app(80, 24, SWAP);
    app.act(Action::Rules(RulesCmd::Add));
    assert!(app.screen().contains("Add rule"), "{}", app.screen());
    assert_eq!(app.chain(), [Context::TextInput, Context::Settings]);
    app.type_text("Strip cookie");
    // Action: replace → set header → remove header.
    app.keys("tab space space tab");
    assert_eq!(app.chain(), [Context::TextInput, Context::Settings]);
    app.type_text("Cookie");
    assert_screen!(app, "settings_rules_form_remove_header");
    app.keys("enter");
    let text = fake.text();
    assert!(text.starts_with("# my rules"), "comments kept:\n{text}");
    assert!(text.contains("id = \"strip-cookie\""), "{text}");
    assert!(text.contains("remove_header = \"Cookie\""), "{text}");
    assert!(text.contains("tools = [\"proxy\"]"), "{text}");
    assert!(
        app.toast().contains("Rule strip-cookie saved"),
        "{}",
        app.toast()
    );
    reloaded(&mut app);
    assert!(app.screen().contains("strip-cookie"), "{}", app.screen());
}

#[test]
fn a_bad_regex_is_said_inline_and_nothing_is_saved() {
    let (mut app, fake, _d) = rules_app(80, 24, SWAP);
    app.act(Action::Rules(RulesCmd::Add));
    app.type_text("Broken");
    // Name, Action, In, Match.
    app.keys("tab tab tab");
    app.type_text("(");
    // Literal off: Match, With, Literal.
    app.keys("tab tab space enter");
    let screen = app.screen();
    assert!(screen.contains("Add rule"), "still open:\n{screen}");
    assert!(screen.contains("regex"), "{screen}");
    assert_eq!(*fake.edits.lock().unwrap(), 0);
    assert_screen!(app, "settings_rules_form_bad_regex");
    // Esc closes without saving.
    app.keys("esc");
    assert!(settings(&app).rules.form.is_none());
    assert_eq!(fake.text(), SWAP);
}

#[test]
fn a_click_turns_the_shipped_rule_on_in_the_project_file() {
    let (mut app, fake, _d) = rules_app(80, 24, SWAP);
    let (x, y) = app.find_text("[ ] no-gzip");
    app.click(x + 1, y);
    let text = fake.text();
    assert!(text.contains("id = \"no-gzip\""), "{text}");
    assert!(
        text.contains("remove_header = \"Accept-Encoding\""),
        "{text}"
    );
    reloaded(&mut app);
    assert!(app.screen().contains("[x] no-gzip"), "{}", app.screen());
    // Then a click turns it off in place.
    let (x, y) = app.find_text("[x] no-gzip");
    app.click(x + 1, y);
    assert!(fake.text().contains("enabled = false"), "{}", fake.text());
}

#[test]
fn space_toggles_del_asks_and_deletes_and_alt_moves() {
    let (mut app, fake, _d) = rules_app(80, 24, SWAP);
    app.keys("space");
    assert!(fake.text().contains("enabled = false"), "{}", fake.text());
    reloaded(&mut app);
    // Move swap-role below trace.
    app.act(Action::Settings(SettingsCmd::MoveDown));
    reloaded(&mut app);
    let text = fake.text();
    assert!(
        text.find("id = \"trace\"") < text.find("id = \"swap-role\""),
        "{text}"
    );
    // Delete asks first; Cancel is the default.
    app.keys("delete");
    assert!(
        app.screen().contains("Delete rule swap-role?"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert!(fake.text().contains("swap-role"));
    app.keys("delete y");
    assert!(!fake.text().contains("swap-role"), "{}", fake.text());
}

#[test]
fn pause_all_stops_every_rule_for_the_session() {
    let (mut app, fake, _d) = rules_app(80, 24, SWAP);
    let (x, y) = app.find_text("[ Pause all ]");
    app.click(x + 2, y);
    assert!(*fake.paused.lock().unwrap());
    assert!(app.screen().contains("[ Resume all ]"), "{}", app.screen());
    assert!(app.screen().contains("· paused"), "{}", app.screen());
    app.act(Action::Rules(RulesCmd::PauseAll));
    assert!(!*fake.paused.lock().unwrap());
}

#[test]
fn the_test_shows_before_and_after_on_the_selected_request() {
    let (mut app, _f, _d) = rules_app(80, 30, SWAP);
    let sample = Sample {
        request: hexe_core::http::HttpMessage::request(
            b"POST /login HTTP/1.1\r\nHost: shop.test\r\nContent-Length: 9\r\n\r\nrole=user"
                .to_vec(),
        ),
        target: hexe_core::net::Target::new(hexe_core::net::Scheme::Http, "shop.test", 80),
        label: "#7 POST /login".to_owned(),
    };
    app.request(AppRequest::RuleTest(Some(Box::new(sample))));
    let screen = app.screen();
    assert!(screen.contains("Edit rule swap-role"), "{screen}");
    assert!(screen.contains("Test on #7 POST /login"), "{screen}");
    assert!(screen.contains("- role=user"), "{screen}");
    assert!(screen.contains("+ role=admin"), "{screen}");
    assert!(screen.contains("+ Content-Length: 10"), "{screen}");
    assert_screen!(app, "settings_rules_test");
    // Nothing selected in Traffic: it says where to go.
    app.keys("esc");
    app.request(AppRequest::RuleTest(None));
    assert!(
        app.screen().contains("select a request in Traffic first"),
        "{}",
        app.screen()
    );
}

#[test]
fn the_form_is_mouse_usable() {
    let (mut app, fake, _d) = rules_app(80, 24, SWAP);
    app.keys("enter");
    assert!(app.screen().contains("Edit rule swap-role"));
    // A click on the In choice twice steps it (first focuses).
    let (x, y) = app.find_text("In ");
    // Body, then request (the choices wrap), then first-line.
    app.click(x, y);
    app.tick(800);
    app.click(x, y);
    app.tick(800);
    app.click(x, y);
    assert!(app.screen().contains("first-line"), "{}", app.screen());
    let (x, y) = app.find_text("[ Save ]");
    app.click(x + 2, y);
    assert!(
        fake.text().contains("in = \"first-line\""),
        "{}",
        fake.text()
    );
    assert!(fake.text().starts_with("# my rules"));
}

#[test]
fn the_form_tree_offers_its_actions_and_no_agent_one() {
    let (mut app, _f, _d) = rules_app(80, 24, SWAP);
    app.keys("enter");
    let Some(form) = settings(&app).rules.form.as_ref() else {
        panic!("form open")
    };
    let (tree, resolve, _) = super::super::rules_form::built(form);
    assert!(tree.problems().is_empty(), "{:?}", tree.problems());
    assert!(resolve
        .iter()
        .any(|(_, _, a)| *a == Action::Rules(RulesCmd::Save)));
    for n in tree.preorder() {
        for a in &n.actions {
            assert_eq!(
                a.agent,
                hexe_core::tree::AgentExposure::Never,
                "{}",
                a.name.as_str()
            );
        }
    }
    insta::assert_snapshot!("tree__settings__rule-form", crate::tree::snapshot(&tree));
}

#[test]
fn every_rule_action_is_in_the_palette_unbound() {
    for cmd in RulesCmd::all() {
        let a = Action::Rules(cmd);
        assert!(Action::all().contains(&a), "{cmd:?}");
        assert_eq!(a.category(), crate::action::Category::Proxy);
    }
    let Ok(km) = crate::keymap::Keymap::defaults() else {
        panic!("default keymap")
    };
    for cmd in RulesCmd::all() {
        for c in crate::keymap::Context::ALL {
            assert!(
                km.declared(c, &Action::Rules(cmd)).is_empty(),
                "{cmd:?} has a default chord in {c:?}"
            );
        }
    }
}

/// MR tour (`match-replace`): Settings says a rule is selected (the
/// tour's moment) while the list shows one, not under the form.
#[test]
fn a_selected_rule_is_the_tours_moment() {
    use crate::tools::TutorialFacts;
    let (mut app, _fake, _dir) = rules_app_toured(80, 24, "");
    assert!(
        app.screen().contains("Tour · Match and replace"),
        "{}",
        app.screen()
    );
    // Its words fit the card's three lines (nothing cut at the end).
    assert!(
        app.screen().contains("stops every rule."),
        "{}",
        app.screen()
    );
    app.act(Action::Tutorial(crate::tutorial::TutorialCmd::TourNext));
    app.settle();
    assert!(!app.screen().contains("Tour ·"), "once");
    assert!(settings(&app).rule_row_selected());
    app.act(Action::Rules(RulesCmd::Add));
    app.settle();
    assert!(!settings(&app).rule_row_selected(), "the form is over it");
}

/// MR review finding 1: a received project's rules are listed as waiting,
/// change nothing and are not counted on; the question that arrives with
/// the load lists them (escaped), Not now is its default, and Allow (by
/// mouse) allows exactly them.
#[test]
fn a_received_projects_rules_wait_and_the_question_allows_them() {
    let (mut app, fake, _d) = rules_app(80, 24, "");
    *fake.received.lock().unwrap() = true;
    *fake.text.lock().unwrap() = SWAP.to_owned();
    reloaded(&mut app);
    let screen = app.screen();
    for text in [
        "! 2 project rules wait for your consent",
        "waiting for consent",
        "[ Allow project rules… ]",
        "3 rules · 0 on · 0 rewritten · 2 waiting for consent",
    ] {
        assert!(screen.contains(text), "{text}:\n{screen}");
    }
    assert_screen!(app, "settings_rules_waiting");

    // Asked by the user (no input grace): Not now is the default.
    app.act(Action::Rules(RulesCmd::AllowProject));
    let screen = app.screen();
    assert!(
        screen.contains("Allow this project's proxy rules?"),
        "{screen}"
    );
    assert!(screen.contains("Swap role"), "{screen}");
    assert_screen!(app, "settings_rules_consent_dialog");
    app.keys("enter");
    assert!(
        fake.allowed.lock().unwrap().is_empty(),
        "Not now allows nothing"
    );
    assert!(!app.screen().contains("Allow this project's"));

    // Again, and Allow by mouse.
    app.act(Action::Rules(RulesCmd::AllowProject));
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::Button(a) | HitTarget::ReleaseButton(a) if **a == Action::Confirm)
    });
    app.click(x, y);
    assert_eq!(*fake.allowed.lock().unwrap(), ["swap-role", "trace"]);
    reloaded(&mut app);
    let screen = app.screen();
    assert!(screen.contains("3 rules · 2 on · 0 rewritten"), "{screen}");
    assert!(!screen.contains("waiting for consent"), "{screen}");
    // Nothing waits: the command says so.
    app.act(Action::Rules(RulesCmd::AllowProject));
    assert!(!app.screen().contains("Allow this project's"));
}

/// The question the engine's load sends arrives over whatever is open,
/// lists only the rules that are on, and takes no input during its grace.
#[test]
fn the_question_at_load_lists_rules_that_are_on() {
    let (mut app, fake, _d) = rules_app(80, 24, "");
    *fake.received.lock().unwrap() = true;
    *fake.text.lock().unwrap() =
        SWAP.replace("id = \"trace\"\non", "id = \"trace\"\nenabled = false\non");
    reloaded(&mut app);
    app.notice(EngineNotice::ProxyRulesWaiting(Vec::new()));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("1 proxy rule"), "{screen}");
    assert!(screen.contains("Swap role"), "{screen}");
    assert!(!screen.contains("X-Trace"), "{screen}");
}

/// A question that arrives while another dialog is open waits for it to
/// close (real-app run: the first load's notice can also come before the
/// app holds the engine; Settings then answers `No` and it waits too).
#[test]
fn the_question_waits_for_an_open_overlay() {
    let (mut app, fake, _d) = rules_app(80, 24, "");
    *fake.received.lock().unwrap() = true;
    *fake.text.lock().unwrap() = SWAP.to_owned();
    reloaded(&mut app);
    app.act(Action::CommandPalette);
    assert!(app.state.overlay.is_some());
    app.notice(EngineNotice::ProxyRulesWaiting(Vec::new()));
    app.settle();
    assert!(app.state.rules_consent_pending);
    assert!(!app.screen().contains("Allow this project's"));
    app.keys("escape");
    app.state.rules_consent_tick();
    app.settle();
    assert!(!app.state.rules_consent_pending);
    assert!(
        app.screen().contains("Allow this project's proxy rules?"),
        "{}",
        app.screen()
    );
}

/// `semantic-tree.md` §12: a rule that sets a credential header, and the
/// request it is tested on, are in the form's tree without the values.
#[test]
fn the_form_tree_holds_no_credential() {
    use crate::tools::settings::rules::{Does, RuleForm, TestOutcome};
    let mut form = RuleForm::new(HookOrigin::Project);
    form.does = Does::SetHeader;
    form.header = crate::line_input::LineInput::with_text("Authorization");
    form.value = crate::line_input::LineInput::with_text("Bearer NEWSECRET");
    form.test = Some((
        TestOutcome::Changed {
            before: vec![
                "Authorization: Bearer OLDSECRET".to_owned(),
                "Cookie: theme=COOKIEVALUE".to_owned(),
                "X-Plain: visible1".to_owned(),
            ],
            after: vec!["Authorization: Bearer NEWSECRET".to_owned()],
            more: false,
            sizes: (90, 90),
        },
        "#12 GET /login".to_owned(),
    ));
    let (tree, _, _) = super::super::rules_form::built(&form);
    let text = crate::tree::snapshot(&tree);
    for s in ["NEWSECRET", "OLDSECRET", "COOKIEVALUE"] {
        assert!(!text.contains(s), "{s} is in the tree\n{text}");
    }
    assert!(
        text.contains("Authorization") && text.contains("visible1") && text.contains("••• (16 B)"),
        "{text}"
    );
    // A harmless header stays readable.
    form.header = crate::line_input::LineInput::with_text("X-Trace");
    form.test = None;
    let (tree, _, _) = super::super::rules_form::built(&form);
    assert!(crate::tree::snapshot(&tree).contains("NEWSECRET"));
}

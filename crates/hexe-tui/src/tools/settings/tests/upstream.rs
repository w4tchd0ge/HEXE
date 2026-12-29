//! Settings › Upstream proxy (`docs/ux/upstream-proxy.md` §6): a rule per
//! row over one list key, passwords that only ever go to the keychain, the
//! question before names go unchecked, and the test.

use hexe_core::net::upstream::ProxyAddr;

use super::*;
use crate::engine::upstream::{PasswordView, TestLine, UpstreamNotice};

const RULES: &str = "[upstream_proxy]\nhttps = \"socks5://me@127.0.0.1:1080\"\nrules = [\n  \"*.corp.test direct\", # the office\n  \"10.0.0.0/8 socks5://jump.test:1080\",\n]\n";

fn select_row(app: &mut App, text: &str) {
    // From the first row down.
    for _ in 0..20 {
        app.keys("k");
    }
    for _ in 0..40 {
        if app
            .screen()
            .lines()
            .any(|l| l.contains('▸') && l.contains(text))
        {
            return;
        }
        app.keys("j");
    }
    panic!("{text} not found:\n{}", app.screen());
}

fn rules_of(dir: &Path) -> Vec<String> {
    crate::config::load(dir)
        .unwrap()
        .settings
        .upstream_proxy
        .rules
}

#[test]
fn rules_are_added_edited_moved_and_removed_and_comments_stay() {
    let dir = dir_with(Some(RULES));
    let (mut app, fake) = app_on(dir.path(), 120, 40);
    open(&mut app, SectionId::UpstreamProxy);
    select_row(&mut app, "*.corp.test direct");
    assert_screen!(app, "settings_upstream_proxy");
    // Moved down, the selection goes with it; and up again.
    app.act(Action::Settings(SettingsCmd::MoveDown));
    fake.run(&mut app);
    assert_eq!(rules_of(dir.path())[1], "*.corp.test direct");
    select_row(&mut app, "*.corp.test direct");
    app.act(Action::Settings(SettingsCmd::MoveUp));
    fake.run(&mut app);
    assert_eq!(rules_of(dir.path())[0], "*.corp.test direct");
    // Added at the end.
    select_row(&mut app, "+ add rule");
    app.keys("enter");
    app.type_text("shop.test http http://127.0.0.1:3128");
    app.keys("enter");
    fake.run(&mut app);
    assert_eq!(
        rules_of(dir.path()),
        [
            "*.corp.test direct",
            "10.0.0.0/8 socks5://jump.test:1080",
            "shop.test http http://127.0.0.1:3128"
        ]
    );
    assert!(file(dir.path()).contains("direct\", # the office"));
    // Removed, and only that one; undone, the list is as it was.
    let before = file(dir.path());
    select_row(&mut app, "10.0.0.0/8");
    app.keys("delete");
    fake.run(&mut app);
    app.act(Action::Settings(SettingsCmd::Undo));
    fake.run(&mut app);
    assert_eq!(file(dir.path()), before);
    select_row(&mut app, "10.0.0.0/8");
    app.keys("delete");
    fake.run(&mut app);
    assert_eq!(rules_of(dir.path()).len(), 2);
    assert!(app.toast().contains("Rule removed"), "{}", app.toast());
    assert!(
        file(dir.path()).contains("# the office"),
        "{}",
        file(dir.path())
    );
}

#[test]
fn a_rule_that_cannot_be_read_is_not_written() {
    let dir = dir_with(Some(RULES));
    let (mut app, fake) = app_on(dir.path(), 120, 40);
    open(&mut app, SectionId::UpstreamProxy);
    select_row(&mut app, "+ add rule");
    app.keys("enter");
    app.type_text("shop.test ftp://127.0.0.1");
    app.keys("enter");
    fake.run(&mut app);
    assert_eq!(file(dir.path()), RULES);
}

#[test]
fn a_password_in_an_address_is_refused_without_repeating_it() {
    let dir = dir_with(Some(
        "[upstream_proxy]\nhttp = \"http://me:SENTINEL@127.0.0.1:3128\"\n",
    ));
    let config = crate::config::load(dir.path()).unwrap();
    let text = format!("{:?}", config.warnings);
    assert!(text.contains("[upstream_proxy] http:"), "{text}");
    assert!(!text.contains("SENTINEL"), "{text}");
}

/// UPSTREAM-5: a password somebody wrote into the file by hand is on no
/// screen and in no tree, and editing the value takes it out.
#[test]
fn a_password_in_the_file_is_not_shown_and_editing_removes_it() {
    let dir = dir_with(Some(
        "[upstream_proxy]\nhttp = \"http://me:SENTINEL@127.0.0.1:3128\"\nrules = [\n  \"*.x.test http://me:SENTINEL@proxy:3128\",\n]\n",
    ));
    let (mut app, fake) = app_on(dir.path(), 120, 40);
    app.no_panel();
    open(&mut app, SectionId::UpstreamProxy);
    let screen = app.screen();
    assert!(screen.contains("http://me:•••@127.0.0.1:3128"), "{screen}");
    assert!(screen.contains("http://me:•••@proxy:3128"), "{screen}");
    assert!(!screen.contains("SENTINEL"), "{screen}");
    let tree = super::super::tree::snapshot_of(&app.state).unwrap();
    assert!(tree.contains("proxy:3128"), "the rule is in it: {tree}");
    assert!(!tree.contains("SENTINEL"), "{tree}");
    select_row(&mut app, "*.x.test");
    app.keys("enter");
    assert!(!app.screen().contains("SENTINEL"), "{}", app.screen());
    app.keys("enter");
    fake.run(&mut app);
    assert_eq!(rules_of(dir.path()), ["*.x.test http://me@proxy:3128"]);
}

#[test]
fn a_rule_for_an_address_says_what_it_means_for_names() {
    let dir = dir_with(Some(RULES));
    let (mut app, _fake) = app_on(dir.path(), 120, 40);
    open(&mut app, SectionId::UpstreamProxy);
    select_row(&mut app, "10.0.0.0/8");
    assert!(
        app.screen().contains("Names are not looked up"),
        "{}",
        app.screen()
    );
}

/// UPSTREAM-12: the note is there while the proxy could read HTTPS.
#[test]
fn unchecked_certificates_behind_a_proxy_are_pointed_out() {
    let note = "the proxy could read HTTPS";
    for (text, shown) in [
        (RULES.to_owned(), true),
        (
            format!("[proxy]\nupstream_tls_verify = true\n{RULES}"),
            false,
        ),
        (
            "[upstream_proxy]\nhttp = \"http://127.0.0.1:1\"\nrules = [\"* direct\"]\n".to_owned(),
            false,
        ),
    ] {
        let dir = dir_with(Some(&text));
        let (mut app, _fake) = app_on(dir.path(), 120, 40);
        app.no_panel();
        open(&mut app, SectionId::UpstreamProxy);
        assert_eq!(app.screen().contains(note), shown, "{}", app.screen());
    }
}

/// UPSTREAM-10: the rules are drawn every frame and read once.
#[test]
fn rules_are_read_once_per_change() {
    let dir = dir_with(Some(RULES));
    let config = Arc::new(crate::config::load(dir.path()).unwrap());
    let mut t = Settings::default();
    t.set_config(&config, None);
    let first = t.rule_views();
    assert!(Arc::ptr_eq(&first, &t.rule_views()));
    std::fs::write(
        dir.path().join("config.toml"),
        RULES.replace("*.corp.test", "*.lab.test"),
    )
    .unwrap();
    t.set_config(&Arc::new(crate::config::load(dir.path()).unwrap()), None);
    assert!(t.rule_views()[0].shown.starts_with("*.lab.test"));
}

#[test]
fn letting_names_through_unchecked_asks_first() {
    let dir = dir_with(Some(RULES));
    let (mut app, fake) = app_on(dir.path(), 120, 40);
    open(&mut app, SectionId::UpstreamProxy);
    select(&mut app, "Allow unchecked names");
    app.keys("space");
    assert!(
        app.screen().contains("Let names through unchecked?"),
        "{}",
        app.screen()
    );
    // Cancel is the default.
    app.keys("enter");
    fake.run(&mut app);
    assert_eq!(file(dir.path()), RULES);
}

/// The engine stand-in for the keychain and the test.
#[derive(Default)]
struct UpstreamFake {
    saved: Mutex<Vec<Option<String>>>,
    tests: Mutex<usize>,
}

impl SettingsApi for UpstreamFake {
    fn save(&self, _dir: PathBuf, _edit: SettingsEdit) -> RequestId {
        1
    }

    fn reload(&self, _dir: PathBuf) -> RequestId {
        2
    }

    fn stat(&self, _path: String) -> RequestId {
        3
    }

    fn upstream_passwords(&self) -> Option<Vec<PasswordView>> {
        let proxy: ProxyAddr = "socks5://me@127.0.0.1:1080".parse().unwrap();
        Some(vec![PasswordView {
            proxy: Arc::new(proxy),
            set: Some(matches!(self.saved.lock().unwrap().last(), Some(Some(_)))),
            problem: None,
        }])
    }

    fn set_upstream_password(
        &self,
        _proxy: &ProxyAddr,
        password: Option<hexe_core::creds::Secret>,
    ) -> Option<RequestId> {
        let mut saved = self.saved.lock().unwrap();
        saved.push(password.map(|p| p.expose().to_owned()));
        Some(50)
    }

    fn test_upstream(&self) -> bool {
        *self.tests.lock().unwrap() += 1;
        true
    }
}

#[test]
fn a_password_is_masked_kept_out_of_everything_and_removed_after_a_question() {
    let dir = dir_with(Some(RULES));
    let config = crate::config::load(dir.path()).unwrap();
    let mut state = AppState::from_config(&config);
    let fake = Arc::new(UpstreamFake::default());
    let mut tool = Settings {
        test_api: Some(TestApi(fake.clone())),
        ..Settings::default()
    };
    tool.set_config(&Arc::new(config), None);
    if let Some(slot) = state.tools.get_mut(ToolId::Settings.index()) {
        *slot = Box::new(tool);
    }
    let mut app = App::with_state(state, 120, 40);
    app.act(Action::Settings(SettingsCmd::Show));
    app.settle();
    open(&mut app, SectionId::UpstreamProxy);
    select_row(&mut app, "me at socks5://127.0.0.1:1080");
    assert!(app.screen().contains("not set"), "{}", app.screen());
    app.keys("enter");
    app.type_text("SENTINEL-1");
    assert!(app.screen().contains("••••"), "{}", app.screen());
    assert!(!app.screen().contains("SENTINEL"));
    let tool = format!("{:?}", app.state.tools[ToolId::Settings.index()]);
    assert!(!tool.contains("SENTINEL"), "{tool}");
    // The larger editor masks it too, and gives it back.
    app.act(Action::FieldExpand).settle();
    assert!(matches!(
        app.state.overlay,
        Some(crate::app::Overlay::Field(_))
    ));
    assert!(app.screen().contains("••••"), "{}", app.screen());
    assert!(!app.screen().contains("SENTINEL"), "{}", app.screen());
    app.keys("enter");
    assert!(app.state.overlay.is_none());
    app.keys("enter");
    assert_eq!(*fake.saved.lock().unwrap(), [Some("SENTINEL-1".to_owned())]);
    app.notice(EngineNotice::Upstream(UpstreamNotice::PasswordSaved {
        request: 50,
        set: true,
        result: Ok(()),
    }));
    assert!(
        app.toast().contains("saved in the keychain"),
        "{}",
        app.toast()
    );
    assert_eq!(file(dir.path()), RULES);
    // Cancel is the default of the question.
    app.keys("delete");
    assert!(app.screen().contains("Remove the proxy password?"));
    app.keys("enter");
    assert_eq!(fake.saved.lock().unwrap().len(), 1);
    app.keys("delete");
    app.keys("y");
    assert_eq!(fake.saved.lock().unwrap().last(), Some(&None));
    // The test says what it found, under its button.
    select_row(&mut app, "Test the proxies");
    app.keys("enter");
    assert_eq!(*fake.tests.lock().unwrap(), 1);
    assert!(app.screen().contains("testing…"), "{}", app.screen());
    app.notice(EngineNotice::Upstream(UpstreamNotice::Tested(vec![
        TestLine {
            ok: false,
            text: "upstream proxy socks5://127.0.0.1:1080: connection refused".into(),
        },
    ])));
    assert!(
        app.screen()
            .contains("✗ upstream proxy socks5://127.0.0.1:1080"),
        "{}",
        app.screen()
    );
}

//! BX3: the remote contexts' defaults, Chrome syntax, the lint, the menu
//! body and the jump toast. BX4: intercept and scope from the browser
//! through the whole app.

use super::*;
use crate::keymap::Keymap;

fn defaults() -> Keymap {
    Keymap::defaults().unwrap_or_else(|e| panic!("{e}"))
}

fn chord(s: &str) -> KeyChord {
    s.parse().unwrap_or_else(|e| panic!("{s}: {e:?}"))
}

/// Design §7.1 and §13.2: the four shortcuts' defaults, in Chrome syntax.
#[test]
fn the_default_shortcuts_are_the_designs() {
    let s = shortcuts(&defaults());
    assert_eq!(
        s.0,
        [
            Some("Alt+G".to_owned()),
            Some("Alt+T".to_owned()),
            Some("Alt+R".to_owned()),
            Some("Alt+A".to_owned()),
        ]
    );
    assert_eq!(s, hexe_core::browser::extension::Shortcuts::default());
}

/// §3.1: the seven lens rows' letters are `[go_menu]`'s, and every letter
/// of `[browser_menu]` is one `[a-z0-9]`, unique.
#[test]
fn the_menu_letters_mirror_go_menu_and_are_unique() {
    let km = defaults();
    let letters = letters(&km);
    let mut seen = std::collections::HashSet::new();
    for r in Row::ALL {
        let l = letters
            .get(r.wire())
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("{r:?} has no letter"));
        assert!(seen.insert(l.to_owned()), "{l} twice");
        if r.lens().is_none() {
            continue;
        }
        // The `[go_menu]` row of the same lens.
        let id = match r {
            Row::Findings => "findings.show",
            Row::Apprentice => "apprentice.show",
            other => match other.wire() {
                "traffic" => "lens.traffic",
                "held" => "lens.held",
                "map" => "lens.map",
                "signals" => "lens.signals",
                _ => "lens.jobs",
            },
        };
        let action = crate::action::Action::from_id(id).unwrap_or_else(|| panic!("{id}"));
        let go = km
            .declared(Context::GoMenu, &action)
            .first()
            .map(ToString::to_string);
        assert_eq!(go.as_deref(), Some(l), "{r:?}");
    }
}

/// Chrome takes ctrl or alt (not both), optional shift, then a key it names.
#[test]
fn chrome_syntax_is_checked() {
    assert_eq!(chrome_key(&chord("alt+g")).as_deref(), Ok("Alt+G"));
    // `shift+5` is `%` in the chord model: not a key Chrome names.
    assert!(chrome_key(&chord("ctrl+shift+5")).is_err());
    assert_eq!(
        chrome_key(&chord("ctrl+alt+g")),
        Err("not both ctrl and alt")
    );
    assert_eq!(chrome_key(&chord("f5")), Err("needs ctrl or alt"));
    assert_eq!(
        chrome_key(&chord("alt+shift+g")).as_deref(),
        Ok("Alt+Shift+G")
    );
    assert_eq!(chrome_key(&chord("ctrl+,")).as_deref(), Ok("Ctrl+Comma"));
    assert_eq!(chrome_key(&chord("alt+home")).as_deref(), Ok("Alt+Home"));
    assert!(chrome_key(&chord("alt+f5")).is_err());
    assert_eq!(menu_letter(&chord("t")), Ok('t'));
    assert_eq!(menu_letter(&chord("7")), Ok('7'));
    assert!(menu_letter(&chord("alt+t")).is_err());
    assert!(menu_letter(&chord("enter")).is_err());
}

/// §3.2: a key Chrome cannot take (or a menu key that is not a letter) is
/// dropped with a notice and the default kept; a valid rebind stays; a
/// duplicate in `[browser_menu]` is the loader's conflict check.
#[test]
fn the_loader_lints_the_remote_contexts() {
    let user = r#"
[browser]
"glass.scope" = "f5"
"glass.recast" = "alt+shift+r"

[browser_menu]
"glass.row.watch" = "ctrl+w"
"glass.row.capture" = "t"
"#;
    let file = crate::keymap::KeymapFile::parse(user).unwrap_or_else(|e| panic!("{e}"));
    let layered =
        crate::config::keymap::layer(&defaults(), &file).unwrap_or_else(|e| panic!("{e}"));
    let (km, notices) = (layered.keymap, layered.warnings);
    let all = notices.join("\n");
    assert!(
        all.contains("[browser] glass.scope \"f5\" is not a Chrome shortcut"),
        "{all}"
    );
    assert!(all.contains("using alt+a"), "{all}");
    assert!(
        all.contains("[browser_menu] glass.row.watch \"ctrl+w\" is not a menu letter"),
        "{all}"
    );
    let s = shortcuts(&km);
    assert_eq!(s.0[3].as_deref(), Some("Alt+A"));
    assert_eq!(s.0[2].as_deref(), Some("Alt+Shift+R"));
    let l = letters(&km);
    assert_eq!(l.get("watch").and_then(Value::as_str), Some("w"));
    // `t` is Traffic's: the duplicate loses, Capture keeps `p`.
    assert_eq!(l.get("traffic").and_then(Value::as_str), Some("t"));
    assert_eq!(l.get("capture").and_then(Value::as_str), Some("p"));
    assert!(!notices.is_empty());
}

/// The remote contexts are in no chain: their keys never run in the TUI.
#[test]
fn remote_keys_never_resolve_here() {
    let km = defaults();
    for chain in crate::keymap::KNOWN_CHAINS {
        assert!(!chain.iter().any(|c| c.is_remote()), "{chain:?}");
    }
    // `alt+g` in the browser is nothing here unless `[global]` binds it.
    let g = km.lookup(&[Context::Global], &chord("alt+g"));
    assert!(!matches!(g, Some(crate::action::Action::Glass(_))), "{g:?}");
}

/// `status.menu`: letters, keys, ten `#rrggbb` tokens and the counts.
#[test]
fn the_menu_body_has_every_part() {
    let km = defaults();
    let theme = crate::theme::Theme::default();
    let body = menu_body(&km, &theme, json!({"held": 2}));
    assert_eq!(body["keys"]["menu"], "Alt+G");
    assert_eq!(body["letters"]["settings"], "e");
    assert_eq!(body["counts"]["held"], 2);
    let t = body["theme"].as_object().unwrap_or_else(|| panic!("theme"));
    assert_eq!(t.len(), 10);
    for (k, v) in t {
        let v = v.as_str().unwrap_or_default();
        assert!(
            v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit()),
            "{k} = {v}"
        );
    }
}

/// §2.2: the toast stays in 44 cells, cuts the host in the middle and
/// shows a hidden character as `·` (page-reported text).
#[test]
fn the_jump_toast_fits_and_escapes() {
    assert_eq!(jump_toast("Held", None, ""), "From the browser · Held");
    assert_eq!(
        jump_toast("Traffic", Some("app.example"), ""),
        "From the browser · Traffic › app.example"
    );
    let long = "a-very-long-subdomain.of-some-target.example.com";
    let t = jump_toast("Map", Some(long), NOT_MAPPED);
    // The fixed words stay whole; the host keeps 12 cells, both ends.
    assert!(t.contains('…') && t.ends_with("not mapped yet"), "{t}");
    assert!(t.starts_with("From the browser · Map › a-ver"), "{t}");
    assert!(t.contains("e.com not"), "{t}");
    let t = jump_toast("Traffic", Some(long), "");
    assert!(crate::ui::width(&t) <= 44, "{t}");
    let t = jump_toast("Traffic", Some("a\u{202e}b"), "");
    assert!(!t.contains('\u{202e}'), "{t:?}");
}

/// Running a `glass.*` action in the TUI says where its key works.
#[test]
fn not_here_names_the_browser() {
    assert_eq!(not_here(Some("Alt+G")), "Press Alt+G inside HEXE's browser");
    assert_eq!(not_here(None), "Open the menu from HEXE's browser toolbar");
}

// ---- through the whole app (§2) ---------------------------------------------

mod app {
    use crate::action::Action;
    use crate::engine::bridge::{GoAnswer, GoReply, GoRequest, GoTo};
    use crate::engine::EngineNotice;
    use crate::testkit::{assert_screen, App};

    fn go(app: &mut App, to: GoTo, host: Option<&str>) -> GoAnswer {
        let (reply, mut rx) = GoReply::new();
        app.notice(EngineNotice::BrowserGo(Box::new(GoRequest {
            to,
            host: host.map(str::to_owned),
            reply,
        })));
        app.settle();
        rx.try_recv().unwrap_or_else(|e| panic!("no answer: {e}"))
    }

    /// Every place answers with its name and toasts `From the browser ·`.
    #[test]
    fn hexe_go_moves_and_says_so_for_every_place() {
        let mut app = App::sized(100, 30);
        app.lens();
        app.settle();
        for to in GoTo::ALL {
            assert_eq!(
                go(&mut app, to, None),
                GoAnswer::Moved(to.title()),
                "{to:?}"
            );
            assert_eq!(
                app.toast(),
                format!("From the browser · {}", to.title()),
                "{to:?}"
            );
        }
    }

    /// Traffic adds a `host:` term to the user's filter, never replacing it.
    #[test]
    fn traffic_adds_the_host_to_the_filter() {
        let mut app = App::sized(120, 30);
        app.lens();
        app.settle();
        assert_eq!(
            go(&mut app, GoTo::Traffic, Some("shop.example")),
            GoAnswer::Moved("Traffic")
        );
        assert_eq!(app.toast(), "From the browser · Traffic › shop.example");
        let screen = app.screen();
        assert!(screen.contains("host:shop.example"), "{screen}");
        assert_screen!(app, "glass_traffic_host");
        assert_eq!(
            crate::tools::logger::with_host_term("status:500", None, "shop.example"),
            "status:500 host:shop.example"
        );
        assert_eq!(
            crate::tools::logger::with_host_term("host:shop.example", None, "shop.example"),
            "host:shop.example"
        );
        assert_eq!(
            crate::tools::logger::with_host_term("  ", None, "a.example"),
            "host:a.example"
        );
        // A second jump replaces the first jump's term, not the user's.
        assert_eq!(
            crate::tools::logger::with_host_term(
                "host:mine.example status:500 host:a.example",
                Some("a.example"),
                "b.example"
            ),
            "host:mine.example status:500 host:b.example"
        );
    }

    /// Map with a host answers at once. Since ST0 the lens is the only shell,
    /// so Target looks straight away: a host it lacks says `not mapped yet`
    /// in the same toast (spec §2.2), and nothing is created.
    #[test]
    fn map_with_a_host_answers_and_names_it() {
        let mut app = App::sized(120, 30);
        app.lens();
        app.settle();
        assert_eq!(
            go(&mut app, GoTo::Map, Some("nowhere.example")),
            GoAnswer::Moved("Map")
        );
        let toast = app.toast();
        assert!(
            toast.starts_with("From the browser · Map › nowhe"),
            "{toast}"
        );
        assert!(toast.ends_with("not mapped yet"), "{toast}");
    }

    /// §2.3: under anything `Esc` would close first, nothing moves.
    #[test]
    fn a_dialog_makes_hexe_busy() {
        let mut app = App::sized(100, 30);
        app.lens();
        app.settle();
        app.act(Action::CommandPalette);
        app.settle();
        let before = app.screen();
        let shown = app.toasts_shown();
        assert_eq!(go(&mut app, GoTo::Held, None), GoAnswer::Busy);
        assert_eq!(app.toasts_shown(), shown, "no toast under the dialog");
        assert_eq!(app.screen(), before, "nothing moved");
        // Closed: the jump is taken.
        app.keys("esc");
        assert_eq!(go(&mut app, GoTo::Held, None), GoAnswer::Moved("Held"));
    }

    /// The `glass.*` rows of the palette carry `(in the browser)`; run
    /// here, they say where they work.
    #[test]
    fn glass_actions_live_in_the_browser() {
        let mut app = App::sized(80, 24);
        app.lens();
        app.settle();
        app.act(Action::CommandPalette);
        app.type_text("HEXE's browser ›");
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("(in the browser)"), "{screen}");
        assert_screen!(app, "glass_palette");
        app.keys("esc");
        app.act(Action::Glass(super::GlassCmd::Shortcut(
            super::Shortcut::Menu,
        )));
        assert_eq!(app.toast(), "Press Alt+G inside HEXE's browser");
        app.act(Action::Glass(super::GlassCmd::Row(super::Row::Held)));
        assert_eq!(app.toast(), "Press Alt+G inside HEXE's browser");
    }

    /// `status.menu` from the app: counts for the five counted lenses.
    #[test]
    fn the_app_builds_the_menu_body() {
        let app = App::sized(80, 24);
        let menu = app.state.glass_menu();
        for k in ["held", "findings", "signals", "jobs", "apprentice"] {
            assert!(menu.body["counts"].get(k).is_some(), "{k}");
        }
        assert_eq!(menu.body["keys"]["menu"], "Alt+G");
        assert_eq!(
            menu.shortcuts,
            hexe_core::browser::extension::Shortcuts::default()
        );
    }

    // ---- BX4: intercept and scope from the browser ---------------------------

    use crate::engine::bridge::{InterceptAnswer, InterceptAsk, OnceReply, ScopeAnswer, ScopeAsk};
    use crate::testkit::{echo_origin, roundtrip, RealEngine};
    use std::time::Duration;

    fn set_intercept(app: &mut App, on: bool) -> InterceptAnswer {
        let (reply, mut rx) = OnceReply::new();
        app.notice(EngineNotice::BrowserIntercept(Box::new(InterceptAsk {
            on,
            reply,
        })));
        app.settle();
        rx.try_recv().unwrap_or_else(|e| panic!("no answer: {e}"))
    }

    /// Asks `scope.add_host`; returns the immediate answer and the
    /// decision's receiver.
    fn ask_scope(
        app: &mut App,
        host: &str,
        subdomains: bool,
    ) -> (ScopeAnswer, tokio::sync::oneshot::Receiver<bool>) {
        let (reply, mut rx) = OnceReply::new();
        let (decided, decision) = OnceReply::new();
        app.notice(EngineNotice::BrowserScope(Box::new(ScopeAsk {
            host: host.to_owned(),
            subdomains,
            reply,
            decided,
        })));
        app.settle();
        (
            rx.try_recv().unwrap_or_else(|e| panic!("no answer: {e}")),
            decision,
        )
    }

    /// D14: `intercept.set` is HEXE's one switch through the `Ctrl+T` path.
    /// On, a request is held; off, it goes out and the reply counts it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn intercept_from_the_browser_is_hexes_switch() {
        let mut rig = RealEngine::start().await;
        let origin = echo_origin().await;
        let mut app = App::sized(120, 30);
        app.lens();
        app.attach(&rig);
        let engine = rig.engine.handle();
        let proxy = rig.proxy_addr().await;
        assert_eq!(
            set_intercept(&mut app, true),
            InterceptAnswer::Done {
                on: true,
                forwarded: 0
            }
        );
        assert!(engine.intercept().is_enabled());
        assert_eq!(app.toast(), "From the browser · Intercept on");
        // Already on: nothing changes, nothing forwarded.
        assert_eq!(
            set_intercept(&mut app, true),
            InterceptAnswer::Done {
                on: true,
                forwarded: 0
            }
        );
        let req = format!(
            "GET http://{origin}/bx4-held HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
        );
        let sent = tokio::spawn(async move { roundtrip(proxy, req.as_bytes()).await });
        let end = tokio::time::Instant::now() + Duration::from_secs(10);
        while engine.intercept().pending().is_empty() {
            assert!(
                tokio::time::Instant::now() < end,
                "nothing was held in 10 s"
            );
            app.pump(&mut rig, Duration::from_millis(50)).await;
        }
        app.pump(&mut rig, Duration::from_millis(100)).await;
        assert_eq!(
            set_intercept(&mut app, false),
            InterceptAnswer::Done {
                on: false,
                forwarded: 1
            }
        );
        assert!(!engine.intercept().is_enabled());
        // The Proxy tool's own words name what went out.
        assert!(
            app.toast().contains("1 held request forwarded"),
            "{}",
            app.toast()
        );
        let answer = tokio::time::timeout(Duration::from_secs(10), sent)
            .await
            .expect("the held request went out within 10 s")
            .unwrap();
        assert!(answer.starts_with(b"HTTP/1.1 200"));
    }

    /// Under a dialog nothing changes: `busy`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn intercept_waits_for_no_dialog() {
        let rig = RealEngine::start().await;
        let mut app = App::sized(100, 30);
        app.lens();
        app.attach(&rig);
        app.act(Action::CommandPalette);
        app.settle();
        assert_eq!(set_intercept(&mut app, true), InterceptAnswer::Busy);
        assert!(!rig.engine.handle().intercept().is_enabled());
        assert_eq!(
            set_scope_busy(&mut app),
            ScopeAnswer::Busy,
            "scope waits the same way"
        );
    }

    fn set_scope_busy(app: &mut App) -> ScopeAnswer {
        ask_scope(app, "shop.example", false).0
    }

    /// G2: the browser's ask is always a question in HEXE (even with a
    /// scope), names the host and its subdomains, and adds two rules on yes;
    /// undo takes them back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn adding_a_host_from_the_browser_asks_and_undoes() {
        let rig = RealEngine::start().await;
        let engine = rig.engine.handle();
        engine.set_scope(
            hexe_core::scope::Scope::new()
                .include(hexe_core::scope::ScopeRule::host("other.example").unwrap()),
        );
        let mut app = App::sized(80, 24);
        app.lens();
        app.attach(&rig);
        app.settle();
        let (answer, mut decision) = ask_scope(&mut app, "shop.example", true);
        assert_eq!(answer, ScopeAnswer::Asking);
        let screen = app.screen();
        assert!(screen.contains("Add to scope?"), "{screen}");
        assert!(
            screen.contains("shop.example and its subdomains"),
            "{screen}"
        );
        assert_screen!(app, "glass_scope_ask");
        app.resize(200, 60);
        assert_screen!(app, "glass_scope_ask");
        // A key in the first second is swallowed (it arrived on its own).
        app.keys("enter");
        assert!(decision.try_recv().is_err(), "not answered yet");
        app.tick(1100);
        // Cancel is the default: Tab to `Add to scope`, then Enter.
        app.keys("tab");
        app.keys("enter");
        assert_eq!(decision.try_recv(), Ok(true));
        let scope = engine.scope().get();
        let host = |h: &str| scope.host_status(h);
        assert_eq!(host("shop.example"), hexe_core::scope::ScopeStatus::InScope);
        assert_eq!(
            host("a.shop.example"),
            hexe_core::scope::ScopeStatus::InScope
        );
        assert!(
            app.toast().starts_with("In scope · shop.example"),
            "{}",
            app.toast()
        );
        // Asked again: nothing to ask.
        assert_eq!(
            ask_scope(&mut app, "shop.example", true).0,
            ScopeAnswer::AlreadyIn
        );
        // Undo returns `out`.
        app.act(Action::Target(
            crate::tools::target::actions::TargetCmd::UndoScope,
        ));
        let scope = engine.scope().get();
        assert_eq!(
            scope.host_status("shop.example"),
            hexe_core::scope::ScopeStatus::OutOfScope
        );
    }

    /// BX4 review: a long host never hides ` and its subdomains` or the
    /// domain that owns it, and an Enter after the grace cancels.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_long_host_shows_its_owner_and_enter_cancels() {
        let rig = RealEngine::start().await;
        let engine = rig.engine.handle();
        let before = engine.scope().get();
        let mut app = App::sized(120, 30);
        app.lens();
        app.attach(&rig);
        app.settle();
        let spoof = "target-corp.com.qqqqqqqqqqqqqqqqqqqqqqqqqqqqqq.attacker.net";
        let (answer, mut decision) = ask_scope(&mut app, spoof, true);
        assert_eq!(answer, ScopeAnswer::Asking);
        let screen = app.screen();
        assert!(
            screen.contains("attacker.net and its subdomains"),
            "{screen}"
        );
        app.tick(1100);
        app.keys("enter");
        assert_eq!(decision.try_recv(), Ok(false));
        assert_eq!(*engine.scope().get(), *before);
    }

    /// No is no: Esc declines, the scope is unchanged; an excluded host is
    /// not asked about.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn declining_leaves_the_scope_and_excluded_is_not_asked() {
        let rig = RealEngine::start().await;
        let engine = rig.engine.handle();
        engine.set_scope(
            hexe_core::scope::Scope::new()
                .exclude(hexe_core::scope::ScopeRule::host("admin.example").unwrap()),
        );
        let before = engine.scope().get();
        let mut app = App::sized(120, 30);
        app.lens();
        app.attach(&rig);
        app.settle();
        let (answer, mut decision) = ask_scope(&mut app, "shop.example", false);
        assert_eq!(answer, ScopeAnswer::Asking);
        // An empty scope: the dialog says what starting it means, whole
        // (QA-2966: it was cut with `…` at every width).
        assert!(
            app.screen()
                .contains("Only it will be in scope · tools run there unasked"),
            "{}",
            app.screen()
        );
        app.keys("esc");
        assert_eq!(decision.try_recv(), Ok(false));
        assert_eq!(*engine.scope().get(), *before);
        assert_eq!(
            ask_scope(&mut app, "admin.example", false).0,
            ScopeAnswer::Excluded
        );
        // A late ask (the bridge gave up) is dropped, not shown.
        let (reply, rx) = OnceReply::new();
        drop(rx);
        let (decided, _d) = OnceReply::new();
        app.notice(EngineNotice::BrowserScope(Box::new(ScopeAsk {
            host: "late.example".into(),
            subdomains: false,
            reply,
            decided,
        })));
        app.settle();
        assert!(!app.screen().contains("Add to scope?"));
    }

    // ---- BX5: send to HEXE ----------------------------------------------------

    use crate::engine::bridge::{
        Prepared, Provenance, SendAnswer, SendAsk, SendKind, SendTool, SendWhat,
    };
    use hexe_core::bridge::template::{Enctype, FormMethod};
    use hexe_core::history::HistoryId;
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, Target};

    const PAGE: &str = "GET /cart?item=7 HTTP/1.1\r\nHost: shop.example\r\nUser-Agent: Chromium\r\nCookie: sid=abc\r\n\r\n";

    fn prepared(kind: SendKind, raw: &str) -> Box<Prepared> {
        Box::new(Prepared {
            request: HttpMessage::request(raw.as_bytes().to_vec()),
            target: Target::new(Scheme::Https, "shop.example", 443),
            provenance: Provenance {
                kind,
                request: "GET https://shop.example/cart?item=7".into(),
                page: Some("https://shop.example/cart?item=7".into()),
                carried: Vec::new(),
                files_left_out: 0,
            },
        })
    }

    fn send(app: &mut App, what: SendWhat) -> SendAnswer {
        let (reply, mut rx) = OnceReply::new();
        app.notice(EngineNotice::BrowserSend(Box::new(SendAsk { what, reply })));
        app.settle();
        rx.try_recv().unwrap_or_else(|e| panic!("no answer: {e}"))
    }

    /// BX9: the page's request opens in Replay as, and nothing is sent;
    /// `busy` while the view has a new identity's form open, wherever the
    /// user is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_page_opens_replay_as_and_sends_nothing() {
        let mut rig = RealEngine::start().await;
        let engine = rig.engine.handle();
        let history = engine.history().unwrap();
        let row = hexe_core::history::NewEntry::new(
            hexe_core::history::ToolSource::Proxy,
            Target::new(Scheme::Https, "shop.example", 443),
            HttpMessage::request(PAGE.as_bytes().to_vec()),
            None,
        );
        let id = history.insert(vec![row]).await.unwrap()[0].id;
        let mut app = App::sized(120, 30);
        app.lens();
        app.attach(&rig);
        app.settle();
        let answer = send(&mut app, SendWhat::Replay(id));
        assert_eq!(answer, SendAnswer::Opened("Replay as"));
        assert_eq!(
            app.toast(),
            format!("From the browser · Replay as › {id} · not sent")
        );
        let ready = |n: &EngineNotice| matches!(n, EngineNotice::Replay(_));
        let n = rig.wait_for("the request", ready).await;
        app.notice(n);
        app.settle();
        app.find_text("GET /cart?item=7");
        app.find_text("from HEXE's browser");
        assert!(!app.screen().contains("sid=abc"), "masked");
        let all = hexe_core::history::HistoryQuery::default();
        assert_eq!(history.count(all).await.unwrap(), 1, "nothing was sent");

        app.act(Action::from_id("replay.identity_new").unwrap());
        app.settle();
        app.act(crate::shell::lens::Lens::Traffic.go_action());
        app.settle();
        assert_eq!(send(&mut app, SendWhat::Replay(id)), SendAnswer::Busy);
    }

    /// BX9: what HEXE kept is toasted by name; nothing moves.
    #[test]
    fn a_kept_login_or_tag_is_toasted() {
        use crate::engine::bridge::Kept;
        let mut app = App::sized(100, 30);
        app.lens();
        app.settle();
        let before = app.state.active;
        let mut said = |k: Kept| {
            app.notice(EngineNotice::BrowserKept(Box::new(k)));
            app.settle();
            assert_eq!(app.state.active, before);
            app.toast()
        };
        let login = said(Kept::Login {
            name: "admin".into(),
            host: "shop.example".into(),
        });
        assert_eq!(login, "From the browser · login admin · shop.example");
        let tagged = said(Kept::Tagged {
            id: HistoryId(12),
            tags: vec!["pdf generator".into()],
        });
        assert_eq!(tagged, "From the browser · #12 tagged pdf generator");
    }

    /// §8.2: the page's request opens a preloaded Recast tab, byte-exact,
    /// with its `From the browser` line; nothing is sent (history does not
    /// grow).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_page_opens_a_preloaded_recast_tab_and_sends_nothing() {
        let mut rig = RealEngine::start().await;
        let engine = rig.engine.handle();
        let mut app = App::sized(80, 24);
        app.lens();
        app.attach(&rig);
        app.settle();
        let count = || async {
            engine
                .history()
                .unwrap()
                .count(hexe_core::history::HistoryQuery::default())
                .await
                .unwrap()
        };
        let before = count().await;
        let answer = send(
            &mut app,
            SendWhat::Open {
                tool: SendTool::Recast,
                prepared: prepared(SendKind::Page(HistoryId(12)), PAGE),
            },
        );
        assert_eq!(answer, SendAnswer::Opened("Recast"));
        assert_eq!(app.toast(), "Recast #1 · from the browser · not sent");
        let screen = app.screen();
        assert!(screen.contains("From the browser · page #12"), "{screen}");
        assert!(screen.contains("not sent"), "{screen}");
        assert!(screen.contains("User-Agent: Chromium"), "{screen}");
        assert_screen!(app, "glass_send_recast");
        app.pump(&mut rig, Duration::from_millis(300)).await;
        assert_eq!(count().await, before, "nothing was sent");
        app.resize(200, 60);
        // The sidebar shows the real engine's random proxy port: masked.
        let masked: Vec<String> = app
            .screen()
            .lines()
            .map(|l| match l.strip_prefix("    :") {
                Some(rest) => {
                    let digits = rest.chars().take_while(char::is_ascii_digit).count();
                    format!("    :{}{}", "#".repeat(digits), &rest[digits..])
                }
                None => l.to_string(),
            })
            .collect();
        insta::assert_snapshot!("glass_send_recast_200x60", masked.join("\n"));
    }

    /// Ritual gets the template with no positions; its Template title says
    /// where it came from.
    #[test]
    fn a_form_opens_a_preloaded_ritual_tab() {
        let mut app = App::sized(80, 24);
        app.lens();
        app.settle();
        let raw = "POST /login HTTP/1.1\r\nHost: shop.example\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 8\r\n\r\nuser=ann";
        let mut p = prepared(SendKind::Form(FormMethod::Post, Enctype::Multipart), raw);
        p.provenance.files_left_out = 1;
        assert_eq!(
            send(
                &mut app,
                SendWhat::Open {
                    tool: SendTool::Ritual,
                    prepared: p
                }
            ),
            SendAnswer::Opened("Ritual")
        );
        assert_eq!(app.toast(), "Ritual #1 · from the browser · not sent");
        let screen = app.screen();
        assert!(
            screen.contains("Template · browser form (POST multipart)"),
            "{screen}"
        );
        assert_screen!(app, "glass_send_ritual");
    }

    /// `traffic.show` selects the row in Traffic and toasts it.
    #[test]
    fn traffic_show_selects_the_row() {
        let mut app = App::sized(100, 30);
        app.lens();
        app.settle();
        assert_eq!(
            send(&mut app, SendWhat::Traffic(HistoryId(12))),
            SendAnswer::Opened("Traffic")
        );
        assert_eq!(app.toast(), "From the browser · Traffic › #12");
        assert_eq!(
            app.state.lens_shown(),
            Some(crate::shell::lens::Lens::Traffic)
        );
    }

    /// Under a dialog nothing opens (`busy`); a send the bridge gave up on
    /// is dropped.
    #[test]
    fn a_send_waits_for_no_dialog_and_a_late_one_is_dropped() {
        let mut app = App::sized(100, 30);
        app.lens();
        app.settle();
        app.act(Action::CommandPalette);
        app.settle();
        let open = || SendWhat::Open {
            tool: SendTool::Recast,
            prepared: prepared(SendKind::Link, PAGE),
        };
        assert_eq!(send(&mut app, open()), SendAnswer::Busy);
        app.keys("esc");
        app.settle();
        let before = app.screen();
        let (reply, rx) = OnceReply::<SendAnswer>::new();
        drop(rx);
        app.notice(EngineNotice::BrowserSend(Box::new(SendAsk {
            what: open(),
            reply,
        })));
        app.settle();
        assert!(!app.screen().contains("From the browser"), "dropped");
        assert_eq!(app.screen(), before);
    }
}

// ---- BX6: capture state (§9.6) ------------------------------------------------

/// The capture toast names the host and the counts; a long or hostile host
/// is cut in the middle and escaped, the counts stay whole.
#[test]
fn the_capture_toast_counts_and_escapes() {
    use hexe_core::bridge::observations::Recorded;
    let rec = Recorded {
        cookies: 3,
        storage_keys: 4,
        endpoints: 12,
        dropped_out_of_scope: 2,
        values: false,
    };
    assert_eq!(
        capture_toast("shop.example", &rec),
        "From the browser · captured · shop.example · 3 cookies · 4 keys · 12 endpoints · 2 out of scope"
    );
    let one = Recorded {
        cookies: 1,
        storage_keys: 1,
        endpoints: 1,
        dropped_out_of_scope: 0,
        values: true,
    };
    assert_eq!(
        capture_toast("a.example", &one),
        "From the browser · captured · a.example · 1 cookie · 1 key · 1 endpoint · values"
    );
    let t = capture_toast("a-very-long-subdomain.of-some-target.example.com", &one);
    assert!(t.contains('…') && t.ends_with("1 endpoint · values"), "{t}");
    let t = capture_toast("a\u{202e}b", &one);
    assert!(!t.contains('\u{202e}'), "{t:?}");
}

mod capture {
    use crate::action::Action;
    use crate::engine::bridge::{Captured, CredAnswer, CredAsk, OnceReply};
    use crate::engine::EngineNotice;
    use crate::testkit::App;
    use hexe_core::bridge::observations::Recorded;
    use hexe_core::creds::Secret;

    fn offer(app: &mut App) -> Option<CredAnswer> {
        let (reply, mut rx) = OnceReply::new();
        app.notice(EngineNotice::BrowserCredential(Box::new(CredAsk {
            host: "shop.example".into(),
            label: "token · shop.example".into(),
            secret: Secret::new("eyJhbGciOiJub25lIn0.e30.".to_owned()),
            reply,
        })));
        app.settle();
        rx.try_recv().ok()
    }

    /// A recorded capture is toasted; nothing moves.
    #[test]
    fn a_capture_is_toasted_and_moves_nothing() {
        let mut app = App::sized(100, 30);
        app.lens();
        app.settle();
        let before = app.state.active;
        app.notice(EngineNotice::BrowserCaptured(Box::new(Captured {
            host: "shop.example".into(),
            recorded: Recorded {
                cookies: 2,
                storage_keys: 0,
                endpoints: 5,
                dropped_out_of_scope: 0,
                values: false,
            },
        })));
        app.settle();
        assert_eq!(
            app.toast(),
            "From the browser · captured · shop.example · 2 cookies · 0 keys · 5 endpoints"
        );
        assert_eq!(app.state.active, before, "nothing moved");
    }

    /// Under anything `Esc` would close first a credential offer is `busy`
    /// and nothing opens; with no engine Target says busy too.
    #[test]
    fn a_credential_offer_waits_for_no_dialog() {
        let mut app = App::sized(100, 30);
        app.lens();
        app.settle();
        app.act(Action::CommandPalette);
        app.settle();
        let before = app.screen();
        assert_eq!(offer(&mut app), Some(CredAnswer::Busy));
        assert_eq!(app.screen(), before, "nothing opened");
        app.keys("esc");
        assert_eq!(offer(&mut app), Some(CredAnswer::Busy), "no engine: busy");
    }
}

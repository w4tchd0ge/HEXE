//! Settings › Browser › Extensions (BX-E, `docs/ux/browser.md` "Your
//! extensions"): the list with each folder's version, permissions, hash
//! and consent state or refusal; add (name, then folder), on/off by key
//! and by a click on the box, remove, the question for changed files
//! (`Not now` the default), the palette entries unbound, and snapshots at
//! 80×24 and 200×60.

use super::*;
use crate::action::BrowserExtCmd;
use crate::engine::browser_ext::{Allowed, ExtReport, ExtView};
use crate::hit::HitTarget;
use hexe_core::browser::user_ext::{Inspected, ManifestInfo, Refusal};

/// An unpacked extension folder in `root/name` asking for `permission`.
fn ext_folder(root: &Path, name: &str, permission: &str) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("manifest.json"),
        format!(
            r#"{{"manifest_version":3,"name":"{name}","version":"1.2",
                "permissions":["{permission}"],
                "background":{{"service_worker":"bg.js"}}}}"#
        ),
    )
    .unwrap();
    std::fs::write(dir.join("bg.js"), "// idle\n").unwrap();
    dir
}

/// Settings on a config listing `entries`, the Browser section open and
/// the list inspected.
fn ext_app(entries: &[(&str, &Path)], w: u16, h: u16) -> (App, Arc<Fake>, tempfile::TempDir) {
    let mut text = String::from("[browser.extensions]\n");
    for (n, p) in entries {
        text.push_str(&format!("{n} = \"{}\"\n", p.display()));
    }
    let dir = dir_with(Some(&text));
    let (mut app, fake) = app_on(dir.path(), w, h);
    app.act(Action::BrowserExt(BrowserExtCmd::Open));
    app.settle();
    fake.run(&mut app);
    (app, fake, dir)
}

fn ext_calls(fake: &Fake) -> usize {
    fake.calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| matches!(c, Call::Ext(..)))
        .count()
}

#[test]
fn the_list_shows_each_folders_status_and_refusal() {
    let root = tempfile::tempdir().unwrap();
    let good = ext_folder(root.path(), "good", "storage");
    let bad = ext_folder(root.path(), "bad", "proxy");
    let missing = root.path().join("missing");
    let (app, _fake, _d) = ext_app(
        &[("good", &good), ("bad", &bad), ("gone", &missing)],
        200,
        60,
    );
    let screen = app.screen();
    for text in [
        "Extensions",
        "[ ] good",
        "1.2 · storage · #",
        "[ ] bad",
        "! refused · asks for proxy",
        "! refused · folder not found",
        "+ add extension",
    ] {
        assert!(screen.contains(text), "{text}:\n{screen}");
    }
    // Off rows say nothing of consent (the doc column may).
    let row = screen
        .lines()
        .find(|l| l.contains("[ ] good"))
        .unwrap_or_default();
    assert!(!row.contains("allowed"), "{row}");
}

#[test]
fn a_toggle_by_key_and_a_click_on_the_box_turn_it_on_and_off() {
    let root = tempfile::tempdir().unwrap();
    let good = ext_folder(root.path(), "good", "storage");
    let (mut app, fake, _d) = ext_app(&[("good", &good)], 200, 60);
    select(&mut app, "[ ] good");
    app.act(Action::Settings(SettingsCmd::Toggle));
    fake.run(&mut app);
    assert!(fake.ext_on.lock().unwrap().contains("good"));
    let screen = app.screen();
    assert!(screen.contains("[x] good"), "{screen}");
    assert!(screen.contains("allowed · 1.2"), "{screen}");
    // The palette command does the same on the selected row.
    app.act(Action::BrowserExt(BrowserExtCmd::Toggle));
    fake.run(&mut app);
    assert!(!fake.ext_on.lock().unwrap().contains("good"));
    // The box by mouse.
    let at = Action::BrowserExt(BrowserExtCmd::ToggleAt(0));
    let (x, y) = app.find(|t| matches!(t, HitTarget::Button(a) if **a == at));
    app.click(x, y);
    fake.run(&mut app);
    assert!(fake.ext_on.lock().unwrap().contains("good"));
    assert!(app.screen().contains("[x] good"), "{}", app.screen());
}

#[test]
fn add_asks_a_name_then_a_folder_and_writes_one_key() {
    let root = tempfile::tempdir().unwrap();
    let good = ext_folder(root.path(), "good", "storage");
    let (mut app, fake, d) = ext_app(&[], 80, 24);
    assert!(
        app.screen().contains("No extensions yet"),
        "{}",
        app.screen()
    );
    // The add row by mouse.
    let add = Action::Settings(SettingsCmd::Button(ButtonId::AddExtension));
    let (x, y) = app.find(|t| matches!(t, HitTarget::Button(a) if **a == add));
    app.click(x, y);
    app.type_text("bad.name");
    app.keys("enter");
    assert!(
        app.screen().contains("a name is 1-32 of"),
        "{}",
        app.screen()
    );
    for _ in 0..8 {
        app.keys("backspace");
    }
    app.type_text("good");
    app.keys("enter");
    app.keys("enter");
    assert!(
        app.screen().contains("Type the extension's folder"),
        "{}",
        app.screen()
    );
    app.type_text(&good.display().to_string());
    app.keys("enter");
    let saves = fake.saves();
    assert_eq!(saves.len(), 1);
    assert_eq!(saves[0].edit.path, ["browser", "extensions"]);
    assert_eq!(saves[0].edit.key, "good");
    fake.run(&mut app);
    assert!(
        file(d.path()).contains(&format!("good = \"{}\"", good.display())),
        "{}",
        file(d.path())
    );
    // The reload asked the engine to look at the new list.
    let screen = app.screen();
    assert!(screen.contains("[ ] good"), "{screen}");
    assert!(screen.contains("1.2 · storage"), "{screen}");
}

#[test]
fn remove_writes_the_key_away_and_turns_it_off() {
    let root = tempfile::tempdir().unwrap();
    let good = ext_folder(root.path(), "good", "storage");
    let other = ext_folder(root.path(), "other", "storage");
    let (mut app, fake, d) = ext_app(&[("good", &good), ("other", &other)], 200, 60);
    select(&mut app, "[ ] good");
    app.act(Action::Settings(SettingsCmd::Toggle));
    fake.run(&mut app);
    select(&mut app, "[x] good");
    app.act(Action::BrowserExt(BrowserExtCmd::Remove));
    fake.run(&mut app);
    assert!(!fake.ext_on.lock().unwrap().contains("good"));
    let text = file(d.path());
    assert!(!text.contains("good ="), "{text}");
    assert!(text.contains("other ="), "{text}");
}

/// Changed files wait: the row says so, the Allow button appears, and the
/// question (Not now by default) allows exactly the files it showed.
#[test]
fn changed_files_wait_until_allowed_again() {
    let root = tempfile::tempdir().unwrap();
    let good = ext_folder(root.path(), "good", "storage");
    let (mut app, fake, _d) = ext_app(&[("good", &good)], 200, 60);
    select(&mut app, "[ ] good");
    app.act(Action::Settings(SettingsCmd::Toggle));
    fake.run(&mut app);
    std::fs::write(good.join("bg.js"), "// changed\n").unwrap();
    app.act(Action::BrowserExt(BrowserExtCmd::Open));
    app.settle();
    // Opening the section on it again looks again.
    app.act(Action::Settings(SettingsCmd::OpenSection(SectionId::Proxy)));
    app.act(Action::BrowserExt(BrowserExtCmd::Open));
    assert!(ext_calls(&fake) > 0);
    fake.run(&mut app);
    let screen = app.screen();
    assert!(screen.contains("! changed · allow again"), "{screen}");
    assert!(
        screen.contains("[ Allow this project's extensions… ]"),
        "{screen}"
    );
    app.act(Action::BrowserExt(BrowserExtCmd::Allow));
    let screen = app.screen();
    assert!(
        screen.contains("Allow this project's browser extensions?"),
        "{screen}"
    );
    app.keys("enter");
    fake.run(&mut app);
    assert!(app.screen().contains("! changed"), "Not now allows nothing");
    // Again, Allow by mouse.
    app.act(Action::BrowserExt(BrowserExtCmd::Allow));
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::Button(a) | HitTarget::ReleaseButton(a) if **a == Action::Confirm)
    });
    app.click(x, y);
    fake.run(&mut app);
    let screen = app.screen();
    assert!(screen.contains("allowed · 1.2"), "{screen}");
    assert!(!screen.contains("[ Allow this project"), "{screen}");
}

#[test]
fn every_extension_action_is_in_the_palette_unbound() {
    for cmd in BrowserExtCmd::all() {
        let a = Action::BrowserExt(cmd);
        assert!(Action::all().contains(&a), "{cmd:?}");
    }
    let Ok(km) = crate::keymap::Keymap::defaults() else {
        panic!("default keymap")
    };
    for cmd in BrowserExtCmd::all() {
        for c in crate::keymap::Context::ALL {
            assert!(
                km.declared(c, &Action::BrowserExt(cmd)).is_empty(),
                "{cmd:?} has a default chord in {c:?}"
            );
        }
    }
    // Nothing that loads code into the browser is on the agent surface.
    for cmd in BrowserExtCmd::all() {
        assert_eq!(
            crate::shell::tree::exposure(&Action::BrowserExt(cmd)),
            hexe_core::tree::AgentExposure::Never
        );
    }
}

/// A view for the snapshots (fixed paths and hashes).
fn view(name: &str, on: bool, status: Result<&str, Refusal>, allowed: Allowed) -> ExtView {
    ExtView {
        name: name.to_owned(),
        path: format!("/home/u/extensions/{name}"),
        on,
        status: status.map(|perms| Inspected {
            manifest: ManifestInfo {
                name: name.to_owned(),
                version: "1.4.2".to_owned(),
                permissions: perms.split(", ").map(str::to_owned).collect(),
            },
            hash: "3f9a1c0b7d".repeat(6) + "3f9a",
            files: 4,
            bytes: 1200,
        }),
        allowed,
        fingerprint: format!("fp-{name}"),
    }
}

#[test]
fn snapshots_extensions() {
    for (w, h) in [(80, 24), (200, 60)] {
        let dir = dir_with(Some(
            "[browser.extensions]\n\
             cookie-editor = \"/home/u/extensions/cookie-editor\"\n\
             json-viewer = \"/home/u/extensions/json-viewer\"\n\
             vpn-helper = \"/home/u/extensions/vpn-helper\"\n",
        ));
        let (mut app, fake) = app_on(dir.path(), w, h);
        app.act(Action::BrowserExt(BrowserExtCmd::Open));
        app.settle();
        fake.calls.lock().unwrap().clear();
        app.notice(EngineNotice::BrowserExtensions(Arc::new(ExtReport {
            views: vec![
                view(
                    "cookie-editor",
                    true,
                    Ok("cookies, storage"),
                    Allowed::Changed,
                ),
                view("json-viewer", true, Ok("storage"), Allowed::Yes),
                view(
                    "vpn-helper",
                    false,
                    Err(Refusal::Permission("proxy".to_owned())),
                    Allowed::New,
                ),
            ],
            unlisted: vec!["dark\u{1b}[31mreader".to_owned()],
        })));
        app.settle();
        select(&mut app, "[x] cookie-editor");
        let screen = app.screen();
        assert!(!screen.contains('\u{1b}'), "escaped: {screen}");
        assert_screen!(app, "settings_extensions");
        app.act(Action::BrowserExt(BrowserExtCmd::Allow));
        assert_screen!(app, "settings_extensions_consent");
        app.keys("escape");
        app.act(Action::BrowserExt(BrowserExtCmd::Add));
        app.type_text("tamper");
        app.keys("enter");
        assert_screen!(app, "settings_extensions_adding");
    }
}

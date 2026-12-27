//! Playtest 2026-12, A1: "edit a credential, change Kind, click
//! `[ Save ]` with the mouse: the new kind is not saved". The real form in
//! the real app against a real engine (in-memory keychain), driven by
//! mouse events and by keys, reading the kind back from the project's
//! `credentials.toml`.
//!
//! The kind was always saved. What the user had hit (confirmed
//! 2026-12-13, QA-2906) is that the **stored secret was kept under the new
//! kind**: a password read as an NTLM hash, a token as a password. A kind
//! change now asks for the new kind's secret and never carries the old one
//! over; the tests at the end drive that in the lens shell.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::creds::{MemoryBackend, SecretBackend};

use super::*;
use crate::engine::creds::KeychainChoice;
use crate::engine::notice::UI_CHANNEL_CAPACITY;
use crate::testkit::RealEngine;

/// An engine with an in-memory keychain and the app on Target ›
/// Credentials.
async fn credentials() -> (RealEngine, App) {
    let (rig, app, _) = credentials_in(false).await;
    (rig, app)
}

/// [`credentials`] in the lens shell when `lens`, with the keychain to
/// look into.
async fn credentials_in(lens: bool) -> (RealEngine, App, Arc<MemoryBackend>) {
    let keychain = Arc::new(MemoryBackend::new());
    let backend = keychain.clone();
    let mut rig = RealEngine::start_with(UI_CHANNEL_CAPACITY, move |o| {
        o.keychain = KeychainChoice::Custom(backend);
    })
    .await;
    let mut app = App::sized(120, 40);
    if lens {
        app.lens();
    }
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Target.tab()));
    app.act(Action::Target(TargetCmd::ShowCredentials));
    app.wait_for_screen(&mut rig, "+ Add").await;
    (rig, app, keychain)
}

/// The secrets in the keychain, by account, sorted.
fn secrets(keychain: &MemoryBackend) -> Vec<String> {
    keychain
        .accounts()
        .iter()
        .map(|a| match keychain.get(a) {
            Ok(s) => s.expose().to_owned(),
            Err(e) => panic!("{a}: {e}"),
        })
        .collect()
}

fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file(&path, name) {
                return Some(found);
            }
        } else if path.file_name().is_some_and(|n| n == name) {
            return Some(path);
        }
    }
    None
}

/// The stored kinds, in file order, as `credentials.toml` spells them.
fn stored_kinds(rig: &RealEngine) -> Vec<String> {
    let Some(path) = find_file(rig.dir.path(), "credentials.toml") else {
        return Vec::new();
    };
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"));
    text.lines()
        .filter_map(|l| l.trim().strip_prefix("kind = "))
        .map(|k| k.trim_matches('"').to_owned())
        .collect()
}

/// Pumps until the form has closed.
async fn form_closed(app: &mut App, rig: &mut RealEngine) {
    for _ in 0..crate::testkit::engine::polls(25) {
        app.pump(rig, Duration::from_millis(25)).await;
        if !app.screen().contains("[ Save ]") {
            return;
        }
    }
    panic!("the form stayed open:\n{}", app.screen());
}

fn click_text(app: &mut App, text: &str) {
    let (x, y) = app.find_text(text);
    app.click(x, y);
    app.settle();
}

/// Adds a password credential `label` by keyboard; the form closes.
async fn add_password(app: &mut App, rig: &mut RealEngine, label: &str) {
    app.act(Action::Target(TargetCmd::CredAdd));
    app.wait_for_screen(rig, "Add credential").await;
    app.type_text(label);
    // Kind, user, domain, hosts, secret.
    app.keys("tab tab tab tab tab");
    app.type_text("hunter2-A1");
    app.keys("enter");
    form_closed(app, rig).await;
    assert!(app.screen().contains(label), "{}", app.screen());
}

async fn open_edit(app: &mut App, rig: &mut RealEngine) {
    app.act(Action::Target(TargetCmd::CredEdit));
    app.wait_for_screen(rig, "Edit credential").await;
}

/// The reported path: edit, change Kind by mouse (a click focuses the
/// choice, the next one steps it), click `[ Save ]`. The new kind is
/// stored; the form shows it again on the next edit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kind_changed_by_mouse_is_saved_by_a_click_on_save() {
    let (mut rig, mut app) = credentials().await;
    add_password(&mut app, &mut rig, "lab admin").await;
    assert_eq!(stored_kinds(&rig), ["password"]);

    open_edit(&mut app, &mut rig).await;
    click_text(&mut app, "‹ Password ›");
    click_text(&mut app, "‹ Password ›");
    assert!(app.screen().contains("‹ NTLM hash ›"), "{}", app.screen());
    // Focus is on Kind when Save is clicked. QA-2906: the stored password
    // is not kept as a hash, so the save asks for one and focuses it.
    click_text(&mut app, "[ Save ]");
    app.pump(&mut rig, Duration::from_millis(100)).await;
    assert_eq!(stored_kinds(&rig), ["password"], "nothing stored yet");
    app.type_text("aad3b435b51404eeaad3b435b51404ee");
    click_text(&mut app, "[ Save ]");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["ntlm-hash"], "{}", app.screen());

    // One more step by mouse (Token), from a text field's focus.
    open_edit(&mut app, &mut rig).await;
    assert!(app.screen().contains("‹ NTLM hash ›"), "{}", app.screen());
    click_text(&mut app, "‹ NTLM hash ›");
    click_text(&mut app, "‹ NTLM hash ›");
    let (x, y) = app.find(|t| match t {
        HitTarget::Button(a) => **a == Action::Target(TargetCmd::FormField(0)),
        _ => false,
    });
    app.click(x, y);
    app.settle();
    click_text(&mut app, "[ Save ]");
    app.pump(&mut rig, Duration::from_millis(100)).await;
    assert_eq!(stored_kinds(&rig), ["ntlm-hash"], "nothing stored yet");
    app.type_text("tok-A1");
    click_text(&mut app, "[ Save ]");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["token"], "{}", app.screen());
    rig.shutdown(Duration::from_secs(5)).await;
}

/// The same with the kind changed by keyboard and Save clicked, and
/// with Enter.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kind_changed_by_keyboard_is_saved_by_click_and_by_enter() {
    let (mut rig, mut app) = credentials().await;
    add_password(&mut app, &mut rig, "lab admin").await;

    open_edit(&mut app, &mut rig).await;
    app.keys("tab right right");
    assert!(app.screen().contains("‹ Token ›"), "{}", app.screen());
    // QA-2906: the new kind's secret is typed (kind → user → domain →
    // hosts → secret).
    app.keys("tab tab tab tab");
    app.type_text("tok-A1");
    click_text(&mut app, "[ Save ]");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["token"]);

    open_edit(&mut app, &mut rig).await;
    app.keys("tab left left");
    assert!(app.screen().contains("‹ Password ›"), "{}", app.screen());
    // Enter on the kind is refused for the missing secret and lands on it.
    app.keys("enter");
    app.pump(&mut rig, Duration::from_millis(100)).await;
    assert_eq!(stored_kinds(&rig), ["token"], "nothing stored yet");
    app.type_text("hunter3-A1");
    app.keys("enter");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["password"]);
    rig.shutdown(Duration::from_secs(5)).await;
}

/// A change that makes another field required (Key file needs a path):
/// Save is refused, the form stays open and names the field; with the
/// path typed, a click on Save stores the new kind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kind_that_needs_another_field_refuses_then_saves() {
    let (mut rig, mut app) = credentials().await;
    add_password(&mut app, &mut rig, "lab admin").await;

    open_edit(&mut app, &mut rig).await;
    app.keys("tab left");
    assert!(app.screen().contains("‹ Key file ›"), "{}", app.screen());
    click_text(&mut app, "[ Save ]");
    app.pump(&mut rig, Duration::from_millis(100)).await;
    let screen = app.screen();
    assert!(screen.contains("Edit credential"), "still open: {screen}");
    assert!(screen.contains("key file path is empty"), "{screen}");
    assert_eq!(stored_kinds(&rig), ["password"], "nothing stored yet");
    // The refusal put the focus on the field it names.
    app.type_text("/home/u/.ssh/id_ed25519");
    click_text(&mut app, "[ Save ]");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["key-file"]);
    rig.shutdown(Duration::from_secs(5)).await;
}

/// The add path: the kind picked by mouse is the kind stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_new_credentials_kind_picked_by_mouse_is_stored() {
    let (mut rig, mut app) = credentials().await;
    app.act(Action::Target(TargetCmd::CredAdd));
    app.wait_for_screen(&mut rig, "Add credential").await;
    app.type_text("api");
    click_text(&mut app, "‹ Password ›");
    click_text(&mut app, "‹ Password ›");
    click_text(&mut app, "‹ NTLM hash ›");
    assert!(app.screen().contains("‹ Token ›"), "{}", app.screen());
    // Kind → user → domain → hosts → secret.
    app.keys("tab tab tab tab");
    app.type_text("tok-A1");
    click_text(&mut app, "[ Save ]");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["token"]);
    rig.shutdown(Duration::from_secs(5)).await;
}

// ---- QA-2906: a kind change never keeps the old secret (lens shell) ------

/// Edit, change the kind by mouse: the secret field says why it is empty,
/// a click on Save is refused with that reason on the secret field and
/// nothing is stored; with the new secret typed the save goes through and
/// the keychain holds the new secret only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_kind_asks_for_its_own_secret_by_mouse() {
    let (mut rig, mut app, keychain) = credentials_in(true).await;
    add_password(&mut app, &mut rig, "lab admin").await;
    assert_eq!(secrets(&keychain), ["hunter2-A1"]);

    open_edit(&mut app, &mut rig).await;
    assert!(
        app.screen().contains("••••••••"),
        "the stored secret is kept"
    );
    click_text(&mut app, "‹ Password ›");
    click_text(&mut app, "‹ Password ›");
    let screen = app.screen();
    assert!(screen.contains("‹ NTLM hash ›"), "{screen}");
    // Visible at once, before any save: the field says why it is empty.
    assert!(
        screen.contains("Kind changed · enter the new NTLM hash"),
        "{screen}"
    );
    assert!(!screen.contains("••••••••"), "no stored mask: {screen}");

    click_text(&mut app, "[ Save ]");
    app.pump(&mut rig, Duration::from_millis(100)).await;
    let screen = app.screen();
    assert!(screen.contains("Edit credential"), "still open: {screen}");
    assert!(
        screen.contains("Kind changed · enter the new NTLM hash"),
        "{screen}"
    );
    assert_eq!(stored_kinds(&rig), ["password"], "nothing stored");
    assert_eq!(secrets(&keychain), ["hunter2-A1"], "nothing changed");

    // The refusal put the focus on the secret field.
    app.type_text("aad3b435b51404eeaad3b435b51404ee");
    click_text(&mut app, "[ Save ]");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["ntlm-hash"]);
    assert_eq!(
        secrets(&keychain),
        ["aad3b435b51404eeaad3b435b51404ee"],
        "one entry, the new secret; the password is gone"
    );
    rig.shutdown(Duration::from_secs(5)).await;
}

/// The same by keyboard, for every other kind a password can become, and
/// back: Enter is refused until the secret is typed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_changed_kind_asks_for_its_own_secret_by_keyboard() {
    let (mut rig, mut app, keychain) = credentials_in(true).await;
    add_password(&mut app, &mut rig, "lab admin").await;

    for (keys, shown, notice, secret, stored) in [
        (
            "tab right",
            "‹ NTLM hash ›",
            "Kind changed · enter the new NTLM hash",
            "0123456789abcdef0123456789abcdef",
            "ntlm-hash",
        ),
        (
            "tab right",
            "‹ Token ›",
            "Kind changed · enter the new token",
            "tok-A1",
            "token",
        ),
        (
            "tab right right",
            "‹ Password ›",
            "Kind changed · enter the new password",
            "hunter3-A1",
            "password",
        ),
    ] {
        let before = stored_kinds(&rig);
        open_edit(&mut app, &mut rig).await;
        app.keys(keys);
        let screen = app.screen();
        assert!(screen.contains(shown), "{screen}");
        assert!(screen.contains(notice), "{screen}");
        app.keys("enter");
        app.pump(&mut rig, Duration::from_millis(100)).await;
        assert!(app.screen().contains("Edit credential"), "refused");
        assert_eq!(stored_kinds(&rig), before, "nothing stored");
        app.type_text(secret);
        app.keys("enter");
        form_closed(&mut app, &mut rig).await;
        assert_eq!(stored_kinds(&rig), [stored]);
        assert_eq!(secrets(&keychain), [secret], "only the new secret");
    }
    rig.shutdown(Duration::from_secs(5)).await;
}

/// Choosing the stored kind again before saving keeps the stored secret:
/// the mask is back, the notice is gone, the save needs no secret.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn going_back_to_the_stored_kind_keeps_the_stored_secret() {
    let (mut rig, mut app, keychain) = credentials_in(true).await;
    add_password(&mut app, &mut rig, "lab admin").await;

    open_edit(&mut app, &mut rig).await;
    app.keys("tab right");
    assert!(app.screen().contains("Kind changed"), "{}", app.screen());
    app.keys("left");
    let screen = app.screen();
    assert!(screen.contains("‹ Password ›"), "{screen}");
    assert!(!screen.contains("Kind changed"), "{screen}");
    assert!(screen.contains("••••••••"), "{screen}");
    // By mouse the same way round: two steps forward, two back.
    click_text(&mut app, "‹ Password ›");
    click_text(&mut app, "‹ NTLM hash ›");
    assert!(app.screen().contains("‹ Token ›"), "{}", app.screen());
    app.keys("left left");
    assert!(!app.screen().contains("Kind changed"), "{}", app.screen());
    click_text(&mut app, "[ Save ]");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["password"]);
    assert_eq!(secrets(&keychain), ["hunter2-A1"], "kept");
    rig.shutdown(Duration::from_secs(5)).await;
}

/// A kind with its own required field and an optional secret (key file,
/// passphrase may be empty): the path is asked for, no secret is, and the
/// old password is removed from the keychain, not left behind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_file_without_a_passphrase_leaves_no_secret_behind() {
    let (mut rig, mut app, keychain) = credentials_in(true).await;
    add_password(&mut app, &mut rig, "lab admin").await;
    assert_eq!(keychain.accounts().len(), 1);

    open_edit(&mut app, &mut rig).await;
    app.keys("tab left");
    let screen = app.screen();
    assert!(screen.contains("‹ Key file ›"), "{screen}");
    assert!(
        screen.contains("Kind changed · passphrase, may be empty"),
        "{screen}"
    );
    click_text(&mut app, "[ Save ]");
    app.pump(&mut rig, Duration::from_millis(100)).await;
    assert!(
        app.screen().contains("key file path is empty"),
        "{}",
        app.screen()
    );
    assert_eq!(keychain.accounts().len(), 1, "nothing changed yet");
    app.type_text("/home/u/.ssh/id_ed25519");
    click_text(&mut app, "[ Save ]");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["key-file"]);
    assert!(
        keychain.accounts().is_empty(),
        "the password is not left in the keychain: {:?}",
        keychain.accounts()
    );
    // And back to a password: required again, stored under the same entry.
    open_edit(&mut app, &mut rig).await;
    app.keys("tab right");
    assert!(app.screen().contains("‹ Password ›"), "{}", app.screen());
    app.keys("enter");
    app.pump(&mut rig, Duration::from_millis(100)).await;
    assert!(
        app.screen()
            .contains("Kind changed · enter the new password"),
        "{}",
        app.screen()
    );
    app.type_text("hunter4-A1");
    app.keys("enter");
    form_closed(&mut app, &mut rig).await;
    assert_eq!(stored_kinds(&rig), ["password"]);
    assert_eq!(secrets(&keychain), ["hunter4-A1"]);
    rig.shutdown(Duration::from_secs(5)).await;
}

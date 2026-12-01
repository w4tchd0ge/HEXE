//! Keymap editor tests (J2), the pure part: values and edits written for
//! an entry, old spellings migrated, the analysis of a captured chord
//! (same-context conflicts, inherited bindings hidden either way, text
//! fields, the kitty protocol), the rows per context and search, and a
//! property test: random rebind sequences, each judged by the loader's dry
//! run, never leave a `keymap.toml` the loader rejects or warns about.

use std::path::Path;

use proptest::prelude::*;

use super::*;
use crate::action::SettingsCmd;
use crate::config::edit::{check_candidate_file, ConfigFile};
use crate::config::{from_sources, Sources};

fn chord(s: &str) -> KeyChord {
    match s.parse() {
        Ok(c) => c,
        Err(e) => panic!("{s:?}: {e}"),
    }
}

fn defaults() -> Keymap {
    match default_keymap() {
        Some(k) => k.clone(),
        None => panic!("default keymap"),
    }
}

/// The keymap `text` loads to, with its warnings.
fn load(text: &str) -> (Keymap, Vec<String>) {
    let sources = Sources {
        config: None,
        keymap: Some(text.to_owned()),
        theme: None,
    };
    match from_sources(Path::new("/nonexistent-hexe-j2"), &sources) {
        Ok(c) => (
            c.keymap,
            c.warnings.into_iter().map(|w| w.message).collect(),
        ),
        Err(e) => panic!("{e}\n{text}"),
    }
}

fn dry_run(text: &str, edits: &[KeyEdit]) -> Result<String, String> {
    let next = candidate(text, edits).map_err(|e| e.to_string())?;
    let sources = Sources {
        config: None,
        keymap: Some(text.to_owned()),
        theme: None,
    };
    check_candidate_file(
        Path::new("/nonexistent-hexe-j2"),
        &sources,
        ConfigFile::Keymap,
        &next,
    )
    .map_err(|e| e.to_string())?;
    Ok(next)
}

#[test]
fn values_are_a_string_for_one_key_and_an_array_otherwise() {
    assert_eq!(chords_value(&[chord("ctrl+i")]).repr(), "\"ctrl+i\"");
    assert_eq!(
        chords_value(&[chord("f5"), chord("ctrl+space")]).repr(),
        "[\"f5\", \"ctrl+space\"]"
    );
    assert_eq!(chords_value(&[]).repr(), "[]");
    // Characters TOML must escape stay one valid value.
    assert_eq!(chords_value(&[chord("\\")]).repr(), "\"\\\\\"");
}

#[test]
fn desired_replaces_adds_and_never_duplicates() {
    let cur = [chord("f5"), chord("ctrl+space")];
    assert_eq!(
        desired(&cur, Slot::Replace(1), chord("f9")),
        [chord("f5"), chord("f9")]
    );
    assert_eq!(
        desired(&cur, Slot::Add, chord("f9")),
        [chord("f5"), chord("ctrl+space"), chord("f9")]
    );
    assert_eq!(desired(&cur, Slot::Add, chord("f5")), cur);
    assert_eq!(
        desired(&cur, Slot::Replace(0), chord("ctrl+space")),
        [chord("ctrl+space")]
    );
    // Out of range: an add.
    assert_eq!(desired(&[], Slot::Replace(3), chord("f9")), [chord("f9")]);
}

#[test]
fn the_default_is_removed_not_written_and_old_spellings_go() {
    let empty = HashMap::new();
    let cast = Action::CastRequest;
    let d = defaults();
    let edits = entry_edits(
        &empty,
        Context::Recast,
        &cast,
        d.declared(Context::Recast, &cast),
    );
    assert_eq!(edits, [KeyEdit::remove(&["recast"], "recast.cast")]);
    let text = "# old names\n[repeater]\n\"repeater.send\" = \"f9\" # nine\n";
    let user = user_entries(Some(text));
    let e = user
        .get(&(Context::Recast, "recast.cast".to_owned()))
        .cloned()
        .unwrap();
    assert_eq!(e.line, 3);
    assert_eq!(e.spellings, [("repeater".into(), "repeater.send".into())]);
    let edits = entry_edits(&user, Context::Recast, &cast, &[chord("f8")]);
    assert_eq!(
        edits,
        [
            KeyEdit::set(&["recast"], "recast.cast", chords_value(&[chord("f8")])),
            KeyEdit::remove(&["repeater"], "repeater.send"),
        ]
    );
    let next = dry_run(text, &edits).unwrap();
    assert!(next.starts_with("# old names\n[repeater]\n"), "{next}");
    assert!(
        next.contains("[recast]\n\"recast.cast\" = \"f8\""),
        "{next}"
    );
    assert!(!next.contains("repeater.send"), "{next}");
    let (km, _) = load(&next);
    assert_eq!(
        km.lookup(&[Context::Recast], &chord("f8")),
        Some(&Action::CastRequest)
    );
}

#[test]
fn an_old_collaborator_table_is_edited_where_the_loader_reads_it() {
    let text = "[collaborator]\n\"oast.poll_now\" = \"f9\"\n";
    let user = user_entries(Some(text));
    let poll = Action::OastPollNow;
    let edits = entry_edits(&user, Context::Oracle, &poll, &[chord("f8")]);
    let next = dry_run(text, &edits).unwrap();
    let (km, warnings) = load(&next);
    assert!(warnings.is_empty(), "{warnings:?}\n{next}");
    assert_eq!(km.lookup(&[Context::Oracle], &chord("f8")), Some(&poll));
    // The old f9 binding is gone; f9 now falls through to its default global
    // binding (insertion.toggle, M6), not the moved Oracle action.
    assert_eq!(
        km.lookup(&[Context::Oracle], &chord("f9")).map(Action::id),
        Some("insertion.toggle")
    );
}

#[test]
fn the_analysis_finds_conflicts_shadows_and_typing() {
    let km = defaults();
    // Same context: the loader would drop one of them.
    let a = analyse(&km, Context::Global, &Action::TabNext, chord("ctrl+q"));
    assert_eq!(a.same, Some(Action::Quit));
    assert_eq!(
        a.offer(Context::Global),
        Some((Context::Global, Action::Quit))
    );
    assert_eq!(
        buttons_for(Context::Global, &a)[0],
        CaptureButton::BindUnbinding(Context::Global, Action::Quit)
    );
    // Inherited: in [recast] Ctrl+T hides Global's Toggle intercept.
    let a = analyse(&km, Context::Recast, &Action::CastRequest, chord("ctrl+t"));
    assert_eq!(a.same, None);
    assert!(
        a.hides
            .contains(&(Context::Global, Action::ToggleIntercept)),
        "{a:?}"
    );
    assert_eq!(
        buttons_for(Context::Recast, &a)[..2],
        [
            CaptureButton::Bind,
            CaptureButton::BindUnbinding(Context::Global, Action::ToggleIntercept)
        ]
    );
    // An inner context wins: Alt+C inserts a payload in editors.
    let a = analyse(&km, Context::Global, &Action::Help, chord("alt+c"));
    assert_eq!(
        a.same,
        Some(Action::Oast(crate::action::OastCmd::CopyPayload))
    );
    assert!(
        a.hidden_by.contains(&(
            Context::Editor,
            Action::Oast(crate::action::OastCmd::InsertPayload)
        )),
        "{a:?}"
    );
    // A bare letter in [recast] types in its editors instead.
    let a = analyse(&km, Context::Recast, &Action::CastRequest, chord("x"));
    assert!(a.types_in.contains(&Context::Editor), "{a:?}");
    assert!(!a.steals_typing);
    let a = analyse(&km, Context::Editor, &Action::CastRequest, chord("x"));
    assert!(a.steals_typing);
    // Already one of its keys.
    let a = analyse(&km, Context::Global, &Action::Quit, chord("ctrl+q"));
    assert!(a.already);
    assert_eq!(
        buttons_for(Context::Global, &a),
        [CaptureButton::Retry, CaptureButton::Cancel]
    );
}

#[test]
fn the_analysis_explains_the_kitty_protocol() {
    let km = defaults();
    let a = analyse(&km, Context::Recast, &Action::CastRequest, chord("ctrl+i"));
    assert!(a.kitty);
    assert_eq!(a.collapse, Some(chord("tab")));
    let a = analyse(&km, Context::Recast, &Action::CastRequest, chord("tab"));
    assert!(!a.kitty);
    assert!(a.twins.contains(&chord("ctrl+i")), "{:?}", a.twins);
    let a = analyse(&km, Context::Recast, &Action::CastRequest, chord("ctrl+r"));
    assert!(a.twins.contains(&chord("ctrl+shift+r")), "{:?}", a.twins);
    let a = analyse(&km, Context::Recast, &Action::CastRequest, chord("super+x"));
    assert!(a.kitty);
    assert_eq!(a.collapse, None);
    let a = analyse(
        &km,
        Context::Recast,
        &Action::CastRequest,
        chord("ctrl+alt+@"),
    );
    assert!(a.altgr);
}

#[test]
fn rows_list_every_action_in_global_and_inherit_elsewhere() {
    let km = defaults();
    let labels = KeyLabels::default();
    let global = rows(&km, Context::Global, "", labels);
    assert_eq!(global.len(), bindable().len(), "every action, once");
    assert!(global.iter().all(|r| r.ctx == Context::Global));
    assert!(global
        .iter()
        .any(|r| r.action == Action::Quit && r.group == Group::Here));
    assert!(global
        .iter()
        .any(|r| r.action == Action::CastRequest && r.group == Group::Unbound));
    assert!(global
        .iter()
        .all(|r| r.action.category() != Category::Mouse));
    let recast = rows(&km, Context::Recast, "", labels);
    assert!(recast
        .iter()
        .any(|r| r.action == Action::CastRequest && r.group == Group::Here));
    assert!(recast
        .iter()
        .any(|r| r.action == Action::Quit && r.group == Group::Global));
    assert!(recast.iter().all(|r| r.group != Group::Unbound));
    for list in [&global, &recast] {
        let mut ids: Vec<(Context, &str)> = list.iter().map(|r| (r.ctx, r.action.id())).collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "a row twice");
    }
    // Groups stay together, in order.
    let groups: Vec<Group> = recast.iter().map(|r| r.group).collect();
    let mut sorted = groups.clone();
    sorted.sort();
    assert_eq!(groups, sorted);
}

#[test]
fn search_finds_titles_ids_and_keys_in_every_context() {
    let km = defaults();
    let labels = KeyLabels::default();
    for q in ["ctrl+space", "Ctrl+Space", "recast.cast", "cast req"] {
        let found = rows(&km, Context::Proxy, &q.to_lowercase(), labels);
        assert!(
            found.iter().any(|r| r.action == Action::CastRequest
                && r.ctx == Context::Recast
                && r.group == Group::Elsewhere),
            "{q}: {found:?}"
        );
    }
    // Not bound here, offered to bind here.
    let found = rows(&km, Context::Proxy, "cast request", labels);
    assert!(found
        .iter()
        .any(|r| r.action == Action::CastRequest && r.ctx == Context::Proxy));
    assert!(rows(&km, Context::Proxy, "zzz-nothing", labels).is_empty());
}

#[test]
fn editable_chords_leave_inherited_keys_to_global() {
    let km = defaults();
    let row = |ctx, action, group| KeyRow { ctx, action, group };
    assert!(editable_chords(&km, &row(Context::Recast, Action::Quit, Group::Global)).is_empty());
    assert_eq!(
        editable_chords(&km, &row(Context::Global, Action::Quit, Group::Here)),
        [chord("ctrl+q")]
    );
    assert_eq!(
        without(&km, Context::Global, &Action::Quit, chord("ctrl+q")),
        Vec::<KeyChord>::new()
    );
}

#[test]
fn a_bind_that_unbinds_the_other_side_passes_the_dry_run() {
    let km = defaults();
    let user = HashMap::new();
    let cap = Capture {
        ctx: Context::Global,
        action: Action::TabNext,
        slot: Slot::Replace(0),
        stage: Stage::Waiting,
    };
    let c = chord("ctrl+q");
    let bind = button_edits(&km, &user, &cap, c, &CaptureButton::Bind).unwrap();
    assert!(dry_run("", &bind).is_err(), "a conflict is a new warning");
    let both = button_edits(
        &km,
        &user,
        &cap,
        c,
        &CaptureButton::BindUnbinding(Context::Global, Action::Quit),
    )
    .unwrap();
    let next = dry_run("", &both).unwrap();
    let (live, warnings) = load(&next);
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(live.lookup(&[], &c), Some(&Action::TabNext));
    assert!(live.bindings_for(&Action::Quit, &[]).is_empty());
    assert_eq!(
        button_edits(&km, &user, &cap, c, &CaptureButton::Retry),
        None
    );
}

#[test]
fn settings_key_commands_are_bindable_and_unbound_by_default() {
    let km = defaults();
    for cmd in [
        SettingsCmd::KeyAdd,
        SettingsCmd::KeyRemove,
        SettingsCmd::KeyReset,
    ] {
        let a = Action::Settings(cmd);
        assert!(a.is_bindable(), "{cmd:?}");
        for ctx in Context::ALL {
            assert!(km.declared(ctx, &a).is_empty(), "{cmd:?} in {ctx}");
        }
    }
}

const CONTEXTS: [Context; 7] = [
    Context::Global,
    Context::Recast,
    Context::Editor,
    Context::List,
    Context::Proxy,
    Context::SettingsFields,
    Context::TextInput,
];

const CHORDS: [&str; 14] = [
    "ctrl+q",
    "f5",
    "alt+.",
    "ctrl+i",
    "tab",
    "x",
    "enter",
    "ctrl+space",
    "f12",
    "ctrl+shift+r",
    "up",
    "alt+m",
    "ctrl+t",
    "esc",
];

fn actions() -> Vec<Action> {
    vec![
        Action::Quit,
        Action::Help,
        Action::TabNext,
        Action::CastRequest,
        Action::RecastTabNext,
        Action::Copy,
        Action::Search,
        Action::ScrollUp,
        Action::Confirm,
        Action::Settings(SettingsCmd::Edit),
        Action::SendToRitual,
        Action::ToggleIntercept,
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    /// Random sequences of binds (replace / add, with or without the
    /// offered unbind), removes and resets, each written only when the
    /// loader's dry run accepts it, always leave a file that loads with no
    /// warning; and the analysis predicts the loader: a key with no
    /// same-context conflict always binds.
    #[test]
    fn random_rebinds_never_produce_a_keymap_the_loader_rejects(
        ops in proptest::collection::vec(
            (0..CONTEXTS.len(), 0..12usize, 0..CHORDS.len(), 0..4u8, 0..3usize),
            1..10,
        )
    ) {
        let acts = actions();
        let mut text = String::from("# mine\n");
        for (ci, ai, ki, kind, slot) in ops {
            let (km, warnings) = load(&text);
            prop_assert!(warnings.is_empty(), "{:?}\n{}", warnings, text);
            let user = user_entries(Some(&text));
            let ctx = CONTEXTS[ci];
            let action = &acts[ai % acts.len()];
            let c = chord(CHORDS[ki]);
            let current = km.declared(ctx, action).to_vec();
            let edits: Vec<Vec<KeyEdit>> = match kind {
                0 | 1 => {
                    let slot = if kind == 0 && !current.is_empty() {
                        Slot::Replace(slot % current.len())
                    } else {
                        Slot::Add
                    };
                    let cap = Capture {
                        ctx,
                        action: action.clone(),
                        slot,
                        stage: Stage::Waiting,
                    };
                    let a = analyse(&km, ctx, action, c);
                    let buttons = buttons_for(ctx, &a);
                    if a.same.is_none() && !a.already {
                        let bind = button_edits(&km, &user, &cap, c, &CaptureButton::Bind);
                        let bind = bind.unwrap_or_default();
                        prop_assert!(
                            dry_run(&text, &bind).is_ok(),
                            "bind {} to {} in {} refused\n{}",
                            c, action.id(), ctx, text
                        );
                    }
                    buttons
                        .iter()
                        .filter_map(|b| button_edits(&km, &user, &cap, c, b))
                        .collect()
                }
                2 if !current.is_empty() => {
                    let gone = current[slot % current.len()];
                    let rest = without(&km, ctx, action, gone);
                    vec![entry_edits(&user, ctx, action, &rest)]
                }
                _ => vec![reset_edits(&user, ctx, action)],
            };
            // The user's choice: the last offered write the dry run takes.
            if let Some(next) = edits.iter().rev().find_map(|e| dry_run(&text, e).ok()) {
                text = next;
            }
        }
        let (_, warnings) = load(&text);
        prop_assert!(warnings.is_empty(), "{:?}\n{}", warnings, text);
        prop_assert!(text.starts_with("# mine\n"), "{}", text);
    }
}

/// Every entry of every context, comparable (ids and canonical chords).
fn entries(km: &Keymap) -> Vec<(Context, String, Vec<String>)> {
    let mut out: Vec<(Context, String, Vec<String>)> = Context::ALL
        .into_iter()
        .flat_map(|ctx| {
            km.entries_in(ctx)
                .into_iter()
                .map(move |(a, chords)| {
                    (
                        ctx,
                        a.id().to_owned(),
                        chords.iter().map(ToString::to_string).collect(),
                    )
                })
                .collect::<Vec<_>>()
        })
        .collect();
    out.sort();
    out
}

/// The Settings undo of `edits` written over `before` (QA review of J2):
/// each key back to its raw text before the write, or removed.
fn undo_of(before: &str, edits: &[KeyEdit]) -> Vec<KeyEdit> {
    edits
        .iter()
        .map(|e| {
            let path: Vec<&str> = e.path.iter().map(String::as_str).collect();
            match edit::raw_value(before, &path, &e.key) {
                Some(raw) => KeyEdit::set(&path, &e.key, EditValue::Raw(raw)),
                None => KeyEdit::remove(&path, &e.key),
            }
        })
        .collect()
}

/// Files the user may already have: empty, old `[repeater]` names, an old
/// `[collaborator]` table, multi-line arrays with comments, CRLF, a BOM,
/// an inline table and dotted keys.
const STARTS: [&str; 8] = [
    "# mine\n",
    "# mine\n[repeater]\n\"repeater.send\" = \"f9\" # nine\n",
    "# mine\n[collaborator]\n\"oast.poll_now\" = \"f9\"\n",
    "# mine\n[global]\n\"app.help\" = [\n  \"?\", # q\n  \"f1\",\n]\n",
    "# mine\r\n[recast]\r\n\"recast.cast\" = \"f9\" # c\r\n",
    "\u{feff}# mine\n[global]\n\"app.quit\" = \"ctrl+q\"\n",
    "# mine\nrecast = { \"recast.cast\" = \"f9\" }\n",
    "# mine\nglobal.\"app.help\" = \"f1\"\n",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    /// Random rebind sequences from odd and legacy files: every write the
    /// dry run accepts is undone exactly by the Settings undo (each key
    /// back to its raw text: the loaded keymap and its warnings are what
    /// they were) and redone by the same edits; the way-back rule keeps
    /// Quit and the palette reachable without the kitty protocol
    /// (QA-260, QA-261).
    #[test]
    fn undo_and_redo_of_random_rebinds_are_exact(
        start in 0..STARTS.len(),
        ops in proptest::collection::vec(
            (0..CONTEXTS.len(), 0..12usize, 0..CHORDS.len(), 0..4u8, 0..3usize, any::<bool>()),
            1..8,
        )
    ) {
        let acts = actions();
        let mut text = STARTS[start].to_owned();
        let quit_or_palette = |km: &Keymap| {
            essential().iter().all(|a| {
                km.declared(Context::Global, a)
                    .iter()
                    .any(|c| !c.needs_enhanced_keyboard())
            })
        };
        for (ci, ai, ki, kind, slot, undo_it) in ops {
            let (km, warnings) = load(&text);
            prop_assert!(quit_or_palette(&km), "{}", text);
            let user = user_entries(Some(&text));
            let ctx = CONTEXTS[ci];
            let action = &acts[ai % acts.len()];
            let c = chord(CHORDS[ki]);
            let current = km.declared(ctx, action).to_vec();
            let offered: Vec<Vec<KeyEdit>> = match kind {
                0 | 1 => {
                    let slot = if kind == 0 && !current.is_empty() {
                        Slot::Replace(slot % current.len())
                    } else {
                        Slot::Add
                    };
                    let cap = Capture {
                        ctx,
                        action: action.clone(),
                        slot,
                        stage: Stage::Waiting,
                    };
                    let a = analyse(&km, ctx, action, c);
                    buttons_for(ctx, &a)
                        .iter()
                        .filter_map(|b| button_edits(&km, &user, &cap, c, b))
                        .collect()
                }
                2 if !current.is_empty() => {
                    let gone = current[slot % current.len()];
                    let rest = without(&km, ctx, action, gone);
                    vec![entry_edits(&user, ctx, action, &rest)]
                }
                _ => vec![reset_edits(&user, ctx, action)],
            };
            // The last offer the dry run and the way-back rule accept.
            let chosen = offered.iter().rev().find_map(|e| {
                let next = dry_run(&text, e).ok()?;
                let (after, _) = load(&next);
                stranded(&km, &after).is_none().then(|| (e.clone(), next))
            });
            let Some((edits, next)) = chosen else { continue };
            let (after, after_warnings) = load(&next);
            // Undo: exact on the keymap and its warnings.
            let undo = undo_of(&text, &edits);
            let back = candidate(&next, &undo);
            prop_assert!(back.is_ok(), "{:?}\n{}", back, next);
            let back = back.unwrap_or_default();
            let (km_back, warnings_back) = load(&back);
            prop_assert_eq!(entries(&km_back), entries(&km), "undo\n{}\n{}", text, back);
            prop_assert_eq!(&warnings_back, &warnings, "undo\n{}\n{}", text, back);
            // Redo: the same edits on the undone text.
            let again = candidate(&back, &edits);
            prop_assert!(again.is_ok(), "{:?}\n{}", again, back);
            let again = again.unwrap_or_default();
            let (km_again, warnings_again) = load(&again);
            prop_assert_eq!(entries(&km_again), entries(&after), "redo\n{}", again);
            prop_assert_eq!(&warnings_again, &after_warnings, "redo\n{}", again);
            text = if undo_it { back } else { next };
        }
        let (km, _) = load(&text);
        prop_assert!(quit_or_palette(&km), "{}", text);
    }
}

/// UX should-fix 5 (`keymap-no-alt.md`): Alt-only bindings, except a
/// kitty-only primary with an Alt fallback; `alt-only` filters the rows.
#[test]
fn alt_only_bindings_and_their_search_filter() {
    let c = |cs: &[&str]| cs.iter().map(|s| chord(s)).collect::<Vec<_>>();
    assert!(alt_only(&c(&["alt+r"])));
    assert!(alt_only(&c(&["alt+left", "alt+shift+,"])));
    assert!(
        !alt_only(&c(&["ctrl+shift+r", "alt+shift+r"])),
        "decided rule"
    );
    assert!(!alt_only(&c(&["shift+f10", "alt+m"])));
    assert!(!alt_only(&[]));
    let km = defaults();
    let labels = KeyLabels::default();
    let found = rows(&km, Context::Global, "alt-only", labels);
    // The No-ALT remap (2026-11-10) gave every former Alt-only default a
    // Ctrl+Shift primary, so render.toggle is no longer Alt-only; the lone
    // remaining Alt-only default is recast.template_change (alt+t, out of the
    // remap's scope), which the filter surfaces from [recast].
    assert!(
        found
            .iter()
            .any(|r| r.action.id() == "recast.template_change"),
        "{found:?}"
    );
    assert!(
        found.iter().all(|r| r.action.id() != "render.toggle"),
        "{found:?}"
    );
    assert!(found.iter().all(|r| r.action != Action::SwitchToRecast));
    assert!(found.iter().all(|r| r.group != Group::Unbound));
    assert_eq!(rows(&km, Context::Global, "/alt-only", labels), found);
}

/// QA-266: a typed key (maybe pasted text) is never bound by Enter.
#[test]
fn typed_keys_are_the_ones_paste_can_deliver() {
    for k in ["x", "space", "enter", "tab", "shift+a", "backspace"] {
        assert!(typed(chord(k)), "{k}");
    }
    for k in ["ctrl+x", "alt+x", "f5", "esc"] {
        assert!(!typed(chord(k)), "{k}");
    }
}

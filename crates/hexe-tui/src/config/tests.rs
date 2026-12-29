//! Loading and layering tests; the `watcher` module drives the real
//! file watcher on temp dirs.

use std::fs;
use std::net::SocketAddr;

use super::*;
use crate::action::Action;
use crate::keymap::{KeyChord, Severity, KNOWN_CHAINS};

fn chord(s: &str) -> KeyChord {
    s.parse().unwrap()
}

fn sources(config: Option<&str>, keymap: Option<&str>, theme: Option<&str>) -> Sources {
    Sources {
        config: config.map(str::to_owned),
        keymap: keymap.map(str::to_owned),
        theme: theme.map(str::to_owned),
    }
}

fn load_text(config: &str) -> Result<Config, ConfigError> {
    from_sources(Path::new("/cfg"), &sources(Some(config), None, None))
}

// ---------------------------------------------------------------------------
// [apprentice] built-in model keys (AP6 step 7)
// ---------------------------------------------------------------------------

fn messages(c: &Config) -> Vec<String> {
    c.warnings.iter().map(|w| w.message.clone()).collect()
}

/// UPSTREAM-6: a `config.toml` that is gone or empty while a proxy is in use
/// does not mean "connect directly".
#[test]
fn a_config_that_vanishes_does_not_turn_the_upstream_proxy_off() {
    let on = load_text("[upstream_proxy]\nhttp = \"http://127.0.0.1:3128\"\n").unwrap();
    let off = load_text("[ui]\n").unwrap();
    for empty in ["", "\n", " \r\n\t"] {
        let empty = load_text(empty).unwrap();
        assert!(empty.upstream_after(&on.upstream()).blocked);
        assert!(!empty.upstream_after(&off.upstream()).is_active());
    }
    let gone = from_sources(Path::new("/cfg"), &sources(None, None, None)).unwrap();
    let now = on.upstream();
    assert!(gone.upstream_after(&now).blocked);
    // It stays that way while the file is away, and ends when it is back.
    assert!(gone.upstream_after(&gone.upstream_after(&now)).blocked);
    assert_eq!(on.upstream_after(&gone.upstream_after(&now)), now);
    // A file without the setting is the user's word, and without a proxy
    // there is nothing to protect.
    assert!(!off.upstream_after(&now).is_active());
    assert!(!gone.upstream_after(&off.upstream()).is_active());
}

/// `[launch] terminal`: auto by default, a terminal id picks it, anything
/// else warns and means auto.
#[test]
fn launch_terminal_is_validated_with_a_warning() {
    use crate::launch::Terminal;
    let c = load_text("").unwrap();
    assert_eq!(c.settings.launch.terminal(), None);
    assert!(messages(&c).iter().all(|m| !m.contains("[launch]")));
    for (text, want) in [
        ("auto", None),
        ("kitty", Some(Terminal::Kitty)),
        ("wezterm", Some(Terminal::Wezterm)),
        ("ghostty", Some(Terminal::Ghostty)),
    ] {
        let c = load_text(&format!("[launch]\nterminal = \"{text}\"\n")).unwrap();
        assert_eq!(c.settings.launch.terminal(), want, "{text}");
        assert!(messages(&c).is_empty(), "{:?}", messages(&c));
    }
    let c = load_text("[launch]\nterminal = \"xterm\"\n").unwrap();
    assert_eq!(c.settings.launch.terminal(), None);
    assert!(
        messages(&c)
            .iter()
            .any(|m| m.contains("[launch] terminal `xterm`") && m.contains("using auto")),
        "{:?}",
        messages(&c)
    );
    let c = load_text("[launch]\nshell = \"x\"\n").unwrap();
    assert!(messages(&c).iter().any(|m| m.contains("launch.shell")));
}

#[test]
fn the_built_in_model_is_off_by_default() {
    let c = load_text("").unwrap();
    let a = &c.settings.apprentice;
    assert!(a.endpoint.is_none() && a.model.is_none());
    assert!(!a.allow_remote && !a.allow_remote_plaintext && !a.use_api_key);
    assert!(a.problems().is_empty());
    let d = crate::app::driver_config(a);
    assert!(d.endpoint.is_none());
    assert_eq!(d.budgets, crate::engine::apprentice::Budgets::default());
}

#[test]
fn endpoint_and_model_come_together() {
    // Playtest #9 (QA-2323): half set up is a quiet note, never a warning
    // (a warning made Settings refuse whichever was entered first).
    let c = load_text("[apprentice]\nendpoint = \"http://127.0.0.1:11434/v1\"\n").unwrap();
    assert!(messages(&c).is_empty(), "{:?}", messages(&c));
    assert_eq!(c.settings.apprentice.setup_note(), Some("needs a model"));
    assert!(crate::app::driver_config(&c.settings.apprentice)
        .endpoint
        .is_none());
    let c = load_text("[apprentice]\nmodel = \"qwen\"\n").unwrap();
    assert!(messages(&c).is_empty(), "{:?}", messages(&c));
    assert_eq!(
        c.settings.apprentice.setup_note(),
        Some("needs an endpoint")
    );
    let c = load_text("[apprentice]\nendpoint = \"http://127.0.0.1:11434/v1\"\nmodel = \"qwen\"\n")
        .unwrap();
    assert!(messages(&c).is_empty(), "{:?}", messages(&c));
    let d = crate::app::driver_config(&c.settings.apprentice);
    assert_eq!(d.endpoint.unwrap().label(), "127.0.0.1:11434");
    assert_eq!(d.model.as_deref(), Some("qwen"));
    // A bad endpoint or model is a load problem, never an error.
    for (text, want) in [
        (
            "endpoint = \"ftp://x\"\nmodel = \"m\"",
            "only http and https",
        ),
        (
            "endpoint = \"http://u:p@127.0.0.1\"\nmodel = \"m\"",
            "user name or password",
        ),
        (
            "endpoint = \"http://127.0.0.1\"\nmodel = \"a\\u001b\"",
            "control character",
        ),
        ("endpoint = \"http://127.0.0.1\"\nmodel = \"\"", "is empty"),
    ] {
        let c = load_text(&format!("[apprentice]\n{text}\n")).unwrap();
        assert!(
            messages(&c).iter().any(|m| m.contains(want)),
            "{text}: {:?}",
            messages(&c)
        );
        assert!(crate::app::driver_config(&c.settings.apprentice)
            .endpoint
            .is_none());
    }
}

#[test]
fn a_remote_endpoint_loads_with_a_warning_and_is_left_to_the_engine() {
    let c = load_text("[apprentice]\nendpoint = \"https://api.example.com/v1\"\nmodel = \"m\"\n")
        .unwrap();
    assert!(messages(&c)
        .iter()
        .any(|m| m.contains("api.example.com:443 is not loopback")));
    let d = crate::app::driver_config(&c.settings.apprentice);
    assert!(
        d.endpoint.is_some() && !d.allow_remote,
        "the engine shows Refused"
    );
    let c = load_text(
        "[apprentice]\nendpoint = \"http://10.0.0.5:11434/v1\"\nmodel = \"m\"\nallow_remote = true\n",
    )
    .unwrap();
    assert!(messages(&c).iter().any(|m| m.contains("plain http")));
    let c = load_text(
        "[apprentice]\nendpoint = \"http://10.0.0.5:11434/v1\"\nmodel = \"m\"\nallow_remote = true\nallow_remote_plaintext = true\n",
    )
    .unwrap();
    assert!(messages(&c).is_empty(), "{:?}", messages(&c));
}

#[test]
fn a_secret_under_apprentice_is_a_problem_that_never_echoes() {
    for key in ["api_key", "token"] {
        let c = load_text(&format!(
            "[apprentice]\nendpoint = \"http://127.0.0.1:1/v1\"\nmodel = \"m\"\n{key} = \"sk-CANARY-42\"\n"
        ))
        .unwrap();
        let all = messages(&c).join("\n");
        assert!(all.contains(settings::SECRET_IN_CONFIG), "{all}");
        assert!(
            !all.contains("CANARY") && !all.contains("unknown key"),
            "{all}"
        );
        assert!(c.settings.apprentice.secret_in_config);
        assert!(!format!("{:?}", c.settings).contains("CANARY"));
        assert!(crate::app::driver_config(&c.settings.apprentice)
            .endpoint
            .is_none());
    }
}

#[test]
fn budgets_out_of_range_are_clamped_with_a_warning() {
    let c = load_text("[apprentice]\ncontext_bytes = 99999999\nmax_rounds = 0\n").unwrap();
    let m = messages(&c);
    assert!(
        m.iter()
            .any(|m| m
                .contains("context_bytes 99999999 is out of range 8192..=2097152; using 2097152")),
        "{m:?}"
    );
    assert!(m.iter().any(|m| m.contains("max_rounds 0 is out of range")));
    let d = crate::app::driver_config(&c.settings.apprentice);
    assert_eq!(d.budgets.context_bytes, 2 * 1024 * 1024);
    assert_eq!(d.budgets.max_rounds, 1);
    let c =
        load_text("[apprentice]\ncontext_bytes = 2097152\nanswer_timeout_secs = 1800\n").unwrap();
    assert!(messages(&c).is_empty());
}

#[test]
fn embedded_defaults_parse_and_match_default_impls() {
    let s = default_settings().unwrap();
    assert_eq!(s, Settings::default());
    // Checked the strict way too: the reference file has no stray keys.
    let mut unknown = Vec::new();
    let _: Settings =
        serde_ignored::deserialize(toml::Deserializer::new(DEFAULT_CONFIG_TOML), |p| {
            unknown.push(p.to_string())
        })
        .unwrap();
    assert!(unknown.is_empty(), "{unknown:?}");
}

#[test]
fn default_values_per_spec() {
    let s = Settings::default();
    assert_eq!(s.ui.key_labels, KeyLabels::Physical);
    assert_eq!(s.ui.theme, "auto");
    assert_eq!(s.ui.color, crate::theme::ColorSetting::Auto);
    assert_eq!(s.mouse.double_click_ms, 400);
    assert_eq!(s.mouse.scroll_lines, 3);
    assert_eq!(s.editors.default, "builtin");
    assert_eq!(
        s.proxy.listen,
        "127.0.0.1:8080".parse::<SocketAddr>().unwrap()
    );
    assert!(!s.proxy.intercept_on_start);
    assert!(!s.proxy.upstream_tls_verify);
    assert_eq!(s.logging.level, LogLevel::Info);
    assert_eq!(s.startup.mode, StartupMode::Prompt);
    assert!(s.tools.is_empty());
}

#[test]
fn startup_mode_parses_and_rejects_unknown_values() {
    for (text, want) in [
        ("prompt", StartupMode::Prompt),
        ("temporary", StartupMode::Temporary),
        ("last", StartupMode::Last),
    ] {
        let c = load_text(&format!("[startup]\nmode = \"{text}\"\n")).unwrap();
        assert_eq!(c.settings.startup.mode, want);
    }
    assert!(load_text("[startup]\nmode = \"ask\"\n").is_err());
}

#[test]
fn no_files_means_defaults() {
    let c = from_sources(Path::new("/cfg"), &Sources::default()).unwrap();
    assert_eq!(c.settings, Settings::default());
    assert!(c.warnings.is_empty());
    assert!(c.theme.is_empty());
    assert!(c.present.is_empty());
    assert_eq!(
        c.keymap.lookup(&[], &chord("ctrl+q")).map(Action::id),
        Some("app.quit")
    );
}

#[test]
fn missing_directory_loads_defaults() {
    let tmp = tempfile::tempdir().unwrap();
    let c = load(&tmp.path().join("nope")).unwrap();
    assert_eq!(c.settings, Settings::default());
}

#[test]
fn user_overrides_layer_over_defaults() {
    let c = load_text(
        r#"
        [mouse]
        scroll_lines = 5

        [proxy]
        listen = "0.0.0.0:9090"

        [editors]
        recast = "nvim"
        "#,
    )
    .unwrap();
    let s = &c.settings;
    assert_eq!(s.mouse.scroll_lines, 5);
    // Siblings in a touched section keep their defaults.
    assert_eq!(s.mouse.double_click_ms, 400);
    assert_eq!(
        s.proxy.listen,
        "0.0.0.0:9090".parse::<SocketAddr>().unwrap()
    );
    assert!(!s.proxy.upstream_tls_verify);
    assert_eq!(s.editors.default, "builtin");
    assert_eq!(s.editors.recast.as_deref(), Some("nvim"));
    // Untouched sections are pure defaults.
    assert_eq!(s.ui, UiConfig::default());
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    assert_eq!(c.present, vec![CONFIG_FILE]);
}

/// Playtest B1: upstream certificates are not verified unless the user asks
/// for it; an explicit `true` still verifies.
#[test]
fn upstream_tls_verification_is_off_unless_asked_for() {
    assert!(!ProxyConfig::default().upstream_tls_verify);
    let c = load_text("[proxy]\nlisten = \"127.0.0.1:8080\"\n").unwrap();
    assert!(!c.settings.proxy.upstream_tls_verify);
    let c = load_text("[proxy]\nupstream_tls_verify = true\n").unwrap();
    assert!(c.settings.proxy.upstream_tls_verify);
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let c = load_text("[proxy]\nupstream_tls_verify = false\n").unwrap();
    assert!(!c.settings.proxy.upstream_tls_verify);
}

/// Playtest B8: what Proxy history hides by default, and the ways to change
/// it. Scripts are not on the default list; `[]` hides nothing; a name the
/// loader does not know is an error, not a silent miss.
#[test]
fn the_history_hide_list_has_a_default_and_reads_a_list() {
    use hexe_core::history::{HideClass, HideSet};
    let default = ProxyConfig::default().history_hide;
    assert_eq!(default, HideSet::DEFAULT);
    let names: Vec<&str> = default.classes().map(HideClass::as_str).collect();
    assert_eq!(names, ["image", "media", "css", "font", "sourcemap"]);
    let c = load_text("[proxy]\nlisten = \"127.0.0.1:8080\"\n").unwrap();
    assert_eq!(c.settings.proxy.history_hide, HideSet::DEFAULT);
    let c = load_text("[proxy]\nhistory_hide = [\"script\", \"css\", \"css\"]\n").unwrap();
    assert_eq!(
        c.settings.proxy.history_hide,
        HideSet::of([HideClass::Script, HideClass::Css])
    );
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let c = load_text("[proxy]\nhistory_hide = []\n").unwrap();
    assert!(c.settings.proxy.history_hide.is_empty());
    for bad in [
        "[proxy]\nhistory_hide = [\"Image\"]\n",
        "[proxy]\nhistory_hide = [\"svg\"]\n",
        "[proxy]\nhistory_hide = \"image\"\n",
    ] {
        assert!(load_text(bad).is_err(), "{bad}");
    }
}

/// Playtest B2: HEXE's browser refuses out-of-scope sites only when asked
/// to; the engine gets the same value, and the core default agrees.
#[test]
fn the_browser_refuses_out_of_scope_only_when_asked() {
    assert!(!crate::config::settings::BrowserConfig::default().block_out_of_scope);
    assert!(!hexe_core::browser::BrowserSettings::default().block_out_of_scope);
    let c = load_text("[browser]\nprofile = \"project\"\n").unwrap();
    assert!(!c.settings.browser.block_out_of_scope);
    assert!(!c.settings.browser.to_core().block_out_of_scope);
    let c = load_text("[browser]\nblock_out_of_scope = true\n").unwrap();
    assert!(c.settings.browser.block_out_of_scope);
    assert!(c.settings.browser.to_core().block_out_of_scope);
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    // Hexglass (BX2): on by default, `false` turns it off.
    assert!(crate::config::settings::BrowserConfig::default().extension);
    assert!(hexe_core::browser::BrowserSettings::default().extension);
    let c = load_text("[browser]\nextension = false\n").unwrap();
    assert!(!c.settings.browser.to_core().extension);
    let c = load_text("[browser]\nblock_out_of_scope = false\n").unwrap();
    assert!(!c.settings.browser.block_out_of_scope);
}

/// BX-E: `[browser.extensions]` is a map of names to absolute (or `~/`)
/// folders; the engine gets `~` expanded; a bad name or a relative path
/// is the loader's error, never a silent entry.
#[test]
fn browser_extensions_are_a_map_of_folders() {
    let c = load_text(
        "[browser.extensions]\ncookie-editor = \"/ext/cookie\"\nviewer = \"~/ext/viewer\"\n",
    )
    .unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let core = c.settings.browser.to_core().user_extensions;
    assert_eq!(core.len(), 2);
    assert_eq!(core[0], ("cookie-editor".into(), "/ext/cookie".into()));
    assert_eq!(core[1].0, "viewer");
    assert!(!core[1].1.starts_with('~'), "{core:?}");
    assert!(core[1].1.ends_with("/ext/viewer"), "{core:?}");
    for bad in [
        "[browser.extensions]\n\"a.b\" = \"/x\"\n",
        "[browser.extensions]\na = \"relative/x\"\n",
        "[browser.extensions]\na = \"/x\\u0007\"\n",
    ] {
        let err = load_text(bad).map(|_| ()).unwrap_err().to_string();
        assert!(err.contains("browser.extensions"), "{bad}: {err}");
    }
    assert!(hexe_core::browser::BrowserSettings::default()
        .user_extensions
        .is_empty());
}

#[test]
fn unknown_keys_warn_and_load() {
    let c = load_text(
        r#"
        future_section = 1
        [ui]
        theme = "light"
        colour = "red"
        [mouse.acceleration]
        on = true
        "#,
    )
    .unwrap();
    assert_eq!(c.settings.ui.theme, "light");
    let msgs: Vec<String> = c.warnings.iter().map(ToString::to_string).collect();
    assert_eq!(msgs.len(), 3, "{msgs:?}");
    for key in ["future_section", "ui.colour", "mouse.acceleration"] {
        assert!(
            msgs.iter().any(|m| m.contains(&format!("`{key}`"))),
            "{key} not in {msgs:?}"
        );
    }
    assert!(msgs[0].starts_with("/cfg/config.toml: "), "{}", msgs[0]);
}

/// `[render] cell_px` is a known key, and a bad value of any type loads
/// with one config warning naming it (never a parse error), meaning auto.
#[test]
fn render_cell_px_is_known_and_never_fatal() {
    let c = load_text("[render]\ncell_px = [20, 40]\n").unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    assert_eq!(c.settings.render.resolve().0.cell_px, Some((20, 40)));
    for bad in [
        "cell_px = \"big\"",
        "cell_px = [0, 99]",
        "cell_px = { w = 1 }",
    ] {
        let c = load_text(&format!("[render]\n{bad}\n")).unwrap();
        let msgs: Vec<String> = c.warnings.iter().map(ToString::to_string).collect();
        assert_eq!(msgs.len(), 1, "{bad}: {msgs:?}");
        assert!(msgs[0].contains("[render] cell_px "), "{bad}: {msgs:?}");
        assert!(msgs[0].contains("ignored"), "{bad}: {msgs:?}");
        assert!(!msgs[0].contains("unknown key"), "{bad}: {msgs:?}");
        assert_eq!(c.settings.render.resolve().0.cell_px, None, "{bad}");
    }
}

/// R9 (config hardening acceptance): a `config.toml` that tries to weaken
/// the render isolation (disable the sandbox, enable JavaScript or the
/// network, pass extra args) or set a limit past its hard maximum is loaded
/// with the hostile keys ignored (each warned) and every number clamped. The
/// resolved settings never carry an unsafe value, and the live-image policy
/// stays off (it is a per-project opt-in, never global).
#[test]
fn hostile_render_config_is_neutralised_with_warnings() {
    let c = load_text(
        r#"
        [render]
        no_sandbox = true
        javascript = true
        network = true
        extra_args = ["--no-sandbox", "--disable-setuid-sandbox"]

        [render.chromium]
        timeout_secs = 9000
        viewport = 100000
        images = "history+live-in-scope"

        [render.pdf]
        max_pages = 10000
        dpi = 100000

        [render.limits]
        max_images = 100000
        "#,
    )
    .unwrap();

    // Every isolation switch is reported as ignored "and cannot be configured".
    let warns: Vec<String> = c.warnings.iter().map(ToString::to_string).collect();
    for key in ["no_sandbox", "javascript", "network", "extra_args"] {
        assert!(
            warns
                .iter()
                .any(|m| m.contains(&format!("`render.{key}`"))
                    && m.contains("cannot be configured")),
            "{key} not reported as an ignored isolation switch: {warns:?}"
        );
    }

    // Resolving clamps every number to its hard maximum and refuses the
    // global live-image opt-in, each with a warning.
    let (opts, rwarns) = c.settings.render.resolve();
    use hexe_core::render::{
        ImagePolicy, HARD_MAX_IMAGES, HARD_MAX_PDF_DPI, HARD_MAX_PDF_PAGES, HARD_MAX_TIMEOUT,
        VIEWPORT_PX,
    };
    let s = &opts.settings;
    assert_eq!(s.limits.timeout, HARD_MAX_TIMEOUT);
    assert_eq!(
        s.chromium.viewport,
        hexe_core::render::Viewport::Px(*VIEWPORT_PX.end())
    );
    assert_eq!(s.limits.pdf_max_pages, HARD_MAX_PDF_PAGES);
    assert_eq!(s.limits.pdf_dpi, HARD_MAX_PDF_DPI);
    assert_eq!(s.limits.max_images, HARD_MAX_IMAGES);
    // The global config can never opt into live image fetching.
    assert_eq!(s.chromium.images, ImagePolicy::HistoryOnly);
    assert!(
        rwarns.iter().any(|m| m.contains("per-project")),
        "global live opt-in refused: {rwarns:?}"
    );
    // The sanitised settings are a fixed point: nothing is over a cap.
    assert_eq!(s.clone().sanitized(), *s);
}

#[test]
fn type_error_reports_line_and_column() {
    let text = "[ui]\ntheme = \"dark\"\n\n[mouse]\nscroll_lines = \"three\"\n";
    let e = load_text(text).unwrap_err();
    assert_eq!(e.path(), Some(Path::new("/cfg/config.toml")));
    assert_eq!(
        e.location(),
        Some(Location {
            line: 5,
            column: 16
        })
    );
    let shown = e.to_string();
    assert!(shown.starts_with("/cfg/config.toml:5:16: "), "{shown}");
    assert!(!shown.contains('\n'), "{shown}");
}

/// `[collaborator]` (before the Collaborator → Oracle rename) is read as
/// `[oracle]` with a warning.
#[test]
fn the_old_collaborator_table_reads_as_oracle() {
    let c = load_text(
        "[collaborator]\nbackend = \"interactsh\"\nserver_url = \"https://oast.example\"\n\
         token = \"s3cret\"\npoll_interval_secs = 9\n",
    )
    .unwrap();
    assert_eq!(c.settings.oracle.backend, OracleBackend::Interactsh);
    assert_eq!(
        c.settings.oracle.server_url.as_deref(),
        Some("https://oast.example")
    );
    assert_eq!(c.settings.oracle.token.as_deref(), Some("s3cret"));
    assert_eq!(c.settings.oracle.poll_interval_secs, 9);
    assert_eq!(c.settings.legacy_collaborator, None);
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
    assert!(
        c.warnings[0]
            .message
            .contains("`[collaborator]` was renamed `[oracle]`"),
        "{:?}",
        c.warnings
    );
    // Current name: no warning.
    let c = load_text("[oracle]\nbackend = \"interactsh\"\n").unwrap();
    assert_eq!(c.settings.oracle.backend, OracleBackend::Interactsh);
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
}

/// With both tables set `[oracle]` wins as a whole: no key of the old
/// table leaks in (its token must never reach the new table's server).
#[test]
fn oracle_wins_over_collaborator_as_a_whole() {
    let c = load_text(
        "[collaborator]\nbackend = \"interactsh\"\nserver_url = \"https://old.example\"\n\
         token = \"old-token\"\n\n[oracle]\nserver_url = \"https://new.example\"\n",
    )
    .unwrap();
    assert_eq!(
        c.settings.oracle.server_url.as_deref(),
        Some("https://new.example")
    );
    assert_eq!(c.settings.oracle.token, None);
    assert_eq!(c.settings.oracle.backend, OracleBackend::None);
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
    assert!(
        c.warnings[0]
            .message
            .contains("`[collaborator]` is ignored"),
        "{:?}",
        c.warnings
    );
}

/// The old table is type-checked like the new one, with its position, and
/// its unknown keys warn under its own name.
#[test]
fn the_old_collaborator_table_is_checked_in_place() {
    let e = load_text("[ui]\n\n[collaborator]\npoll_interval_secs = 0\n").unwrap_err();
    assert_eq!(e.location().map(|l| l.line), Some(4), "{e}");
    let c = load_text("[collaborator]\nbogus = 1\n").unwrap();
    assert!(
        c.warnings
            .iter()
            .any(|w| w.message.contains("unknown key `collaborator.bogus`")),
        "{:?}",
        c.warnings
    );
}

#[test]
fn range_and_enum_errors_have_locations() {
    let e = load_text("[mouse]\ndouble_click_ms = 10\n").unwrap_err();
    assert_eq!(e.location().map(|l| l.line), Some(2), "{e}");
    assert!(e.to_string().contains("out of range"), "{e}");

    let e = load_text("[ui]\nkey_labels = \"fancy\"\n").unwrap_err();
    assert_eq!(e.location().map(|l| l.line), Some(2), "{e}");

    let e = load_text("[proxy]\nlisten = \"localhost\"\n").unwrap_err();
    assert_eq!(e.location().map(|l| l.line), Some(2), "{e}");

    let e = load_text("[logging]\nlevel = \"loud\"\n").unwrap_err();
    assert_eq!(e.location().map(|l| l.line), Some(2), "{e}");
}

#[test]
fn syntax_error_reports_location() {
    let e = load_text("[ui\n").unwrap_err();
    assert!(matches!(e, ConfigError::Parse { .. }), "{e:?}");
    assert_eq!(e.location().map(|l| l.line), Some(1), "{e}");
}

#[test]
fn location_handles_multibyte_and_bounds() {
    let text = "a = \"é\"\nbé = 1";
    // Byte offset of '=' on line 2: "a = \"é\"\n" is 9 bytes, "bé " is 4.
    assert_eq!(Location::of(text, 13), Location { line: 2, column: 4 });
    // Inside a multibyte char and past the end: clamped, no panic.
    assert_eq!(Location::of(text, 6), Location { line: 1, column: 6 });
    assert_eq!(Location::of(text, 999), Location { line: 2, column: 7 });
    assert_eq!(Location::of("", 0), Location { line: 1, column: 1 });
}

#[test]
fn error_column_counts_chars_after_multibyte_text_on_the_same_line() {
    // The bad value follows multibyte text on its own line: the column is in
    // characters, not bytes.
    let text = "[mouse]\n# ü\nx = { a = \"日本語\", b = 1 }\nscroll_lines = \"ñ\"\n";
    let e = load_text(text).unwrap_err();
    assert_eq!(
        e.location(),
        Some(Location {
            line: 4,
            column: 16
        }),
        "{e}"
    );
    let text = "mouse = { note = \"日本語\", scroll_lines = \"z\" }\n";
    let e = load_text(text).unwrap_err();
    let byte = text.find("\"z\"").unwrap();
    let want = text[..byte].chars().count() + 1;
    assert_eq!(
        e.location(),
        Some(Location {
            line: 1,
            column: want
        }),
        "{e}"
    );
    assert!(want < byte + 1, "test must exercise multibyte text");
}

/// S3: `[[actions]]` entries are validated with file:line:col, and an
/// invalid one rejects the file (nothing half-applied).
#[test]
fn actions_and_wordlists_load_with_positions() {
    let ok = "[wordlists]\ncommon = \"~/lists/common.txt\"\n\n[[actions]]\nid = \"u.whatweb\"\nlabel = \"whatweb\"\ntool = \"whatweb\"\nclass = \"passive\"\nmatch = { service = [\"http*\"] }\nargs = [\"--color=never\", \"{scheme}://{host}:{port}/\"]\n";
    let c = load_text(ok).unwrap();
    assert!(c.actions.get("u.whatweb").is_some());
    assert!(c.actions.get("http.ffuf.common").is_some(), "built-ins too");
    assert_eq!(
        c.settings.wordlists.get("common").map(String::as_str),
        Some("~/lists/common.txt")
    );
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    // Without a file: the built-ins.
    let none = from_sources(Path::new("/cfg"), &sources(None, None, None)).unwrap();
    assert!(none.actions.get("tls.sslscan").is_some());

    let bad = ok.replace("{scheme}://{host}", "{scheme}://{hostname}");
    let e = load_text(&bad).unwrap_err();
    assert_eq!(
        e.location(),
        Some(Location {
            line: 10,
            column: 26
        }),
        "{e}"
    );
    let text = e.to_string();
    assert!(
        text.starts_with("/cfg/config.toml:10:26: [[actions]]"),
        "{text}"
    );
    assert!(text.contains("unknown placeholder {hostname}"), "{text}");
}

/// The `[wordlists]` and `[[actions]]` examples in docs/CONFIG.md load.
#[test]
fn config_md_action_examples_load() {
    let doc = include_str!("../../../../docs/CONFIG.md");
    let blocks: Vec<&str> = doc
        .split("```toml\n")
        .skip(1)
        .filter_map(|b| b.split_once("```").map(|(code, _)| code))
        .filter(|code| code.contains("[[actions]]") || code.contains("[wordlists]"))
        .collect();
    assert_eq!(blocks.len(), 2, "{blocks:?}");
    let c = load_text(&blocks.concat()).unwrap();
    assert!(c.actions.get("web.whatweb").is_some());
    let spray = c.actions.get("smb.nxc.spray").unwrap();
    assert_eq!(spray.class, hexe_core::actions::ActionClass::Intrusive);
    assert_eq!(c.settings.wordlists.len(), 3);
}

#[test]
fn crlf_line_endings_report_the_right_line() {
    let e = load_text("[ui]\r\ntheme = \"dark\"\r\n[mouse]\r\nscroll_lines = 0\r\n").unwrap_err();
    assert_eq!(
        e.location(),
        Some(Location {
            line: 4,
            column: 16
        }),
        "{e}"
    );
}

#[test]
fn utf8_bom_is_accepted() {
    // Windows editors (Notepad) save with a BOM.
    let r = load_text("\u{feff}[mouse]\nscroll_lines = 5\n");
    assert_eq!(r.map(|c| c.settings.mouse.scroll_lines).ok(), Some(5));
}

#[test]
fn tools_deserialize_into_generic_tool_config() {
    let c = load_text(
        r#"
        [tools.httpx]
        binary = "httpx"
        args = ["-u", "{target}"]
        output = "jsonl"
        field = "url"
        finding = "url"
        "#,
    )
    .unwrap();
    let t = &c.settings.tools["httpx"];
    assert_eq!(t.binary, "httpx");
    assert_eq!(t.output, hexe_core::tools::OutputFormat::Jsonl);
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
}

#[test]
fn invalid_tools_warn_and_type_errors_fail() {
    // Valid TOML for the type but rejected by the registry: a warning.
    let c = load_text("[tools.x]\nbinary = \"x\"\nargs = [\"--no-target\"]\n").unwrap();
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
    assert!(c.warnings[0].message.contains("[tools]"));
    // Built-in ids cannot be redefined.
    let c = load_text("[tools.nmap]\nbinary = \"nmap\"\nargs = [\"{target}\"]\n").unwrap();
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
    // GenericToolConfig denies unknown fields: an error with a position.
    let e = load_text("[tools.x]\nbinary = \"x\"\nbogus = 1\n").unwrap_err();
    assert!(e.location().is_some(), "{e}");
}

#[test]
fn editor_templates_and_resolution_through_config() {
    let c = load_text(
        r#"
        [editors]
        default = "$EDITOR"
        ritual = "hx"
        nvim = "nvim {file}"
        recast = "nvim"
        "#,
    )
    .unwrap();
    let e = &c.settings.editors;
    assert_eq!(
        e.templates.get("nvim").map(String::as_str),
        Some("nvim {file}")
    );
    assert_eq!(
        e.resolve(EditorContext::Recast, Some("vi")),
        EditorChoice::External {
            template: "nvim {file}".into(),
            origin: EditorOrigin::Config("recast")
        }
    );
    assert_eq!(
        e.resolve(EditorContext::Body, Some("vi")),
        EditorChoice::External {
            template: "vi {file}".into(),
            origin: EditorOrigin::EnvEditor
        }
    );
    assert_eq!(e.resolve(EditorContext::Body, None), EditorChoice::Builtin);
    // A non-string editor entry is a type error.
    assert!(load_text("[editors]\nrecast = 3\n").is_err());
}

#[test]
fn empty_editor_entry_warns() {
    let c = load_text("[editors]\nrecast = \"\"\n").unwrap();
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
}

#[test]
fn keymap_override_applies() {
    let c = from_sources(
        Path::new("/cfg"),
        &sources(
            None,
            Some("[global]\n\"app.help\" = [\"f12\", \"?\"]\n"),
            None,
        ),
    )
    .unwrap();
    assert_eq!(
        c.keymap.lookup(&[], &chord("f12")).map(Action::id),
        Some("app.help")
    );
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    assert_eq!(c.present, vec![KEYMAP_FILE]);
}

#[test]
fn keymap_unknown_action_drops_only_that_line() {
    let c = from_sources(
        Path::new("/cfg"),
        &sources(
            None,
            Some("[global]\n\"app.frobnicate\" = \"f12\"\n\"app.help\" = \"f11\"\n"),
            None,
        ),
    )
    .unwrap();
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
    assert_eq!(c.warnings[0].file, Path::new("/cfg/keymap.toml"));
    assert!(
        c.warnings[0].message.contains("app.frobnicate"),
        "{:?}",
        c.warnings
    );
    assert_eq!(
        c.keymap.lookup(&[], &chord("f11")).map(Action::id),
        Some("app.help")
    );
    assert_eq!(c.keymap.lookup(&[], &chord("f12")), None);
}

#[test]
fn keymap_wrong_shape_is_a_whole_file_error() {
    // A table where a context should be a table of chords: a TOML shape
    // error, so nothing from the file is applied.
    let e = from_sources(
        Path::new("/cfg"),
        &sources(None, Some("global = 1\n"), None),
    )
    .unwrap_err();
    assert_eq!(e.path(), Some(Path::new("/cfg/keymap.toml")));
    assert!(e.location().is_some(), "{e}");
}

#[test]
fn keymap_toml_error_has_location() {
    let e = from_sources(
        Path::new("/cfg"),
        &sources(None, Some("[global]\n\"app.help\" = 7\n"), None),
    )
    .unwrap_err();
    assert_eq!(e.path(), Some(Path::new("/cfg/keymap.toml")));
    assert_eq!(e.location().map(|l| l.line), Some(2), "{e}");
}

/// QA-333: a multi-line toml error (`invalid table header` / `duplicate
/// key …`) must read as one line with both sentences separated, not glued
/// together when the status bar or `word_wrap` flattens it.
#[test]
fn keymap_toml_error_is_a_single_readable_line() {
    let e = from_sources(
        Path::new("/cfg"),
        &sources(
            None,
            Some("[recast]\n\"recast.cast\" = \"f8\"\n[recast]\n\"recast.cast\" = \"f9\"\n"),
            None,
        ),
    )
    .unwrap_err();
    let text = e.to_string();
    assert!(!text.contains("headerduplicate"), "sentences glued: {text}");
    assert!(
        text.contains("invalid table header: duplicate key"),
        "reason not readable: {text}"
    );
    // Single line: no embedded newline reaches the status bar.
    assert!(!text.contains('\n'), "multi-line error text: {text:?}");
}

#[test]
fn keymap_user_conflict_keeps_default_with_warning() {
    let c = from_sources(
        Path::new("/cfg"),
        &sources(None, Some("[global]\n\"app.help\" = \"ctrl+q\"\n"), None),
    )
    .unwrap();
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
    assert_eq!(c.warnings[0].file, Path::new("/cfg/keymap.toml"));
    assert_eq!(
        c.keymap.lookup(&[], &chord("ctrl+q")).map(Action::id),
        Some("app.quit")
    );
    assert_eq!(
        c.keymap.lookup(&[], &chord("?")).map(Action::id),
        Some("app.help")
    );
    assert!(c
        .keymap
        .check(KNOWN_CHAINS)
        .iter()
        .all(|i| i.severity() != Severity::Error));
}

#[test]
fn theme_toml_is_parsed_with_warnings_and_located_errors() {
    let c = from_sources(
        Path::new("/cfg"),
        &sources(
            None,
            None,
            Some("[ui]\nborder = \"#ff0000\"\n[colors]\nx = 1\n"),
        ),
    )
    .unwrap();
    assert_eq!(c.theme.colors.len(), 1);
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
    assert_eq!(c.warnings[0].file, Path::new("/cfg/theme.toml"));
    assert!(c.warnings[0].message.contains("unknown key `colors`"));
    let e = from_sources(Path::new("/cfg"), &sources(None, None, Some("[colors\n"))).unwrap_err();
    assert_eq!(e.path(), Some(Path::new("/cfg/theme.toml")));
    assert!(e.location().is_some());
    let e = from_sources(
        Path::new("/cfg"),
        &sources(None, None, Some("[ui]\naccent = \"#ggg\"\n")),
    )
    .unwrap_err();
    assert_eq!(
        e.to_string(),
        "/cfg/theme.toml:2:10: bad colour `#ggg`, expected \"#rrggbb\""
    );
}

/// A6 review: hostile `theme.toml` values never panic; errors are located.
#[test]
fn hostile_theme_toml_is_rejected_or_ignored_without_panicking() {
    let load = |t: &str| from_sources(Path::new("/cfg"), &sources(None, None, Some(t)));
    // Deep nesting: the TOML parser's recursion limit, a located error.
    let deep = format!(
        "[ui]\naccent = {}{}\n",
        "[".repeat(10_000),
        "]".repeat(10_000)
    );
    let e = load(&deep).unwrap_err();
    assert_eq!(e.path(), Some(Path::new("/cfg/theme.toml")));
    let deep = format!("[ui]\naccent = {}\n", "{a = ".repeat(5_000));
    assert!(load(&deep).is_err());
    for bad in [
        "[ui]\naccent = { c256 = 99999999999999999 }\n",
        "[ui]\naccent = { c256 = -1 }\n",
        "[ui]\naccent = { hex = 1 }\n",
        "[ui]\naccent = { c16 = 3 }\n",
        "[ui]\naccent = \"#\u{202e}ffffff\"\n",
        "[ui]\naccent = \"\"\n",
        "[palette]\nink = { c256 = 3 }\n",
        "[palette]\nink = []\n",
        "inherits = 3\n",
        "inherits = \"\\u0000\"\n",
        "[ui]\naccent = \"#ffffff\"\naccent = \"#000000\"\n",
    ] {
        let e = load(bad).unwrap_err();
        assert!(e.location().is_some(), "{bad:?}: {e}");
    }
    // Token references cannot loop: one level, against the direct values.
    let c = load("[ui]\nwarn = \"accent\"\naccent = \"warn\"\nok = \"ok\"\n").unwrap();
    let inputs = crate::theme::ThemeInputs {
        choice: crate::theme::ThemeChoice::Palette(crate::theme::PaletteId::Graphite),
        color: crate::theme::ColorSetting::Fixed(crate::theme::Depth::TrueColor),
        overrides: c.theme,
        ..crate::theme::ThemeInputs::default()
    };
    let (t, _) = inputs.build();
    let dark = crate::theme::Theme::dark();
    assert_eq!((t.warn, t.accent, t.ok), (dark.accent, dark.warn, dark.ok));
    // Large but sane: 10 000 palette entries load (and quickly).
    let mut big = String::from("[palette]\n");
    for i in 0..10_000 {
        big.push_str(&format!("c{i} = \"#{:06x}\"\n", i * 97));
    }
    let start = crate::testkit::cpu::Work::start();
    assert_eq!(load(&big).unwrap().theme.palette.len(), 10_000);
    assert!(start.cpu() < std::time::Duration::from_secs(20));
}

/// A6 review: an over-sized file (or a symlink to `/dev/zero`) is an I/O
/// error naming the file, not an out-of-memory abort.
#[test]
fn oversized_config_files_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(THEME_FILE);
    fs::write(&path, "# x\n".repeat(64)).unwrap();
    assert!(read_capped(&path, 1024).unwrap().is_some());
    fs::write(&path, "# x\n".repeat(300)).unwrap();
    let e = read_capped(&path, 1024).unwrap_err();
    assert_eq!(e.path(), Some(path.as_path()));
    assert!(e.to_string().contains("larger than 1 KiB"), "{e}");
    assert!(read_capped(&tmp.path().join("missing.toml"), 1024)
        .unwrap()
        .is_none());
    fs::write(&path, b"[ui]\n\xff\n").unwrap();
    assert!(read_capped(&path, 1024).is_err());
    #[cfg(unix)]
    {
        let zero = tmp.path().join("zero.toml");
        std::os::unix::fs::symlink("/dev/zero", &zero).unwrap();
        let e = read_optional(&zero).unwrap_err();
        assert!(e.to_string().contains("larger than"), "{e}");
    }
}

#[test]
fn ui_theme_and_color_settings() {
    let c = from_sources(
        Path::new("/cfg"),
        &sources(
            Some("[ui]\ntheme = \"solarized\"\ncolor = \"256\"\n"),
            None,
            None,
        ),
    )
    .unwrap();
    assert_eq!(
        c.settings.ui.color,
        crate::theme::ColorSetting::Fixed(crate::theme::Depth::C256)
    );
    assert!(
        c.warnings[0].message.contains("theme `solarized`"),
        "{:?}",
        c.warnings
    );
    // QA-CQ2-T1: an unknown depth is a warning and means auto (it used to
    // reject the whole file).
    let c = from_sources(
        Path::new("/cfg"),
        &sources(Some("[ui]\ncolor = \"lots\"\n"), None, None),
    )
    .unwrap();
    assert_eq!(c.settings.ui.color, crate::theme::ColorSetting::Auto);
    assert!(
        c.warnings[0]
            .message
            .starts_with("[ui] color \"lots\" ignored"),
        "{:?}",
        c.warnings
    );
}

/// `[ui] accent` (theme.md §6.7): presets and `#rrggbb` load quietly; any
/// other value is a warning and means the palette's own accent.
#[test]
fn ui_accent_validates_like_the_other_ui_keys() {
    use crate::theme::accent::{AccentChoice, Preset};
    let load = |text: &str| from_sources(Path::new("/cfg"), &sources(Some(text), None, None));
    let c = load("").unwrap();
    assert_eq!(c.settings.ui.accent(), AccentChoice::Default);
    for (text, want) in [
        ("default", AccentChoice::Default),
        ("plum", AccentChoice::Preset(Preset::Plum)),
        (
            "#12ab34",
            AccentChoice::Custom(crate::theme::color::Rgb(0x12, 0xab, 0x34)),
        ),
    ] {
        let c = load(&format!("[ui]\naccent = \"{text}\"\n")).unwrap();
        assert!(c.warnings.is_empty(), "{text}: {:?}", c.warnings);
        assert_eq!(c.settings.ui.accent(), want);
    }
    for bad in ["orange", "#12ab3", "", "plum!", "#7d2a9a; x"] {
        let c = load(&format!("[ui]\naccent = {bad:?}\n")).unwrap();
        assert_eq!(c.settings.ui.accent(), AccentChoice::Default, "{bad:?}");
        assert!(
            c.warnings
                .iter()
                .any(|w| w.message.starts_with("[ui] accent `")
                    && w.message.ends_with("; using default")),
            "{bad:?}: {:?}",
            c.warnings
        );
    }
}

#[test]
fn reads_files_from_disk() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join(CONFIG_FILE), "[mouse]\nscroll_lines = 7\n").unwrap();
    fs::write(tmp.path().join(THEME_FILE), "x = 1\n").unwrap();
    let c = load(tmp.path()).unwrap();
    assert_eq!(c.settings.mouse.scroll_lines, 7);
    assert_eq!(c.present, vec![CONFIG_FILE, THEME_FILE]);
    assert_eq!(c.dir, tmp.path());
}

#[cfg(unix)]
#[test]
fn unreadable_file_is_io_error() {
    let tmp = tempfile::tempdir().unwrap();
    // A directory where a file is expected cannot be read as text.
    fs::create_dir(tmp.path().join(CONFIG_FILE)).unwrap();
    let e = load(tmp.path()).unwrap_err();
    assert!(matches!(e, ConfigError::Io { .. }), "{e:?}");
}

#[test]
fn merge_tables_is_deep_and_replaces_arrays() {
    let mut base: toml::Table = toml::from_str("[a]\nx = 1\ny = [1, 2]\n[b]\nz = 1").unwrap();
    let over: toml::Table = toml::from_str("[a]\ny = [3]\nw = 2").unwrap();
    merge_tables(&mut base, over);
    let want: toml::Table = toml::from_str("[a]\nx = 1\ny = [3]\nw = 2\n[b]\nz = 1").unwrap();
    assert_eq!(base, want);
}

// ---------------------------------------------------------------------------
// Playtest #6 (QA-2320): a broken file runs on its defaults
// ---------------------------------------------------------------------------

#[test]
fn lenient_load_puts_only_the_broken_file_on_defaults() {
    let dir = Path::new("/cfg");
    // config.toml does not parse; keymap.toml is fine and still applies.
    let c = from_sources_lenient(
        dir,
        sources(
            Some("[mouse\nscroll_lines = 9\n"),
            Some("[global]\n\"app.help\" = \"f12\"\n"),
            None,
        ),
        Vec::new(),
    )
    .unwrap();
    assert_eq!(c.broken.len(), 1);
    assert_eq!(c.broken[0].path(), Some(dir.join(CONFIG_FILE).as_path()));
    assert_eq!(c.broken[0].location().map(|l| l.line), Some(1));
    assert_eq!(c.settings.mouse.scroll_lines, 3, "defaults");
    assert!(c.sources.config.is_none());
    assert!(c.keymap.lookup(&[], &chord("f12")).is_some(), "keymap kept");
    // The first broken file is Settings' failure banner, not a second row.
    assert!(
        !c.warnings
            .iter()
            .any(|w| w.message.contains("built-in defaults")),
        "{:?}",
        c.warnings
    );
    assert_eq!(
        c.broken_sources.config.as_deref(),
        Some("[mouse\nscroll_lines = 9\n")
    );
    // A type error and a broken keymap and theme: each on its defaults,
    // config.toml named first.
    let c = from_sources_lenient(
        dir,
        sources(
            Some("[mouse]\nscroll_lines = \"x\"\n"),
            Some("[global]\n\"app.help\" = 7\n"),
            Some("[ui]\naccent = \"#ggg\"\n"),
        ),
        Vec::new(),
    )
    .unwrap();
    let names: Vec<_> = c
        .broken
        .iter()
        .filter_map(|e| e.path().and_then(Path::file_name))
        .collect();
    assert_eq!(names, [CONFIG_FILE, KEYMAP_FILE, THEME_FILE]);
    // The others are listed as Problems.
    let listed: Vec<_> = c
        .warnings
        .iter()
        .filter(|w| w.message.contains("built-in defaults"))
        .filter_map(|w| w.file.file_name())
        .collect();
    assert_eq!(listed, [KEYMAP_FILE, THEME_FILE]);
    // The strict loader still refuses (the watcher and Settings use it).
    assert!(load_text("[mouse\n").is_err());
}

#[test]
fn lenient_load_reads_from_disk_and_never_touches_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(CONFIG_FILE);
    fs::write(&path, "[[[\n").unwrap();
    let c = load_lenient(tmp.path()).unwrap();
    assert_eq!(c.broken.len(), 1);
    assert_eq!(fs::read_to_string(&path).unwrap(), "[[[\n");
    assert!(
        c.broken[0].reason().starts_with("1:"),
        "{}",
        c.broken[0].reason()
    );
}

#[test]
fn background_writes_are_refused_while_config_toml_does_not_load() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join(CONFIG_FILE);
    for (text, typed) in [
        ("[mouse\n", false),
        ("[mouse]\nscroll_lines = \"x\"\n", true),
    ] {
        fs::write(&path, text).unwrap();
        let e = edit::write_layout(&path, "proxy", Some("columns"), None).unwrap_err();
        // A type error parses, so only the new rule stops it.
        assert!(!typed || e.contains("does not load"), "{e}");
        let e = edit::write_values(&path, &[(&["ui"], "theme", "dark")]).unwrap_err();
        assert!(!typed || e.contains("does not load"), "{e}");
        assert_eq!(fs::read_to_string(&path).unwrap(), text, "untouched");
    }
    // A file that loads is written as before.
    fs::write(&path, "[mouse]\nscroll_lines = 4\n").unwrap();
    edit::write_layout(&path, "proxy", Some("columns"), None).unwrap();
    assert!(fs::read_to_string(&path).unwrap().contains("orientation"));
}

#[test]
fn config_docs_mention_every_default_key() {
    fn paths(t: &toml::Table, prefix: &str, out: &mut Vec<String>) {
        for (k, v) in t {
            let p = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            match v {
                toml::Value::Table(t) => paths(t, &p, out),
                _ => out.push(p),
            }
        }
    }
    let doc = include_str!("../../../../docs/CONFIG.md");
    let table: toml::Table = toml::from_str(DEFAULT_CONFIG_TOML).unwrap();
    let mut keys = Vec::new();
    paths(&table, "", &mut keys);
    assert!(keys.len() >= 9, "{keys:?}");
    for key in keys {
        let leaf = key.rsplit('.').next().unwrap_or(&key);
        assert!(
            doc.contains(&format!("`{leaf}`")),
            "docs/CONFIG.md lacks `{leaf}`"
        );
    }
}

mod watcher {
    use std::path::Path;
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::sync::mpsc::Receiver;

    use super::super::*;

    /// Short debounce so tests are quick; generous timeouts so slow CI
    /// machines still pass.
    const DEBOUNCE: Duration = Duration::from_millis(50);
    use crate::testkit::engine::WAIT;

    async fn next(rx: &mut Receiver<ConfigEvent>) -> ConfigEvent {
        tokio::time::timeout(WAIT, rx.recv())
            .await
            .expect("timed out waiting for a config event")
            .expect("watcher closed")
    }

    /// Asserts nothing arrives for a while (debounce + slack).
    async fn quiet(rx: &mut Receiver<ConfigEvent>) {
        let r = tokio::time::timeout(Duration::from_millis(600), rx.recv()).await;
        assert!(r.is_err(), "unexpected event: {r:?}");
    }

    fn reloaded(ev: ConfigEvent) -> Arc<Config> {
        match ev {
            ConfigEvent::Reloaded(c) => c,
            other => panic!("expected reload, got {other:?}"),
        }
    }

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::write(dir.join(name), text).unwrap();
    }

    /// Writes `text` to a temp file and renames it over `name`, like vim.
    fn replace(dir: &Path, name: &str, text: &str) {
        let tmp = dir.join(format!(".{name}.swp"));
        std::fs::write(&tmp, text).unwrap();
        std::fs::rename(&tmp, dir.join(name)).unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reloads_on_write() {
        let tmp = tempfile::tempdir().unwrap();
        let (_guard, mut rx) =
            ConfigWatcher::spawn_with(tmp.path().to_path_buf(), DEBOUNCE).unwrap();
        write(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = 9\n");
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 9);
        // Unrelated files are ignored.
        write(tmp.path(), "notes.txt", "hi");
        quiet(&mut rx).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reloads_on_rename_replace() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = 2\n");
        let (_guard, mut rx) =
            ConfigWatcher::spawn_with(tmp.path().to_path_buf(), DEBOUNCE).unwrap();
        replace(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = 4\n");
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 4);
        replace(
            tmp.path(),
            KEYMAP_FILE,
            "[global]\n\"app.help\" = \"f12\"\n",
        );
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 4);
        assert!(c.keymap.lookup(&[], &"f12".parse().unwrap()).is_some());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bad_edit_is_reported_and_not_applied() {
        let tmp = tempfile::tempdir().unwrap();
        let (_guard, mut rx) =
            ConfigWatcher::spawn_with(tmp.path().to_path_buf(), DEBOUNCE).unwrap();
        write(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = 6\n");
        let good = reloaded(next(&mut rx).await);
        assert_eq!(good.settings.mouse.scroll_lines, 6);

        write(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = \"x\"\n");
        match next(&mut rx).await {
            ConfigEvent::Reloaded(_) => panic!("a bad edit must never be sent as Reloaded"),
            ev => {
                let e = ev.error().unwrap();
                assert_eq!(e.location().map(|l| l.line), Some(2));
                // Playtest #6: it carries the config with the file on its
                // defaults, for an app already running on them.
                let ConfigEvent::Partial { config, .. } = &ev else {
                    panic!("no partial config: {ev:?}");
                };
                assert_eq!(config.broken.len(), 1);
                assert_eq!(config.settings.mouse.scroll_lines, 3);
            }
        }
        // Same bad text again (touch): no duplicate error.
        write(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = \"x\"\n");
        quiet(&mut rx).await;

        // A bad keymap is reported against keymap.toml.
        write(tmp.path(), KEYMAP_FILE, "[global]\n\"app.help\" = 7\n");
        write(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = 8\n");
        match next(&mut rx).await {
            ConfigEvent::Reloaded(_) => panic!("bad keymap must not reload"),
            ev => {
                let e = ev.error().unwrap();
                assert_eq!(e.path(), Some(tmp.path().join(KEYMAP_FILE).as_path()));
            }
        }

        // Fixing it reloads with the latest good state.
        std::fs::remove_file(tmp.path().join(KEYMAP_FILE)).unwrap();
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 8);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn directory_created_later_is_picked_up() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hexe");
        let (_guard, mut rx) = ConfigWatcher::spawn_with(dir.clone(), DEBOUNCE).unwrap();
        std::fs::create_dir(&dir).unwrap();
        // Creating the empty directory changes no text: nothing to report.
        quiet(&mut rx).await;
        write(&dir, CONFIG_FILE, "[ui]\ntheme = \"light\"\n");
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.ui.theme, "light");
    }

    /// Regression: the directory is deleted and recreated within one
    /// debounce window. The old inotify watch died with the old inode, so
    /// the watch must be re-armed on the new directory.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn directory_replaced_within_debounce_is_rewatched() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hexe");
        std::fs::create_dir(&dir).unwrap();
        let (_guard, mut rx) = ConfigWatcher::spawn_with(dir.clone(), DEBOUNCE).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        std::fs::create_dir(&dir).unwrap();
        // Nothing changed textually: no event.
        quiet(&mut rx).await;
        write(&dir, CONFIG_FILE, "[mouse]\nscroll_lines = 11\n");
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 11);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn directory_deleted_then_recreated_later() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hexe");
        std::fs::create_dir(&dir).unwrap();
        write(&dir, CONFIG_FILE, "[mouse]\nscroll_lines = 2\n");
        let (_guard, mut rx) = ConfigWatcher::spawn_with(dir.clone(), DEBOUNCE).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        // Back to defaults.
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 3);
        std::fs::create_dir(&dir).unwrap();
        quiet(&mut rx).await;
        write(&dir, CONFIG_FILE, "[mouse]\nscroll_lines = 12\n");
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 12);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn file_deleted_then_recreated() {
        let tmp = tempfile::tempdir().unwrap();
        write(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = 2\n");
        let (_guard, mut rx) =
            ConfigWatcher::spawn_with(tmp.path().to_path_buf(), DEBOUNCE).unwrap();
        std::fs::remove_file(tmp.path().join(CONFIG_FILE)).unwrap();
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 3);
        assert!(c.present.is_empty());
        write(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = 13\n");
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 13);
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn symlinked_directory_is_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("dotfiles");
        std::fs::create_dir(&real).unwrap();
        let link = tmp.path().join("hexe");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let (_guard, mut rx) = ConfigWatcher::spawn_with(link.clone(), DEBOUNCE).unwrap();
        // Written through the real path, not the link.
        write(&real, CONFIG_FILE, "[mouse]\nscroll_lines = 14\n");
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 14);
        assert_eq!(c.dir, link);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rapid_writes_coalesce_into_one_reload_of_the_last() {
        let tmp = tempfile::tempdir().unwrap();
        let (_guard, mut rx) =
            ConfigWatcher::spawn_with(tmp.path().to_path_buf(), DEBOUNCE).unwrap();
        for n in 1..=30 {
            write(
                tmp.path(),
                CONFIG_FILE,
                &format!("[mouse]\nscroll_lines = {n}\n"),
            );
        }
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 30);
        quiet(&mut rx).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn bad_edit_then_good_edit_reloads() {
        let tmp = tempfile::tempdir().unwrap();
        let (_guard, mut rx) =
            ConfigWatcher::spawn_with(tmp.path().to_path_buf(), DEBOUNCE).unwrap();
        replace(tmp.path(), CONFIG_FILE, "[mouse\n");
        assert!(next(&mut rx).await.error().is_some());
        replace(tmp.path(), CONFIG_FILE, "[mouse]\nscroll_lines = 15\n");
        let c = reloaded(next(&mut rx).await);
        assert_eq!(c.settings.mouse.scroll_lines, 15);
    }

    /// The watcher must not spin on its own reads: after a reload it stays
    /// quiet even though reading the files raises access events.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn own_reads_do_not_retrigger() {
        let tmp = tempfile::tempdir().unwrap();
        let (_guard, mut rx) =
            ConfigWatcher::spawn_with(tmp.path().to_path_buf(), DEBOUNCE).unwrap();
        write(
            tmp.path(),
            CONFIG_FILE,
            "[ui]\ntheme = \"bad\"\n[mouse]\nscroll_lines = 0\n",
        );
        assert!(next(&mut rx).await.error().is_some());
        // Reading the file again from outside: access only, no event.
        let _ = std::fs::read_to_string(tmp.path().join(CONFIG_FILE)).unwrap();
        quiet(&mut rx).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn dropping_the_guard_closes_the_channel() {
        let tmp = tempfile::tempdir().unwrap();
        let (guard, mut rx) =
            ConfigWatcher::spawn_with(tmp.path().to_path_buf(), DEBOUNCE).unwrap();
        drop(guard);
        let r = tokio::time::timeout(WAIT, rx.recv()).await;
        assert!(matches!(r, Ok(None)), "{r:?}");
    }
}

/// QA-CQ2-T1: a `[ui] color` that is no colour depth used to reject the
/// whole `config.toml` (every other key lost, the proxy back on 8080). It
/// is ignored with a warning naming the key and the value; the rest of the
/// file loads, and a later error still has its own line.
#[test]
fn a_bad_ui_color_is_a_warning_and_the_rest_of_the_file_loads() {
    for bad in ["\"purple\"", "17", "true", "[1]", "\"\""] {
        let text = format!(
            "# mine\n[proxy]\nlisten = \"127.0.0.1:29422\"\n[ui]\ncolor = {bad} # x\ntheme = \"light\"\n"
        );
        let c = load_text(&text).unwrap_or_else(|e| panic!("{bad}: {e}"));
        assert_eq!(
            c.settings.proxy.listen.to_string(),
            "127.0.0.1:29422",
            "{bad}"
        );
        assert_eq!(c.settings.ui.theme, "light", "{bad}");
        assert_eq!(
            c.settings.ui.color,
            crate::theme::ColorSetting::Auto,
            "{bad}"
        );
        let msgs: Vec<String> = c.warnings.iter().map(ToString::to_string).collect();
        assert_eq!(msgs.len(), 1, "{bad}: {msgs:?}");
        assert!(msgs[0].contains("[ui] color "), "{bad}: {msgs:?}");
        assert!(msgs[0].contains("ignored; use \"auto\""), "{bad}: {msgs:?}");
        assert!(c.broken.is_empty(), "{bad}");
    }
    let c = load_text("[ui]\ncolor = \"purple\"\n").unwrap();
    assert!(
        c.warnings[0].to_string().contains("\"purple\""),
        "{:?}",
        c.warnings
    );
    // Good values are untouched and warn nothing.
    for good in ["\"auto\"", "\"none\"", "256", "\"16\"", "\"truecolor\""] {
        let c = load_text(&format!("[ui]\ncolor = {good}\n")).unwrap();
        assert!(c.warnings.is_empty(), "{good}: {:?}", c.warnings);
    }
    // Another wrong value in the same file is still an error at its line.
    let e = load_text("[ui]\ncolor = \"purple\"\n[proxy]\nlisten = 5\n").unwrap_err();
    assert_eq!(e.location().map(|l| l.line), Some(4), "{e}");
}

/// QA-CQ2-T3: a long `cell_px` value is shown short, so the warning's
/// `ignored` is within an 80-column status line.
#[test]
fn a_long_cell_px_value_is_shown_short() {
    let c = load_text("[render]\ncell_px = [8, 16, 32]\n").unwrap();
    let msg = c.warnings[0].message.clone();
    assert!(
        msg.starts_with("[render] cell_px [8, 16, …] ignored;"),
        "{msg}"
    );
    let c = load_text("[render]\ncell_px = \"a-very-long-value-indeed\"\n").unwrap();
    let msg = c.warnings[0].message.clone();
    assert!(
        msg.starts_with("[render] cell_px \"a-very-l… ignored;"),
        "{msg}"
    );
    // ` 0/0 │ Intercept off ! Config: config.toml: ` is 43 cells.
    for bad in ["[8, 16, 32]", "[64, 64, 64, 64]", "\"lol\"", "[65, 65]"] {
        let c = load_text(&format!("[render]\ncell_px = {bad}\n")).unwrap();
        let msg = &c.warnings[0].message;
        let end = msg
            .find("ignored")
            .map(|i| msg[..i].chars().count() + "ignored".len());
        assert!(end.is_some_and(|n| 43 + n <= 79), "{bad}: {msg}");
    }
}

/// The Scry tab's saved layout was `[layout.comparer]` before the tool was
/// renamed: it is read as `[layout.scry]`, with no warning, and the current
/// table wins when the file holds both.
#[test]
fn an_old_comparer_layout_reads_as_scry() {
    let c = load_text("[layout.comparer]\nratio = [40]\n").unwrap();
    assert!(messages(&c).is_empty(), "{:?}", messages(&c));
    let entry = c.settings.layout.get("scry");
    assert_eq!(entry.and_then(|e| e.ratio.clone()), Some(vec![40]));
    assert!(c.settings.layout.get("comparer").is_none());
    for both in [
        "[layout.comparer]\nratio = [40]\n[layout.scry]\nratio = [55]\n",
        "[layout.scry]\nratio = [55]\n[layout.comparer]\nratio = [40]\n",
    ] {
        let c = load_text(both).unwrap();
        assert!(messages(&c).is_empty(), "{:?}", messages(&c));
        let entry = c.settings.layout.get("scry");
        assert_eq!(entry.and_then(|e| e.ratio.clone()), Some(vec![55]));
        assert!(c.settings.layout.get("comparer").is_none());
    }
}

/// K3 review: hexe-oracle sends the secret key on every call, so an
/// `http://` server off loopback is a load warning (Settings refuses it
/// inline); interactsh keeps its own, looser check.
#[test]
fn a_cleartext_hexe_oracle_url_off_loopback_is_a_warning() {
    let c =
        load_text("[oracle]\nbackend = \"hexe-oracle\"\nserver_url = \"http://oast.example\"\n")
            .unwrap();
    assert_eq!(c.warnings.len(), 1, "{:?}", c.warnings);
    assert!(
        c.warnings[0]
            .message
            .contains("[oracle] server_url: must use https"),
        "{:?}",
        c.warnings
    );
    for quiet in [
        "[oracle]\nbackend = \"hexe-oracle\"\nserver_url = \"http://127.0.0.1:8080\"\n",
        "[oracle]\nbackend = \"hexe-oracle\"\nserver_url = \"https://oast.example\"\n",
        "[oracle]\nbackend = \"interactsh\"\nserver_url = \"http://oast.example\"\n",
    ] {
        let c = load_text(quiet).unwrap();
        assert!(c.warnings.is_empty(), "{quiet}: {:?}", c.warnings);
    }
}

/// QA-3066: `[oracle] payload_domain` is kept as a lower-cased DNS name for
/// hexe-oracle; anything else is a load warning and dropped (payloads then
/// use the server URL's host, as before), never a refused file.
#[test]
fn payload_domain_is_a_dns_name_or_ignored_with_a_warning() {
    let oracle = |extra: &str| {
        format!(
            "[oracle]\nbackend = \"hexe-oracle\"\n\
             server_url = \"https://api.hexe-proxy.com:8443\"\n{extra}"
        )
    };
    for (value, want) in [
        ("coven.hexe-proxy.com", "coven.hexe-proxy.com"),
        ("Coven.HEXE-Proxy.com.", "coven.hexe-proxy.com"),
        ("  oast-1.example  ", "oast-1.example"),
        ("xn--bcher-kva.example", "xn--bcher-kva.example"),
    ] {
        let c = load_text(&oracle(&format!("payload_domain = {value:?}\n"))).unwrap();
        assert!(c.warnings.is_empty(), "{value}: {:?}", c.warnings);
        assert_eq!(c.settings.oracle.payload_domain.as_deref(), Some(want));
    }
    let long_label = format!("{}.example", "a".repeat(64));
    for (value, why) in [
        ("https://coven.hexe-proxy.com", "no scheme"),
        ("coven.hexe-proxy.com/x", "no path"),
        ("coven.hexe-proxy.com:8443", "no port"),
        ("[::1]", "no port"),
        ("127.0.0.1", "an IP address"),
        ("", "empty"),
        (".", "empty"),
        ("a..b", "not a DNS name"),
        ("-a.example", "not a DNS name"),
        ("a_b.example", "not a DNS name"),
        ("bücher.example", "not a DNS name"),
        ("a b.example", "not a DNS name"),
        (long_label.as_str(), "not a DNS name"),
    ] {
        let c = load_text(&oracle(&format!("payload_domain = {value:?}\n"))).unwrap();
        assert_eq!(c.warnings.len(), 1, "{value}: {:?}", c.warnings);
        let m = &c.warnings[0].message;
        assert!(m.starts_with("[oracle] payload_domain ignored: "), "{m}");
        assert!(m.contains(why), "{value}: {m}");
        assert_eq!(c.settings.oracle.payload_domain, None, "{value}");
    }
    // A wrong type still rejects the file, as for every key.
    assert!(load_text(&oracle("payload_domain = 5\n")).is_err());
    // Unset: unchanged.
    let c = load_text(&oracle("")).unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    assert_eq!(c.settings.oracle.payload_domain, None);
}

/// QA-3066: only hexe-oracle uses `payload_domain`; with interactsh (or a
/// plugin provider) it is named as ignored, with Oracle off it is quiet.
#[test]
fn payload_domain_on_another_backend_is_named_as_ignored() {
    for backend in ["interactsh", "plugin:example.line-oast/line"] {
        let c = load_text(&format!(
            "[oracle]\nbackend = {backend:?}\nserver_url = \"https://oast.example\"\n\
             payload_domain = \"oast.example\"\n"
        ))
        .unwrap();
        assert_eq!(c.warnings.len(), 1, "{backend}: {:?}", c.warnings);
        assert_eq!(
            c.warnings[0].message,
            "[oracle] payload_domain is ignored: only the hexe-oracle backend uses it"
        );
    }
    let c = load_text("[oracle]\npayload_domain = \"oast.example\"\n").unwrap();
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
}

proptest::proptest! {
    /// QA-3066: any value is either a clean DNS name or an error; no panic.
    #[test]
    fn payload_domain_check_never_panics(value in ".{0,300}") {
        if let Ok(name) = settings::normalize_payload_domain(&value) {
            proptest::prop_assert!(name.len() <= 253);
            proptest::prop_assert!(name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-'));
        }
    }
}

/// VIM: `[editor] mode` knows two words; anything else is a warning and
/// HEXE's keys.
#[test]
fn the_editor_mode_is_hexe_or_vim() {
    assert!(!load_text("").unwrap().settings.editor.vim());
    let c = load_text("[editor]\nmode = \"vim\"\n").unwrap();
    assert!(c.settings.editor.vim() && c.warnings.is_empty());
    let c = load_text("[editor]\nmode = \"emacs\"\n").unwrap();
    assert!(!c.settings.editor.vim());
    assert_eq!(c.warnings.len(), 1);
    let text = c.warnings[0].to_string();
    assert!(text.contains("[editor] mode `emacs`"), "{text}");
}

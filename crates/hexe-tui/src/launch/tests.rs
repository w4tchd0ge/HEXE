//! `hexe launch`: choice, command lines and the written config.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::files::{self, StylePaths};
use super::*;

/// A lookup that finds exactly `installed`, at `/usr/bin/<name>`.
fn installed(names: &'static [&'static str]) -> impl Fn(&str) -> Option<PathBuf> {
    move |name| {
        names
            .contains(&name)
            .then(|| PathBuf::from(format!("/usr/bin/{name}")))
    }
}

/// The terminals whose config names the override file (Konsole's holds its
/// content, `konsole/tests.rs`).
const ONE_FILE: [Terminal; 3] = [Terminal::Kitty, Terminal::Ghostty, Terminal::Wezterm];

fn used(t: Terminal) -> Choice {
    Choice::Use(t, PathBuf::from(format!("/usr/bin/{}", t.id())))
}

#[test]
fn detection_order_is_flag_then_config_then_path() {
    use Terminal::*;
    let all = installed(&["kitty", "wezterm", "ghostty"]);
    // PATH order: kitty, ghostty, wezterm.
    assert_eq!(choose(None, None, Os::Linux, &all).ok(), Some(used(Kitty)));
    let no_kitty = installed(&["wezterm", "ghostty"]);
    assert_eq!(
        choose(None, None, Os::Linux, &no_kitty).ok(),
        Some(used(Ghostty))
    );
    let only_wez = installed(&["wezterm"]);
    assert_eq!(
        choose(None, None, Os::Linux, &only_wez).ok(),
        Some(used(Wezterm))
    );
    // Konsole only when there is nothing else, and not on macOS.
    let konsole = installed(&["konsole"]);
    assert_eq!(
        choose(None, None, Os::Linux, &konsole).ok(),
        Some(used(Konsole))
    );
    assert_eq!(
        choose(None, None, Os::Mac, &konsole).ok(),
        Some(Choice::NotFound)
    );
    // Config beats PATH, the flag beats config.
    assert_eq!(
        choose(None, Some(Wezterm), Os::Linux, &all).ok(),
        Some(used(Wezterm))
    );
    assert_eq!(
        choose(Some(Ghostty), Some(Wezterm), Os::Linux, &all).ok(),
        Some(used(Ghostty))
    );
    // Nothing installed: run here.
    assert_eq!(
        choose(None, None, Os::Linux, installed(&[])).ok(),
        Some(Choice::NotFound)
    );
}

#[test]
fn macos_skips_ghostty_and_refuses_it_when_asked() {
    use Terminal::*;
    let ghostty_wez = installed(&["ghostty", "wezterm"]);
    assert_eq!(
        choose(None, None, Os::Mac, &ghostty_wez).ok(),
        Some(used(Wezterm))
    );
    assert_eq!(
        choose(None, None, Os::Mac, installed(&["ghostty"])).ok(),
        Some(Choice::NotFound)
    );
    for (flag, config) in [(Some(Ghostty), None), (None, Some(Ghostty))] {
        let e = choose(flag, config, Os::Mac, &ghostty_wez);
        assert!(matches!(e, Err(LaunchError::NotOnMacOs(Ghostty))), "{e:?}");
        let text = e.err().map(|e| e.to_string()).unwrap_or_default();
        assert!(text.contains("macOS"), "{text}");
    }
}

#[test]
fn an_explicit_terminal_that_is_missing_is_an_error() {
    let e = choose(
        Some(Terminal::Kitty),
        None,
        Os::Linux,
        installed(&["wezterm"]),
    );
    assert!(
        matches!(e, Err(LaunchError::NotInstalled(Terminal::Kitty, "--term"))),
        "{e:?}"
    );
    let e = choose(
        None,
        Some(Terminal::Ghostty),
        Os::Linux,
        installed(&["kitty"]),
    );
    assert!(
        matches!(
            e,
            Err(LaunchError::NotInstalled(
                Terminal::Ghostty,
                "[launch] terminal"
            ))
        ),
        "{e:?}"
    );
}

#[test]
fn terminal_ids_and_settings_parse() {
    for t in DETECT_ORDER {
        assert_eq!(Terminal::parse(t.id()), Some(t));
        assert_eq!(
            TerminalSetting::parse(t.id()),
            Some(TerminalSetting::Fixed(t))
        );
    }
    assert_eq!(TerminalSetting::parse("auto"), Some(TerminalSetting::Auto));
    assert_eq!(TerminalSetting::parse("Kitty"), None);
    assert_eq!(TerminalSetting::parse("xterm"), None);
    assert_eq!(TerminalSetting::Auto.fixed(), None);
}

#[test]
fn launched_only_for_exactly_one() {
    assert!(launched_from(Some(OsStr::new("1"))));
    for v in ["", "0", "true", "11"] {
        assert!(!launched_from(Some(OsStr::new(v))), "{v}");
    }
    assert!(!launched_from(None));
}

#[cfg(unix)]
#[test]
fn path_lookup_needs_an_absolute_dir_and_the_executable_bit() -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir()?;
    let bin = tmp.path().join("bin");
    let other = tmp.path().join("other");
    std::fs::create_dir_all(&bin)?;
    std::fs::create_dir_all(&other)?;
    let plain = bin.join("kitty");
    std::fs::write(&plain, "")?;
    std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(0o644))?;
    let exe = other.join("kitty");
    std::fs::write(&exe, "")?;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))?;
    // A directory of that name is not a program either.
    std::fs::create_dir_all(bin.join("wezterm"))?;
    let path = std::env::join_paths([
        PathBuf::from("relative"),
        PathBuf::new(),
        bin.clone(),
        other.clone(),
    ])
    .map_err(std::io::Error::other)?;
    assert_eq!(find_on_path("kitty", Some(&path)), Some(exe));
    assert_eq!(find_on_path("wezterm", Some(&path)), None);
    assert_eq!(find_on_path("kitty", None), None);
    Ok(())
}

fn plan(user_style: bool, os: Os) -> Plan {
    Plan {
        exe: PathBuf::from("/opt/hexe dir/hexe"),
        args: vec![
            OsString::from("--project"),
            OsString::from("acme corp's \"site\""),
            OsString::from("--debug"),
            OsString::from("-x"),
        ],
        config_file: PathBuf::from("/home/u/.cache/hexe/term/x.conf"),
        user_style,
        os,
    }
}

fn strs(v: &[OsString]) -> Vec<&str> {
    v.iter()
        .map(|a| a.to_str().unwrap_or("<non-utf8>"))
        .collect()
}

const TAIL: [&str; 5] = [
    "/opt/hexe dir/hexe",
    "--project",
    "acme corp's \"site\"",
    "--debug",
    "-x",
];

fn launched_env() -> Vec<(OsString, OsString)> {
    vec![(OsString::from("HEXE_LAUNCHED"), OsString::from("1"))]
}

#[test]
fn kitty_command_line() {
    let c = command(
        Terminal::Kitty,
        PathBuf::from("/usr/bin/kitty"),
        &plan(true, Os::Linux),
    );
    assert_eq!(c.program, PathBuf::from("/usr/bin/kitty"));
    let mut want = vec![
        "--config",
        "/home/u/.cache/hexe/term/x.conf",
        "--class",
        "hexe",
        "--title",
        "HEXE",
        "--detach",
    ];
    want.extend(TAIL);
    assert_eq!(strs(&c.args), want);
    assert_eq!(c.env, launched_env());
    // `--detach` is Linux-only.
    let mac = command(Terminal::Kitty, PathBuf::from("/k"), &plan(true, Os::Mac));
    assert!(!strs(&mac.args).contains(&"--detach"));
}

#[test]
fn wezterm_command_line() {
    let c = command(
        Terminal::Wezterm,
        PathBuf::from("/usr/bin/wezterm"),
        &plan(false, Os::Linux),
    );
    let mut want = vec![
        "--config-file",
        "/home/u/.cache/hexe/term/x.conf",
        "start",
        "--always-new-process",
        "--class",
        "hexe",
        "--",
    ];
    want.extend(TAIL);
    assert_eq!(strs(&c.args), want);
    assert_eq!(c.env, launched_env());
}

#[test]
fn ghostty_command_line() {
    let c = command(
        Terminal::Ghostty,
        PathBuf::from("/usr/bin/ghostty"),
        &plan(true, Os::Linux),
    );
    let mut want = vec![
        "--config-file=/home/u/.cache/hexe/term/x.conf",
        "--class=io.hexe.Hexe",
        "--x11-instance-name=hexe",
        "--title=HEXE",
        "-e",
    ];
    want.extend(TAIL);
    assert_eq!(strs(&c.args), want);
    assert_eq!(c.env, launched_env());
    // --no-user-style: Ghostty's own default files stay out.
    let c = command(
        Terminal::Ghostty,
        PathBuf::from("/g"),
        &plan(false, Os::Linux),
    );
    assert_eq!(strs(&c.args)[1], "--config-default-files=false");
}

#[cfg(unix)]
#[test]
fn passthrough_args_stay_byte_exact() {
    use std::os::unix::ffi::OsStrExt;
    let mut p = plan(true, Os::Linux);
    let raw = OsStr::from_bytes(b"/tmp/a\xffb").to_os_string();
    p.args = vec![OsString::from("--project"), raw.clone()];
    for t in DETECT_ORDER {
        let c = command(t, PathBuf::from("/t"), &p);
        assert_eq!(c.args.last(), Some(&raw), "{t}");
    }
}

fn style(local: &str) -> StylePaths {
    StylePaths {
        kitty_user: Some(PathBuf::from("/home/u/.config/kitty/kitty.conf")),
        wezterm_user: Some(PathBuf::from("/home/u/.config/wezterm/wezterm.lua")),
        local_dir: PathBuf::from(local),
    }
}

#[test]
fn kitty_config_wraps_the_body_with_the_includes() -> Result<(), LaunchError> {
    let text = files::render(Terminal::Kitty, true, &style("/home/u/.config/hexe"))?;
    let user = text
        .find("include /home/u/.config/kitty/kitty.conf\n")
        .unwrap_or(usize::MAX);
    let clear = text.find("\nclear_all_shortcuts yes").unwrap_or(0);
    let paste = text
        .find("\nmap ctrl+shift+v paste_from_clipboard")
        .unwrap_or(0);
    let local = text
        .find("include /home/u/.config/hexe/kitty.local.conf\n")
        .unwrap_or(0);
    assert!(user < clear && clear < paste && paste < local, "{text}");
    for opt in [
        "clear_all_mouse_actions yes",
        "macos_option_as_alt yes",
        "confirm_os_window_close 0",
        "enable_audio_bell no",
    ] {
        assert!(text.contains(opt), "{opt}");
    }
    // --no-user-style: no user include; the override stays.
    let text = files::render(Terminal::Kitty, false, &style("/home/u/.config/hexe"))?;
    assert!(!text.contains("kitty/kitty.conf"), "{text}");
    assert!(text.contains("kitty.local.conf"));
    Ok(())
}

#[test]
fn wezterm_config_fills_the_template() -> Result<(), LaunchError> {
    let text = files::render(Terminal::Wezterm, true, &style("/home/u/my \"hexe\" cfg"))?;
    assert!(!text.contains("__HEXE_"), "{text}");
    assert!(
        text.contains("local user_config = \"/home/u/.config/wezterm/wezterm.lua\"\n"),
        "{text}"
    );
    assert!(
        text.contains("local local_config = \"/home/u/my \\034hexe\\034 cfg/wezterm.local.lua\"\n"),
        "{text}"
    );
    for opt in [
        "config.enable_kitty_keyboard = true",
        "config.disable_default_key_bindings = true",
        "config.disable_default_mouse_bindings = true",
        "config.enable_tab_bar = false",
        "config.send_composed_key_when_left_alt_is_pressed = false",
        "config.send_composed_key_when_right_alt_is_pressed = false",
        "PasteFrom 'Clipboard'",
        "'format-window-title'",
    ] {
        assert!(text.contains(opt), "{opt}");
    }
    let text = files::render(Terminal::Wezterm, false, &style("/c"))?;
    assert!(text.contains("local user_config = nil\n"), "{text}");
    Ok(())
}

#[test]
fn ghostty_config_adds_the_optional_override() -> Result<(), LaunchError> {
    let text = files::render(Terminal::Ghostty, true, &style("/home/u/a b"))?;
    assert!(text.contains("\nkeybind = clear\n"), "{text}");
    assert!(text.contains("keybind = ctrl+shift+v=paste_from_clipboard"));
    assert!(
        text.ends_with("config-file = \"?/home/u/a b/ghostty.local.conf\"\n"),
        "{text}"
    );
    assert!(!text.contains("macos-option-as-alt ="), "{text}");
    Ok(())
}

#[test]
fn paths_that_a_format_would_misread_are_refused() {
    let bad = |local: &str, t: Terminal| files::render(t, false, &style(local)).is_err();
    // A newline would start a config line, in every format.
    for t in ONE_FILE {
        assert!(bad("/home/u\ninclude /etc/x", t), "{t}");
        assert!(bad("/home/u\r", t), "{t}");
    }
    // kitty expands `$`; Ghostty strings cannot hold `"`.
    assert!(bad("/home/$USER", Terminal::Kitty));
    assert!(files::kitty_path(Path::new("/home/u/x ")).is_err());
    assert!(bad("/home/u\"x", Terminal::Ghostty));
    // Lua escapes anything.
    assert!(!bad("/home/$U\"'\\ x", Terminal::Wezterm));
    assert_eq!(
        files::lua_string(Path::new("/a\\b\"c d")).ok().as_deref(),
        Some("\"/a\\092b\\034c d\"")
    );
    // Spaces and quotes are fine where the format allows them.
    assert!(!bad("/home/o'brien x", Terminal::Kitty));
    assert!(!bad("/home/o'brien x", Terminal::Ghostty));
}

#[cfg(unix)]
#[test]
fn lua_strings_escape_non_utf8_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let p = Path::new(OsStr::from_bytes(b"/h/\xff\xc3\xa9"));
    assert_eq!(
        files::lua_string(p).ok().as_deref(),
        Some("\"/h/\\255\\195\\169\"")
    );
    // kitty and Ghostty need UTF-8.
    assert!(files::kitty_path(p).is_err());
    assert!(files::ghostty_path(p).is_err());
}

#[test]
fn user_configs_resolve_like_the_terminals_do() {
    let local = Path::new("/c/hexe");
    let home = Some(PathBuf::from("/home/u"));
    let xdg = Some(PathBuf::from("/home/u/.config"));
    // kitty: KITTY_CONFIG_DIRECTORY wins; else XDG.
    let s = StylePaths::resolve(
        local,
        Some(PathBuf::from("/k")),
        None,
        xdg.clone(),
        home.clone(),
        |_| false,
    );
    assert_eq!(s.kitty_user, Some(PathBuf::from("/k/kitty.conf")));
    assert_eq!(s.wezterm_user, None);
    let s = StylePaths::resolve(local, None, None, xdg.clone(), home.clone(), |p| {
        p == Path::new("/home/u/.wezterm.lua")
    });
    assert_eq!(
        s.kitty_user,
        Some(PathBuf::from("/home/u/.config/kitty/kitty.conf"))
    );
    assert_eq!(s.wezterm_user, Some(PathBuf::from("/home/u/.wezterm.lua")));
    // WEZTERM_CONFIG_FILE wins; a relative one is ignored.
    let s = StylePaths::resolve(
        local,
        Some(PathBuf::from("rel")),
        Some(PathBuf::from("/w.lua")),
        xdg,
        home,
        |_| true,
    );
    assert_eq!(s.wezterm_user, Some(PathBuf::from("/w.lua")));
    assert_eq!(
        s.kitty_user,
        Some(PathBuf::from("/home/u/.config/kitty/kitty.conf"))
    );
    assert_eq!(
        s.local(Terminal::Ghostty),
        PathBuf::from("/c/hexe/ghostty.local.conf")
    );
}

#[cfg(unix)]
#[test]
fn config_is_written_private_and_overwritten() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("cache").join("term");
    let p = files::write(&dir, Terminal::Kitty, "one\n")?;
    assert_eq!(p, dir.join("kitty.conf"));
    assert_eq!(std::fs::read_to_string(&p)?, "one\n");
    assert_eq!(std::fs::metadata(&dir)?.permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::metadata(&p)?.permissions().mode() & 0o777, 0o600);
    // Every launch overwrites; a loosened directory is tightened again.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755))?;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644))?;
    files::write(&dir, Terminal::Kitty, "two\n")?;
    assert_eq!(std::fs::read_to_string(&p)?, "two\n");
    assert_eq!(std::fs::metadata(&dir)?.permissions().mode() & 0o777, 0o700);
    assert_eq!(std::fs::metadata(&p)?.permissions().mode() & 0o777, 0o600);
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_symlink_is_never_written_through() -> Result<(), Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let victim = tmp.path().join("victim");
    std::fs::write(&victim, "keep")?;
    let dir = tmp.path().join("term");
    std::fs::create_dir(&dir)?;
    std::os::unix::fs::symlink(&victim, dir.join("ghostty.conf"))?;
    let e = files::write(&dir, Terminal::Ghostty, "x");
    assert!(matches!(e, Err(LaunchError::NotOurs(_))), "{e:?}");
    assert_eq!(std::fs::read_to_string(&victim)?, "keep");
    // A symlinked directory is refused too.
    let real = tmp.path().join("real");
    std::fs::create_dir(&real)?;
    let link = tmp.path().join("link");
    std::os::unix::fs::symlink(&real, &link)?;
    let e = files::write(&link, Terminal::Kitty, "x");
    assert!(matches!(e, Err(LaunchError::NotOurs(_))), "{e:?}");
    assert!(std::fs::read_dir(&real)?.next().is_none());
    Ok(())
}

#[test]
fn bundled_assets_name_only_what_was_verified() {
    // The paste binding survives the cleared shortcuts in every config.
    assert!(files::KITTY_BODY.contains("map ctrl+shift+v paste_from_clipboard"));
    assert!(files::GHOSTTY_BODY.contains("keybind = ctrl+shift+v=paste_from_clipboard"));
    assert!(files::WEZTERM_BODY.contains("mods = 'CTRL|SHIFT'"));
    // Clears come before the paste binding.
    let k = files::KITTY_BODY;
    assert!(k.find("clear_all_shortcuts").unwrap_or(usize::MAX) < k.find("map ").unwrap_or(0));
    let g = files::GHOSTTY_BODY;
    assert!(
        g.find("keybind = clear").unwrap_or(usize::MAX) < g.find("keybind = ctrl").unwrap_or(0)
    );
}

/// QA (launch review): config injection. A path holding the other
/// template placeholder, Lua string terminators, `#`, `=`/`?` or quotes
/// lands in the file as one well-formed value per format and never adds a
/// line; a newline is refused for every format.
#[test]
fn hostile_paths_never_break_or_extend_a_config() -> Result<(), LaunchError> {
    let user = PathBuf::from("/h/__HEXE_LOCAL_CONFIG__/]]\"\\'#=?/wezterm.lua");
    let paths = StylePaths {
        kitty_user: Some(PathBuf::from("/h/a b#c=d?e'f]]/kitty.conf")),
        wezterm_user: Some(user),
        local_dir: PathBuf::from("/h/__HEXE_USER_CONFIG__/x]]=?#"),
    };
    let text = files::render(Terminal::Wezterm, true, &paths)?;
    let line = |prefix: &str| {
        text.lines()
            .find(|l| l.starts_with(prefix))
            .map(str::to_owned)
            .unwrap_or_default()
    };
    assert_eq!(
        line("local user_config = "),
        "local user_config = \"/h/__HEXE_LOCAL_CONFIG__/]]\\034\\092'#=?/wezterm.lua\""
    );
    assert_eq!(
        line("local local_config = "),
        "local local_config = \"/h/__HEXE_USER_CONFIG__/x]]=?#/wezterm.local.lua\""
    );
    assert_eq!(
        text.lines().count(),
        files::WEZTERM_BODY.lines().count() + 1,
        "{text}"
    );
    let text = files::render(Terminal::Kitty, true, &paths)?;
    assert!(
        text.contains("\ninclude /h/a b#c=d?e'f]]/kitty.conf\n"),
        "{text}"
    );
    let text = files::render(Terminal::Ghostty, true, &paths)?;
    assert!(
        text.contains("\nconfig-file = \"?/h/__HEXE_USER_CONFIG__/x]]=?#/ghostty.local.conf\"\n"),
        "{text}"
    );
    for bad in ["/h/a\nclear_all_shortcuts no", "/h/a\rb", "/h/\u{1b}x"] {
        let paths = StylePaths {
            kitty_user: Some(PathBuf::from(bad)),
            wezterm_user: Some(PathBuf::from(bad)),
            local_dir: PathBuf::from(bad),
        };
        for t in ONE_FILE {
            assert!(
                matches!(
                    files::render(t, true, &paths),
                    Err(LaunchError::UnsafePath(..))
                ),
                "{t}: {bad:?}"
            );
        }
    }
    Ok(())
}

/// QA (launch review): `spawn` really starts the terminal with the argv
/// intact (spaces, leading dashes, `--`, shell syntax), `HEXE_LAUNCHED=1`,
/// stdin on `/dev/null`, in a process group of its own, and returns
/// without waiting for it.
#[cfg(target_os = "linux")]
#[test]
fn spawn_detaches_with_the_argv_intact() -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir()?;
    let out = tmp.path().join("out");
    let script = tmp.path().join("fake-kitty");
    std::fs::write(
        &script,
        "#!/bin/sh\n\
         {\n\
         for a in \"$@\"; do printf '<%s>\\n' \"$a\"; done\n\
         printf 'env=%s\\n' \"$HEXE_LAUNCHED\"\n\
         printf 'stdin=%s\\n' \"$(readlink /proc/$$/fd/0)\"\n\
         printf 'pgid=%s\\n' \"$(cut -d' ' -f5 /proc/$$/stat)\"\n\
         printf 'pid=%s\\n' \"$$\"\n\
         } > \"$1.tmp\"\n\
         mv \"$1.tmp\" \"$1\"\n\
         exec sleep 20\n",
    )?;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))?;
    let cmd = LaunchCommand {
        program: script,
        args: [
            out.as_os_str(),
            OsStr::new("--"),
            OsStr::new("-e"),
            OsStr::new("a b  c"),
            OsStr::new("--project=x;y"),
            OsStr::new("$(id)"),
        ]
        .map(OsStr::to_os_string)
        .to_vec(),
        env: vec![(OsString::from(LAUNCHED_ENV), OsString::from("1"))],
    };
    let started = std::time::Instant::now();
    spawn(Terminal::Kitty, &cmd)?;
    assert!(
        // Half of what the terminal runs, so a loaded machine has room.
        started.elapsed() < std::time::Duration::from_secs(10),
        "spawn waited for the terminal"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !out.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let text = std::fs::read_to_string(&out)?;
    let lines: Vec<&str> = text.lines().collect();
    let first = format!("<{}>", out.display());
    assert_eq!(
        lines.get(..6),
        Some(
            &[
                first.as_str(),
                "<-->",
                "<-e>",
                "<a b  c>",
                "<--project=x;y>",
                "<$(id)>"
            ][..]
        ),
        "{text}"
    );
    assert_eq!(lines.get(6), Some(&"env=1"), "{text}");
    assert_eq!(lines.get(7), Some(&"stdin=/dev/null"), "{text}");
    let pgid = lines.get(8).map(|l| l.trim_start_matches("pgid="));
    let pid = lines.get(9).map(|l| l.trim_start_matches("pid="));
    assert_eq!(pgid, pid, "its own process group: {text}");
    Ok(())
}

/// QA-2359: a terminal that cannot open a window (it prints an error and
/// exits non-zero at once) is reported with what it said and that HEXE
/// runs in place; one that keeps running, or exits 0 after forking
/// (`kitty --detach`), is left detached.
#[cfg(target_os = "linux")]
#[test]
fn a_terminal_that_exits_at_once_with_an_error_is_reported(
) -> Result<(), Box<dyn std::error::Error>> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir()?;
    let make = |name: &str, body: &str| -> std::io::Result<std::path::PathBuf> {
        let p = tmp.path().join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n"))?;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700))?;
        Ok(p)
    };
    let cmd = |program| LaunchCommand {
        program,
        args: Vec::new(),
        env: Vec::new(),
    };
    let log = tmp.path().join("kitty.launch.log");
    let fail = make(
        "fail",
        "echo \"[glfw error 65544]: X11: Failed to open display\" >&2; exit 1",
    )?;
    let err = spawn_watched(Terminal::Kitty, &cmd(fail), &log, EXIT_WATCH)
        .err()
        .ok_or("a failing terminal must be an error")?;
    let text = err.to_string();
    assert!(
        text.contains("kitty exited at once with status 1"),
        "{text}"
    );
    assert!(text.contains("Failed to open display"), "{text}");
    assert!(text.contains("run `hexe` without `launch`"), "{text}");
    let forked = make("forked", "exit 0")?;
    assert!(spawn_watched(Terminal::Kitty, &cmd(forked), &log, EXIT_WATCH).is_ok());
    let runs = make("runs", "exec sleep 20")?;
    let started = std::time::Instant::now();
    assert!(spawn_watched(Terminal::Kitty, &cmd(runs), &log, EXIT_WATCH).is_ok());
    assert!(
        started.elapsed() < std::time::Duration::from_secs(10),
        "bounded wait"
    );
    Ok(())
}

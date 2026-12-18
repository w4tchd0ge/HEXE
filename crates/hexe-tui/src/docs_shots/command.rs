//! Command scenes: a command's captured output as a terminal frame.
//!
//! [`run`] executes the command with stdout and stderr on one file (so
//! their order is the order written), [`parse_ansi`] turns the bytes into
//! styled lines (SGR colours and attributes interpreted, carriage returns,
//! tabs and line erases applied, every other escape sequence dropped) and
//! [`layout`] draws a prompt line and those lines into a
//! [`Buffer`], which the SVG exporter draws like any frame.
//!
//! Nothing here knows about HEXE's app or example project: other
//! repositories use `hexe docs-shots` for their own CLI output. The one
//! HEXE convenience is `{hexe}` in the command, which stands for the
//! running binary (shown as `hexe`).

use std::ffi::OsString;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthChar;

use super::scene::{CommandRun, CommandScene};
use crate::theme::Theme;

/// The placeholder for the running binary in `command` and `sh`.
pub const SELF_PLACEHOLDER: &str = "{hexe}";

/// Most output read from a command (the rest is dropped).
const MAX_OUTPUT: u64 = 4 * 1024 * 1024;

/// Columns a tab stop is apart.
const TAB: usize = 8;

/// The longest line kept (a `\r`-less progress stream cannot eat memory).
const MAX_LINE: usize = 10_000;

/// A styled line: its cells in order.
pub type Line = Vec<(char, Style)>;

/// The command text shown after the prompt when the scene sets none.
pub fn display_text(scene: &CommandScene) -> String {
    if let Some(d) = &scene.display {
        return d.clone();
    }
    match &scene.run {
        CommandRun::Shell(line) => line.replace(SELF_PLACEHOLDER, "hexe"),
        CommandRun::Argv(argv) => argv
            .iter()
            .map(|a| {
                let a = a.replace(SELF_PLACEHOLDER, "hexe");
                let bare = !a.is_empty()
                    && a.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_./=:,@%+".contains(c));
                if bare {
                    a
                } else {
                    format!("'{}'", a.replace('\'', "'\\''"))
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// Runs the scene's command and returns what it wrote to stdout and
/// stderr, in order. `base`: the scene file's directory. `env`: the
/// environment the command starts from (the scene's `env` is applied on
/// top). `exe`: what `{hexe}` stands for.
pub fn run(
    scene: &CommandScene,
    base: &Path,
    env: &[(OsString, OsString)],
    exe: &Path,
) -> Result<Vec<u8>, String> {
    let exe = exe.to_string_lossy();
    let mut cmd = match &scene.run {
        CommandRun::Argv(argv) => {
            let mut parts = argv.iter().map(|a| a.replace(SELF_PLACEHOLDER, &exe));
            let Some(program) = parts.next() else {
                return Err("no program".to_owned());
            };
            let mut c = Command::new(program);
            c.args(parts);
            c
        }
        CommandRun::Shell(line) => {
            let mut c = Command::new("sh");
            c.arg("-c").arg(line.replace(SELF_PLACEHOLDER, &exe));
            c
        }
    };
    cmd.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    for (k, v) in &scene.env {
        if v.is_empty() {
            cmd.env_remove(k);
        } else {
            cmd.env(k, v);
        }
    }
    let cwd = match &scene.cwd {
        Some(dir) => base.join(dir),
        None => base.to_path_buf(),
    };
    if !cwd.as_os_str().is_empty() {
        cmd.current_dir(&cwd);
    }
    // One file for both streams: what was written first is read first.
    let mut capture = tempfile::tempfile().map_err(|e| format!("no capture file: {e}"))?;
    let clone = |f: &std::fs::File| f.try_clone().map_err(|e| format!("no capture file: {e}"));
    cmd.stdin(Stdio::null())
        .stdout(Stdio::from(clone(&capture)?))
        .stderr(Stdio::from(clone(&capture)?));
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("the command did not start: {e}"))?;
    let end = Instant::now() + Duration::from_millis(scene.timeout_ms);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= end => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "the command was still running after {} ms",
                    scene.timeout_ms
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => return Err(format!("the command could not be waited for: {e}")),
        }
    };
    let mut out = Vec::new();
    capture
        .seek(SeekFrom::Start(0))
        .and_then(|_| capture.take(MAX_OUTPUT).read_to_end(&mut out))
        .map_err(|e| format!("the output could not be read: {e}"))?;
    if status.code() != Some(scene.exit) {
        let text = String::from_utf8_lossy(&out);
        let tail: Vec<&str> = text.lines().rev().take(15).collect();
        let tail: Vec<&str> = tail.into_iter().rev().collect();
        return Err(format!(
            "the command ended with {status}, expected exit code {}; its last output:\n{}",
            scene.exit,
            tail.join("\n")
        ));
    }
    Ok(out)
}

/// The theme's colour for ANSI colour `n` (0–7; 8–15 the bright ones).
fn ansi_color(n: u8, theme: &Theme) -> Color {
    use hexe_core::history::Highlight;
    match n {
        0 => theme.text_disabled,
        1 | 9 => theme.danger,
        2 | 10 => theme.ok,
        3 | 11 => theme.warn,
        4 | 12 => theme.info,
        5 | 13 => theme.highlight(Highlight::Magenta),
        6 | 14 => theme.highlight(Highlight::Cyan),
        8 => theme.text_muted,
        _ => theme.text,
    }
}

/// Applies one SGR sequence's parameters to `style`.
fn sgr(params: &str, style: &mut Style, theme: &Theme) {
    let mut codes = params
        .split([';', ':'])
        .map(|p| p.parse::<u16>().unwrap_or(0));
    while let Some(code) = codes.next() {
        match code {
            0 => *style = Style::default(),
            1 => *style = style.add_modifier(Modifier::BOLD),
            2 => *style = style.add_modifier(Modifier::DIM),
            3 => *style = style.add_modifier(Modifier::ITALIC),
            4 => *style = style.add_modifier(Modifier::UNDERLINED),
            7 => *style = style.add_modifier(Modifier::REVERSED),
            8 => *style = style.add_modifier(Modifier::HIDDEN),
            9 => *style = style.add_modifier(Modifier::CROSSED_OUT),
            22 => *style = style.remove_modifier(Modifier::BOLD | Modifier::DIM),
            23 => *style = style.remove_modifier(Modifier::ITALIC),
            24 => *style = style.remove_modifier(Modifier::UNDERLINED),
            27 => *style = style.remove_modifier(Modifier::REVERSED),
            28 => *style = style.remove_modifier(Modifier::HIDDEN),
            29 => *style = style.remove_modifier(Modifier::CROSSED_OUT),
            30..=37 => style.fg = u8::try_from(code - 30).ok().map(|n| ansi_color(n, theme)),
            39 => style.fg = None,
            40..=47 => style.bg = u8::try_from(code - 40).ok().map(|n| ansi_color(n, theme)),
            49 => style.bg = None,
            90..=97 => style.fg = u8::try_from(code - 82).ok().map(|n| ansi_color(n, theme)),
            100..=107 => style.bg = u8::try_from(code - 92).ok().map(|n| ansi_color(n, theme)),
            38 | 48 => {
                let byte = |v: Option<u16>| u8::try_from(v.unwrap_or(0)).unwrap_or(u8::MAX);
                let color = match codes.next() {
                    Some(5) => {
                        let i = byte(codes.next());
                        Some(if i < 16 {
                            ansi_color(i, theme)
                        } else {
                            Color::Indexed(i)
                        })
                    }
                    Some(2) => {
                        let (r, g, b) =
                            (byte(codes.next()), byte(codes.next()), byte(codes.next()));
                        Some(Color::Rgb(r, g, b))
                    }
                    _ => None,
                };
                if let Some(c) = color {
                    if code == 38 {
                        style.fg = Some(c);
                    } else {
                        style.bg = Some(c);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Terminal output as styled lines: SGR is interpreted with `theme`'s
/// colours, `\r`, `\t`, backspace and erase-in-line are applied, and
/// every other control character or escape sequence is dropped.
pub fn parse_ansi(bytes: &[u8], theme: &Theme) -> Vec<Line> {
    let text = String::from_utf8_lossy(bytes);
    let mut lines: Vec<Line> = vec![Vec::new()];
    let mut col = 0usize;
    let mut style = Style::default();
    let mut chars = text.chars().peekable();
    // The line being written (there is always one).
    fn last(lines: &mut Vec<Line>) -> &mut Line {
        if lines.is_empty() {
            lines.push(Vec::new());
        }
        let i = lines.len() - 1;
        &mut lines[i]
    }
    let put = |lines: &mut Vec<Line>, col: &mut usize, c: char, style: Style| {
        let line = last(lines);
        if *col >= MAX_LINE {
            return;
        }
        while line.len() < *col {
            line.push((' ', Style::default()));
        }
        if let Some(cell) = line.get_mut(*col) {
            *cell = (c, style);
        } else {
            line.push((c, style));
        }
        *col += 1;
    };
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                lines.push(Vec::new());
                col = 0;
            }
            '\r' => col = 0,
            '\t' => {
                let next = (col / TAB + 1) * TAB;
                while col < next {
                    put(&mut lines, &mut col, ' ', style);
                }
            }
            '\u{8}' => col = col.saturating_sub(1),
            '\u{1b}' => match chars.next() {
                // CSI: parameters, then one final byte.
                Some('[') => {
                    let mut params = String::new();
                    let mut end = None;
                    for p in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&p) {
                            end = Some(p);
                            break;
                        }
                        params.push(p);
                    }
                    match end {
                        Some('m') => sgr(&params, &mut style, theme),
                        // Erase in line: to the end (0), or all of it (2).
                        Some('K') => {
                            let line = last(&mut lines);
                            match params.as_str() {
                                "" | "0" => line.truncate(col),
                                "2" => line.clear(),
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
                // OSC (and other strings): up to BEL or ESC \.
                Some(']' | 'P' | '^' | '_' | 'X') => {
                    while let Some(p) = chars.next() {
                        if p == '\u{7}' {
                            break;
                        }
                        if p == '\u{1b}' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                // Charset selection and the like: one more byte.
                Some('(' | ')' | '*' | '+' | '#' | '%' | ' ') => {
                    chars.next();
                }
                // A two-byte escape, or a lone ESC at the end.
                Some(_) | None => {}
            },
            c if c.is_control() => {}
            c => put(&mut lines, &mut col, c, style),
        }
    }
    // Trailing blanks carry nothing; neither do empty lines at the end.
    for line in &mut lines {
        while line
            .last()
            .is_some_and(|(c, s)| *c == ' ' && s.bg.is_none() && s.add_modifier.is_empty())
        {
            line.pop();
        }
    }
    while lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    lines
}

/// Wraps `line` at `width` cells (a wide character is two).
fn wrap(line: &Line, width: usize) -> Vec<Line> {
    let mut rows: Vec<Line> = vec![Vec::new()];
    let mut used = 0usize;
    for (c, style) in line {
        let w = UnicodeWidthChar::width(*c).unwrap_or(0);
        if w == 0 {
            continue;
        }
        if used + w > width {
            rows.push(Vec::new());
            used = 0;
        }
        if let Some(row) = rows.last_mut() {
            row.push((*c, *style));
        }
        used += w;
    }
    rows
}

/// The frame of a command scene: a blank cell of padding all round, the
/// prompt and `display` on the first line, then `output`, wrapped at
/// `cols`. More than `max_rows` rows are cut, with a line saying how many
/// lines are not shown.
pub fn layout(
    prompt: &str,
    display: &str,
    output: &[Line],
    cols: u16,
    max_rows: Option<u16>,
    theme: &Theme,
) -> Buffer {
    let inner = usize::from(cols.saturating_sub(2)).max(1);
    let mut first: Line = prompt
        .chars()
        .map(|c| (c, Style::default().fg(theme.accent)))
        .collect();
    first.extend(display.chars().map(|c| {
        (
            c,
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        )
    }));
    let mut rows: Vec<Line> = wrap(&first, inner);
    for line in output {
        rows.extend(wrap(line, inner));
    }
    if let Some(max) = max_rows {
        let keep = usize::from(max.saturating_sub(2)).max(2);
        if rows.len() > keep {
            let hidden = rows.len() - (keep - 1);
            rows.truncate(keep - 1);
            rows.push(
                format!("… {hidden} more lines")
                    .chars()
                    .map(|c| (c, Style::default().fg(theme.text_muted)))
                    .collect(),
            );
        }
    }
    let height = u16::try_from(rows.len() + 2).unwrap_or(u16::MAX);
    let mut buf = Buffer::empty(Rect::new(0, 0, cols, height));
    let mut text = [0u8; 4];
    for (y, row) in rows.iter().enumerate() {
        let y = u16::try_from(y + 1).unwrap_or(u16::MAX);
        let mut x = 1u16;
        for (c, style) in row {
            let w = u16::try_from(UnicodeWidthChar::width(*c).unwrap_or(0)).unwrap_or(0);
            if x.saturating_add(w) > cols.saturating_sub(1) {
                break;
            }
            buf.set_string(x, y, c.encode_utf8(&mut text), *style);
            x += w;
        }
    }
    buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docs_shots::svg::plain_text;

    fn text(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| l.iter().map(|(c, _)| *c).collect())
            .collect()
    }

    #[test]
    fn sgr_is_interpreted_with_the_theme() {
        let t = Theme::dark();
        let lines = parse_ansi(
            b"plain \x1b[1;31mbold red\x1b[0m \x1b[38;5;208mx\x1b[38;2;1;2;3my\x1b[39;4mz\x1b[m.\n",
            &t,
        );
        assert_eq!(text(&lines), ["plain bold red xyz."]);
        let l = &lines[0];
        assert_eq!(l[0].1, Style::default());
        assert_eq!(
            l[6].1,
            Style::default().fg(t.danger).add_modifier(Modifier::BOLD)
        );
        assert_eq!(l[14].1, Style::default(), "reset");
        assert_eq!(l[15].1.fg, Some(Color::Indexed(208)));
        assert_eq!(l[16].1.fg, Some(Color::Rgb(1, 2, 3)));
        assert_eq!(l[17].1.fg, None);
        assert!(l[17].1.add_modifier.contains(Modifier::UNDERLINED));
        assert_eq!(l[18].1, Style::default());
    }

    #[test]
    fn other_sequences_are_stripped_and_controls_applied() {
        let t = Theme::dark();
        let lines = parse_ansi(
            b"\x1b]0;title\x07a\x1b[2Jb\x1b[?25l\x1b(Bc\x1b]8;;http://x\x1b\\d\x07\n\
              10%\r100%\x1b[K\n\
              abcdef\rxy\x1b[K\n\
              a\tb\n\
              ab\x08c\n\n\n",
            &t,
        );
        assert_eq!(text(&lines), ["abcd", "100%", "xy", "a       b", "ac"]);
    }

    #[test]
    fn layout_draws_the_prompt_and_wraps() {
        let t = Theme::dark();
        let out = parse_ansi(b"one\n0123456789abcdef\n", &t);
        let buf = layout("$ ", "tool --flag", &out, 14, None, &t);
        assert_eq!(
            plain_text(&buf),
            "              \n $ tool --fla \n g            \n one          \n 0123456789ab \n cdef         \n              \n"
        );
        // The prompt is the accent, the command bold.
        assert_eq!(buf[(1, 1)].fg, t.accent);
        assert!(buf[(3, 1)].modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn layout_cuts_at_max_rows() {
        let t = Theme::dark();
        let out = parse_ansi(b"1\n2\n3\n4\n5\n6\n", &t);
        let buf = layout("$ ", "x", &out, 30, Some(6), &t);
        assert_eq!(buf.area.height, 6);
        let shown = plain_text(&buf);
        let rows: Vec<&str> = shown.lines().map(str::trim).collect();
        assert_eq!(rows, ["", "$ x", "1", "2", "… 4 more lines", ""]);
    }

    #[test]
    fn display_text_defaults_to_what_runs() {
        let scene = |run: CommandRun, display: Option<&str>| CommandScene {
            run,
            cwd: None,
            display: display.map(str::to_owned),
            prompt: "$ ".to_owned(),
            env: Default::default(),
            cols: 80,
            max_rows: None,
            exit: 0,
            timeout_ms: 1000,
        };
        let argv = CommandRun::Argv(vec![
            "{hexe}".to_owned(),
            "--project".to_owned(),
            "my shop".to_owned(),
        ]);
        assert_eq!(
            display_text(&scene(argv.clone(), None)),
            "hexe --project 'my shop'"
        );
        assert_eq!(
            display_text(&scene(argv, Some("hexe -p shop"))),
            "hexe -p shop"
        );
        let sh = CommandRun::Shell("{hexe} --help | head -3".to_owned());
        assert_eq!(display_text(&scene(sh, None)), "hexe --help | head -3");
    }

    #[cfg(unix)]
    #[test]
    fn run_captures_both_streams_in_order_and_checks_the_exit_code() {
        let scene = |line: &str, exit: i32| CommandScene {
            run: CommandRun::Shell(line.to_owned()),
            cwd: None,
            display: None,
            prompt: "$ ".to_owned(),
            env: [("SHOT_VAR".to_owned(), "from-scene".to_owned())].into(),
            cols: 80,
            max_rows: None,
            exit,
            timeout_ms: 10_000,
        };
        let env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
        let exe = Path::new("/bin/echo");
        let dir = std::env::temp_dir();
        let out = run(
            &scene("echo out; echo err >&2; echo $SHOT_VAR; {hexe} self", 0),
            &dir,
            &env,
            exe,
        )
        .unwrap();
        assert_eq!(
            String::from_utf8_lossy(&out),
            "out\nerr\nfrom-scene\nself\n"
        );
        let e = run(&scene("echo nope; exit 3", 0), &dir, &env, exe).unwrap_err();
        assert!(
            e.contains("expected exit code 0") && e.contains("nope"),
            "{e}"
        );
        assert!(run(&scene("exit 3", 3), &dir, &env, exe).is_ok());
        let mut slow = scene("sleep 5", 0);
        slow.timeout_ms = 100;
        let e = run(&slow, &dir, &env, exe).unwrap_err();
        assert!(e.contains("still running after 100 ms"), "{e}");
    }
}

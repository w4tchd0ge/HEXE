use super::*;

fn counts(findings: u64, hits: u64, jobs: u64) -> Waiting {
    let some = |n: u64, name: &str| Waits::new(n, Some(name.to_owned()));
    Waiting {
        findings: some(findings, "IDOR in /api/orders\u{1b}[31m"),
        hits: some(hits, "A query"),
        jobs: some(jobs, "nmap · 10.0.0.5"),
        ..Waiting::default()
    }
}

fn draw(line: &Line<'_>, width: u16) -> (String, HitMap) {
    let row = Rect::new(0, 0, width, 1);
    let mut buf = Buffer::empty(row);
    let mut hits = HitMap::new();
    render(line, row, &mut buf, &mut hits, &Theme::default());
    let text = (0..width).map(|x| buf[(x, 0)].symbol()).collect();
    (text, hits)
}

fn plain(counts: &Waiting) -> Line<'_> {
    Line {
        counts,
        back: None,
        over: None,
    }
}

#[test]
fn only_what_waits_has_a_word() {
    let c = counts(1, 0, 2);
    let (text, _) = draw(&plain(&c), 120);
    assert!(text.starts_with(" Waiting for you   1 new finding   2 jobs stopped"));
    assert!(!text.contains("called back"), "{text}");
    assert!(text.ends_with(" ✕ "), "{text}");
}

#[test]
fn all_three_and_the_way_back_fit_at_every_width() {
    let c = counts(12, 3, 2);
    for width in [60, 80, 100, 173] {
        let line = Line {
            back: Some("Transmuter"),
            ..plain(&c)
        };
        let (text, hits) = draw(&line, width);
        for word in [
            "12 ",
            "new findings",
            "3 ",
            "called back",
            "2 ",
            "stopped",
            "✕",
        ] {
            assert!(text.contains(word), "{width}: {word:?} in {text:?}");
        }
        for cmd in [
            WaitingCmd::Back,
            WaitingCmd::Findings,
            WaitingCmd::Signals,
            WaitingCmd::Jobs,
            WaitingCmd::Close,
        ] {
            let target = HitTarget::Button(Box::new(Action::Waiting(cmd)));
            assert!(
                hits.regions().iter().any(|(_, t)| *t == target),
                "{width}: {cmd:?}"
            );
        }
    }
}

#[test]
fn the_word_under_the_pointer_says_what_escaped() {
    let c = counts(1, 1, 0);
    let line = Line {
        over: Some(WaitingCmd::Findings),
        ..plain(&c)
    };
    let (text, _) = draw(&line, 120);
    assert!(text.contains("IDOR in /api/orders\\x1b"), "{text}");
    assert!(!text.contains('\u{1b}'));
    // No word moves for it.
    let (without, _) = draw(&plain(&c), 120);
    let at = |t: &str| t.find("1 payload");
    assert_eq!(at(&text), at(&without));
}

#[test]
fn a_tiny_row_does_not_panic() {
    let c = counts(u64::MAX, 1, 1);
    for width in 0..40 {
        let _ = draw(
            &Line {
                back: Some("Recast 3"),
                ..plain(&c)
            },
            width,
        );
    }
}

//! A step's anchor drawn only some frames later (EG5): content a surface
//! loads off the UI thread (the Map card's Facts, answered by an
//! `EngineNotice`) is not in the hit map when its step comes on. The step
//! keeps waiting — never completed, skipped or lit somewhere else — and its
//! callout attaches to the anchor on the first frame that records it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use ratatui::layout::Rect;
use ratatui::Frame;

use crate::app::tutorial_app::{ANCHOR_SLOT, CALLOUT_SLOT, TUTORIAL_NOTE};
use crate::hit::{HitMap, LayoutNote};
use crate::testkit::App;
use crate::tools::tab::TabId;
use crate::tools::{PaneSet, PaneSpec, RenderCx, Split, ToolId, ToolView};
use crate::tutorial::anchor::Region;
use crate::tutorial::model::{parse_tutorial, Tutorial};
use crate::tutorial::{Position, Runner};

/// One chapter, one Look step lighting only `region:card facts`.
fn data() -> &'static Tutorial {
    let t = parse_tutorial(
        r#"label = "test"
mission = "m"
left_for_you = "l"
[[chapter]]
id = "late"
title = "Late"
minutes = 1
summary = "s"
learned = "Learned"
[[chapter.step]]
kind = "look"
anchors = ["region:card facts"]
words = "w"
plain = "p"
nudge = "n"
show_me_says = "s"
"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    Box::leak(Box::new(t))
}

const PANES: &[PaneSpec] = &[PaneSpec {
    title: "Late",
    context: crate::keymap::Context::List,
    empty: &["late"],
    hints: &[],
}];

/// A stand-in for the active tool: names its area `card facts` only once
/// its answer has "landed" (`ready`).
#[derive(Debug)]
struct Late {
    id: ToolId,
    panes: PaneSet,
    ready: Arc<AtomicBool>,
}

impl ToolView for Late {
    fn tree(&self) -> crate::dispatch::LensTree {
        // ST6.2: a test probe's tree stands for its pane chain.
        crate::dispatch::chain_tree("probe", "Probe", &self.focus_chain())
    }

    fn id(&self) -> ToolId {
        self.id
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn render(&self, _: TabId, area: Rect, _: &mut Frame, hits: &mut HitMap, _: &RenderCx) {
        if self.ready.load(Ordering::SeqCst) {
            let facts = Rect::new(area.x, area.y, area.width.min(20), area.height.min(4));
            hits.name(facts, Region::CardFacts);
        }
    }
}

fn note(app: &App, want: usize) -> Option<Rect> {
    app.hits()
        .notes_for(TUTORIAL_NOTE)
        .find_map(|(slot, n)| match n {
            LayoutNote::Area(r) if slot == want => Some(r),
            _ => None,
        })
}

fn facts(app: &App) -> Option<Rect> {
    app.hits()
        .named()
        .iter()
        .find_map(|(r, n)| (*n == Region::CardFacts).then_some(*r))
}

#[test]
fn a_step_whose_anchor_is_drawn_frames_later_waits_then_attaches() {
    for (w, h) in [(80, 24), (160, 45)] {
        let mut app = App::sized(w, h);
        app.lens();
        app.state.start_example(None, false);
        app.state.tutorial.label = Some("tutorial test".into());
        let ready = Arc::new(AtomicBool::new(false));
        let id = app.active();
        app.install(Box::new(Late {
            id,
            panes: PaneSet::new(PANES, Split::Rows(&[100])),
            ready: ready.clone(),
        }));
        let now = app.now();
        let probe = app.state.tutorial_probe();
        let mut runner = Runner::new(data());
        runner.example = true;
        runner.go(
            Position {
                chapter: 0,
                step: 0,
            },
            now,
            &probe,
        );
        app.state.tutorial.runner = Some(runner);
        let on = |app: &App| app.state.tutorial.runner.as_ref().and_then(|r| r.at);
        let here = Some(Position {
            chapter: 0,
            step: 0,
        });
        // Several frames (and seconds) with the answer still out.
        for _ in 0..5 {
            app.tick(1_000);
            app.state.dirty = true;
            app.settle();
            let screen = app.screen();
            assert_eq!(facts(&app), None, "{w}x{h}");
            assert_eq!(on(&app), here, "{w}x{h}: the step moved on\n{screen}");
            assert!(
                app.state
                    .tutorial
                    .runner
                    .as_ref()
                    .is_some_and(|r| !r.completed.contains(&(0, 0))),
                "{w}x{h}: completed without its anchor"
            );
            assert_eq!(note(&app, ANCHOR_SLOT), None, "{w}x{h}: lit elsewhere");
            assert!(
                note(&app, CALLOUT_SLOT).is_some(),
                "{w}x{h}: no callout while waiting\n{screen}"
            );
        }
        // The answer lands: the next frame records the region, and the
        // step lights it.
        ready.store(true, Ordering::SeqCst);
        app.state.dirty = true;
        app.settle();
        let screen = app.screen();
        assert!(facts(&app).is_some(), "{w}x{h}: the region\n{screen}");
        assert_eq!(on(&app), here, "{w}x{h}\n{screen}");
        assert_eq!(
            note(&app, ANCHOR_SLOT),
            facts(&app),
            "{w}x{h}: the callout attaches to the late anchor\n{screen}"
        );
        assert!(
            app.state
                .tutorial
                .runner
                .as_ref()
                .and_then(|r| r.step.as_ref())
                .is_some_and(|s| !s.wandered),
            "{w}x{h}: still offers `Take me back`\n{screen}"
        );
    }
}

//! The one config write queue (J5, `docs/ux/settings.md` §6.2): every
//! write to `config.toml` (Settings edits and Render's "Save … as
//! default") runs here, one at a time, on the blocking pool, so two writers
//! of one file never race each other.
//!
//! Queued Settings edits of the same key collapse to the newest: the
//! survivor keeps the oldest one's `expect` (what the file held before the
//! run began) and the replaced request is answered
//! [`SaveError::Superseded`]. Each job's answer is delivered as a notice.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use crate::config::edit::{self, SaveError, SettingsEdit};

use super::{render, EngineNotice, NoticeTx, RequestId};

/// One write.
#[derive(Debug)]
pub enum WriteJob {
    /// A Settings edit in config directory `dir`.
    Settings {
        /// Answered with [`EngineNotice::SettingsSaved`].
        request: RequestId,
        /// The config directory.
        dir: PathBuf,
        /// The edit.
        edit: SettingsEdit,
    },
    /// `[render.renderer] <category>` ("Save renderer as default").
    RenderDefault {
        /// Answered with [`EngineNotice::RenderDefaultSaved`].
        request: RequestId,
        /// `config.toml`.
        path: PathBuf,
        /// The category.
        category: hexe_core::render::Category,
        /// The renderer.
        choice: hexe_core::render::Choice,
    },
    /// `[render] image_backend` and `protocol`.
    ImageDefaults {
        /// `config.toml`.
        path: PathBuf,
        /// The backend.
        backend: String,
        /// The protocol.
        protocol: String,
    },
    /// `[layout.<tool>]` `orientation` / `ratio` (resizable split panes).
    Layout {
        /// `config.toml`.
        path: PathBuf,
        /// The tool's [`crate::tools::ToolId::config_id`] (or `shell`), for
        /// the answer.
        tool_id: String,
        /// The table edits (PL2: every view of the tool at once).
        edits: Vec<edit::LayoutEdit>,
    },
}

impl WriteJob {
    /// Runs the write (blocking) and builds its answer.
    fn run(self) -> EngineNotice {
        match self {
            WriteJob::Settings { request, dir, edit } => EngineNotice::SettingsSaved {
                request,
                result: edit::write(&dir, &edit),
            },
            WriteJob::RenderDefault {
                request,
                path,
                category,
                choice,
            } => EngineNotice::RenderDefaultSaved {
                request,
                category,
                choice: choice.as_str().to_owned(),
                result: render::write_default(&path, category, &choice),
            },
            WriteJob::ImageDefaults {
                path,
                backend,
                protocol,
            } => {
                let result = render::write_image_defaults(&path, &backend, &protocol);
                EngineNotice::ImageDefaultsSaved {
                    backend,
                    protocol,
                    result,
                }
            }
            WriteJob::Layout {
                path,
                tool_id,
                edits,
            } => {
                let result = edit::write_layout_edits(&path, &edits);
                EngineNotice::LayoutSaved { tool_id, result }
            }
        }
    }

    /// The answer when the job could not run at all.
    fn failed(&self, why: &str) -> EngineNotice {
        match self {
            WriteJob::Settings { request, .. } => EngineNotice::SettingsSaved {
                request: *request,
                result: Err(SaveError::Io(why.to_owned())),
            },
            WriteJob::RenderDefault {
                request,
                category,
                choice,
                ..
            } => EngineNotice::RenderDefaultSaved {
                request: *request,
                category: *category,
                choice: choice.as_str().to_owned(),
                result: Err(why.to_owned()),
            },
            WriteJob::ImageDefaults {
                backend, protocol, ..
            } => EngineNotice::ImageDefaultsSaved {
                backend: backend.clone(),
                protocol: protocol.clone(),
                result: Err(why.to_owned()),
            },
            WriteJob::Layout { tool_id, .. } => EngineNotice::LayoutSaved {
                tool_id: tool_id.clone(),
                result: Err(why.to_owned()),
            },
        }
    }
}

#[derive(Debug, Default)]
struct Queue {
    jobs: VecDeque<WriteJob>,
    running: bool,
}

/// The queue and its worker (started on demand, one at most).
#[derive(Debug, Clone)]
pub struct ConfigWriter {
    queue: Arc<Mutex<Queue>>,
    ui: NoticeTx,
}

impl ConfigWriter {
    /// A queue answering on `ui`.
    pub fn new(ui: NoticeTx) -> Self {
        Self {
            queue: Arc::default(),
            ui,
        }
    }

    /// Queues `job`; must be called inside a tokio runtime.
    pub fn push(&self, job: WriteJob) {
        let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        let mut superseded = None;
        if let WriteJob::Settings { dir, edit, .. } = &job {
            let slot = edit.slot();
            let older = q.jobs.iter_mut().find(|j| {
                matches!(j, WriteJob::Settings { dir: d, edit: e, .. }
                    if d == dir && e.slot() == slot)
            });
            if let Some(older) = older {
                let mut job = job;
                if let (
                    WriteJob::Settings { edit: new, .. },
                    WriteJob::Settings {
                        edit: old,
                        request: old_request,
                        ..
                    },
                ) = (&mut job, &*older)
                {
                    // The file still holds what the oldest edit expected.
                    new.expect.clone_from(&old.expect);
                    new.force |= old.force;
                    superseded = Some(*old_request);
                }
                *older = job;
            } else {
                q.jobs.push_back(job);
            }
        } else {
            q.jobs.push_back(job);
        }
        if let Some(request) = superseded {
            let ui = self.ui.clone();
            tokio::spawn(async move {
                ui.deliver(EngineNotice::SettingsSaved {
                    request,
                    result: Err(SaveError::Superseded),
                })
                .await;
            });
        }
        if !q.running {
            q.running = true;
            tokio::spawn(work(Arc::clone(&self.queue), self.ui.clone()));
        }
    }
}

/// Runs queued jobs in order until the queue is empty.
async fn work(queue: Arc<Mutex<Queue>>, ui: NoticeTx) {
    loop {
        let job = {
            let mut q = queue.lock().unwrap_or_else(PoisonError::into_inner);
            match q.jobs.pop_front() {
                Some(j) => j,
                None => {
                    q.running = false;
                    return;
                }
            }
        };
        // The answer if the blocking job dies, so nobody waits forever.
        let fallback = job.failed("saving failed");
        let notice = match tokio::task::spawn_blocking(move || job.run()).await {
            Ok(n) => n,
            Err(e) => {
                tracing::error!(error = %e, "config write failed to run");
                fallback
            }
        };
        ui.deliver(notice).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::edit::{EditOp, EditValue, KeyEdit};

    fn edit(v: i64, expect: Option<&str>) -> SettingsEdit {
        SettingsEdit::new(
            KeyEdit {
                path: vec!["mouse".into()],
                key: "scroll_lines".into(),
                op: EditOp::Set(EditValue::Int(v)),
            },
            expect.map(str::to_owned),
        )
    }

    /// §6.2: one write at a time; queued edits of one key collapse to the
    /// newest with the oldest's `expect`.
    #[tokio::test]
    async fn queued_edits_of_one_key_collapse() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.toml"),
            "[mouse]\nscroll_lines = 5\n",
        )
        .unwrap();
        let (ui, mut rx) = super::super::notice::channel(16);
        let w = ConfigWriter::new(ui);
        let d = dir.path().to_path_buf();
        // Stop the worker from starting: mark it running, queue, then start.
        w.queue.lock().unwrap().running = true;
        for (request, (v, expect)) in [
            (1, (6, Some("5"))),
            (2, (7, Some("6"))),
            (3, (8, Some("7"))),
        ] {
            w.push(WriteJob::Settings {
                request,
                dir: d.clone(),
                edit: edit(v, expect),
            });
        }
        assert_eq!(w.queue.lock().unwrap().jobs.len(), 1);
        tokio::spawn(work(Arc::clone(&w.queue), w.ui.clone()));
        let mut answers = Vec::new();
        while answers.len() < 3 {
            match rx.recv().await {
                Some(EngineNotice::SettingsSaved { request, result }) => {
                    answers.push((request, result.is_ok()));
                }
                Some(_) => {}
                None => break,
            }
        }
        answers.sort_unstable();
        assert_eq!(answers, [(1, false), (2, false), (3, true)]);
        assert_eq!(
            std::fs::read_to_string(dir.path().join("config.toml")).unwrap(),
            "[mouse]\nscroll_lines = 8\n"
        );
        assert!(!w.queue.lock().unwrap().running, "worker stopped");
    }

    /// J5 on the real engine: a Settings save and Render's save as default
    /// share the queue; the reload sees both writes; a path stat answers.
    #[tokio::test]
    async fn the_real_engine_saves_reloads_and_stats() {
        let mut rig = crate::testkit::RealEngine::start().await;
        let cfg = tempfile::tempdir().unwrap();
        let path = cfg.path().join("config.toml");
        std::fs::write(&path, "# mine\n[mouse]\nhover = true # p\n").unwrap();
        let h = rig.engine.handle();
        let edit = SettingsEdit::new(
            KeyEdit {
                path: vec!["mouse".into()],
                key: "hover".into(),
                op: EditOp::Set(EditValue::Bool(false)),
            },
            Some("true".into()),
        );
        let save = h.save_settings(cfg.path().to_path_buf(), edit);
        let render = h.save_render_default(
            path.clone(),
            hexe_core::render::Category::Svg,
            hexe_core::render::Choice::Off,
        );
        rig.wait_for("settings saved", |n| {
            matches!(n, EngineNotice::SettingsSaved { request, result: Ok(_) } if *request == save)
        })
        .await;
        rig.wait_for("render saved", |n| {
            matches!(n, EngineNotice::RenderDefaultSaved { request, result: Ok(()), .. }
                if *request == render)
        })
        .await;
        let reload = h.reload_config(cfg.path().to_path_buf());
        let n = rig
            .wait_for(
                "reloaded",
                |n| matches!(n, EngineNotice::ConfigLoaded { request, .. } if *request == reload),
            )
            .await;
        let EngineNotice::ConfigLoaded { result: Ok(c), .. } = n else {
            panic!("{n:?}");
        };
        assert!(!c.settings.mouse.hover);
        assert_eq!(c.settings.render.renderer.svg, "off");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.starts_with("# mine\n[mouse]\nhover = false # p\n"),
            "{text}"
        );
        let stat = h.stat_path(cfg.path().display().to_string());
        let n = rig
            .wait_for(
                "stat",
                |n| matches!(n, EngineNotice::PathStat { request, .. } if *request == stat),
            )
            .await;
        assert!(matches!(
            n,
            EngineNotice::PathStat {
                kind: super::super::PathKind::Dir,
                ..
            }
        ));
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }
}

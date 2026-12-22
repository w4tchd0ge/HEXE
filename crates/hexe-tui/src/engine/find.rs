//! Find and replace jobs of the message role's bottom bar (feedback F5 /
//! F5b): [`hexe_core::find`] over a message's bytes. A small message is
//! searched where the key lands ([`FindJob::run`]); a large one, and every
//! recipe replace (it reads the recipe library and runs a recipe per
//! match), runs on tokio's blocking pool and answers with one
//! [`EngineNotice::Find`] tagged with the request id (rule 5).
//!
//! The job holds the bytes it searches (a cheap clone of the stored
//! buffer), so the answer is about exactly those bytes; the pane that
//! asked drops an answer its buffer has moved on from.

use bytes::Bytes;
use hexe_core::find::{Edit, FindError, Found, Mode, Pattern, Replacement};
use hexe_core::http::Span;
use hexe_core::ops::OpRegistry;
use hexe_core::recipe::Profile;
use hexe_core::scanner::{DirRecipeResolver, NoRecipeResolver, RecipeResolver};

use super::{EngineHandle, EngineNotice, RequestId};

/// What a replace writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplaceWith {
    /// The replace field, read as the mode reads it.
    Text(String),
    /// The saved recipe of this library name, run on each match.
    Recipe(String),
}

/// What to do with the matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindWork {
    /// List them.
    Find,
    /// Plan a replace of every match, or of the match at `only`.
    Replace {
        /// What replaces a match.
        with: ReplaceWith,
        /// The one match to replace (`None`: all).
        only: Option<Span>,
    },
}

/// One find or replace over `hay`.
#[derive(Debug, Clone)]
pub struct FindJob {
    /// The bytes searched.
    pub hay: Bytes,
    /// The find field.
    pub pattern: String,
    /// How the fields are read.
    pub mode: Mode,
    /// Match case.
    pub case: bool,
    /// Selection only: the bytes searched.
    pub scope: Option<Span>,
    /// What to do.
    pub work: FindWork,
}

/// The answer to a [`FindJob`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindReply {
    /// The matches, or why the find field cannot be read.
    Found(Result<Found, FindError>),
    /// The edits of a replace, in order, or why nothing is replaced.
    Planned(Result<Vec<Edit>, FindError>),
}

impl FindJob {
    /// True when the job has to run off the UI thread: a recipe replace
    /// (disk and a recipe run per match) or more than `inline` bytes.
    pub fn heavy(&self, inline: usize) -> bool {
        self.hay.len() > inline
            || matches!(
                self.work,
                FindWork::Replace {
                    with: ReplaceWith::Recipe(_),
                    ..
                }
            )
    }

    /// Runs the job here (the blocking pool's side, small messages, and
    /// tests); `recipes` reads a saved recipe by its library name.
    pub fn run(&self, recipes: &dyn RecipeResolver) -> FindReply {
        let pattern = Pattern::compile(&self.pattern, self.mode, self.case);
        match &self.work {
            FindWork::Find => FindReply::Found(pattern.map(|p| p.find_all(&self.hay, self.scope))),
            FindWork::Replace { with, only } => FindReply::Planned(pattern.and_then(|p| {
                let with = match with {
                    ReplaceWith::Text(t) => Replacement::parse(self.mode, t)?,
                    ReplaceWith::Recipe(name) => {
                        let recipe = recipes.resolve(name).map_err(FindError::Recipe)?;
                        // The payload profile: pure steps only, bounded, no
                        // process step, the same on every match.
                        let built = recipe
                            .build(&OpRegistry::installed(), Profile::Payload)
                            .map_err(|e| {
                                FindError::Recipe(format!("not for a replace · {}", e.first()))
                            })?;
                        Replacement::Recipe(std::sync::Arc::new(built))
                    }
                };
                p.plan(&self.hay, self.scope, &with, *only)
            })),
        }
    }
}

impl EngineHandle {
    /// Runs `job` on the blocking pool (saved recipes are read from the
    /// recipe library); answers with [`EngineNotice::Find`] tagged with
    /// the returned id. Never blocks the caller.
    pub fn find(&self, job: FindJob) -> RequestId {
        let request = self.next_request();
        let dir = self.inner.options.recipes_dir.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let finding = matches!(job.work, FindWork::Find);
            let reply = tokio::task::spawn_blocking(move || match dir {
                Some(d) => job.run(&DirRecipeResolver::new(d)),
                None => job.run(&NoRecipeResolver),
            })
            .await
            .unwrap_or_else(|e| {
                let lost = FindError::Recipe(format!("the search was lost · {e}"));
                if finding {
                    FindReply::Found(Err(lost))
                } else {
                    FindReply::Planned(Err(lost))
                }
            });
            ui.deliver(EngineNotice::Find {
                request,
                reply: Box::new(reply),
            })
            .await;
        });
        request
    }
}

#[cfg(test)]
mod tests {
    use hexe_core::recipe::{Recipe, RecipeOp};

    use super::*;

    fn job(hay: &'static [u8], pattern: &str, mode: Mode, work: FindWork) -> FindJob {
        FindJob {
            hay: Bytes::from_static(hay),
            pattern: pattern.to_owned(),
            mode,
            case: false,
            scope: None,
            work,
        }
    }

    /// A resolver with one saved recipe, `b64`.
    struct One;

    impl RecipeResolver for One {
        fn resolve(&self, name: &str) -> Result<Recipe, String> {
            if name != "b64" {
                return Err(hexe_core::recipe::missing_reference(name));
            }
            let mut r = Recipe::new("b64");
            r.operations.push(RecipeOp::new("base64-encode"));
            Ok(r)
        }
    }

    #[test]
    fn a_job_finds_and_plans_a_saved_recipe_per_match() {
        let hay = br#"{"pass":"hunter2","pin":"1234"}"#;
        let found = job(hay, r#":"([^"]+)""#, Mode::Recipe, FindWork::Find).run(&One);
        let FindReply::Found(Ok(found)) = found else {
            panic!("{found:?}");
        };
        assert_eq!(found.spans.len(), 2);
        let planned = job(
            hay,
            r#":"([^"]+)""#,
            Mode::Recipe,
            FindWork::Replace {
                with: ReplaceWith::Recipe("b64".to_owned()),
                only: None,
            },
        )
        .run(&One);
        let FindReply::Planned(Ok(edits)) = planned else {
            panic!("{planned:?}");
        };
        assert_eq!(
            hexe_core::find::apply(hay, &edits).as_deref(),
            Some(br#"{"pass":"aHVudGVyMg==","pin":"MTIzNA=="}"#.as_slice())
        );
    }

    #[test]
    fn a_missing_recipe_and_a_bad_pattern_are_answers_not_panics() {
        let gone = job(
            b"abc",
            "b",
            Mode::Recipe,
            FindWork::Replace {
                with: ReplaceWith::Recipe("nope".to_owned()),
                only: None,
            },
        );
        assert!(gone.heavy(usize::MAX));
        assert!(matches!(
            gone.run(&One),
            FindReply::Planned(Err(FindError::Recipe(_)))
        ));
        let bad = job(b"abc", "(", Mode::Regex, FindWork::Find);
        assert!(!bad.heavy(16));
        assert!(bad.heavy(2));
        assert!(matches!(
            bad.run(&NoRecipeResolver),
            FindReply::Found(Err(FindError::BadRegex(_)))
        ));
    }

    /// The pool path: a job answers with one `Find` notice under its id.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_engine_answers_a_find_with_its_request_id() {
        let mut rig = crate::testkit::engine::RealEngine::start().await;
        let id = rig
            .engine
            .handle()
            .find(job(b"a-b-a", "a", Mode::Plain, FindWork::Find));
        let notice = rig
            .wait_for(
                "a find",
                |n| matches!(n, EngineNotice::Find { request, .. } if *request == id),
            )
            .await;
        let EngineNotice::Find { reply, .. } = notice else {
            panic!("no reply");
        };
        let FindReply::Found(Ok(found)) = *reply else {
            panic!("not a find reply");
        };
        assert_eq!(found.spans.len(), 2);
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }
}

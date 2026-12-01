use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use hexe_core::plugin::view::{
    ActionDecl, PaneDecl, PaneKind, PaneModel, SplitDecl, StyleRole, StyledLine, ViewEffect,
    ViewEvent, ViewId, ViewModel, ViewProvider, ViewResponse, ViewSpec,
};
use hexe_core::plugin::{Plugin, PluginError, PluginMeta, Registrar, API_VERSION};

const ITEMS: [&str; 3] = ["alpha", "beta", "gamma"];

struct Notes {
    selected: AtomicUsize,
    rev: AtomicU64,
}

impl Notes {
    fn model(&self) -> ViewModel {
        let sel = self.selected.load(Ordering::Relaxed).min(ITEMS.len() - 1);
        let rows = ITEMS.iter().map(|i| StyledLine::plain(*i)).collect();
        let mut model = ViewModel::new(
            // A greater `rev` is a newer model.
            self.rev.fetch_add(1, Ordering::Relaxed),
            vec![
                PaneModel::list(rows),
                PaneModel::key_value(vec![
                    ("item".to_owned(), StyledLine::role(ITEMS[sel], StyleRole::Code)),
                    ("position".to_owned(), StyledLine::plain(format!("{} of 3", sel + 1))),
                ]),
            ],
        );
        model.status = Some(StyledLine::plain("3 items"));
        model.actions = vec![ActionDecl::new("greet", "Say hello")];
        model
    }
}

impl ViewProvider for Notes {
    fn view_specs(&self) -> Vec<ViewSpec> {
        let Ok(id) = ViewId::new("notes") else {
            return Vec::new();
        };
        let mut spec = ViewSpec::new(
            id,
            "Notes",
            vec![
                PaneDecl::new("Items", PaneKind::List),
                PaneDecl::new("About", PaneKind::KeyValue),
            ],
        )
        // A suggestion: bound only if nothing else has the key.
        .key("n", "greet");
        spec.split = SplitDecl::cols(&[40, 60]);
        vec![spec]
    }

    fn view_model(&self, _view: &ViewId) -> ViewModel {
        self.model()
    }

    fn on_view_event(&self, _view: &ViewId, event: ViewEvent) -> ViewResponse {
        match event {
            ViewEvent::Select { pane: 0, row } => {
                self.selected.store(row, Ordering::Relaxed);
                ViewResponse::model(self.model())
            }
            ViewEvent::Invoke { action } if action.as_str() == "greet" => {
                let sel = self.selected.load(Ordering::Relaxed).min(ITEMS.len() - 1);
                ViewResponse::default()
                    .effect(ViewEffect::Notify(format!("hello from {}", ITEMS[sel])))
            }
            // New events may be added: answer nothing to the rest.
            _ => ViewResponse::default(),
        }
    }
}

struct NotesPlugin;

impl Plugin for NotesPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "acme.notes".to_owned(),
            name: "Notes".to_owned(),
            version: "1.0".to_owned(),
            api_version: API_VERSION,
            description: "A list and a detail pane.".to_owned(),
        }
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        // The returned notifier says "my view changed" from any thread.
        let _notifier = registrar.view(Arc::new(Notes {
            selected: AtomicUsize::new(0),
            rev: AtomicU64::new(1),
        }))?;
        Ok(())
    }
}

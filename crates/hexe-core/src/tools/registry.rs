//! The set of tools the UI can offer: built-in adapters plus config entries.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::error::ToolError;
use super::generic::{GenericTool, GenericToolConfig};
use super::{Ffuf, Nmap, Sslscan, Subfinder, Tool};

/// Tools by id, in registration order.
#[derive(Debug, Clone, Default)]
pub struct ToolRegistry {
    tools: Vec<Arc<dyn Tool>>,
}

impl ToolRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in adapters: nmap, ffuf, subfinder, sslscan (playtest I1).
    pub fn builtin() -> Self {
        Self {
            tools: vec![
                Arc::new(Nmap),
                Arc::new(Ffuf),
                Arc::new(Subfinder),
                Arc::new(Sslscan),
            ],
        }
    }

    /// Adds a tool; ids must be unique.
    pub fn register(&mut self, tool: Arc<dyn Tool>) -> Result<(), ToolError> {
        if self.get(tool.id()).is_some() {
            return Err(ToolError::DuplicateTool(tool.id().to_owned()));
        }
        self.tools.push(tool);
        Ok(())
    }

    /// Registers every `[tools.<id>]` entry; invalid or duplicate entries are
    /// skipped and returned so the UI can report them.
    pub fn extend_from_config(
        &mut self,
        entries: &BTreeMap<String, GenericToolConfig>,
    ) -> Vec<ToolError> {
        entries
            .iter()
            .filter_map(|(id, config)| {
                GenericTool::new(id, config.clone())
                    .and_then(|tool| self.register(Arc::new(tool)))
                    .err()
            })
            .collect()
    }

    /// Looks a tool up by id.
    pub fn get(&self, id: &str) -> Option<&Arc<dyn Tool>> {
        self.tools.iter().find(|t| t.id() == id)
    }

    /// All tools, in registration order.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<dyn Tool>> {
        self.tools.iter()
    }

    /// Number of registered tools.
    pub fn len(&self) -> usize {
        self.tools.len()
    }

    /// Whether no tools are registered.
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{DiscoveryKind, OutputFormat};

    fn entry(binary: &str, args: &[&str]) -> GenericToolConfig {
        GenericToolConfig {
            name: Some("Nice Name".into()),
            binary: binary.into(),
            args: args.iter().map(|s| (*s).to_owned()).collect(),
            output: OutputFormat::Lines,
            finding: DiscoveryKind::Host,
            field: None,
            install_hint: None,
            version_args: None,
        }
    }

    #[test]
    fn builtins_are_present_and_cannot_be_shadowed() {
        let mut reg = ToolRegistry::builtin();
        let ids: Vec<&str> = reg.iter().map(|t| t.id()).collect();
        assert_eq!(ids, ["nmap", "ffuf", "subfinder", "sslscan"]);
        let mut entries = BTreeMap::new();
        entries.insert("nmap".to_owned(), entry("nmap", &["{target}"]));
        entries.insert("httpx".to_owned(), entry("httpx", &["-u", "{target}"]));
        let errors = reg.extend_from_config(&entries);
        assert!(matches!(&errors[..], [ToolError::DuplicateTool(id)] if id == "nmap"));
        assert_eq!(reg.len(), 5);
    }

    #[test]
    fn config_entries_register_and_bad_ones_are_reported() {
        let mut reg = ToolRegistry::new();
        let mut entries = BTreeMap::new();
        entries.insert("good".to_owned(), entry("good", &["{target}"]));
        entries.insert("bad".to_owned(), entry("bad", &["no placeholder"]));
        let errors = reg.extend_from_config(&entries);
        assert_eq!(errors.len(), 1);
        assert!(matches!(&errors[0], ToolError::Config { id, .. } if id == "bad"));
        assert_eq!(reg.len(), 1);
        assert_eq!(reg.get("good").map(|t| t.display_name()), Some("Nice Name"));

        // Re-registering the same id is refused.
        let errors = reg.extend_from_config(&entries);
        assert!(errors
            .iter()
            .any(|e| matches!(e, ToolError::DuplicateTool(id) if id == "good")));
        assert_eq!(reg.len(), 1);
    }
}

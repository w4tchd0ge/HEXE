//! An example entity-graph plugin, written against `hexe_core`'s public
//! plugin boundary only (EG6): it adds a component, a system and a pivot
//! without any change to `hexe-core`.
//!
//! - **component** `plugin.example.risk` ("Risk"): how many findings sit on
//!   a host (on the host itself or on one of its ports or endpoints), and a
//!   level;
//! - **system**: whenever a finding is found on something (`found_on`), or
//!   a finding changes, it recomputes the risk of the host underneath;
//! - **pivot**: a host carrying the component offers "Explain risk", which
//!   answers with a notice.
//!
//! It names entities by key text only and never sends anything.

#![allow(dead_code)]

use std::sync::Arc;

use hexe_core::graph::world::Dir;
use hexe_core::plugin::{
    ChangeKind, GraphComponent, GraphCx, GraphInterest, GraphOps, GraphPivotProvider, GraphSystem,
    PivotItem, Plugin, PluginChange, PluginEffect, PluginError, PluginMeta, Registrar, SurfaceMeta,
    API_VERSION,
};
use serde::{Deserialize, Serialize};

/// The plugin's id: its names are `plugin.example.*`.
pub const ID: &str = "example";

/// The component's full name.
pub const RISK: &str = "plugin.example.risk";

/// What the component holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Risk {
    /// Findings on the host and under it.
    pub findings: usize,
    /// `low`, `medium` or `high`.
    pub level: String,
}

impl Risk {
    fn of(findings: usize) -> Self {
        let level = match findings {
            0 | 1 => "low",
            2 | 3 => "medium",
            _ => "high",
        };
        Self {
            findings,
            level: level.to_owned(),
        }
    }
}

/// The plugin.
pub struct RiskPlugin;

impl Plugin for RiskPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: ID.to_owned(),
            name: "Host risk".to_owned(),
            version: "1.0".to_owned(),
            api_version: API_VERSION,
            description: "Counts the findings on each host".to_owned(),
        }
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        let risk: GraphComponent<Risk> = registrar.graph_component("risk", Some("Risk"))?;
        registrar.graph_system(Arc::new(RiskSystem {
            meta: SurfaceMeta::current("example.risk-system", "Host risk"),
            risk: risk.clone(),
        }))?;
        registrar.graph_pivot_provider(Arc::new(RiskPivots {
            meta: SurfaceMeta::current("example.risk-pivots", "Host risk"),
            risk,
        }))?;
        Ok(())
    }
}

/// Sets the risk of the host under every finding that changed.
struct RiskSystem {
    meta: SurfaceMeta,
    risk: GraphComponent<Risk>,
}

/// The host a key sits under (itself for a host), walking `contains` up.
fn host_of(cx: &GraphCx<'_>, key: &str) -> Option<String> {
    let mut key = key.to_owned();
    for _ in 0..4 {
        if key.starts_with("host:") {
            return Some(key);
        }
        key = cx
            .neighbors(&key, "contains", Dir::In, 1)
            .into_iter()
            .next()?;
    }
    None
}

/// Findings on `host` and on everything it contains (two levels down).
fn findings_under(cx: &GraphCx<'_>, host: &str) -> usize {
    let mut places = vec![host.to_owned()];
    let mut level = vec![host.to_owned()];
    for _ in 0..2 {
        level = level
            .iter()
            .flat_map(|k| cx.neighbors(k, "contains", Dir::Out, 1000))
            .collect();
        places.extend(level.iter().cloned());
    }
    let mut findings: Vec<String> = places
        .iter()
        .flat_map(|k| cx.neighbors(k, "found_on", Dir::In, 1000))
        .collect();
    findings.sort();
    findings.dedup();
    findings.len()
}

impl GraphSystem for RiskSystem {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn interest(&self) -> GraphInterest {
        GraphInterest::new()
            .component("finding")
            .relation("found_on")
    }

    fn run(&self, cx: &GraphCx<'_>, changes: &[PluginChange], out: &mut GraphOps) {
        let mut hosts: Vec<String> = Vec::new();
        for change in changes {
            match change.kind {
                // Loaded late, or changes were dropped: look at every finding.
                ChangeKind::Resync => {
                    for finding in cx.keys_with("finding", 1000) {
                        for place in cx.neighbors(&finding, "found_on", Dir::Out, 100) {
                            hosts.extend(host_of(cx, &place));
                        }
                    }
                }
                ChangeKind::RelationAdded | ChangeKind::RelationRemoved => {
                    if let Some(place) = &change.other {
                        hosts.extend(host_of(cx, place));
                    }
                }
                ChangeKind::ComponentSet => {
                    if let Some(finding) = &change.key {
                        for place in cx.neighbors(finding, "found_on", Dir::Out, 100) {
                            hosts.extend(host_of(cx, &place));
                        }
                    }
                }
                _ => {}
            }
        }
        hosts.sort();
        hosts.dedup();
        for host in hosts {
            let risk = Risk::of(findings_under(cx, &host));
            if cx.get(&self.risk, &host).as_ref() != Some(&risk) {
                out.set(&self.risk, &host, &risk);
            }
        }
    }
}

/// "Explain risk" on every entity that carries the component.
struct RiskPivots {
    meta: SurfaceMeta,
    risk: GraphComponent<Risk>,
}

impl GraphPivotProvider for RiskPivots {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn requires(&self) -> Vec<String> {
        vec![self.risk.name().as_str().to_owned()]
    }

    fn pivots(&self, cx: &GraphCx<'_>, entity_key: &str) -> Vec<PivotItem> {
        let Some(risk) = cx.get(&self.risk, entity_key) else {
            return Vec::new();
        };
        vec![PivotItem::new(
            "explain",
            format!("Explain risk ({}, {} findings)", risk.level, risk.findings),
        )]
    }

    fn invoke(&self, item: &str, entity_key: &str) -> Vec<PluginEffect> {
        match item {
            "explain" => vec![PluginEffect::Notice(format!(
                "Risk of {entity_key}: counted from its findings"
            ))],
            _ => Vec::new(),
        }
    }
}

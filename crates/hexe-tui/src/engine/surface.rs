//! The Map's surface-tree extras (U8, `docs/ux/map.md` §12, G5, G6): one
//! bounded, off-thread read of the discovered endpoints and of where
//! findings sit, for [`super::EngineHandle::surface_extras`]; and the
//! cancel flag of the row build in flight
//! ([`super::EngineHandle::surface_rows`], QA-2201).

use std::sync::{Mutex, PoisonError};

use hexe_core::assets::validate::HttpUrl;
use hexe_core::assets::AssetStore;
use hexe_core::bridge::observations::EndpointObs;
use hexe_core::findings::{FindingPlace, FindingsStore};
use hexe_core::graph::feed::BROWSER;
use hexe_core::history::{HistoryId, HistoryStore};
use hexe_core::sitemap::Origin;
use hexe_core::surface::{DiscoveredNode, FindingOwner, SurfaceExtras, MAX_DISCOVERED, MAX_OWNERS};

/// The endpoints HEXE's browser captured (BX6), as discovered nodes with
/// the source `browser`: a path no request reached shows never-requested.
/// Only those in scope now arrive here; bounded by the store's caps and
/// [`MAX_DISCOVERED`].
fn browser_nodes(browser: &[(HttpUrl, Vec<EndpointObs>)], out: &mut SurfaceExtras) {
    for (url, endpoints) in browser {
        for e in endpoints {
            if out.discovered.len() >= MAX_DISCOVERED {
                out.discovered_capped = true;
                return;
            }
            let path = if e.path == "/" { "" } else { e.path.as_str() };
            out.discovered.push(DiscoveredNode {
                described: Vec::new(),
                origin: Origin::new(url.scheme, &url.host, url.port),
                path: path.to_owned(),
                status: None,
                source: BROWSER.to_owned(),
            });
        }
    }
}

/// Reads the extras. A store that is missing gives nothing for its part; a
/// store that fails is the error (the tree shows the traffic part and says
/// the scan data is unavailable).
pub(super) async fn read_surface_extras(
    assets: Option<AssetStore>,
    findings: Option<FindingsStore>,
    history: Option<HistoryStore>,
    browser: &[(HttpUrl, Vec<EndpointObs>)],
) -> Result<SurfaceExtras, String> {
    let mut out = SurfaceExtras::default();
    if let Some(a) = assets {
        let (nodes, more) = a
            .discovered_nodes(MAX_DISCOVERED)
            .await
            .map_err(|e| e.to_string())?;
        out.discovered = nodes;
        out.discovered_capped = more;
        // MAP-SRC: the listed shares, rows under their service.
        let mut shares = a.rtree_roots(None).await.map_err(|e| e.to_string())?;
        shares.truncate(hexe_core::surface::MAX_SHARES);
        out.shares = shares;
    }
    browser_nodes(browser, &mut out);
    let Some(f) = findings else {
        return Ok(out);
    };
    let (places, more) = f.owners(MAX_OWNERS).await.map_err(|e| e.to_string())?;
    out.owners_capped = more;
    // QA-2221: a finding owns the endpoint of every request it names: its
    // origin's row and the rows its exchange evidence came from.
    let requests = |p: &FindingPlace| -> Vec<HistoryId> {
        let mut ids: Vec<HistoryId> = p.history.into_iter().collect();
        for id in &p.evidence {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        ids
    };
    let mut ids: Vec<HistoryId> = places.iter().flat_map(requests).collect();
    ids.sort_unstable_by_key(|id| id.0);
    ids.dedup();
    // One batched lookup of the requests the findings name (heads only, no
    // bytes: cap 0).
    let rows = match (&history, ids.is_empty()) {
        (Some(h), false) => h.request_heads(ids, 0).await.unwrap_or_default(),
        _ => Vec::new(),
    };
    let by_id: std::collections::HashMap<HistoryId, &hexe_core::history::HistorySummary> =
        rows.iter().map(|(s, _)| (s.id, s)).collect();
    for p in &places {
        let mut placed: Vec<FindingOwner> = Vec::new();
        for s in requests(p).iter().filter_map(|id| by_id.get(id)) {
            let owner =
                FindingOwner::at(p.severity, &s.host, s.port, &s.url).with_method(&s.method);
            if !placed.contains(&owner) {
                placed.push(owner);
            }
        }
        if placed.is_empty() {
            // No request it names is still recorded: its host (G6).
            match &p.host {
                Some(h) => placed.push(FindingOwner::on_host(p.severity, h)),
                None => continue,
            }
        }
        // At most MAX_OWNERS placements (what `SurfaceTree::place` reads),
        // worst first.
        if out.owners.len().saturating_add(placed.len()) > MAX_OWNERS {
            out.owners_capped = true;
            break;
        }
        out.owners.extend(placed);
    }
    Ok(out)
}

use crate::tools::target::surface::BuildCancel;

/// The Map's row build in flight: a new one cancels it (like the facet
/// passes, U3).
#[derive(Debug, Default)]
pub(super) struct BuildSlot {
    running: Mutex<Option<BuildCancel>>,
}

impl BuildSlot {
    /// A new build: the one running (if any) is cancelled.
    pub(super) fn begin(&self) -> BuildCancel {
        let cancel = BuildCancel::new();
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = running.replace(cancel.clone()) {
            old.cancel();
        }
        cancel
    }

    /// The build `cancel` ended; forgets it unless a newer one took its
    /// place.
    pub(super) fn end(&self, cancel: &BuildCancel) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if running.as_ref().is_some_and(|c| c.same(cancel)) {
            *running = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(host: &str, path: &str) -> hexe_core::history::NewEntry {
        use hexe_core::http::HttpMessage;
        use hexe_core::net::{Scheme, Target};
        let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
        hexe_core::history::NewEntry::new(
            hexe_core::history::ToolSource::Proxy,
            Target::new(Scheme::Https, host, 443),
            HttpMessage::request(req.into_bytes()),
            None,
        )
    }

    /// QA-2221: a finding made from a Proxy row (`Proxy #N` plus its
    /// exchange evidence) owns that request's endpoint, not the host; a
    /// finding with evidence from two requests owns both endpoints; the
    /// host only carries them as its worst-below roll-up.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_proxy_finding_owns_its_endpoints_not_the_host() {
        use hexe_core::findings::{
            evidence_from_history, Asset, FindingDraft, Origin, OriginKind, Severity,
            StoreOptions as FOpts,
        };
        use hexe_core::history::StoreOptions;
        use hexe_core::sitemap::Origin as SiteOrigin;
        use hexe_core::surface::{SevKey, SurfaceTree};
        let history = HistoryStore::open_in_memory(StoreOptions::default())
            .await
            .unwrap();
        let rows = history
            .insert(vec![
                entry("shop.test", "/api/v1/users"),
                entry("shop.test", "/api/v1/orders/7?x=1"),
            ])
            .await
            .unwrap();
        let (users, orders) = (rows[0].id, rows[1].id);
        let findings = FindingsStore::open_in_memory(FOpts::default())
            .await
            .unwrap();
        let mut f2 = FindingDraft::titled("F-2");
        f2.severity = Severity::Low;
        f2.assets.push(Asset::host("shop.test"));
        f2.origin = Some(Origin {
            kind: OriginKind::History,
            reference: format!("Proxy {orders}"),
        });
        let ev = evidence_from_history(&history, orders, vec![], None)
            .await
            .unwrap();
        findings.create(f2, vec![ev]).await.unwrap();
        // Evidence only (no `#N` in the origin), from both requests.
        let mut f1 = FindingDraft::titled("F-1");
        f1.severity = Severity::Info;
        f1.assets.push(Asset::host("shop.test"));
        f1.origin = Some(Origin {
            kind: OriginKind::History,
            reference: "Intercept · shop.test".into(),
        });
        let mut evs = Vec::new();
        for id in [users, orders] {
            evs.push(
                evidence_from_history(&history, id, vec![], None)
                    .await
                    .unwrap(),
            );
        }
        findings.create(f1, evs).await.unwrap();
        let x = read_surface_extras(None, Some(findings), Some(history), &[])
            .await
            .unwrap();
        assert_eq!(
            x.owners,
            vec![
                FindingOwner::at(Severity::Low, "shop.test", 443, "/api/v1/orders/7")
                    .with_method("GET"),
                FindingOwner::at(Severity::Info, "shop.test", 443, "/api/v1/users")
                    .with_method("GET"),
                FindingOwner::at(Severity::Info, "shop.test", 443, "/api/v1/orders/7")
                    .with_method("GET"),
            ]
        );
        let origin = SiteOrigin::new(hexe_core::net::Scheme::Https, "shop.test", 443);
        let mut tree = SurfaceTree::join([&origin], &[], &[]);
        tree.place(&x.owners);
        let key = |port: Option<u16>, path: Option<&str>| SevKey {
            host: 0,
            port,
            path: path.map(str::to_owned),
        };
        assert_eq!(
            tree.own_severity(&key(Some(443), Some("/api/v1/orders/7"))),
            Some(Severity::Low)
        );
        assert_eq!(
            tree.own_severity(&key(Some(443), Some("/api/v1/users"))),
            Some(Severity::Info)
        );
        assert_eq!(tree.own_severity(&key(None, None)), None, "not on the host");
        assert_eq!(
            tree.severity_below(&key(None, None)),
            Some(Severity::Low),
            "the host's collapsed roll-up"
        );
    }

    #[test]
    fn a_new_build_cancels_the_one_in_flight() {
        let slot = BuildSlot::default();
        let a = slot.begin();
        let b = slot.begin();
        assert!(a.is_cancelled(), "superseded");
        assert!(!b.is_cancelled());
        // The superseded build ending does not forget the new one.
        slot.end(&a);
        let c = slot.begin();
        assert!(b.is_cancelled());
        slot.end(&c);
        assert!(slot
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_none());
    }
}

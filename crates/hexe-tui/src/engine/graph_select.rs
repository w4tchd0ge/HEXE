//! The pivot popup on a request-editor selection (EG5, spec P3): the
//! selection is resolved against the world **off the UI thread**
//! ([`WorldGraph::select`] reads the world under its lock) and the pivots
//! of what it stands on come back in the same answer, one
//! [`EngineNotice::Entity`] carrying [`EntityReply::Pivots`] whose `title`
//! says which it is (`id · GET /user` or `id · any endpoint`).
//!
//! [`EngineHandle::graph`]'s request-id calls take a ready ref; this is the
//! one call that has to look at the world before it knows the ref.

use hexe_core::http::{HttpMessage, Span};

use super::graph::{EntityReply, GraphCtx};
use super::notice::{EngineNotice, RequestId};
use super::EngineHandle;

impl EngineHandle {
    /// The pivots of what a request-editor selection stands on: the param
    /// (or cookie) entity of the request's endpoint when `target` (where the
    /// request was sent, `host`, `port`) is known and the world holds it,
    /// else the old whole-project name node (an edited Recast request to a
    /// URL never sent). Answers with one [`EngineNotice::Entity`]; `None`
    /// when no history store is open.
    pub fn entity_select_pivots(
        &self,
        message: HttpMessage,
        target: Option<(String, u16)>,
        span: Span,
    ) -> Option<RequestId> {
        // A selection is a param, cookie or value, never a host or a
        // service: no Orchestrate rows, so no tool catalogue is built.
        let ctx = GraphCtx::of(&self.inner)?;
        let request = self.next_request();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let g = ctx.world_graph();
            let target = target.as_ref().map(|(h, p)| (h.as_str(), *p));
            let result = match g.select(&message, target, span) {
                Some(sel) => match g.pivots(&sel.entity).await {
                    Ok(pivots) => Ok(EntityReply::Pivots {
                        entity: sel.entity,
                        pivots,
                        title: Some(sel.title),
                        building: g.building(),
                    }),
                    Err(e) => Err(e.to_string()),
                },
                None => Err("the selection is no parameter or cookie".to_owned()),
            };
            ui.deliver(EngineNotice::Entity { request, result }).await;
        });
        Some(request)
    }
}

#[cfg(test)]
mod tests {
    use hexe_core::graph::view::EntityRef;
    use hexe_core::graph::NodeId;
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::net::{Scheme, Target};

    use super::*;
    use crate::testkit::engine::RealEngine;

    fn entry(target: &str) -> NewEntry {
        let req = format!("GET {target} HTTP/1.1\r\nHost: shop.example\r\n\r\n");
        NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "shop.example", 443),
            HttpMessage::request(req.into_bytes()),
            Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
        )
    }

    /// The span of the first `needle` in `msg`.
    fn span_of(msg: &HttpMessage, needle: &str) -> Span {
        let bytes = msg.as_bytes();
        let at = bytes
            .windows(needle.len())
            .position(|w| w == needle.as_bytes())
            .unwrap();
        Span::new(at, at + needle.len())
    }

    async fn ask(
        rig: &mut RealEngine,
        msg: &HttpMessage,
        target: Option<(String, u16)>,
    ) -> (EntityRef, Vec<hexe_core::graph::Pivot>, Option<String>) {
        let handle = rig.engine.handle();
        let req = handle
            .entity_select_pivots(msg.clone(), target, span_of(msg, "id"))
            .unwrap();
        let notice = rig
            .wait_for(
                "selection pivots",
                |n| matches!(n, EngineNotice::Entity { request, .. } if *request == req),
            )
            .await;
        let EngineNotice::Entity { result, .. } = notice else {
            unreachable!()
        };
        let Ok(EntityReply::Pivots {
            entity,
            pivots,
            title,
            ..
        }) = result
        else {
            panic!("expected Pivots: {result:?}")
        };
        (entity, pivots, title)
    }

    /// Spec P3 / acceptance 10: a param of a sent request resolves to that
    /// endpoint's param entity (with the two P3 rows last in Related); the
    /// same selection in a request to a URL never sent falls back to the
    /// whole-project name, and the title says which.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_selected_param_resolves_to_its_endpoint_or_falls_back_to_the_name() {
        let mut rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .history()
            .unwrap()
            .insert(vec![entry("/user?id=1"), entry("/other?id=2")])
            .await
            .unwrap();
        let sent =
            HttpMessage::request(b"GET /user?id=1 HTTP/1.1\r\nHost: shop.example\r\n\r\n".to_vec());
        let target = Some(("shop.example".to_owned(), 443));
        // The world takes the rows one at a time: wait until it holds BOTH
        // (the param resolves AND `/other` counts as `+1 elsewhere`), not
        // just the first, which raced the `+N elsewhere` read (QA-EG5-18).
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        let (entity, pivots, title) = loop {
            let got = ask(&mut rig, &sent, target.clone()).await;
            let elsewhere = got.1.get(2).and_then(|p| p.count).map(|c| c.value());
            if got.0.durable().is_some() && elsewhere == Some(1) {
                break got;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the world never held both rows (param on /user + 1 elsewhere): {got:?}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        };
        assert_eq!(title.as_deref(), Some("id · GET /user"));
        assert_eq!(entity.to_node(), Some(NodeId::ParamName("id".into())));
        let labels: Vec<&str> = pivots.iter().map(|p| p.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "→ requests carrying `id`",
                "→ same param on this endpoint",
                "→ same name elsewhere",
            ],
            "the old row first, the two P3 rows last"
        );
        // `+N elsewhere`: the other endpoint carrying `id`.
        assert_eq!(pivots[2].count.map(|c| c.value()), Some(1));

        let unsent = HttpMessage::request(
            b"GET /never-sent?id=1 HTTP/1.1\r\nHost: shop.example\r\n\r\n".to_vec(),
        );
        let (entity, pivots, title) = ask(&mut rig, &unsent, target).await;
        assert_eq!(title.as_deref(), Some("id · any endpoint"));
        assert_eq!(entity, EntityRef::Node(NodeId::ParamName("id".into())));
        assert_eq!(pivots[0].label, "→ requests carrying `id`");
        assert_eq!(pivots.len(), 1, "the old whole-project rows only");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }
}

//! Send to Recast with a session template (L7): the engine side of
//! [`EngineHandle::recast_template`].
//!
//! One request reads the asset host (to pin the connection to its scanned
//! address), the same-origin history rows with their request heads, and,
//! only when no history row serves, the originating ffuf run's command
//! line; then [`hexe_core::recast::template::build`] decides. The answer
//! is one [`EngineNotice::RecastTemplate`]. Nothing is sent (rule 9).

use hexe_core::assets::HostId;
use hexe_core::recast::template::{
    build, described, ffuf_request, load_rows, FfufRequest, PlainWhy, TemplateMode, TemplatePick,
    TemplateSource, Templated, UrlSpot,
};

use hexe_core::graph::world::Method;

use super::notice::{EngineNotice, RequestId};
use super::EngineHandle;

/// What to build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateAsk {
    /// The discovered URL.
    pub url: String,
    /// The asset host it was found on.
    pub host_id: HostId,
    /// Which template.
    pub pick: TemplatePick,
    /// Open the operation an API description names here with this method,
    /// if it does (OPENAPI).
    pub method: Option<Method>,
}

/// What was built for a [`TemplateAsk`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateReply {
    /// The URL asked for.
    pub url: String,
    /// The host asked for.
    pub host_id: HostId,
    /// The request, its target, its source and the picker's candidates.
    pub built: Templated,
}

impl EngineHandle {
    /// Builds the Recast request for `ask` on a spawned task (see the
    /// module docs); it arrives as [`EngineNotice::RecastTemplate`] with
    /// the returned id.
    pub fn recast_template(&self, ask: TemplateAsk) -> RequestId {
        let request = self.next_request();
        let handle = self.clone();
        tokio::spawn(async move {
            let result = handle.template_for(ask).await.map(Box::new);
            handle
                .inner
                .ui
                .deliver(EngineNotice::RecastTemplate { request, result })
                .await;
        });
        request
    }

    async fn template_for(&self, ask: TemplateAsk) -> Result<TemplateReply, String> {
        let inner = &self.inner;
        let host = match &inner.assets {
            Some(a) => a.host(ask.host_id).await.ok().flatten(),
            None => None,
        };
        if let (Some(method), Some(a)) = (ask.method, &inner.assets) {
            let ops = a
                .api_operations(ask.url.clone())
                .await
                .map_err(|e| sentence(&e.to_string()))?;
            if let Some(op) = ops.into_iter().find(|o| o.method == method.as_str()) {
                let spot = UrlSpot::for_url(&op.url, host.as_ref()).map_err(|e| e.to_string())?;
                return Ok(TemplateReply {
                    built: described(&spot, &op.method, &op.sketch),
                    url: op.url,
                    host_id: ask.host_id,
                });
            }
            if hexe_core::apispec::request::is_templated(&ask.url) {
                return Err("The API description no longer names it".to_owned());
            }
        }
        let spot = UrlSpot::for_url(&ask.url, host.as_ref()).map_err(|e| e.to_string())?;
        let (rows, unavailable) = match &inner.history {
            Some(h) => match load_rows(h, &spot, ask.pick).await {
                Ok(rows) => (rows, false),
                Err(e) => {
                    tracing::warn!(error = %e, "history unreadable for a Recast template");
                    (Vec::new(), true)
                }
            },
            None => (Vec::new(), true),
        };
        let scope = inner.scope.clone();
        let mut built =
            build(&spot, ask.pick, &rows, None, &scope).map_err(|e| sentence(&e.to_string()))?;
        if ask.pick == TemplatePick::Auto(TemplateMode::Session)
            && matches!(built.source, TemplateSource::Plain(_))
        {
            if let Some(f) = self.originating_ffuf(&ask, &spot).await {
                built = build(&spot, ask.pick, &rows, Some(&f), &scope)
                    .map_err(|e| sentence(&e.to_string()))?;
            }
        }
        if unavailable && built.source == TemplateSource::Plain(PlainWhy::NoHistory) {
            built.source = TemplateSource::Plain(PlainWhy::Unavailable);
        }
        Ok(TemplateReply {
            url: ask.url,
            host_id: ask.host_id,
            built,
        })
    }

    /// The request of the ffuf run that found `ask.url` on one of the
    /// host's services (its newest finding job), if it carries anything.
    async fn originating_ffuf(&self, ask: &TemplateAsk, spot: &UrlSpot) -> Option<FfufRequest> {
        let assets = self.inner.assets.as_ref()?;
        let url = spot.url();
        let mut job = None;
        for svc in assets.services(Some(ask.host_id)).await.ok()? {
            let found = assets.discovered_urls(svc.id).await.ok()?;
            if let Some(j) = found.iter().find(|d| d.url == url).and_then(|d| d.job_id) {
                job = Some(j);
                break;
            }
        }
        let job = job?;
        let record = self.inner.jobs.record(job).await.ok()?;
        ffuf_request(job, &record.argv_redacted)
    }
}

/// `history entry #3 is gone` → `History entry #3 is gone`.
fn sentence(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

//! The example project in the engine (Q7, `docs/design/tour-demo.md` §2–§6).
//!
//! When [`EngineOptions::example`](super::EngineOptions::example) is set the
//! engine:
//!
//! - starts the **demo shop** ([`hexe_core::demo::DemoShop`]) on loopback,
//!   preferred port then `+1 ..= +999`, stopped with the engine (its token is
//!   a child of the engine's);
//! - makes the shop's origin, as actually bound, the project's **only scope
//!   include**;
//! - builds every engine-side client (proxy upstream, Recast, Ritual, the
//!   scanner, the managed browser's listener, replays) with a **loopback-only
//!   connect policy guarded to the shop's address**: a name is never resolved
//!   and nothing but the shop is ever dialled;
//! - turns the paths that do not go through that client off, each with the
//!   reason [`UNAVAILABLE`]: Oracle, the Apprentice (MCP server and model
//!   driver), Jobs and external tools, plugins from the config directory;
//! - **seeds** the session ([`hexe_core::demo::session_script`]) through
//!   its own proxy listener, one request at a time, so the rows are ordinary
//!   proxy rows `#1 … #20`; straight to the shop as `recast` rows when the
//!   proxy cannot listen (never faked as proxy rows); not at all when the
//!   project already holds traffic (a reopened example project);
//! - files **one tool-found path nobody requested** ([`FOUND_PATH`],
//!   reported by ffuf, [`seed_found`]) through the same ffuf import a real
//!   report takes, so the Map has a real `unseen` row (U9); idempotent (the
//!   same report twice is a duplicate import).
//!
//! The UI learns all of it from [`EngineNotice::Example`] and the sync
//! accessor [`EngineHandle::example`](super::EngineHandle::example).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

pub use hexe_core::actions::replay::CancellationToken;
use hexe_core::demo::session::session_id;
use hexe_core::demo::{session_script, DemoShop, RequestForm, ShopConfig, DEFAULT_PORT};
use hexe_core::history::{HistoryQuery, HistoryStore, NewEntry, ToolSource};
use hexe_core::net::{
    AddrGuard, Client, ClientConfig, ConnectPolicy, DialProbe, Scheme, SendOptions, Target,
};
use hexe_core::scope::{Protocol, Scope, ScopeRule};

use super::notice::{EngineNotice, NoticeTx};

/// Why a feature that could leave the machine is off.
pub const UNAVAILABLE: &str = "unavailable in the example project";

/// The status line's words while the guarantee holds (`tour.md` §5.2).
pub const LABEL: &str = "example project · nothing leaves this machine";

/// The proxy port tried first in the example project (`127.0.0.1:8080`,
/// easy to type into a browser); any free port when it is taken.
pub const PROXY_PORT: u16 = 8080;

/// How long the seed waits for one row to be recorded.
const ROW_WAIT: Duration = Duration::from_secs(5);

/// The path the example project's ffuf report found and nobody requested
/// (U9: the Map's `unseen` row, tutorial Map step 3, practice task
/// `unseen`). The seed script never requests it.
pub const FOUND_PATH: &str = "/backup";

/// The ffuf report's file name in the Imports (deterministic).
pub const FOUND_REPORT: &str = "example-ffuf.json";

/// The ffuf `-of json` report of one hit, `http://<shop>/backup` 200,
/// as ffuf writes it (deterministic: a fixed time and command line).
pub fn found_report(shop: SocketAddr) -> Vec<u8> {
    let origin = format!("http://{}:{}", shop.ip(), shop.port());
    let host = format!("{}:{}", shop.ip(), shop.port());
    format!(
        concat!(
            r#"{{"commandline":"ffuf -u {origin}/FUZZ -w common.txt -mc 200 -of json -o {report}","#,
            r#""time":"2026-11-18T09:00:00+00:00","results":[{{"input":{{"FFUFHASH":"e1","FUZZ":"backup"}},"#,
            r#""position":1,"status":200,"length":118,"words":12,"lines":4,"content-type":"text/html","#,
            r#""redirectlocation":"","scraper":{{}},"duration":1200000,"resultfile":"","#,
            r#""url":"{origin}{path}","host":"{host}"}}],"config":{{}}}}"#
        ),
        origin = origin,
        host = host,
        path = FOUND_PATH,
        report = FOUND_REPORT,
    )
    .into_bytes()
}

/// Files [`found_report`] into the example project's assets through the
/// ordinary ffuf import (the shop's origin added as its service, like the
/// import prompt's "Add as service"); a reopened project's second import is
/// a duplicate, never a second row. Never a finding, never a job.
pub async fn seed_found(assets: &hexe_core::assets::AssetStore, shop: SocketAddr) {
    let policy = hexe_core::assets::OriginPolicy::Decided {
        add: vec![(shop.ip().to_string(), shop.port())],
    };
    if let Err(e) = assets
        .import_bytes_with(FOUND_REPORT, found_report(shop), policy)
        .await
    {
        tracing::warn!(error = %e, "example seed: the found path was not filed");
    }
}

/// What the example project asks of the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExampleOptions {
    /// The shop's preferred port (`9000`; `0` asks the OS, tests).
    pub shop_port: u16,
    /// Seed the scripted session at start.
    pub seed: bool,
    /// Records every resolution and dial of every client (the egress
    /// test); `None` in the app.
    pub probe: Option<DialProbe>,
    /// The full engagement ([`super::engagement`]) rather than the
    /// tutorial's twenty requests.
    pub full: bool,
}

impl Default for ExampleOptions {
    fn default() -> Self {
        Self {
            shop_port: DEFAULT_PORT,
            seed: true,
            probe: None,
            full: false,
        }
    }
}

/// The example project as the UI shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExampleInfo {
    /// The shop's bound address (`None`: it did not start).
    pub shop: Option<SocketAddr>,
    /// The proxy listener's address, once it runs.
    pub proxy: Option<SocketAddr>,
    /// Rows the seed recorded (`None`: not done yet).
    pub seeded: Option<usize>,
    /// Why something did not work (the shop did not start, the seed is
    /// incomplete), shown as is.
    pub degraded: Option<String>,
    /// Every engine client is under the loopback-only policy. The
    /// `nothing leaves this machine` line is shown only while this holds.
    pub loopback_only: bool,
    /// The full engagement, not the tutorial's twenty requests.
    pub full: bool,
}

/// What changed in the example project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExampleUpdate {
    /// The shop runs (or did not start) and the scope is set.
    Ready(ExampleInfo),
    /// The session is recorded: this many rows.
    Seeded(ExampleInfo),
    /// Something went wrong; the example project carries on with what it
    /// has.
    Degraded(ExampleInfo),
}

impl ExampleUpdate {
    /// The info it carries.
    pub fn info(&self) -> &ExampleInfo {
        match self {
            Self::Ready(i) | Self::Seeded(i) | Self::Degraded(i) => i,
        }
    }
}

/// The engine's example-project state.
#[derive(Debug)]
pub struct ExampleSlot {
    /// The options it started with.
    pub options: ExampleOptions,
    /// The running shop (taken by shutdown).
    shop: StdMutex<Option<DemoShop>>,
    info: StdMutex<ExampleInfo>,
    /// The policy every engine client gets.
    pub connect: ConnectPolicy,
    /// The full engagement's in-process Oracle.
    pub oracle: Option<hexe_core::oast::MemoryBackend>,
}

impl ExampleSlot {
    /// Starts the shop (its token a child of `shutdown`) and builds the
    /// policy. A shop that cannot bind leaves the slot without one: the
    /// policy then refuses every address.
    pub fn start(options: ExampleOptions, shutdown: &CancellationToken) -> Self {
        let started = DemoShop::start(ShopConfig {
            preferred_port: options.shop_port,
            shutdown: Some(shutdown.child_token()),
            ..ShopConfig::default()
        });
        let (shop, degraded) = match started {
            Ok(s) => (Some(s), None),
            Err(e) => {
                tracing::error!(error = %e, "demo shop did not start");
                (None, Some(format!("The demo shop did not start · {e}")))
            }
        };
        let addr = shop.as_ref().map(DemoShop::local_addr);
        if let Some(a) = addr {
            tracing::info!(addr = %a, "demo shop running");
        }
        let connect = ConnectPolicy::Guarded {
            loopback_only: true,
            guard: shop_guard(addr),
        };
        Self {
            info: StdMutex::new(ExampleInfo {
                shop: addr,
                proxy: None,
                seeded: None,
                degraded,
                loopback_only: connect.is_loopback_only(),
                full: options.full,
            }),
            oracle: None,
            options,
            shop: StdMutex::new(shop),
            connect,
        }
    }

    /// The scope: the shop's origin and nothing else (empty, so nothing
    /// is in scope, when the shop did not start); the full engagement adds
    /// its made-up networks, which the connect policy still refuses.
    pub fn scope(&self) -> Scope {
        match self.info().shop {
            Some(a) if self.options.full => super::engagement::scope(shop_scope(a)),
            Some(a) => shop_scope(a),
            None => Scope::new(),
        }
    }

    /// A snapshot of what the UI shows.
    pub fn info(&self) -> ExampleInfo {
        self.info
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn update(&self, f: impl FnOnce(&mut ExampleInfo)) -> ExampleInfo {
        let mut g = self.info.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut g);
        g.clone()
    }

    /// The proxy listener runs at `addr`.
    pub fn set_proxy(&self, addr: Option<SocketAddr>) -> ExampleInfo {
        self.update(|i| i.proxy = addr)
    }

    /// Stops the shop and waits until its port is closed.
    pub async fn stop(&self) {
        let shop = self
            .shop
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(s) = shop {
            s.stop().await;
            tracing::info!("demo shop stopped");
        }
    }

    /// The client the seed sends with: loopback only (the proxy listener
    /// and the shop are both on loopback), recorded by the probe.
    fn seed_client(&self) -> Option<Client> {
        Client::new(ClientConfig {
            connect: ConnectPolicy::LoopbackOnly,
            probe: self.options.probe.clone(),
            read_timeout: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(3),
            ..ClientConfig::default()
        })
        .map_err(|e| tracing::error!(error = %e, "example seed client"))
        .ok()
    }
}

/// The settings the example project forces (`tour-demo.md` §2): no
/// Oracle, no plugins, checks, hooks or recipes from the config directory
/// (built-ins only, deterministic), the recipe library in the example
/// project's own directory (QA-2081: [`seed_recipes`] puts the practice
/// task's recipe there, never in the user's config), intercept off (a held
/// request would stall the seed), no intrusive checks, the proxy on
/// `127.0.0.1:8080` (never a configured address).
pub fn force_options(o: &mut super::EngineOptions) {
    o.oracle = None;
    // Off, and a handle of its own: the example never leaves loopback.
    o.upstream = hexe_core::net::Upstream::default();
    o.plugins_dir = None;
    o.data_dir = None;
    o.checks_dir = None;
    o.vars_file = None;
    o.hooks_file = None;
    o.recipes_dir = o
        .paths
        .as_ref()
        .map(|p| p.project_dir.join(hexe_core::recipe::RECIPES_DIR));
    o.intercept_on_start = false;
    o.intrusive_checks = false;
    if !o.listen.ip().is_loopback() {
        o.listen = proxy_listen();
    }
}

/// The recipe the example project ships (QA-2081): practice task 4 ("Run
/// the scan again with a recipe") picks it in the rerun form.
pub const PRACTICE_RECIPE: &str = "url-encode";

/// Writes [`PRACTICE_RECIPE`] into the example project's recipe library
/// `dir` (0600, atomic, off the UI thread), unless a file of that name is
/// already there (a reopened example project keeps its own).
pub async fn seed_recipes(dir: std::path::PathBuf) {
    let job = move || {
        let text = format!(
            "id = \"{PRACTICE_RECIPE}\"\n\
             description = \"The example project's recipe: URL-encode the payload.\"\n\
             \n[[steps]]\nop = \"url-encode\"\n"
        );
        let recipe = match hexe_core::recipe::Recipe::from_toml(text.as_bytes()) {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(error = %e, "example recipe does not parse");
                return;
            }
        };
        let file = hexe_core::recipe::file_name_for(PRACTICE_RECIPE);
        match hexe_core::recipe::save(&dir, &file, &recipe, hexe_core::recipe::SaveMode::CreateNew)
        {
            Ok(_) | Err(hexe_core::recipe::LibraryError::Exists(_)) => {}
            Err(e) => tracing::warn!(error = %e, "example recipe not written"),
        }
    };
    if let Err(e) = tokio::task::spawn_blocking(job).await {
        tracing::warn!(error = %e, "example recipe task");
    }
}

/// The guard behind the example policy: the shop's own address only.
fn shop_guard(shop: Option<SocketAddr>) -> AddrGuard {
    AddrGuard::new(move |host, addr| {
        match shop {
        // The shop's own address exactly (QA-1901): another loopback
        // address on the shop's port (`[::1]`, `127.0.0.2`) is someone
        // else's service.
        Some(s) if addr.port() == s.port() && addr.ip().to_canonical() == s.ip().to_canonical() => Ok(()),
        _ => Err(format!(
            "{host}: the example project reaches only the demo shop ({UNAVAILABLE} for anything else)"
        )),
    }
    })
}

/// One include rule, `http://127.0.0.1:<port>`, strict.
pub fn shop_scope(shop: SocketAddr) -> Scope {
    let rule = ScopeRule::host(&shop.ip().to_string())
        .and_then(|r| r.with_ports(&shop.port().to_string()))
        .map(|r| r.with_protocol(Protocol::Http));
    match rule {
        Ok(r) => Scope::new().include(r),
        Err(e) => {
            // Never expected for an IP literal and a port number.
            tracing::error!(error = %e, "example scope rule");
            Scope::new()
        }
    }
}

/// The address the proxy listens on in the example project: `8080` on
/// loopback (never a configured address).
pub fn proxy_listen() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), PROXY_PORT)
}

/// Records the session (see the module docs) and says so on `ui`; with
/// `full`, also the engagement's traffic and what a tester made of it.
pub(super) async fn seed(
    slot: Arc<ExampleSlot>,
    history: Option<HistoryStore>,
    assets: Option<hexe_core::assets::AssetStore>,
    ui: NoticeTx,
    cancel: CancellationToken,
    full: Option<super::EngineHandle>,
) {
    let begun = std::time::Instant::now();
    let info = slot.info();
    let (Some(shop), Some(store)) = (info.shop, history) else {
        return;
    };
    // The tool-found path first (idempotent): it is in the assets before
    // the UI hears `Seeded` and reads the Map's extras.
    if let Some(a) = &assets {
        seed_found(a, shop).await;
    }
    // A reopened example project keeps what it has: idempotent.
    match store.count(HistoryQuery::default()).await {
        Ok(n) if n > 0 => {
            let info = slot.update(|i| i.seeded = Some(n as usize));
            ui.deliver(EngineNotice::Example(ExampleUpdate::Seeded(info)))
                .await;
            return;
        }
        Ok(_) => {}
        Err(e) => tracing::warn!(error = %e, "example seed: history count"),
    }
    let Some(client) = slot.seed_client() else {
        return;
    };
    if let Some(handle) = &full {
        super::engagement::plant_canary(handle);
    }
    let via_proxy = info.proxy;
    let mut sid = hexe_core::demo::session::FIRST_SID.to_owned();
    let mut rows = 0usize;
    let mut failure = None;
    for step in session_script() {
        if cancel.is_cancelled() {
            return;
        }
        let sent = match via_proxy {
            Some(proxy) => {
                let target = Target::new(Scheme::Http, proxy.ip().to_string(), proxy.port());
                let request = step.to_request(shop, RequestForm::Absolute, &sid);
                client
                    .send(&target, &request, &SendOptions::default())
                    .await
            }
            None => {
                let target = Target::new(Scheme::Http, shop.ip().to_string(), shop.port());
                let request = step.to_request(shop, RequestForm::Origin, &sid);
                client
                    .send(&target, &request, &SendOptions::default())
                    .await
            }
        };
        let exchange = match sent {
            Ok(x) => x,
            Err(e) => {
                failure = Some(format!("request {} failed: {e}", step.id));
                break;
            }
        };
        if let Some(new) = session_id(&exchange.response) {
            sid = new;
        }
        if via_proxy.is_none() {
            // Honestly labelled: sent by HEXE, not seen by its proxy.
            let target = Target::new(Scheme::Http, shop.ip().to_string(), shop.port());
            let mut e = NewEntry::new(
                ToolSource::Recast,
                target,
                exchange.request.clone(),
                Some(exchange.response.clone()),
            );
            e.origin_ref = Some("example/seed".to_owned());
            if let Err(err) = store.insert(vec![e]).await {
                failure = Some(format!("row {} not stored: {err}", step.id));
                break;
            }
        }
        // One row at a time, so ids follow the script.
        if !wait_rows(&store, u64::from(step.id), &cancel).await {
            failure = Some(format!("row {} was not recorded", step.id));
            break;
        }
        rows += 1;
    }
    if let (Some(_), None) = (&full, &failure) {
        use super::engagement::browse_on;
        match browse_on(&client, &store, shop, via_proxy, &sid, &cancel).await {
            Ok(n) => {
                rows += n;
                if !wait_rows(&store, rows as u64, &cancel).await {
                    failure = Some("some rows were not recorded".to_owned());
                }
            }
            Err(e) => failure = Some(e),
        }
    }
    if cancel.is_cancelled() {
        return;
    }
    let info = slot.update(|i| {
        i.seeded = Some(rows);
        if let Some(f) = &failure {
            i.degraded = Some(format!("example traffic incomplete · {f}"));
        } else if via_proxy.is_none() {
            i.degraded =
                Some("The proxy is not listening · the example traffic was sent directly".into());
        }
    });
    let ms = begun.elapsed().as_millis();
    tracing::info!(rows, ms, failure = ?failure, "example session seeded");
    let update = if failure.is_some() {
        ExampleUpdate::Degraded(info)
    } else {
        ExampleUpdate::Seeded(info)
    };
    ui.deliver(EngineNotice::Example(update)).await;
    if let (Some(handle), Some(oracle)) = (full, slot.oracle.clone()) {
        super::engagement::work(handle, shop, oracle, cancel).await;
    }
}

/// Waits until the store holds `n` rows.
async fn wait_rows(store: &HistoryStore, n: u64, cancel: &CancellationToken) -> bool {
    let deadline = tokio::time::Instant::now() + ROW_WAIT;
    loop {
        if matches!(store.count(HistoryQuery::default()).await, Ok(c) if c >= n) {
            return true;
        }
        if cancel.is_cancelled() || tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guard_allows_the_shop_only() {
        let shop: SocketAddr = "127.0.0.1:9123".parse().unwrap_or_else(|e| panic!("{e}"));
        let g = shop_guard(Some(shop));
        assert!(g.check("127.0.0.1", shop).is_ok());
        let other: SocketAddr = "127.0.0.1:5432".parse().unwrap_or_else(|e| panic!("{e}"));
        assert!(g.check("127.0.0.1", other).is_err());
        // QA-1901: the shop's port on another loopback address is not
        // the shop.
        for other in ["[::1]:9123", "127.0.0.2:9123"] {
            let a: SocketAddr = other.parse().unwrap_or_else(|e| panic!("{e}"));
            assert!(g.check("x", a).is_err(), "{other}");
        }
        let mapped: SocketAddr = "[::ffff:127.0.0.1]:9123"
            .parse()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(g.check("x", mapped).is_ok(), "the shop, v4-mapped");
        let remote: SocketAddr = "10.0.0.1:9123".parse().unwrap_or_else(|e| panic!("{e}"));
        assert!(g.check("10.0.0.1", remote).is_err());
        assert!(shop_guard(None).check("127.0.0.1", shop).is_err());
    }

    #[test]
    fn the_scope_is_the_shop_origin_and_nothing_else() {
        let shop: SocketAddr = "127.0.0.1:9123".parse().unwrap_or_else(|e| panic!("{e}"));
        let s = shop_scope(shop);
        assert!(s.url_in_scope("http://127.0.0.1:9123/search?q=x"));
        assert!(!s.url_in_scope("http://127.0.0.1:9124/"));
        assert!(!s.url_in_scope("https://127.0.0.1:9123/"));
        assert!(!s.url_in_scope("http://example.com/"));
        assert!(!s.url_in_scope("http://localhost:9123/"));
    }
}

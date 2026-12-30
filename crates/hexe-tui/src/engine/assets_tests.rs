//! Assets wiring tests (S1): an nmap import through the engine answered as
//! a notice, the same file twice a no-op, a bad file an error text, and
//! the project file surviving a restart.

use std::net::SocketAddr;
use std::path::Path;

use hexe_core::assets::{BatchOutcome, FileOutcome, ImportOutcome};
use tokio::sync::mpsc;

use super::assets::AssetsReply;
use super::notice::{self, EngineNotice, RequestId};
use super::{DataPaths, Engine, EngineOptions, SHUTDOWN_BOUND};

type R = Result<(), Box<dyn std::error::Error>>;

use crate::testkit::engine::WAIT;

const SCAN: &str = r#"<nmaprun scanner="nmap" args="nmap -sV 192.0.2.10" start="1793527200" version="7.94">
<host><status state="up"/><address addr="192.0.2.10" addrtype="ipv4"/>
<hostnames><hostname name="-oX /tmp/x" type="PTR"/></hostnames>
<ports><port protocol="tcp" portid="443"><state state="open"/><service name="http" tunnel="ssl"/></port></ports>
</host></nmaprun>"#;

fn options(dir: &Path) -> EngineOptions {
    EngineOptions {
        paths: Some(DataPaths::under(dir)),
        listen: SocketAddr::from(([127, 0, 0, 1], 0)),
        intercept_on_start: false,
        upstream_tls_verify: true,
        oracle: None,
        jobs: Default::default(),
        keychain: Default::default(),
        plugins_dir: None,
        data_dir: None,
        checks_dir: None,
        casts_dir: None,
        recipes_dir: None,
        vars_file: None,
        hooks_file: None,
        intrusive_checks: false,
        apprentice: Default::default(),
        upstream: Default::default(),
        example: None,
    }
}

async fn start(dir: &Path) -> Result<(Engine, mpsc::Receiver<EngineNotice>), String> {
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start(options(dir), tx)
        .await
        .map_err(|e| e.to_string())?;
    Ok((engine, rx))
}

/// Reads notices until the reply to `request` arrives.
async fn reply(
    rx: &mut mpsc::Receiver<EngineNotice>,
    request: RequestId,
) -> Result<Result<AssetsReply, String>, String> {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(EngineNotice::Assets { request: r, result })) if r == request => {
                return Ok(result)
            }
            Ok(Some(_)) => {}
            Ok(None) => return Err("channel closed".into()),
            Err(_) => return Err("timed out".into()),
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nmap_import_round_trips_through_the_engine() -> R {
    let dir = tempfile::tempdir()?;
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;
    let scan = scan.to_string_lossy().into_owned();

    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    assert!(h.assets().available());

    let req = h.assets().import(scan.clone(), None);
    let Ok(AssetsReply::Imported(outcome)) = reply(&mut rx, req).await? else {
        return Err("not imported".into());
    };
    let [FileOutcome::Imported(record)] = outcome.files.as_slice() else {
        return Err("unexpected duplicate".into());
    };
    let record = record.clone();
    assert_eq!(
        (record.counts.hosts_new, record.counts.services_new),
        (1, 1)
    );

    let req = h.assets().import(scan.clone(), None);
    let Ok(AssetsReply::Imported(again)) = reply(&mut rx, req).await? else {
        return Err("no reply".into());
    };
    assert_eq!(
        *again,
        BatchOutcome::from(ImportOutcome::Duplicate(record.clone()))
    );

    // A missing file comes back as an error text; nothing changes.
    let missing = dir.path().join("nope.xml").to_string_lossy().into_owned();
    let req = h.assets().import(missing, None);
    let err = reply(&mut rx, req).await?.err().ok_or("accepted")?;
    assert!(err.starts_with("no such file · "), "{err}");

    let req = h.assets().hosts();
    let Ok(AssetsReply::Hosts(hosts)) = reply(&mut rx, req).await? else {
        return Err("no hosts".into());
    };
    assert_eq!(hosts.len(), 1);
    assert!(!hosts[0].hostnames[0].validated);
    let host = hosts[0].id;
    let req = h.assets().services(Some(host));
    let Ok(AssetsReply::Services(services)) = reply(&mut rx, req).await? else {
        return Err("no services".into());
    };
    assert_eq!(services.len(), 1);
    let service = services[0].id;
    let req = h.assets().observations(service);
    let Ok(AssetsReply::Observations(obs)) = reply(&mut rx, req).await? else {
        return Err("no observations".into());
    };
    assert_eq!(obs.len(), 1);
    // S5: no job ran yet, so no URLs or TLS results; a replay of nothing
    // sends nothing.
    let req = h.assets().results(service);
    let Ok(AssetsReply::Results { urls, tls, .. }) = reply(&mut rx, req).await? else {
        return Err("no results".into());
    };
    assert!(urls.is_empty() && tls.is_empty());
    let req = h.assets().replay(service, None, true);
    let Ok(AssetsReply::Replayed {
        report, skipped, ..
    }) = reply(&mut rx, req).await?
    else {
        return Err("no replay reply".into());
    };
    assert_eq!((report.sent, report.failed, skipped), (0, 0, 0));
    // Regression (S5 QA): a replay's token is tied to shutdown, so a
    // replay never outlives the engine (or its project).
    let token = h.replay_token();
    assert!(!token.is_cancelled());
    engine.shutdown(SHUTDOWN_BOUND).await;
    assert!(token.is_cancelled());

    // F5: assets live in the one engagement DB (the history file).
    let db = DataPaths::under(dir.path()).history_db;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&db)?.permissions().mode() & 0o777, 0o600);
    }

    let (engine, mut rx) = start(dir.path()).await?;
    let req = engine.handle().assets().imports();
    let Ok(AssetsReply::Imports(imports)) = reply(&mut rx, req).await? else {
        return Err("no imports".into());
    };
    assert_eq!(imports, [record]);
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

/// L7: `recast_template` reads the asset host, the history and the scope
/// in the engine: an in-scope same-origin proxy request is the template
/// (pinned to the scanned address), out of scope it is never used, and a
/// bad URL is an error text. Nothing is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recast_template_uses_in_scope_history_only() -> R {
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, Target};
    use hexe_core::recast::template::{PlainWhy, TemplateMode, TemplatePick, TemplateSource};
    use hexe_core::scope::{Scope, ScopeRule};

    use super::template::{TemplateAsk, TemplateReply};

    async fn answer(
        rx: &mut mpsc::Receiver<EngineNotice>,
        request: RequestId,
    ) -> Result<Result<Box<TemplateReply>, String>, String> {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(EngineNotice::RecastTemplate { request: r, result })) if r == request => {
                    return Ok(result)
                }
                Ok(Some(_)) => {}
                Ok(None) => return Err("channel closed".into()),
                Err(_) => return Err("timed out".into()),
            }
        }
    }

    let dir = tempfile::tempdir()?;
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    let Ok(AssetsReply::Imported(_)) = reply(&mut rx, req).await? else {
        return Err("not imported".into());
    };
    let req = h.assets().hosts();
    let Ok(AssetsReply::Hosts(hosts)) = reply(&mut rx, req).await? else {
        return Err("no hosts".into());
    };
    let host_id = hosts[0].id;
    let Some(history) = h.history() else {
        return Err("no history".into());
    };
    let raw = "POST /login HTTP/1.1\r\nHost: 192.0.2.10\r\nCookie: sid=s3cret\r\nContent-Length: 3\r\n\r\na=1";
    let rows = history
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "192.0.2.10", 443),
            HttpMessage::request(raw.as_bytes().to_vec()),
            Some(HttpMessage::response(
                b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec(),
            )),
        )])
        .await?;
    let ask = TemplateAsk {
        url: "https://192.0.2.10/admin".into(),
        host_id,
        pick: TemplatePick::Auto(TemplateMode::Session),
        method: None,
    };

    // No include rule: nothing is in scope, the history is never used.
    let Ok(r) = answer(&mut rx, h.recast_template(ask.clone())).await? else {
        return Err("no template".into());
    };
    assert_eq!(r.built.source, TemplateSource::Plain(PlainWhy::OutOfScope));
    assert!(!String::from_utf8_lossy(r.built.request.as_bytes()).contains("s3cret"));

    h.set_scope(Scope::new().include(ScopeRule::host("192.0.2.10")?));
    let Ok(r) = answer(&mut rx, h.recast_template(ask.clone())).await? else {
        return Err("no template".into());
    };
    assert!(
        matches!(&r.built.source, TemplateSource::History { id, .. } if *id == rows[0].id),
        "{:?}",
        r.built.source
    );
    assert_eq!(
        String::from_utf8_lossy(r.built.request.as_bytes()),
        "GET /admin HTTP/1.1\r\nHost: 192.0.2.10\r\nCookie: sid=s3cret\r\n\r\n"
    );
    assert_eq!(
        r.built.target,
        Target::new(Scheme::Https, "192.0.2.10", 443)
    );
    assert_eq!(r.built.candidates.len(), 1);
    // The row itself is untouched.
    let Some(rec) = history.get(rows[0].id).await? else {
        return Err("row gone".into());
    };
    assert_eq!(rec.request.as_bytes(), raw.as_bytes());

    // A bad URL is an error text.
    let bad = TemplateAsk {
        url: "ftp://192.0.2.10/".into(),
        ..ask
    };
    assert!(answer(&mut rx, h.recast_template(bad)).await?.is_err());
    // No replay runs: Stop has nothing to stop.
    assert!(!h.stop_replay(hexe_core::assets::ServiceId(1)));
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

/// OPENAPI: a response in history is read, filed, and one of its operations
/// opens as a request with the file's values; no row is added to history
/// (nothing was sent) and the scope is unchanged.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_api_description_in_traffic_becomes_requests_without_sending() -> R {
    use hexe_core::assets::ApiImport;
    use hexe_core::graph::world::Method;
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, Target};
    use hexe_core::recast::template::{TemplateMode, TemplatePick, TemplateSource};

    use super::template::TemplateAsk;

    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    // The described server itself: nobody may connect to it.
    let server = std::net::TcpListener::bind("127.0.0.1:0")?;
    server.set_nonblocking(true)?;
    let port = server.local_addr()?.port();
    let origin = format!("https://127.0.0.1:{port}");
    let Some(history) = h.history() else {
        return Err("no history".into());
    };
    let doc = r#"{"openapi":"3.1.0","servers":[{"url":"/v1"}],"paths":{"/orders/{id}":{"put":{
        "parameters":[{"name":"id","in":"path","example":42}],
        "requestBody":{"content":{"application/json":{"example":{"qty":2}}}}}}}}"#;
    let row = |body: &str| {
        NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "127.0.0.1", port),
            HttpMessage::request(
                b"GET /openapi.json HTTP/1.1\r\nHost: api.example\r\n\r\n".to_vec(),
            ),
            Some(HttpMessage::response(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .into_bytes(),
            )),
        )
    };
    let rows = history.insert(vec![row(doc), row("<html>")]).await?;
    let req = h.assets().read_api_response(rows[1].id);
    assert!(reply(&mut rx, req).await?.is_err());
    let req = h.assets().read_api_response(rows[0].id);
    let Ok(AssetsReply::ApiRead(source)) = reply(&mut rx, req).await? else {
        return Err("not read".into());
    };
    let address = source.servers().remove(0);
    assert_eq!(address, format!("{origin}/v1"));
    let ask = ApiImport {
        source: *source,
        server: address,
    };
    let req = h.assets().import_api(ask);
    let Ok(AssetsReply::ApiImported(o)) = reply(&mut rx, req).await? else {
        return Err("not imported".into());
    };
    assert_eq!(o.new, 1);
    let req = h.assets().hosts();
    let Ok(AssetsReply::Hosts(hosts)) = reply(&mut rx, req).await? else {
        return Err("no hosts".into());
    };
    let request = h.recast_template(TemplateAsk {
        url: format!("{origin}/v1/orders/{{id}}"),
        host_id: hosts[0].id,
        pick: TemplatePick::Auto(TemplateMode::Session),
        method: Some(Method::new(b"PUT")),
    });
    let deadline = tokio::time::Instant::now() + WAIT;
    let built = loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(EngineNotice::RecastTemplate { request: r, result })) if r == request => {
                break result?.built;
            }
            Ok(Some(_)) => {}
            _ => return Err("no answer".into()),
        }
    };
    let text = String::from_utf8_lossy(built.request.as_bytes()).into_owned();
    assert!(text.starts_with("PUT /v1/orders/42 HTTP/1.1\r\n"), "{text}");
    assert!(
        text.contains(&format!("Host: 127.0.0.1:{port}\r\n")),
        "{text}"
    );
    let TemplateSource::Description { points, .. } = &built.source else {
        return Err("not the described one".into());
    };
    assert_eq!(&text[points[0].clone()], "42");
    // Nothing was sent, nothing came into scope.
    assert_eq!(history.count(Default::default()).await?, 2);
    assert!(h.scope_view().is_unconstrained());
    let connected = server.accept().map(|_| ()).map_err(|e| e.kind());
    assert_eq!(connected, Err(std::io::ErrorKind::WouldBlock));
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

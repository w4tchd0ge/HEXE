//! The overlay store against real files (old file, newer file, hostile
//! rows, bounds) and the tracker's rules against a world: round trips,
//! pending rows, aliases, despawn, explicit remove, merges, unknown rows.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::Connection;
use serde_json::json;

use super::*;
use crate::assets::{AssetOptions, AssetStore, Proto};
use crate::findings::{FindingDraft, FindingsStore, StoreOptions as FOpts};
use crate::graph::world::components::{Note, Tags};
use crate::graph::world::{
    ChangeLog, Commands, CompName, Dir, EndpointPath, EntityId, EntityKey, HostKey, Method,
    PersistRegistry, RelKind, RelName, World,
};
use crate::history::{HistoryStore, NewEntry, StoreOptions, ToolSource};
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};

const BUSY: Duration = Duration::from_secs(5);

/// A project database as the stores before EG3 make it: history, findings
/// and assets, with a row in each, and no graph tables.
async fn old_project(dir: &Path) -> PathBuf {
    let path = dir.join("history.sqlite");
    let history = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    history
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "shop.example", 443),
            HttpMessage::request(b"GET /a?id=1 HTTP/1.1\r\nHost: shop.example\r\n\r\n".to_vec()),
            None,
        )])
        .await
        .unwrap();
    let findings = FindingsStore::open(&path, FOpts::default()).await.unwrap();
    findings
        .create(FindingDraft::titled("Reflected input"), Vec::new())
        .await
        .unwrap();
    let assets = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    let nmap = r#"<?xml version="1.0"?><nmaprun scanner="nmap" args="nmap" start="1700000000" version="7.94">
<host><status state="up"/><address addr="192.0.2.10" addrtype="ipv4"/>
<ports><port protocol="tcp" portid="443"><state state="open"/><service name="https"/></port></ports></host>
</nmaprun>"#;
    assets
        .import_bytes("scan.xml", nmap.as_bytes().to_vec())
        .await
        .unwrap();
    drop((history, findings, assets));
    path
}

fn raw(path: &Path) -> Connection {
    Connection::open(path).unwrap()
}

/// Everything in the file except the overlay's own two tables and version
/// row: every other table's rows, the schema versions and the file stamps.
fn dump_others(path: &Path) -> Vec<String> {
    let conn = raw(path);
    let mut out = Vec::new();
    for pragma in ["user_version", "application_id"] {
        let v: i64 = conn.pragma_query_value(None, pragma, |r| r.get(0)).unwrap();
        out.push(format!("{pragma}={v}"));
    }
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    for table in tables {
        if table.starts_with("graph_") {
            continue;
        }
        let sql = if table == "subsystem_schema" {
            "SELECT * FROM subsystem_schema WHERE name <> 'graph' ORDER BY name".to_owned()
        } else {
            format!("SELECT * FROM \"{table}\"")
        };
        let mut stmt = conn.prepare(&sql).unwrap();
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).unwrap();
        let mut lines = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            let cells: Vec<String> = (0..columns)
                .map(|i| format!("{:?}", row.get_ref(i).unwrap()))
                .collect();
            lines.push(cells.join("|"));
        }
        lines.sort();
        out.push(format!("{table}: {}", lines.join("\n")));
    }
    out
}

type Rows = Vec<(String, String, i64, String)>;
type Relations = Vec<(String, String, String)>;

/// The overlay's rows, exactly as stored.
fn dump_overlay(path: &Path) -> (Rows, Relations) {
    let conn = raw(path);
    let comps = conn
        .prepare(
            "SELECT entity_key, component, version, value FROM graph_components
             ORDER BY entity_key, component",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let rels = conn
        .prepare("SELECT from_key, kind, to_key FROM graph_relations ORDER BY 1, 2, 3")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    (comps, rels)
}

fn put(path: &Path, key: &str, component: &str, version: i64, value: &str) {
    raw(path)
        .execute(
            "INSERT INTO graph_components (entity_key, component, version, value)
             VALUES (?, ?, ?, ?)",
            rusqlite::params![key, component, version, value],
        )
        .unwrap();
}

// ---- the store ----------------------------------------------------------------

#[tokio::test]
async fn an_old_file_gains_the_tables_and_nothing_else_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = old_project(dir.path()).await;
    let before = dump_others(&path);
    {
        let conn = raw(&path);
        let graph: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'graph_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(graph, 0, "the fixture has no graph tables");
        let row: i64 = conn
            .query_row(
                "SELECT count(*) FROM subsystem_schema WHERE name = 'graph'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(row, 0);
    }

    let store = GraphOverlayStore::open(&path, BUSY).await.unwrap();
    let loaded = store.load(Limits::default()).await.unwrap();
    assert_eq!(loaded, Loaded::default());
    assert_eq!(store.writes(), 0);
    drop(store);

    let conn = raw(&path);
    let version: i64 = conn
        .query_row(
            "SELECT version FROM subsystem_schema WHERE name = 'graph'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    for table in ["graph_components", "graph_relations"] {
        let sql: String = conn
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert!(sql.contains("WITHOUT ROWID"), "{sql}");
    }
    drop(conn);
    assert_eq!(
        dump_others(&path),
        before,
        "no other table or version moved"
    );

    // Opening again is a no-op, and the other stores still open the file.
    let again = GraphOverlayStore::open(&path, BUSY).await.unwrap();
    drop(again);
    assert_eq!(dump_others(&path), before);
    HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    FindingsStore::open(&path, FOpts::default()).await.unwrap();
    AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
}

/// Design 9, last paragraph: what the other stores (unchanged by EG3, so
/// this is also what the previous build does) make of a file that has the
/// overlay's tables and an unknown `subsystem_schema` row: they ignore both.
#[tokio::test]
async fn the_other_stores_ignore_the_graph_tables_and_an_unknown_subsystem_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = old_project(dir.path()).await;
    let store = GraphOverlayStore::open(&path, BUSY).await.unwrap();
    store
        .put_component("host:ip:192.0.2.10", "tags", 1, r#"{"tags":["a"]}"#)
        .await
        .unwrap();
    drop(store);
    raw(&path)
        .execute_batch(
            "UPDATE subsystem_schema SET version = 99 WHERE name = 'graph';
             INSERT INTO subsystem_schema (name, version) VALUES ('from_the_future', 7);
             CREATE TABLE future_table (x);",
        )
        .unwrap();
    let before = dump_overlay(&path);

    let history = HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
    assert_eq!(history.len().await.unwrap(), 1);
    let findings = FindingsStore::open(&path, FOpts::default()).await.unwrap();
    findings
        .create(FindingDraft::titled("Still writable"), Vec::new())
        .await
        .unwrap();
    let assets = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    assert_eq!(assets.hosts().await.unwrap().len(), 1);
    drop((history, findings, assets));

    assert_eq!(dump_overlay(&path), before, "left exactly as they were");
    let conn = raw(&path);
    let rows: Vec<(String, i64)> = conn
        .prepare("SELECT name, version FROM subsystem_schema ORDER BY name")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(rows.contains(&("graph".to_owned(), 99)));
    assert!(rows.contains(&("from_the_future".to_owned(), 7)));
}

#[tokio::test]
async fn a_newer_overlay_is_refused_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = old_project(dir.path()).await;
    drop(GraphOverlayStore::open(&path, BUSY).await.unwrap());
    put(
        &path,
        "host:ip:192.0.2.10",
        "tags",
        1,
        r#"{"tags":["keep"]}"#,
    );
    raw(&path)
        .execute_batch(
            "UPDATE subsystem_schema SET version = 2 WHERE name = 'graph';
             ALTER TABLE graph_components ADD COLUMN later TEXT;",
        )
        .unwrap();
    let others = dump_others(&path);
    let schema: Vec<String> = raw(&path)
        .prepare("SELECT sql FROM sqlite_schema WHERE name LIKE 'graph_%' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();

    let err = GraphOverlayStore::open(&path, BUSY).await.unwrap_err();
    assert!(
        matches!(
            err,
            OverlayError::SchemaTooNew {
                found: 2,
                supported: 1
            }
        ),
        "{err}"
    );
    assert!(err.to_string().contains("newer"), "{err}");

    assert_eq!(dump_others(&path), others);
    let conn = raw(&path);
    let version: i64 = conn
        .query_row(
            "SELECT version FROM subsystem_schema WHERE name = 'graph'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(version, 2, "never downgraded");
    let after: Vec<String> = conn
        .prepare("SELECT sql FROM sqlite_schema WHERE name LIKE 'graph_%' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(after, schema);
    let rows: i64 = conn
        .query_row("SELECT count(*) FROM graph_components", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    // The rest of the project still opens.
    HistoryStore::open(&path, StoreOptions::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_foreign_or_missing_file_is_refused_without_being_created() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope.sqlite");
    let err = GraphOverlayStore::open(&missing, BUSY).await.unwrap_err();
    assert!(matches!(err, OverlayError::Io { .. }), "{err}");
    assert!(!missing.exists(), "the overlay never creates the database");

    let foreign = dir.path().join("other.sqlite");
    raw(&foreign)
        .execute_batch("CREATE TABLE t (x); PRAGMA application_id = 1234;")
        .unwrap();
    let err = GraphOverlayStore::open(&foreign, BUSY).await.unwrap_err();
    assert!(matches!(err, OverlayError::Foreign { .. }), "{err}");
    let tables: i64 = raw(&foreign)
        .query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tables, 1);

    let garbage = dir.path().join("garbage.sqlite");
    std::fs::write(&garbage, vec![0x41; 8192]).unwrap();
    assert!(GraphOverlayStore::open(&garbage, BUSY).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn the_database_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = old_project(dir.path()).await;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    drop(GraphOverlayStore::open(&path, BUSY).await.unwrap());
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
}

#[tokio::test]
async fn row_writes_and_one_transaction_per_batch() {
    let store = GraphOverlayStore::open_in_memory().await.unwrap();
    store
        .put_component("host:ip:10.0.0.1", "tags", 1, r#"{"tags":["a"]}"#)
        .await
        .unwrap();
    store
        .put_component("host:ip:10.0.0.1", "tags", 1, r#"{"tags":["b"]}"#)
        .await
        .unwrap();
    assert!(store
        .put_relation(
            "host:ip:10.0.0.1",
            "plugin:plugin.x.link",
            "host:ip:10.0.0.2"
        )
        .await
        .unwrap());
    assert!(!store
        .put_relation(
            "host:ip:10.0.0.1",
            "plugin:plugin.x.link",
            "host:ip:10.0.0.2"
        )
        .await
        .unwrap());
    let loaded = store.load(Limits::default()).await.unwrap();
    assert_eq!(loaded.components.len(), 1);
    assert_eq!(
        loaded.components[0].value.as_deref(),
        Some(r#"{"tags":["b"]}"#)
    );
    assert_eq!(loaded.relations.len(), 1);

    let transactions = store.transactions();
    let changed = store
        .apply(vec![
            WriteOp::PutComponent {
                key: "host:ip:10.0.0.2".into(),
                component: "note".into(),
                version: 1,
                value: r#"{"text":"n"}"#.into(),
            },
            WriteOp::DeleteComponent {
                key: "host:ip:10.0.0.1".into(),
                component: "tags".into(),
            },
            WriteOp::DeleteRelation {
                from: "host:ip:10.0.0.1".into(),
                kind: "plugin:plugin.x.link".into(),
                to: "host:ip:10.0.0.2".into(),
            },
        ])
        .await
        .unwrap();
    assert_eq!(changed, 3);
    assert_eq!(store.transactions(), transactions + 1);
    assert!(!store
        .delete_component("host:ip:10.0.0.1", "tags")
        .await
        .unwrap());
    assert!(!store
        .delete_relation(
            "host:ip:10.0.0.1",
            "plugin:plugin.x.link",
            "host:ip:10.0.0.2"
        )
        .await
        .unwrap());
    let loaded = store.load(Limits::default()).await.unwrap();
    assert_eq!(loaded.components.len(), 1);
    assert!(loaded.relations.is_empty());
    assert_eq!(store.apply(Vec::new()).await.unwrap(), 0);
}

#[tokio::test]
async fn hostile_rows_are_bounded_and_never_fail_a_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = old_project(dir.path()).await;
    let store = GraphOverlayStore::open(&path, BUSY).await.unwrap();
    {
        let conn = raw(&path);
        let big = "x".repeat(300 * 1024);
        conn.execute(
            "INSERT INTO graph_components VALUES ('host:ip:10.0.0.1', 'tags', 1, ?)",
            [&big],
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO graph_components VALUES ('host:ip:10.0.0.2', 'tags', 1, '{not json');
             INSERT INTO graph_components VALUES ('host:ip:10.0.0.3', 'tags', 'soon', '{}');
             INSERT INTO graph_components VALUES ('host:ip:10.0.0.4', 'tags', 1, x'00ff00');
             INSERT INTO graph_components VALUES ('not a key', 'tags', 1, '{\"tags\":[]}');
             INSERT INTO graph_components VALUES (x'fffe', 'tags', 1, '{}');
             INSERT INTO graph_components VALUES ('host:ip:10.0.0.5', x'fffe', 1, '{}');
             INSERT INTO graph_components VALUES (CAST(x'ff' AS TEXT), 'tags', 1, '{}');
             INSERT INTO graph_relations VALUES (x'00', 'plugin:plugin.x.l', 'host:ip:10.0.0.1');
             INSERT INTO graph_relations VALUES ('nope', 'plugin:plugin.x.l', 'host:ip:10.0.0.1');
             INSERT INTO graph_relations VALUES ('host:ip:10.0.0.1', 'contains', 'host:ip:10.0.0.2');",
        )
        .unwrap();
        let long = format!("host:name:{}", "a".repeat(20_000));
        conn.execute(
            "INSERT INTO graph_components VALUES (?, 'tags', 1, '{}')",
            [&long],
        )
        .unwrap();
    }
    let before = dump_others(&path);
    let loaded = store.load(Limits::default()).await.unwrap();
    // Readable keys: .1 (oversized: no text), .2, .3, .4 (blob value: no
    // text) and the invalid key text. The blob keys, the non-UTF-8 key, the
    // blob name and the over-long key are left out.
    let keys: Vec<&str> = loaded.components.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "host:ip:10.0.0.1",
            "host:ip:10.0.0.2",
            "host:ip:10.0.0.3",
            "host:ip:10.0.0.4",
            "not a key"
        ]
    );
    assert_eq!(loaded.components[0].value, None, "oversized: not read");
    assert_eq!(loaded.components[2].version, i64::MAX);
    assert_eq!(loaded.components[3].value, None);
    assert_eq!(loaded.relations.len(), 2);
    assert_eq!(loaded.skipped, 5);
    assert!(!loaded.truncated);

    // The tracker takes all of it in without attaching or writing a thing.
    let mut world = World::new();
    let mut tracker = Tracker::new(PersistRegistry::builtin());
    assert!(tracker.install(&world, loaded).is_none());
    let stats = tracker.stats();
    assert_eq!(stats.frozen, 4, "{stats:?}");
    assert_eq!(stats.invalid, 2, "{stats:?}");
    assert_eq!(stats.unknown, 1, "{stats:?}");
    let mut c = Commands::new();
    for n in 1..=5 {
        let h = c.host(HostKey::parse(&format!("10.0.0.{n}")).unwrap());
        c.set(h, tags(&["new"]));
    }
    let log = world.apply(c);
    let attach = tracker.observe(&world, &log);
    assert!(attach.is_none(), "frozen rows attach without commands");
    let ops = tracker.finish(&world, None);
    // Only the host with no stored row is written; the four frozen rows
    // block the write that would replace them.
    assert_eq!(
        ops,
        vec![WriteOp::PutComponent {
            key: "host:ip:10.0.0.5".into(),
            component: "tags".into(),
            version: 1,
            value: r#"{"tags":["new"]}"#.into(),
        }]
    );
    assert_eq!(tracker.stats().suppressed, 4);
    assert_eq!(dump_others(&path), before);
}

#[tokio::test]
async fn a_hundred_thousand_rows_load_within_the_caps() {
    let dir = tempfile::tempdir().unwrap();
    let path = old_project(dir.path()).await;
    let store = GraphOverlayStore::open(&path, BUSY).await.unwrap();
    {
        let mut conn = raw(&path);
        let tx = conn.transaction().unwrap();
        {
            let mut stmt = tx
                .prepare("INSERT INTO graph_components VALUES (?, 'tags', 1, ?)")
                .unwrap();
            for i in 0..100_050u32 {
                let key = format!("host:ip:10.{}.{}.{}", i >> 16, (i >> 8) & 255, i & 255);
                stmt.execute([key.as_str(), r#"{"tags":["t"]}"#]).unwrap();
            }
            let mut stmt = tx
                .prepare(
                    "INSERT INTO graph_relations VALUES (?, 'plugin:plugin.x.l', 'host:ip:10.0.0.1')",
                )
                .unwrap();
            for i in 2..2_000u32 {
                let key = format!("host:ip:10.0.{}.{}", (i >> 8) & 255, i & 255);
                stmt.execute([key.as_str()]).unwrap();
            }
        }
        tx.commit().unwrap();
    }
    let started = std::time::Instant::now();
    let loaded = store.load(Limits::default()).await.unwrap();
    assert_eq!(loaded.components.len(), Limits::default().rows);
    assert!(loaded.truncated, "the file holds more than one load reads");
    assert_eq!(store.writes(), 0);

    let world = World::new();
    let mut tracker = Tracker::new(PersistRegistry::builtin());
    assert!(tracker.install(&world, loaded).is_none());
    let stats = tracker.stats();
    assert_eq!(stats.components, 100_000);
    assert_eq!(stats.pending, 100_000 + 1_998);
    assert!(started.elapsed() < Duration::from_secs(30));

    // Tighter caps: rows, then bytes.
    let few = store
        .load(Limits {
            rows: 10,
            relations: 3,
            ..Limits::default()
        })
        .await
        .unwrap();
    assert_eq!((few.components.len(), few.relations.len()), (10, 3));
    assert!(few.truncated);
    let small = store
        .load(Limits {
            total_bytes: 1_000,
            ..Limits::default()
        })
        .await
        .unwrap();
    assert!(small.truncated);
    assert!(small.components.len() < 40);
}

// ---- the tracker ---------------------------------------------------------------

fn tags(list: &[&str]) -> Tags {
    Tags {
        tags: list
            .iter()
            .map(|t| (*t).to_owned())
            .collect::<BTreeSet<_>>(),
    }
}

fn hk(text: &str) -> HostKey {
    HostKey::parse(text).unwrap()
}

fn name(text: &str) -> CompName {
    CompName::new(text).unwrap()
}

fn link() -> RelKind {
    RelKind::Plugin(RelName::new("plugin.demo.link").unwrap())
}

/// A world, its tracker and the store, driven the way the world task does.
struct Rig {
    world: World,
    tracker: Tracker,
    store: GraphOverlayStore,
    path: PathBuf,
    _dir: tempfile::TempDir,
}

impl Rig {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = old_project(dir.path()).await;
        let store = GraphOverlayStore::open(&path, BUSY).await.unwrap();
        let mut rig = Self {
            world: World::new(),
            tracker: Tracker::new(PersistRegistry::builtin()),
            store,
            path,
            _dir: dir,
        };
        rig.load().await;
        rig
    }

    /// Reads the file into a new tracker over the current world.
    async fn load(&mut self) {
        let loaded = self.store.load(Limits::default()).await.unwrap();
        self.tracker = Tracker::new(PersistRegistry::builtin());
        let attach = self.tracker.install(&self.world, loaded);
        let log = attach.map(|c| self.world.apply(c));
        let ops = self.tracker.finish(&self.world, log.as_ref());
        self.store.apply(ops).await.unwrap();
    }

    /// Closes and opens the project: a new connection, world and tracker.
    async fn reopen(&mut self) {
        self.store = GraphOverlayStore::open(&self.path, BUSY).await.unwrap();
        self.world = World::new();
        self.load().await;
    }

    /// Throws the world away, as a rebuild does.
    fn rebuild(&mut self) {
        self.world = World::new();
        self.tracker.reset();
    }

    async fn run(&mut self, f: impl FnOnce(&mut Commands)) -> ChangeLog {
        let mut c = Commands::new();
        f(&mut c);
        let log = self.world.apply(c);
        assert!(log.rejected().is_empty(), "{:?}", log.rejected());
        if self.tracker.wants(&log) {
            let attach = self.tracker.observe(&self.world, &log);
            let alog = attach.map(|c| self.world.apply(c));
            let ops = self.tracker.finish(&self.world, alog.as_ref());
            self.store.apply(ops).await.unwrap();
        }
        log
    }

    async fn host(&mut self, text: &str) -> EntityId {
        let mut c = Commands::new();
        let h = c.host(hk(text));
        let log = self.world.apply(c);
        let id = log.entity(h).unwrap();
        if self.tracker.wants(&log) {
            let attach = self.tracker.observe(&self.world, &log);
            let alog = attach.map(|c| self.world.apply(c));
            let ops = self.tracker.finish(&self.world, alog.as_ref());
            self.store.apply(ops).await.unwrap();
        }
        id
    }

    fn id(&self, host: &str) -> EntityId {
        self.world
            .lookup(&EntityKey::Host(hk(host)))
            .unwrap_or_else(|| panic!("no host {host}"))
    }

    fn rows(&self) -> Vec<(String, String, i64, String)> {
        dump_overlay(&self.path).0
    }

    fn relations(&self) -> Vec<(String, String, String)> {
        dump_overlay(&self.path).1
    }
}

fn row(key: &str, component: &str, value: &str) -> (String, String, i64, String) {
    (key.to_owned(), component.to_owned(), 1, value.to_owned())
}

#[tokio::test]
async fn tags_notes_dynamic_values_and_plugin_relations_round_trip() {
    let mut rig = Rig::new().await;
    let a = rig.host("10.0.0.5").await;
    let b = rig.host("shop.example").await;
    let risk = name("plugin.demo.risk");
    rig.run(|c| {
        c.set(a, tags(&["prod", "idor"]));
        c.set(a, Note::new("check the admin panel"));
        c.set_dyn(a, risk.clone(), json!({ "score": 7, "why": ["x"] }));
        c.set(b, tags(&["shop"]));
        c.relate(a, link(), b);
        // Derived data is never saved.
        c.set(a, crate::graph::world::components::Seen::once(5));
        c.relate(a, RelKind::Reflects, b);
    })
    .await;
    assert_eq!(
        rig.rows(),
        vec![
            row(
                "host:ip:10.0.0.5",
                "note",
                r#"{"text":"check the admin panel"}"#
            ),
            row(
                "host:ip:10.0.0.5",
                "plugin.demo.risk",
                r#"{"score":7,"why":["x"]}"#
            ),
            row("host:ip:10.0.0.5", "tags", r#"{"tags":["idor","prod"]}"#),
            row("host:name:shop.example", "tags", r#"{"tags":["shop"]}"#),
        ]
    );
    assert_eq!(
        rig.relations(),
        vec![(
            "host:ip:10.0.0.5".to_owned(),
            "plugin:plugin.demo.link".to_owned(),
            "host:name:shop.example".to_owned()
        )]
    );

    // Reopen: the world is empty, so every row waits …
    rig.reopen().await;
    let writes = rig.store.writes();
    assert_eq!(rig.tracker.stats().pending, 5);
    // … and attaches when its entity appears, one end at a time.
    let a = rig.host("10.0.0.5").await;
    assert_eq!(rig.world.get::<Tags>(a), Some(&tags(&["prod", "idor"])));
    assert_eq!(
        rig.world.get::<Note>(a).map(|n| n.text.as_str()),
        Some("check the admin panel")
    );
    assert_eq!(
        rig.world.get_dyn(a, "plugin.demo.risk"),
        Some(&json!({ "score": 7, "why": ["x"] }))
    );
    assert!(rig.world.neighbors(a, &link(), Dir::Out).is_empty());
    let b = rig.host("shop.example").await;
    assert_eq!(rig.world.get::<Tags>(b), Some(&tags(&["shop"])));
    assert_eq!(rig.world.neighbors(a, &link(), Dir::Out), &[b]);
    assert_eq!(rig.tracker.stats().pending, 0);
    assert_eq!(rig.store.writes(), writes, "loading wrote nothing");

    // A change after the load is a row write again (a `set` replaces).
    rig.run(|c| c.set(b, tags(&["checkout"]))).await;
    assert!(rig.rows().contains(&row(
        "host:name:shop.example",
        "tags",
        r#"{"tags":["checkout"]}"#
    )));
    assert_eq!(rig.store.writes(), writes + 1);
}

#[tokio::test]
async fn rows_attach_to_an_existing_world_through_an_alias_and_to_children() {
    let mut rig = Rig::new().await;
    // Stored under the name; the entity's primary key is the address.
    put(
        &rig.path,
        "host:name:shop.example",
        "tags",
        1,
        r#"{"tags":["byname"]}"#,
    );
    put(
        &rig.path,
        "endpoint:name:shop.example/tcp/443/GET /admin",
        "note",
        1,
        r#"{"text":"via alias"}"#,
    );
    put(
        &rig.path,
        "port:ip:10.0.0.5/tcp/443",
        "plugin.demo.banner",
        1,
        r#""nginx""#,
    );
    let before = rig.rows();

    rig.run(|c| {
        let h = c.host(hk("10.0.0.5"));
        c.add_alias(h, EntityKey::Host(hk("shop.example")));
        let p = c.port(h, Proto::Tcp, 443.try_into().unwrap());
        c.endpoint(
            p,
            Method::new(b"GET"),
            EndpointPath::new(b"/admin").unwrap(),
        );
    })
    .await;
    // The world existed before the file was read.
    rig.load().await;
    let h = rig.id("10.0.0.5");
    assert_eq!(rig.world.get::<Tags>(h), Some(&tags(&["byname"])));
    let ep = rig
        .world
        .lookup_durable(&"endpoint:ip:10.0.0.5/tcp/443/GET /admin".parse().unwrap())
        .unwrap();
    assert_eq!(
        rig.world.get::<Note>(ep).map(|n| n.text.as_str()),
        Some("via alias")
    );
    let port = rig
        .world
        .lookup_durable(&"port:ip:10.0.0.5/tcp/443".parse().unwrap())
        .unwrap();
    assert_eq!(
        rig.world.get_dyn(port, "plugin.demo.banner"),
        Some(&json!("nginx"))
    );
    assert_eq!(rig.rows(), before, "attaching wrote nothing");
    assert_eq!(rig.store.writes(), 0);

    // The alias appearing later attaches too (no entity is added by it).
    rig.reopen().await;
    let h = rig.host("10.0.0.5").await;
    assert_eq!(rig.world.get::<Tags>(h), None);
    rig.run(|c| c.add_alias(h, EntityKey::Host(hk("shop.example"))))
        .await;
    assert_eq!(rig.world.get::<Tags>(h), Some(&tags(&["byname"])));
    assert_eq!(rig.rows(), before);

    // The next write of that component moves the row to the primary key,
    // in the same transaction.
    let transactions = rig.store.transactions();
    rig.run(|c| c.set(h, tags(&["more"]))).await;
    assert_eq!(rig.store.transactions(), transactions + 1);
    let rows = rig.rows();
    assert!(rows.contains(&row("host:ip:10.0.0.5", "tags", r#"{"tags":["more"]}"#)));
    assert!(!rows.iter().any(|r| r.0 == "host:name:shop.example"));
}

#[tokio::test]
async fn a_despawn_keeps_the_rows_and_an_explicit_remove_deletes_them() {
    let mut rig = Rig::new().await;
    let a = rig.host("10.0.0.5").await;
    let b = rig.host("10.0.0.6").await;
    let risk = name("plugin.demo.risk");
    rig.run(|c| {
        c.set(a, tags(&["keep"]));
        c.set(a, Note::new("n"));
        c.set_dyn(a, risk.clone(), json!(1));
        c.relate(a, link(), b);
        c.set(b, tags(&["other"]));
    })
    .await;
    let stored = (rig.rows(), rig.relations());
    let writes = rig.store.writes();

    // A sync removes the entity: nothing is deleted, the rows wait.
    rig.run(|c| c.despawn(a)).await;
    assert_eq!((rig.rows(), rig.relations()), stored);
    assert_eq!(rig.store.writes(), writes);
    assert_eq!(rig.tracker.stats().pending, 4);

    // It comes back (a later scan): so does its data.
    let a = rig.host("10.0.0.5").await;
    assert_eq!(rig.world.get::<Tags>(a), Some(&tags(&["keep"])));
    assert_eq!(rig.world.get_dyn(a, "plugin.demo.risk"), Some(&json!(1)));
    assert_eq!(rig.world.neighbors(a, &link(), Dir::Out), &[b]);
    assert_eq!(rig.store.writes(), writes);

    // A rebuild throws every entity away: same thing.
    rig.rebuild();
    assert_eq!(rig.tracker.stats().pending, 5);
    let a = rig.host("10.0.0.5").await;
    let b = rig.host("10.0.0.6").await;
    assert_eq!(rig.world.get::<Note>(a).map(|n| n.text.as_str()), Some("n"));
    assert_eq!(rig.world.neighbors(b, &link(), Dir::In), &[a]);
    assert_eq!((rig.rows(), rig.relations()), stored);
    assert_eq!(rig.store.writes(), writes);

    // Only an explicit remove deletes: that row and no other.
    rig.run(|c| {
        c.remove::<Tags>(a);
        c.remove_dyn(a, risk.clone());
        c.unrelate(a, link(), b);
    })
    .await;
    assert_eq!(
        rig.rows(),
        vec![
            row("host:ip:10.0.0.5", "note", r#"{"text":"n"}"#),
            row("host:ip:10.0.0.6", "tags", r#"{"tags":["other"]}"#),
        ]
    );
    assert!(rig.relations().is_empty());
    rig.reopen().await;
    let a = rig.host("10.0.0.5").await;
    assert_eq!(rig.world.get::<Tags>(a), None);
    assert_eq!(rig.world.get_dyn(a, "plugin.demo.risk"), None);
}

#[tokio::test]
async fn a_merge_rekeys_typed_rows_in_one_transaction() {
    let mut rig = Rig::new().await;
    let a = rig.host("10.0.0.5").await;
    let b = rig.host("shop.example").await;
    let other = rig.host("10.0.0.9").await;
    rig.run(|c| {
        // Both have tags; only the name-keyed host has a note.
        c.set(a, tags(&["addr"]));
        c.set(b, tags(&["name"]));
        c.set(b, Note::new("from the name"));
        c.relate(b, link(), other);
        c.relate(other, link(), b);
    })
    .await;
    let transactions = rig.store.transactions();

    // A scan validates the name for the address: the two hosts are one.
    rig.run(|c| c.merge(b, a)).await;
    assert_eq!(
        rig.store.transactions(),
        transactions + 1,
        "one transaction"
    );
    assert_eq!(
        rig.rows(),
        vec![
            row("host:ip:10.0.0.5", "note", r#"{"text":"from the name"}"#),
            row("host:ip:10.0.0.5", "tags", r#"{"tags":["addr","name"]}"#),
        ]
    );
    assert_eq!(
        rig.relations(),
        vec![
            (
                "host:ip:10.0.0.5".to_owned(),
                "plugin:plugin.demo.link".to_owned(),
                "host:ip:10.0.0.9".to_owned()
            ),
            (
                "host:ip:10.0.0.9".to_owned(),
                "plugin:plugin.demo.link".to_owned(),
                "host:ip:10.0.0.5".to_owned()
            ),
        ]
    );

    rig.reopen().await;
    let a = rig.host("10.0.0.5").await;
    let other = rig.host("10.0.0.9").await;
    assert_eq!(rig.world.get::<Tags>(a), Some(&tags(&["addr", "name"])));
    assert_eq!(
        rig.world.get::<Note>(a).map(|n| n.text.as_str()),
        Some("from the name")
    );
    assert_eq!(rig.world.neighbors(a, &link(), Dir::Out), &[other]);
}

#[tokio::test]
async fn a_merge_of_dynamic_values_keeps_the_survivors_and_shadows_the_other() {
    let mut rig = Rig::new().await;
    let a = rig.host("10.0.0.5").await;
    let b = rig.host("shop.example").await;
    let both = name("plugin.demo.both");
    let only = name("plugin.demo.only");
    rig.run(|c| {
        c.set_dyn(a, both.clone(), json!("survivor"));
        c.set_dyn(b, both.clone(), json!("merged away"));
        c.set_dyn(b, only.clone(), json!({ "moved": true }));
    })
    .await;
    rig.run(|c| c.merge(b, a)).await;
    assert_eq!(
        rig.world.get_dyn(a, "plugin.demo.both"),
        Some(&json!("survivor"))
    );
    assert_eq!(
        rig.world.get_dyn(a, "plugin.demo.only"),
        Some(&json!({ "moved": true }))
    );
    // Both had it: the survivor's row stays under its primary key, the
    // other row is kept where it was. Only one had it: re-keyed.
    assert_eq!(
        rig.rows(),
        vec![
            row("host:ip:10.0.0.5", "plugin.demo.both", r#""survivor""#),
            row("host:ip:10.0.0.5", "plugin.demo.only", r#"{"moved":true}"#),
            row(
                "host:name:shop.example",
                "plugin.demo.both",
                r#""merged away""#
            ),
        ]
    );
    let stored = rig.rows();

    // On a load the row under the primary key wins, whatever order the
    // keys appear in; the shadow is not read and not rewritten.
    rig.reopen().await;
    let a = rig.host("10.0.0.5").await;
    rig.run(|c| c.add_alias(a, EntityKey::Host(hk("shop.example"))))
        .await;
    assert_eq!(
        rig.world.get_dyn(a, "plugin.demo.both"),
        Some(&json!("survivor"))
    );
    rig.reopen().await;
    let a = rig.host("shop.example").await;
    assert_eq!(
        rig.world.get_dyn(a, "plugin.demo.both"),
        Some(&json!("merged away")),
        "until the address is known the name-keyed host shows its own row"
    );
    let ip = rig.host("10.0.0.5").await;
    rig.run(|c| c.merge(a, ip)).await;
    assert_eq!(
        rig.world.get_dyn(ip, "plugin.demo.both"),
        Some(&json!("survivor"))
    );
    assert_eq!(rig.rows(), stored);

    // A change to the survivor's value never touches the shadow …
    rig.run(|c| c.set_dyn(ip, both.clone(), json!("edited")))
        .await;
    assert!(rig.rows().contains(&row(
        "host:name:shop.example",
        "plugin.demo.both",
        r#""merged away""#
    )));
    // … and an explicit remove deletes both, or the shadow would come back.
    rig.run(|c| c.remove_dyn(ip, both.clone())).await;
    assert_eq!(
        rig.rows(),
        vec![row(
            "host:ip:10.0.0.5",
            "plugin.demo.only",
            r#"{"moved":true}"#
        )]
    );
}

#[tokio::test]
async fn two_stored_rows_of_one_entity_are_combined() {
    let mut rig = Rig::new().await;
    put(
        &rig.path,
        "host:ip:10.0.0.5",
        "tags",
        1,
        r#"{"tags":["a"]}"#,
    );
    put(
        &rig.path,
        "host:name:shop.example",
        "tags",
        1,
        r#"{"tags":["b"]}"#,
    );
    put(
        &rig.path,
        "host:ip:10.0.0.5",
        "note",
        1,
        r#"{"text":"one"}"#,
    );
    put(
        &rig.path,
        "host:name:shop.example",
        "note",
        1,
        r#"{"text":"two"}"#,
    );
    rig.reopen().await;
    rig.run(|c| {
        let h = c.host(hk("10.0.0.5"));
        c.add_alias(h, EntityKey::Host(hk("shop.example")));
    })
    .await;
    let h = rig.id("10.0.0.5");
    assert_eq!(rig.world.get::<Tags>(h), Some(&tags(&["a", "b"])));
    let note = rig.world.get::<Note>(h).unwrap().text.clone();
    assert!(note.contains("one") && note.contains("two"), "{note}");
    // The combination is a new value: written once, under the primary key.
    let rows = rig.rows();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.contains(&row("host:ip:10.0.0.5", "tags", r#"{"tags":["a","b"]}"#)));
    // And the next load has nothing left to combine or write.
    let stored = rig.rows();
    rig.reopen().await;
    let writes = rig.store.writes();
    rig.run(|c| {
        let h = c.host(hk("10.0.0.5"));
        c.add_alias(h, EntityKey::Host(hk("shop.example")));
    })
    .await;
    assert_eq!(rig.store.writes(), writes);
    assert_eq!(rig.rows(), stored);
}

#[tokio::test]
async fn unknown_and_newer_rows_survive_everything_byte_for_byte() {
    let mut rig = Rig::new().await;
    // No loaded code claims this name; this plugin name is not a valid
    // component name; this known type is from a newer build.
    put(
        &rig.path,
        "host:ip:10.0.0.5",
        "acme_risk",
        3,
        r#"{"anything": [1, 2,3]}"#,
    );
    put(
        &rig.path,
        "host:ip:10.0.0.5",
        "host",
        1,
        r#"{"shadow":"of a built-in"}"#,
    );
    put(
        &rig.path,
        "host:ip:10.0.0.5",
        "plugin.x.y",
        1,
        r#"{ "spaced":   true }"#,
    );
    put(
        &rig.path,
        "host:ip:10.0.0.5",
        "tags",
        99,
        r#"{"labels":{"v2":["x"]}}"#,
    );
    put(&rig.path, "host:ip:10.0.0.5", "plugin.Bad Name", 1, "1");
    put(
        &rig.path,
        "host:ip:10.0.0.6",
        "plugin.x.z",
        7,
        r#"{"too":"new"}"#,
    );
    raw(&rig.path)
        .execute_batch(
            "INSERT INTO graph_relations VALUES
               ('host:ip:10.0.0.5', 'later_kind', 'host:ip:10.0.0.6'),
               ('host:ip:10.0.0.5', 'contains', 'host:ip:10.0.0.6');",
        )
        .unwrap();
    let fixed = (rig.rows(), rig.relations());
    let untouched = |rig: &Rig| {
        let (rows, rels) = (rig.rows(), rig.relations());
        for row in &fixed.0 {
            assert!(rows.contains(row), "missing or changed: {row:?}\n{rows:?}");
        }
        for rel in &fixed.1 {
            assert!(rels.contains(rel), "missing: {rel:?}");
        }
    };

    rig.reopen().await;
    let a = rig.host("10.0.0.5").await;
    let b = rig.host("10.0.0.6").await;
    // The dynamic row is read (it is a plugin value); the rest are not.
    assert_eq!(
        rig.world.get_dyn(a, "plugin.x.y"),
        Some(&json!({ "spaced": true }))
    );
    assert_eq!(rig.world.get::<Tags>(a), None);
    assert_eq!(rig.world.get_dyn(b, "plugin.x.z"), None);
    untouched(&rig);

    // Set and remove other components on the same entity and on others.
    let other = name("plugin.x.other");
    rig.run(|c| {
        c.set(a, Note::new("mine"));
        c.set_dyn(a, other.clone(), json!([1]));
        c.set(b, tags(&["b"]));
        c.relate(a, link(), b);
    })
    .await;
    untouched(&rig);
    rig.run(|c| {
        c.remove::<Note>(a);
        c.remove_dyn(a, other.clone());
        c.remove::<Tags>(b);
        c.unrelate(a, link(), b);
    })
    .await;
    assert_eq!((rig.rows(), rig.relations()), fixed);

    // A write that would replace the newer `tags` row is not made; a
    // remove does not delete it either.
    rig.run(|c| c.set(a, tags(&["mine"]))).await;
    rig.run(|c| c.set_dyn(b, name("plugin.x.z"), json!("mine")))
        .await;
    assert_eq!((rig.rows(), rig.relations()), fixed);
    assert_eq!(rig.tracker.stats().suppressed, 2);
    rig.run(|c| {
        c.remove::<Tags>(a);
        c.remove_dyn(b, name("plugin.x.z"));
    })
    .await;
    assert_eq!((rig.rows(), rig.relations()), fixed);

    // A rebuild, a despawn, a merge and a reopen.
    rig.rebuild();
    let a = rig.host("10.0.0.5").await;
    let b = rig.host("10.0.0.6").await;
    rig.run(|c| c.despawn(b)).await;
    let n = rig.host("shop.example").await;
    rig.run(|c| c.merge(a, n)).await;
    rig.reopen().await;
    rig.host("10.0.0.5").await;
    assert_eq!((rig.rows(), rig.relations()), fixed);
}

#[tokio::test]
async fn pending_rows_are_bounded_and_stay_on_disk() {
    let mut rig = Rig::new().await;
    let a = rig.host("10.0.0.5").await;
    rig.run(|c| c.set(a, tags(&["t"]))).await;
    let stored = rig.rows();
    // Fill the pending set to its bound with rows of other hosts.
    let loaded = Loaded {
        components: (0..PENDING_MAX as u32)
            .map(|i| StoredComponent {
                key: format!("host:ip:11.{}.{}.{}", i >> 16, (i >> 8) & 255, i & 255),
                component: "tags".into(),
                version: 1,
                value: Some(r#"{"tags":[]}"#.into()),
            })
            .collect(),
        ..Loaded::default()
    };
    assert!(rig.tracker.install(&rig.world, loaded).is_none());
    assert_eq!(rig.tracker.stats().pending, PENDING_MAX as u64);
    // At the bound a row that should wait is dropped from memory only.
    rig.run(|c| c.despawn(a)).await;
    let stats = rig.tracker.stats();
    assert_eq!(stats.pending, PENDING_MAX as u64);
    assert_eq!(stats.pending_dropped, 1);
    assert_eq!(rig.rows(), stored, "still on disk");
    rig.reopen().await;
    let a = rig.host("10.0.0.5").await;
    assert_eq!(rig.world.get::<Tags>(a), Some(&tags(&["t"])));
}

#[tokio::test]
async fn a_batch_that_touches_nothing_saved_is_not_looked_at() {
    let mut rig = Rig::new().await;
    let mut c = Commands::new();
    let h = c.host(hk("10.0.0.5"));
    c.set(h, crate::graph::world::components::Seen::once(1));
    let log = rig.world.apply(c);
    assert!(!rig.tracker.wants(&log), "nothing pending, nothing saved");
    let h = log.entity(h).unwrap();
    let mut c = Commands::new();
    c.set(h, tags(&["x"]));
    let log = rig.world.apply(c);
    assert!(rig.tracker.wants(&log));
}

/// QA-EG5b-1/2 (5.14): a stored row of a known component at the current
/// version with valid JSON that is only over the caps (300 tags, a 20 KiB
/// note) is read cut to the caps, as a save cuts it, and the next write
/// saves the cut value; frozen rows (newer, unreadable) are named in
/// `kept()` with why, and they stay byte for byte.
#[tokio::test]
async fn an_over_cap_row_is_read_cut_and_saved_cut_and_kept_rows_say_why() {
    use crate::graph::world::components::{MAX_NOTE_BYTES, MAX_TAGS};
    use crate::graph::KeptWhy;
    let mut rig = Rig::new().await;
    let many: Vec<String> = (0..300).map(|i| format!("t{i:03}")).collect();
    let value = serde_json::to_string(&json!({ "tags": many })).unwrap();
    put(&rig.path, "host:ip:10.0.0.5", "tags", 1, &value);
    let big = "n".repeat(20_011);
    let value = serde_json::to_string(&json!({ "text": big })).unwrap();
    put(&rig.path, "host:ip:10.0.0.5", "note", 1, &value);
    put(
        &rig.path,
        "host:ip:10.0.0.6",
        "tags",
        9,
        r#"{"tags":["x"]}"#,
    );
    put(&rig.path, "host:ip:10.0.0.6", "note", 1, "{not json");
    rig.reopen().await;
    let stats = rig.tracker.stats();
    assert_eq!(stats.frozen, 2, "{stats:?}");
    assert_eq!(stats.components, 2, "{stats:?}");
    let kept = rig.tracker.kept();
    assert_eq!(
        kept.iter()
            .map(|((k, c), w)| (k.as_str(), c.as_str(), *w))
            .collect::<Vec<_>>(),
        vec![
            ("host:ip:10.0.0.6", "note", KeptWhy::Unreadable),
            ("host:ip:10.0.0.6", "tags", KeptWhy::Newer),
        ]
    );
    let a = rig.host("10.0.0.5").await;
    let shown = rig.world.get::<Tags>(a).cloned().unwrap();
    assert_eq!(shown.tags.len(), MAX_TAGS, "cut to the cap");
    assert_eq!(shown.tags.first().map(String::as_str), Some("t000"));
    let note = rig.world.get::<Note>(a).map(|n| n.text.len());
    assert_eq!(note, Some(MAX_NOTE_BYTES), "cut to the cap");
    // Loading wrote nothing; the next edit saves the cut value.
    let mut next = shown.clone();
    next.tags.remove("t000");
    next.tags.insert("fresh".to_owned());
    let set = next.clone();
    rig.run(|c| {
        c.set(a, set);
        c.set(a, Note::new("mine"));
    })
    .await;
    rig.reopen().await;
    let a = rig.host("10.0.0.5").await;
    assert_eq!(rig.world.get::<Tags>(a), Some(&next), "saved and read back");
    assert_eq!(
        rig.world.get::<Note>(a).map(|n| n.text.as_str()),
        Some("mine")
    );
    assert_eq!(rig.tracker.stats().frozen, 2);
    // The kept rows stay byte for byte.
    let rows = rig.rows();
    assert!(rows.contains(&(
        "host:ip:10.0.0.6".to_owned(),
        "tags".to_owned(),
        9,
        r#"{"tags":["x"]}"#.to_owned()
    )));
    assert!(rows.contains(&row("host:ip:10.0.0.6", "note", "{not json")));
}

/// The EG5b sweep (1c): a frozen row a read-first write runs into (a row
/// the load did not read) joins `kept()` with why, so the engine can say
/// the change is not saved and refuse the next edit; its write is skipped.
#[tokio::test]
async fn a_frozen_row_read_late_is_kept_with_its_reason() {
    use crate::graph::KeptWhy;
    let mut rig = Rig::new().await;
    let a = rig.host("10.0.0.5").await;
    rig.run(|c| c.set(a, tags(&["mine"]))).await;
    assert!(rig.tracker.kept().is_empty());
    let late = StoredComponent {
        key: "host:ip:10.0.0.5".into(),
        component: "tags".into(),
        version: 7,
        value: Some(r#"{"tags":["v7"]}"#.into()),
    };
    let attach = rig.tracker.read_late(&rig.world, vec![late]);
    assert!(attach.is_none(), "a frozen row attaches nothing");
    let ops = rig.tracker.finish(&rig.world, None);
    assert!(ops.is_empty(), "the write to it is skipped: {ops:?}");
    assert_eq!(
        rig.tracker
            .kept()
            .get(&("host:ip:10.0.0.5".to_owned(), "tags".to_owned()))
            .copied(),
        Some(KeptWhy::Newer)
    );
}

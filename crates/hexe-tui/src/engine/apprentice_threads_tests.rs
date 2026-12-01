//! AP6 §16 through the real engine: main and task threads, the one model
//! slot, roles, the open-task cap, Tier 2 in a task, persistence.

use super::*;

fn with_tasks(url: &str, max: usize) -> DriverConfig {
    DriverConfig {
        max_tasks: max,
        ..driver_config(url)
    }
}

fn thread_of(handle: &EngineHandle, id: &ThreadId) -> ThreadSummary {
    handle
        .apprentice()
        .snapshot()
        .threads
        .iter()
        .find(|t| t.id == *id)
        .cloned()
        .unwrap()
}

/// The exchanges of thread `id` (shown for the read, then the old one again).
fn items_of(handle: &EngineHandle, id: &ThreadId) -> Vec<ExchangeView> {
    let api = handle.apprentice();
    let before = api.snapshot().shown_thread;
    api.show_thread(id);
    let out = api.snapshot().thread.to_vec();
    api.show_thread(&before);
    out
}

fn user_text(body: &Value) -> String {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["role"] == "user")
        .map(|m| m["content"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The body of mock request `i`, once it arrived.
async fn body_when(mock: &Mock, i: usize) -> Value {
    wait_for(|| mock.requests.lock().unwrap().len() > i).await;
    mock.body(i)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_model_call_at_a_time_with_the_shown_thread_first() {
    let mock = Mock::start(vec![
        hanging("main thinks"),
        sse(&[text("second answer"), done()]),
        sse(&[text("third answer"), done()]),
    ])
    .await;
    let rig = started(Tier::ReadOnly).await;
    let handle = rig.engine.handle();
    let api = handle.apprentice();
    api.set_driver_config(with_tasks(&mock.url(), 2));
    let main = api.ask("main question".into(), vec![]).unwrap();
    let h = handle.clone();
    wait_for(|| !exchange(&h, main).prose.is_empty()).await;
    // Two tasks queue behind the busy slot.
    let t1 = api
        .new_task("one", "task one question".into(), vec![])
        .unwrap();
    let t2 = api
        .new_task("two", "task two question".into(), vec![])
        .unwrap();
    wait_for(|| thread_of(&h, &t1).state == ThreadState::Queued).await;
    wait_for(|| thread_of(&h, &t2).state == ThreadState::Queued).await;
    assert_eq!(mock.conns(), 1, "one model call at a time");
    assert_eq!(api.snapshot().driver.slot_holder, Some(ThreadId::main()));
    // The operator looks at task two: it goes first when the slot frees.
    api.show_thread(&t2);
    assert!(matches!(
        api.snapshot().driver.state,
        DriverState::Queued { .. }
    ));
    // Stopping main stops main only.
    assert!(api.stop_thread(&ThreadId::main()));
    wait_for(|| thread_of(&h, &t2).state == ThreadState::Idle).await;
    wait_for(|| thread_of(&h, &t1).state == ThreadState::Idle).await;
    assert_eq!(mock.conns(), 3);
    assert!(user_text(&mock.body(1)).contains("task two question"));
    assert!(user_text(&mock.body(2)).contains("task one question"));
    // A task's context holds no main history.
    assert!(!user_text(&mock.body(1)).contains("main question"));
    // Each task's result reached main as one bounded line.
    let main_items = items_of(&handle, &ThreadId::main());
    let results: Vec<_> = main_items
        .iter()
        .filter(|e| e.from_task.is_some())
        .collect();
    assert_eq!(results.len(), 2);
    assert!(results[0]
        .from_task
        .as_deref()
        .unwrap()
        .starts_with("task #2 · two · done"));
    assert_eq!(&*results[0].prose, "second answer");
    api.stop();
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_open_task_cap_holds_for_operator_and_agent() {
    let start = |i: usize, t: &str| {
        json!({ "index": i, "id": format!("c{i}"), "function": {
            "name": "task_start",
            "arguments": json!({ "title": t, "prompt": format!("look at {t}") }).to_string(),
        } })
    };
    // Main calls task_start twice in one round: the second is refused at
    // the cap (1).
    let two = json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [
        start(0, "a"), start(1, "b")
    ] }, "finish_reason": "tool_calls" }] });
    let mock = Mock::start(vec![
        sse(&[two]),
        sse(&[text("done"), done()]),
        sse(&[text("done"), done()]),
    ])
    .await;
    let rig = started(Tier::ReadOnly).await;
    let handle = rig.engine.handle();
    let api = handle.apprentice();
    api.set_driver_config(with_tasks(&mock.url(), 1));
    let id = api.ask("plan".into(), vec![]).unwrap();
    assert!(tool_names(&body_when(&mock, 0).await).contains(&"task_start".to_owned()));
    ended(&handle, id).await;
    let h = handle.clone();
    wait_for(|| h.apprentice().snapshot().threads.len() == 2).await;
    let tasks = of_kind(&handle, HandoffKind::Task);
    assert_eq!(tasks.len(), 1, "one task started");
    assert_eq!(
        tasks[0].asked.as_ref().unwrap().thread.as_ref().unwrap().id,
        "main"
    );
    let refusals = of_kind(&handle, HandoffKind::Refusal);
    assert!(
        refusals.iter().any(|r| matches!(&r.payload,
            Payload::Refusal(p) if p.tool == "task_start" && format!("{p:?}").contains("Task limit reached (1)"))),
        "{refusals:?}"
    );
    // The operator is held to the same cap.
    assert!(matches!(
        api.new_task("c", "x".into(), vec![]),
        Err(TaskError::Full { open: 1, max: 1 })
    ));
    assert_eq!(api.snapshot().threads.len(), 2);
    api.stop();
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_cannot_start_tasks_and_main_without_tasks_has_no_task_start() {
    let mock = Mock::start(vec![
        sse(&[call("task_start", json!({ "title": "x", "prompt": "y" }))]),
        sse(&[text("ok"), done()]),
        sse(&[text("main ok"), done()]),
    ])
    .await;
    let rig = started(Tier::ReadOnly).await;
    let handle = rig.engine.handle();
    let api = handle.apprentice();
    api.set_driver_config(with_tasks(&mock.url(), 2));
    let t = api.new_task("t", "go".into(), vec![]).unwrap();
    let h = handle.clone();
    wait_for(|| mock.conns() == 2 && thread_of(&h, &t).state == ThreadState::Idle).await;
    assert!(!tool_names(&mock.body(0)).contains(&"task_start".to_owned()));
    let refusals = of_kind(&handle, HandoffKind::Refusal);
    assert_eq!(refusals.len(), 1);
    let Payload::Refusal(r) = &refusals[0].payload else {
        panic!()
    };
    assert!(r.what.contains("not offered to a task"), "{r:?}");
    assert!(of_kind(&handle, HandoffKind::Task).is_empty());
    assert_eq!(api.snapshot().threads.len(), 2, "no new thread");
    // max_tasks = 0: main is not offered task_start, the operator cannot
    // start one either.
    api.set_driver_config(with_tasks(&mock.url(), 0));
    let id = api.ask("hi".into(), vec![]).unwrap();
    ended(&handle, id).await;
    assert!(!tool_names(&mock.body(2)).contains(&"task_start".to_owned()));
    assert!(api.new_task("n", "x".into(), vec![]).is_err());
    api.stop();
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_task_at_tier2_is_caged_and_its_mutating_send_parks() {
    let (port, hits) = origin().await;
    let (sink_port, sink_hits) = sink().await;
    let mock = Mock::start(vec![
        sse(&[call(
            "send_request",
            json!({ "url": format!("http://localhost:{sink_port}/x") }),
        )]),
        posting_model(port)[0].clone(),
        sse(&[text("done"), done()]),
    ])
    .await;
    let rig = started(Tier::Send).await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
    let api = handle.apprentice();
    api.set_driver_config(with_tasks(&mock.url(), 2));
    let t = api
        .new_task("cart", "probe the cart".into(), vec![])
        .unwrap();
    // Round 1 names an out-of-scope host: caged, the sink sees nothing.
    let h = handle.clone();
    wait_for(|| !of_kind(&h, HandoffKind::Refusal).is_empty()).await;
    assert_eq!(sink_hits.load(Ordering::SeqCst), 0);
    // Round 2 POSTs in scope: parked, never sent.
    let send = parked(&handle).await;
    let card = api.handoff(send).unwrap();
    assert_eq!(card.state, HandoffState::Pending);
    let asked = card.asked.as_ref().unwrap().thread.clone().unwrap();
    assert_eq!(asked.id, t.to_string());
    assert_eq!(asked.label(), "task #1 · cart");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    // Stopping the task denies its parked send.
    assert!(api.stop_thread(&t));
    wait_for(|| h.apprentice().handoff(send).unwrap().state != HandoffState::Pending).await;
    assert_eq!(
        api.handoff(send).unwrap().state,
        HandoffState::Denied(DenyReason::Stopped)
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    assert_eq!(api.snapshot().tier, Tier::Send);
    api.stop();
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_tasks_result_to_main_is_bounded() {
    let long = "r".repeat(10_000);
    let mock = Mock::start(vec![sse(&[text(&long), done()])]).await;
    let rig = started(Tier::ReadOnly).await;
    let handle = rig.engine.handle();
    let api = handle.apprentice();
    api.set_driver_config(with_tasks(&mock.url(), 2));
    let t = api.new_task("", "summarise".into(), vec![]).unwrap();
    // The operator watches the task: main's new line marks it unread.
    api.show_thread(&t);
    let h = handle.clone();
    wait_for(|| thread_of(&h, &t).state == ThreadState::Idle && thread_of(&h, &t).exchanges == 1)
        .await;
    assert_eq!(
        &*thread_of(&handle, &t).title,
        "summarise",
        "title from the prompt"
    );
    let h2 = handle.clone();
    wait_for(|| thread_of(&h2, &ThreadId::main()).unread).await;
    let main = items_of(&handle, &ThreadId::main());
    let r = main.iter().find(|e| e.from_task.is_some()).unwrap();
    assert!(
        r.prose.len() <= thread::MAX_TASK_RESULT + 4,
        "{}",
        r.prose.len()
    );
    api.stop();
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn threads_persist_and_reload_as_history() {
    let mock = Mock::start(vec![
        sse(&[text("first answer"), done()]),
        sse(&[text("task answer"), done()]),
        hanging("never ends"),
    ])
    .await;
    let rig = started(Tier::ReadOnly).await;
    let handle = rig.engine.handle();
    let api = handle.apprentice();
    api.set_driver_config(with_tasks(&mock.url(), 2));
    let id = api
        .ask(
            "what is the stack?".into(),
            vec!["host:shop.example".into()],
        )
        .unwrap();
    ended(&handle, id).await;
    let t = api
        .new_task("jwt", "look at the jwt".into(), vec![])
        .unwrap();
    let h = handle.clone();
    wait_for(|| thread_of(&h, &t).state == ThreadState::Idle && thread_of(&h, &t).exchanges == 1)
        .await;
    assert!(api.close_task(&t));
    // Quit mid-answer.
    let mid = api.ask("second question".into(), vec![]).unwrap();
    wait_for(|| !exchange(&h, mid).prose.is_empty()).await;
    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    let api = handle.apprentice();
    let snap = api.snapshot();
    assert_eq!(snap.threads.len(), 2);
    let task = snap.threads.iter().find(|s| s.id == t).unwrap();
    assert!(task.closed);
    assert_eq!(&*task.title, "jwt");
    let main = snap.thread.to_vec();
    let first = main.iter().find(|e| e.id == id).unwrap();
    assert_eq!(&*first.prose, "first answer");
    assert_eq!(first.ending, Some(ExchangeEnding::Done));
    assert!(first.restored);
    assert_eq!(&*first.about, &["host:shop.example".to_owned()]);
    let cut = main.iter().find(|e| e.id == mid).unwrap();
    assert_eq!(cut.ending, Some(ExchangeEnding::Closed));
    assert!(cut.incomplete);
    assert!(main.iter().any(|e| e.from_task.is_some()));
    // A new exchange id never reuses an old one, and the reloaded history
    // reaches the model as context.
    api.start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::ReadOnly)
        .unwrap();
    let mock2 = Mock::start(vec![sse(&[text("again"), done()])]).await;
    api.set_driver_config(driver_config(&mock2.url()));
    let next = api.ask("again".into(), vec![]).unwrap();
    assert!(next > mid);
    ended(&handle, next).await;
    let ctx = mock2.body(0).to_string();
    assert!(ctx.contains("what is the stack?") && ctx.contains("first answer"));
    // A closed task takes no prompt; it can be deleted, and so can all.
    assert_eq!(
        api.ask_in(&t, "more".into(), vec![], None),
        Err(AskError::Closed)
    );
    assert!(api.delete_thread(&t));
    assert!(!api.delete_thread(&ThreadId::main()));
    assert_eq!(api.snapshot().threads.len(), 1);
    assert!(api.delete_all_threads());
    assert!(api.snapshot().thread.is_empty());
    api.stop();
    // Files: owner-only, the task file gone, main archived.
    let threads = crate::engine::DataPaths::under(rig.dir.path())
        .project_dir
        .join("apprentice")
        .join("threads");
    let task_file = threads.join(format!("{t}.jsonl"));
    wait_for(|| !task_file.exists() && !threads.join("main.jsonl").exists()).await;
    let archived = std::fs::read_dir(&threads)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("main-"))
        .count();
    assert!(archived >= 1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&threads).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
        for f in std::fs::read_dir(&threads).unwrap().filter_map(Result::ok) {
            let m = f.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(m, 0o600, "{:?}", f.path());
        }
    }
    rig.shutdown(T).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pending_send_from_before_a_restart_never_reenters_the_queue() {
    let (port, hits) = origin().await;
    let mock = Mock::start(posting_model(port)).await;
    let rig = started(Tier::Send).await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
    let api = handle.apprentice();
    api.set_driver_config(driver_config(&mock.url()));
    let id = api.ask("post it".into(), vec![]).unwrap();
    let send = parked(&handle).await;
    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    let api = handle.apprentice();
    let e = api
        .snapshot()
        .thread
        .iter()
        .find(|e| e.id == id)
        .cloned()
        .unwrap();
    assert!(e.ending.is_some());
    assert!(e.handoffs.contains(&send), "{e:?}");
    assert!(
        api.snapshot().pending.is_empty(),
        "nothing re-enters the queue"
    );
    assert!(!api.approve_handoff(send));
    assert!(matches!(
        api.handoff(send).unwrap().state,
        HandoffState::Denied(_) | HandoffState::Expired
    ));
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    rig.shutdown(T).await;
}

#[test]
fn hostile_thread_files_load_as_far_as_they_are_readable() {
    let tmp = tempfile::tempdir().unwrap();
    let app = tmp.path().join("apprentice");
    let dir = app.join("threads");
    std::fs::create_dir_all(&dir).unwrap();
    let h = Header::new(ThreadId::main(), "main", vec![], StartedBy::Operator);
    let mut body = thread::encode(&Record::Header(h)).unwrap();
    body.extend(b"not json\n\xff\xfe\n");
    body.extend(
        thread::encode(&Record::Exchange(ExchangeRecord {
            id: 41,
            at_unix_ms: 1,
            prompt: "\u{1b}[2Jhello".into(),
            about: vec![],
            prose: "half".into(),
            ending: RecordEnding::Answering,
            incomplete: false,
            tools: vec![],
            handoffs: vec![],
            memory: vec![],
        }))
        .unwrap(),
    );
    std::fs::write(dir.join("main.jsonl"), body).unwrap();
    std::fs::write(dir.join("task-1.jsonl"), vec![b'x'; 3 * 1024 * 1024]).unwrap();
    std::fs::write(dir.join("evil.jsonl"), b"x").unwrap();
    let slot = DriverSlot::new(Some(&app), 0);
    let mut g = slot.lock();
    assert_eq!(g.threads.len(), 1);
    assert_eq!(g.next_exchange, 41);
    let e = g.main().items.front_mut().unwrap().view();
    assert_eq!(e.ending, Some(ExchangeEnding::Closed));
    assert!(e.incomplete);
    assert!(!e.prompt.contains('\u{1b}'), "escaped for the screen");
    assert_eq!(g.load.refused_files, 1);
    assert!(g.load.skipped_lines >= 2);
}

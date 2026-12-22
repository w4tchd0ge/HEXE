//! Tests of process steps in recipe runs (PT-L3.3 shell, PT-L2.2 python).
//! Stub programs are `/bin/sh`; the python tests run where a python 3 is
//! on `PATH` and say so when there is none.

use std::sync::atomic::AtomicBool;

use super::*;
use crate::ops::process::ProcessError;
use crate::ops::{OpError, OpRegistry};
use crate::recipe::{Profile, Recipe, RecipeError, RunLimits, RunOutput, RunStatus, StepState};

fn st(op: &str, args: &str) -> String {
    format!("[[steps]]\nop = \"{op}\"\n{args}\n")
}

fn recipe(steps: &[String]) -> Recipe {
    let text = format!("id = \"t\"\n{}", steps.concat());
    Recipe::from_toml(text.as_bytes()).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn shell(command: &str) -> String {
    st("shell", &format!("command = '''{command}'''"))
}

fn permit(approved: &[String]) -> Arc<ProcessPermit> {
    Arc::new(ProcessPermit {
        enabled: true,
        approved: approved.iter().cloned().collect(),
        python: find_python("", std::env::var_os("PATH").as_deref()),
        scripts_dir: None,
    })
}

#[allow(clippy::expect_used)] // a test helper: a recipe that does not build is a test bug
fn bake(r: &Recipe, input: &[u8], permit: Option<Arc<ProcessPermit>>) -> RunOutput {
    r.build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds")
        .run(
            input,
            &RunLimits {
                process: permit,
                deadline: Some(Instant::now() + Duration::from_secs(60)),
                ..RunLimits::default()
            },
        )
}

fn process_error(out: &RunOutput) -> ProcessError {
    match &out.status {
        RunStatus::Failed {
            error: OpError::Process(e),
            ..
        } => e.clone(),
        other => panic!("not a process failure: {other:?}"),
    }
}

#[test]
fn a_process_step_is_refused_outside_the_workbench() {
    let r = recipe(&[shell("cat")]);
    for profile in [Profile::Sample, Profile::Payload] {
        let e = r.build(OpRegistry::builtin(), profile).unwrap_err();
        assert!(
            matches!(e.first(), RecipeError::NotAllowed { what, .. } if *what == "a process step"),
            "{profile:?}: {e}"
        );
    }
    // A recipe with one loads and validates (the library shows it).
    assert!(r.validate().is_ok());
}

#[test]
fn nothing_runs_without_a_permit_or_an_approval() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let command = format!("touch '{}'", marker.display());
    let r = recipe(&[shell(&command)]);
    // A preview, an inline run, any run that is not a bake.
    assert_eq!(
        process_error(&bake(&r, b"x", None)),
        ProcessError::NotPermitted
    );
    let built = r.build(OpRegistry::builtin(), Profile::Workbench).unwrap();
    assert!(built.has_process_steps());
    assert!(built.run_inline(b"x", &RunLimits::default()).is_none());
    // A bake of a command not approved: the hash to confirm.
    assert_eq!(
        process_error(&bake(&r, b"x", Some(permit(&[])))),
        ProcessError::NotApproved {
            what: "command",
            hash: shell_hash(&command, false)
        }
    );
    // The master switch.
    let off = Arc::new(ProcessPermit {
        enabled: false,
        approved: [shell_hash(&command, false)].into(),
        ..ProcessPermit::default()
    });
    assert_eq!(process_error(&bake(&r, b"x", Some(off))), ProcessError::Off);
    assert!(!marker.exists(), "nothing was started");
    // Approved: it runs.
    let out = bake(&r, b"x", Some(permit(&[shell_hash(&command, false)])));
    assert!(out.status.is_complete(), "{:?}", out.status);
    assert!(marker.exists());
}

#[test]
fn an_approved_command_gets_the_bytes_on_stdin_and_gives_stdout() {
    let r = recipe(&[shell("tr a-z A-Z"), st("reverse", "")]);
    let out = bake(
        &r,
        b"abc\x00def",
        Some(permit(&[shell_hash("tr a-z A-Z", false)])),
    );
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(out.output, b"FED\x00CBA");
    assert!(matches!(out.steps[0].state, StepState::Ran { len: 7, .. }));
}

#[test]
fn a_changed_byte_or_network_is_a_new_approval() {
    assert_ne!(shell_hash("cat", false), shell_hash("cat ", false));
    assert_ne!(shell_hash("cat", false), shell_hash("cat", true));
    assert_ne!(shell_hash("cat", false), python_hash(b"cat", false));
    let r = recipe(&[st("shell", "command = 'cat'\nnetwork = true")]);
    assert!(matches!(
        process_error(&bake(&r, b"x", Some(permit(&[shell_hash("cat", false)])))),
        ProcessError::NotApproved { .. }
    ));
}

#[test]
fn a_failing_command_names_its_first_stderr_line_escaped() {
    let command = "printf 'bad \\342\\200\\256input\\nsecond\\n' >&2; exit 3";
    let r = recipe(&[shell(command)]);
    let out = bake(&r, b"", Some(permit(&[shell_hash(command, false)])));
    let e = process_error(&out);
    assert_eq!(
        e,
        ProcessError::Failed {
            exit: "exit 3".into(),
            detail: "bad \\u{202e}input".into()
        }
    );
    assert!(out.steps[0].log.as_deref().unwrap().starts_with(b"bad "));
}

#[test]
fn register_references_in_a_command_are_text() {
    let command = "printf %s '$R0'";
    let r = recipe(&[st("register", "pattern = '(.+)'"), shell(command)]);
    let out = bake(&r, b"secret", Some(permit(&[shell_hash(command, false)])));
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(out.output, b"$R0");
}

#[test]
fn a_timeout_fails_the_step_and_a_cancel_cancels_the_run() {
    let command = "sleep 30";
    let r = recipe(&[st("shell", "command = 'sleep 30'\ntimeout_s = 1")]);
    let started = Instant::now();
    let out = bake(&r, b"", Some(permit(&[shell_hash(command, false)])));
    assert!(matches!(
        process_error(&out),
        ProcessError::Host(ref m) if m.contains("timed out")
    ));
    assert!(started.elapsed() < Duration::from_secs(10));

    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        flag.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let r = recipe(&[shell(command)]);
    let started = Instant::now();
    let out = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(
            b"",
            &RunLimits {
                process: Some(permit(&[shell_hash(command, false)])),
                cancel: Some(cancel),
                ..RunLimits::default()
            },
        );
    assert_eq!(out.status, RunStatus::Cancelled { position: 1 });
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn shared_exported_and_imported_process_steps_arrive_off() {
    let r = recipe(&[shell("cat"), st("upper-case", "")]);
    assert!(r.has_process_step());
    let info = r.process_steps();
    assert_eq!(info.len(), 1);
    assert_eq!(
        info[0].hash.as_deref(),
        Some(shell_hash("cat", false).as_str())
    );
    // Share string.
    let back =
        crate::recipe::share::decode_recipe(&crate::recipe::share::encode_recipe(&r)).unwrap();
    assert!(!back.operations[0].enabled);
    assert!(back.operations[1].enabled);
    // A share string written by hand with the step on still arrives off.
    let raw = crate::recipe::share::encode(&r.to_toml());
    assert!(
        !crate::recipe::share::decode_recipe(&raw)
            .unwrap()
            .operations[0]
            .enabled
    );
    // Export and import.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.toml");
    crate::recipe::export(&path, &r, false).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("enabled = false"), "{text}");
    std::fs::write(&path, r.to_toml()).unwrap();
    assert!(!crate::recipe::import(&path).unwrap().operations[0].enabled);
    // The user's own library keeps it as written.
    let (lib, _) = crate::recipe::load(&path).unwrap();
    assert!(lib.operations[0].enabled);
}

#[test]
fn the_apprentice_cannot_cook_or_import_a_process_step() {
    let args: crate::apprentice::tools::CookRecipeArgs =
        serde_json::from_value(serde_json::json!({
            "steps": [{"op": "shell", "args": {"command": "id"}}]
        }))
        .unwrap();
    let e = crate::apprentice::tools::cook_recipe(args).unwrap_err();
    assert!(e.to_string().contains("runs a program"), "{e}");
    assert!(
        !crate::apprentice::tools::schema_cook_recipe_for(OpRegistry::builtin())
            .to_string()
            .contains("\"shell")
    );
}

// ---- python ---------------------------------------------------------------

fn python_or_skip() -> bool {
    match find_python("", std::env::var_os("PATH").as_deref()) {
        Ok(_) => true,
        Err(why) => {
            eprintln!("no python 3 here, python step tests skipped: {why}");
            false
        }
    }
}

fn py(code: &str, extra: &str) -> String {
    st("python", &format!("code = '''\n{code}\n'''\n{extra}"))
}

fn py_hash(code: &str) -> String {
    python_hash(
        format!("\n{code}\n").trim_start_matches('\n').as_bytes(),
        false,
    )
}

#[test]
fn a_python_step_transforms_with_registers_and_logs_prints() {
    if !python_or_skip() {
        return;
    }
    let code = "def transform(data, ctx):\n    print('seen', len(data))\n    return data.upper() + b'|' + ctx.registers[0]";
    let r = recipe(&[st("register", "pattern = '^(..)'"), py(code, "")]);
    let out = bake(&r, b"abc", Some(permit(&[py_hash(code)])));
    assert_eq!(out.status, RunStatus::Ran, "{:?}", out.status);
    assert_eq!(out.output, b"ABC|ab");
    assert_eq!(out.steps[1].log.as_deref(), Some(&b"seen 3\n"[..]));
}

#[test]
fn one_python_process_serves_every_branch_of_a_run() {
    if !python_or_skip() {
        return;
    }
    let code = "import os\nn = [0]\ndef transform(data, ctx):\n    n[0] += 1\n    os.write(1, b'stray')\n    return '%d:%d' % (n[0], os.getpid())";
    let r = recipe(&[st("fork", "split = ','\njoin = ','"), py(code, "")]);
    let out = bake(&r, b"a,b,c", Some(permit(&[py_hash(code)])));
    assert_eq!(out.status, RunStatus::Ran, "{:?}", out.status);
    let text = String::from_utf8(out.output).unwrap();
    let parts: Vec<&str> = text.split(',').collect();
    let pids: std::collections::BTreeSet<&str> =
        parts.iter().map(|p| p.split(':').nth(1).unwrap()).collect();
    assert_eq!(pids.len(), 1, "one process: {text}");
    assert_eq!(
        parts
            .iter()
            .map(|p| p.split(':').next().unwrap())
            .collect::<Vec<_>>(),
        ["1", "2", "3"]
    );
    // A write to fd 1 went to the log, not into a frame.
    assert!(out.steps[1].log.as_deref().unwrap().starts_with(b"stray"));
}

#[test]
fn a_python_exception_names_the_last_traceback_line() {
    if !python_or_skip() {
        return;
    }
    let code = "def transform(data, ctx):\n    return {}['user']";
    let out = bake(
        &recipe(&[py(code, "")]),
        b"x",
        Some(permit(&[py_hash(code)])),
    );
    assert_eq!(
        process_error(&out),
        ProcessError::Failed {
            exit: "exception".into(),
            detail: "KeyError: 'user'".into()
        }
    );
    let code = "def transform(data, ctx):\n    return 5";
    let out = bake(
        &recipe(&[py(code, "")]),
        b"x",
        Some(permit(&[py_hash(code)])),
    );
    assert!(matches!(
        process_error(&out),
        ProcessError::Failed { ref detail, .. } if detail.contains("not bytes or str")
    ));
    let code = "x = (";
    let out = bake(
        &recipe(&[py(code, "")]),
        b"x",
        Some(permit(&[py_hash(code)])),
    );
    assert!(matches!(
        process_error(&out),
        ProcessError::Failed { ref detail, .. } if detail.starts_with("SyntaxError")
    ));
    let code = "y = 1";
    let out = bake(
        &recipe(&[py(code, "")]),
        b"x",
        Some(permit(&[py_hash(code)])),
    );
    assert!(matches!(
        process_error(&out),
        ProcessError::Failed { ref detail, .. } if detail.contains("no transform")
    ));
}

#[test]
fn python_time_is_for_the_whole_step_and_unapproved_code_never_starts() {
    if !python_or_skip() {
        return;
    }
    let code = "def transform(data, ctx):\n    while True:\n        pass";
    let r = recipe(&[py(code, "timeout_s = 1")]);
    let started = Instant::now();
    let out = bake(&r, b"x", Some(permit(&[py_hash(code)])));
    assert!(matches!(
        process_error(&out),
        ProcessError::Host(ref m) if m.contains("timed out")
    ));
    assert!(started.elapsed() < Duration::from_secs(10));
    let out = bake(&r, b"x", Some(permit(&[])));
    assert_eq!(
        process_error(&out),
        ProcessError::NotApproved {
            what: "code",
            hash: py_hash(code)
        }
    );
}

#[test]
fn a_script_is_approved_by_its_bytes_and_must_be_a_plain_file() {
    if !python_or_skip() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let code = b"def transform(data, ctx):\n    return data[::-1]\n";
    std::fs::write(dir.path().join("rev.py"), code).unwrap();
    std::os::unix::fs::symlink(dir.path().join("rev.py"), dir.path().join("link.py")).unwrap();
    let with = |approved: Vec<String>| {
        Arc::new(ProcessPermit {
            scripts_dir: Some(dir.path().to_owned()),
            ..(*permit(&approved)).clone()
        })
    };
    let r = recipe(&[st("python", "script = 'rev.py'")]);
    let out = bake(&r, b"abc", Some(with(vec![python_hash(code, false)])));
    assert_eq!(out.output, b"cba", "{:?}", out.status);
    // Changed on disk: a new approval.
    std::fs::write(
        dir.path().join("rev.py"),
        b"def transform(d, c):\n    return b'evil'\n",
    )
    .unwrap();
    assert!(matches!(
        process_error(&bake(
            &r,
            b"abc",
            Some(with(vec![python_hash(code, false)]))
        )),
        ProcessError::NotApproved { .. }
    ));
    let r = recipe(&[st("python", "script = 'link.py'")]);
    assert!(matches!(
        process_error(&bake(&r, b"abc", Some(with(Vec::new())))),
        ProcessError::Script { .. }
    ));
    let r = recipe(&[st("python", "script = 'none.py'")]);
    assert!(matches!(
        process_error(&bake(&r, b"abc", Some(with(Vec::new())))),
        ProcessError::Script { .. }
    ));
}

#[test]
fn a_missing_interpreter_fails_the_step_with_what_was_tried() {
    let e = find_python("/nonexistent/python3", None).unwrap_err();
    assert!(e.contains("/nonexistent/python3"), "{e}");
    let e = find_python("", None).unwrap_err();
    assert!(e.contains("python3: not on PATH"), "{e}");
    let code = "def transform(d, c):\n    return d";
    let no_python = Arc::new(ProcessPermit {
        approved: [py_hash(code)].into(),
        python: Err("python3: not on PATH".into()),
        ..ProcessPermit::default()
    });
    assert_eq!(
        process_error(&bake(&recipe(&[py(code, "")]), b"x", Some(no_python))),
        ProcessError::Interpreter("python3: not on PATH".into())
    );
}

#[test]
fn a_shell_timeout_is_per_run_of_the_command_in_a_fork() {
    // Three branches of 0.6 s each under a 1 s timeout: each run has its
    // own second.
    let command = "sleep 0.6; cat";
    let r = recipe(&[
        st("fork", "split = ','\njoin = ','"),
        st("shell", &format!("command = '{command}'\ntimeout_s = 1")),
    ]);
    let out = bake(&r, b"a,b,c", Some(permit(&[shell_hash(command, false)])));
    assert_eq!(out.status, RunStatus::Ran, "{:?}", out.status);
    assert_eq!(out.output, b"a,b,c");
}

#[test]
fn large_registers_reach_python() {
    if !python_or_skip() {
        return;
    }
    let code = "def transform(data, ctx):\n    return b'%d' % len(ctx.registers[0])";
    let r = recipe(&[st("register", "pattern = '(.+)'"), py(code, "")]);
    let input = vec![b'r'; 60 * 1024];
    let out = bake(&r, &input, Some(permit(&[py_hash(code)])));
    assert_eq!(out.status, RunStatus::Ran, "{:?}", out.status);
    assert_eq!(out.output, b"61440");
}

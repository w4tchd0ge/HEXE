//! Tests of the process host with stub programs (`/bin/sh` scripts).

use super::*;

static NEVER: AtomicBool = AtomicBool::new(false);

fn watch(timeout_ms: u64) -> Watch<'static> {
    Watch {
        timeout: Duration::from_millis(timeout_ms),
        deadline: None,
        cancel: &NEVER,
    }
}

fn sh(job: &JobDir, script: &str, network: bool) -> Launch {
    Launch {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        job: job.path().to_owned(),
        network,
        read_only_fs: false,
    }
}

#[test]
fn stdin_reaches_the_program_and_stdout_comes_back() {
    let job = JobDir::new().unwrap();
    let out = run_once(
        &sh(&job, "tr a-z A-Z; echo oops >&2", true),
        b"hello \x00 bytes".to_vec(),
        1024,
        1024,
        &watch(10_000),
    )
    .unwrap();
    assert_eq!(out.stdout, b"HELLO \x00 BYTES");
    assert_eq!(out.stderr.bytes, b"oops\n");
    assert!(out.exit.success());
    assert!(out.isolated, "nothing was asked of a wrapper");
}

#[test]
fn the_job_folder_is_the_empty_working_directory_and_tmpdir() {
    let job = JobDir::new().unwrap();
    let out = run_once(
        &sh(&job, "pwd; ls -A | wc -l; printf %s \"$TMPDIR\"", true),
        Vec::new(),
        1024,
        1024,
        &watch(10_000),
    )
    .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let canonical = std::fs::canonicalize(job.path()).unwrap();
    let mut lines = text.lines();
    assert_eq!(
        std::fs::canonicalize(lines.next().unwrap()).unwrap(),
        canonical
    );
    assert_eq!(lines.next().unwrap().trim(), "0");
    assert_eq!(lines.next().unwrap(), job.path().to_str().unwrap());
}

#[test]
fn a_non_zero_exit_is_reported_not_an_error() {
    let job = JobDir::new().unwrap();
    let out = run_once(
        &sh(&job, "exit 3", true),
        Vec::new(),
        64,
        64,
        &watch(10_000),
    )
    .unwrap();
    assert_eq!(out.exit, ExitCode::Code(3));
}

#[test]
fn output_over_the_cap_kills_the_program() {
    let job = JobDir::new().unwrap();
    let started = Instant::now();
    let err = run_once(
        &sh(&job, "while :; do echo yyyyyyyyyyyyyyyy; done", true),
        Vec::new(),
        4096,
        64,
        &watch(20_000),
    )
    .unwrap_err();
    assert_eq!(err, HostError::OutputTooLarge { limit: 4096 });
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_program_that_never_reads_its_input_does_not_stall_the_run() {
    let job = JobDir::new().unwrap();
    let out = run_once(
        &sh(&job, "echo done", true),
        vec![b'x'; 8 * 1024 * 1024],
        64,
        64,
        &watch(10_000),
    )
    .unwrap();
    assert_eq!(out.stdout, b"done\n");
}

#[test]
fn a_timeout_kills_the_whole_group() {
    let job = JobDir::new().unwrap();
    let pidfile = job.path().join("bg.pid");
    // It sleeps longer than anything here waits: only a kill ends it in time.
    let script = format!("sleep 120 & echo $! > '{}'; wait", pidfile.display());
    let launch = sh(&job, &script, true);
    // On a busy machine the shell may not get that far in 300 ms: it then
    // gets longer.
    let pid = [300, 3_000, 30_000].into_iter().find_map(|ms| {
        let started = Instant::now();
        let err = run_once(&launch, Vec::new(), 64, 64, &watch(ms)).unwrap_err();
        assert_eq!(err, HostError::TimedOut(Duration::from_millis(ms)));
        assert!(started.elapsed() < Duration::from_secs(60));
        let pid = std::fs::read_to_string(&pidfile).ok()?;
        pid.trim().parse::<i32>().ok()
    });
    let pid = pid.expect("the background process was started");
    // The background `sleep` was in the group and is gone (or a zombie
    // about to be reaped by init).
    let mut gone = false;
    for _ in 0..crate::test_clock::polls(10) {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        if stat.is_empty() || stat.contains(") Z ") {
            gone = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(gone, "the background process outlived the timeout");
}

#[test]
fn cancel_and_deadline_stop_the_program() {
    let job = JobDir::new().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let t = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        flag.store(true, Ordering::Relaxed);
    });
    let w = Watch {
        timeout: Duration::from_secs(20),
        deadline: None,
        cancel: &cancel,
    };
    let err = run_once(&sh(&job, "sleep 20", true), Vec::new(), 64, 64, &w).unwrap_err();
    assert_eq!(err, HostError::Cancelled);
    t.join().unwrap();
    let w = Watch {
        timeout: Duration::from_secs(20),
        deadline: Some(Instant::now() + Duration::from_millis(100)),
        cancel: &NEVER,
    };
    let err = run_once(&sh(&job, "sleep 20", true), Vec::new(), 64, 64, &w).unwrap_err();
    assert_eq!(err, HostError::Deadline);
}

#[test]
fn a_missing_program_is_a_spawn_error() {
    let job = JobDir::new().unwrap();
    let launch = Launch {
        program: "/nonexistent/hexe-no-such-program".into(),
        args: Vec::new(),
        job: job.path().to_owned(),
        network: true,
        read_only_fs: false,
    };
    assert!(matches!(
        run_once(&launch, Vec::new(), 64, 64, &watch(1000)),
        Err(HostError::Spawn { .. })
    ));
}

/// The kernel puts one of these into every new network namespace while the
/// module of that tunnel is loaded (`sit0` is a common one): down, and with
/// no route it leads nowhere.
const TUNNEL_STUBS: [&str; 9] = [
    "erspan0", "gre0", "gretap0", "ip6_vti0", "ip6gre0", "ip6tnl0", "ip_vti0", "sit0", "tunl0",
];

#[test]
fn without_network_the_program_sees_only_loopback_where_a_wrapper_works() {
    let job = JobDir::new().unwrap();
    let look = "cat /proc/net/dev; echo routes; \
                cat /proc/net/route /proc/net/ipv6_route 2>/dev/null; true";
    let out = run_once(
        &sh(&job, look, false),
        Vec::new(),
        64 * 1024,
        1024,
        &watch(10_000),
    )
    .unwrap();
    if !out.isolated {
        assert!(!network_isolation_available());
        eprintln!("no working namespace wrapper here: not isolated");
        return;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (devices, routes) = text.split_once("routes\n").unwrap();
    let interfaces: Vec<&str> = devices
        .lines()
        .skip(2)
        .filter_map(|l| l.split(':').next())
        .map(str::trim)
        .filter(|name| !TUNNEL_STUBS.contains(name))
        .collect();
    assert_eq!(interfaces, ["lo"], "{text}");
    // And no way out: every route, of IPv4 or IPv6, is loopback's.
    let ways_out: Vec<&str> = routes
        .lines()
        .filter(|l| !l.starts_with("Iface"))
        .filter(|l| !l.split_whitespace().any(|field| field == "lo"))
        .collect();
    assert!(ways_out.is_empty(), "{ways_out:?}");
}

#[test]
fn a_read_only_file_system_leaves_only_the_job_folder_writable() {
    let job = JobDir::new().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("planted");
    let launch = Launch {
        read_only_fs: true,
        ..sh(
            &job,
            &format!(
                "echo ok > inside && cat inside; echo x > '{}' 2>/dev/null; echo $?",
                target.display()
            ),
            false,
        )
    };
    let out = run_once(&launch, Vec::new(), 1024, 1024, &watch(10_000)).unwrap();
    if wrapper(true).is_none() {
        eprintln!("no working bwrap here: the file system is not read-only");
        return;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.starts_with("ok\n"), "{text}");
    assert_ne!(text.lines().nth(1), Some("0"), "{text}");
    assert!(!target.exists());
}

#[test]
fn job_folders_are_private_and_take_plain_names_only() {
    let job = JobDir::new().unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(job.path()).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
    let p = job.write("runner.py", b"x").unwrap();
    assert_eq!(
        std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(
        job.write("runner.py", b"again").is_err(),
        "never overwritten"
    );
    for bad in ["", "..", "a/b", "../x"] {
        assert!(job.write(bad, b"x").is_err(), "{bad}");
    }
    let path = job.path().to_owned();
    drop(job);
    assert!(!path.exists());
}

/// A framed echo server in sh: upper-cases each request's data.
const UPPER: &str = r#"
while IFS= read -r line; do
  n=$(printf '%s' "$line" | sed 's/.*"len":\([0-9]*\).*/\1/')
  dd bs=1 count="$n" of=data 2>/dev/null
  tr a-z A-Z < data > out
  echo "call" >&2
  printf '{"ok":true,"len":%s}\n' "$(wc -c < out | tr -d ' ')"
  cat out
done
"#;

#[test]
fn a_session_serves_many_calls_with_one_process() {
    let job = JobDir::new().unwrap();
    let mut s = Session::start(&sh(&job, UPPER, true), 1024).unwrap();
    for word in ["alpha", "beta\nwith newline", ""] {
        let reply = s
            .call(Map::new(), word.as_bytes(), 1024, &watch(10_000))
            .unwrap();
        assert_eq!(reply.header.get("ok"), Some(&Value::Bool(true)));
        assert_eq!(reply.data, word.to_uppercase().as_bytes());
    }
    // stderr is the log, never the reply.
    for _ in 0..crate::test_clock::polls(10) {
        if s.log().bytes == b"call\ncall\ncall\n" {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(s.log().bytes, b"call\ncall\ncall\n");
}

#[test]
fn a_bad_frame_kills_the_session_for_good() {
    let job = JobDir::new().unwrap();
    let mut s = Session::start(&sh(&job, "read -r l; echo not json", true), 64).unwrap();
    let e = s.call(Map::new(), b"x", 64, &watch(10_000)).unwrap_err();
    assert_eq!(e, HostError::Frame("the header is not JSON".into()));
    assert_eq!(s.call(Map::new(), b"x", 64, &watch(10_000)).unwrap_err(), e);
}

#[test]
fn a_reply_over_the_limit_or_a_silent_program_fails() {
    let job = JobDir::new().unwrap();
    let mut s = Session::start(
        &sh(&job, "read -r l; printf '{\"len\":100}\\n'; sleep 5", true),
        64,
    )
    .unwrap();
    let e = s.call(Map::new(), b"x", 10, &watch(10_000)).unwrap_err();
    assert_eq!(
        e,
        HostError::Frame("100 bytes is over the limit of 10".into())
    );

    let mut s = Session::start(&sh(&job, "sleep 30", true), 64).unwrap();
    let started = Instant::now();
    let e = s.call(Map::new(), b"x", 10, &watch(200)).unwrap_err();
    assert_eq!(e, HostError::TimedOut(Duration::from_millis(200)));
    assert!(started.elapsed() < Duration::from_secs(5));

    let mut s = Session::start(&sh(&job, "exit 4", true), 64).unwrap();
    let e = s.call(Map::new(), b"x", 10, &watch(5000)).unwrap_err();
    assert!(matches!(e, HostError::Ended(_)), "{e:?}");
}

#[test]
fn frames_round_trip_and_headers_are_bounded() {
    let mut h = Map::new();
    h.insert("ok".into(), Value::Bool(true));
    let bytes = encode_frame(h, b"\x00\x01\n raw").unwrap();
    let frame = read_frame(&mut &bytes[..], 64).unwrap().unwrap();
    assert_eq!(frame.data, b"\x00\x01\n raw");
    assert_eq!(frame.header.get("len"), Some(&Value::from(7)));
    assert_eq!(read_frame(&mut &b""[..], 64), Ok(None));
    let long = vec![b' '; MAX_HEADER + 10];
    assert!(read_frame(&mut &long[..], 64).is_err());
    assert!(read_frame(&mut &b"{\"len\":5}\nabc"[..], 64).is_err());
    assert!(read_frame(&mut &b"[1]\n"[..], 64).is_err());
    assert!(read_frame(&mut &b"{\"len\":-1}\n"[..], 64).is_err());
    let mut big = Map::new();
    big.insert("x".into(), Value::String("y".repeat(MAX_HEADER)));
    assert!(encode_frame(big, b"").is_none());
}

#[test]
fn wrapper_arguments_name_the_namespaces() {
    let job = Path::new("/tmp/job");
    let (p, a) = Wrapper::Bwrap("/usr/bin/bwrap".into())
        .prefix(job, false, true)
        .unwrap();
    assert_eq!(p, Path::new("/usr/bin/bwrap"));
    let a: Vec<String> = a.iter().map(|s| s.to_string_lossy().into_owned()).collect();
    for flag in [
        "--ro-bind",
        "--unshare-net",
        "--unshare-pid",
        "--die-with-parent",
        "--new-session",
    ] {
        assert!(a.iter().any(|x| x == flag), "{flag} in {a:?}");
    }
    assert_eq!(a.last().map(String::as_str), Some("--"));
    let (_, a) = Wrapper::Bwrap("/usr/bin/bwrap".into())
        .prefix(job, true, false)
        .unwrap();
    assert!(!a.iter().any(|x| x == "--unshare-net"));
    assert!(Wrapper::Unshare("/usr/bin/unshare".into())
        .prefix(job, false, true)
        .is_none());
    let (_, a) = Wrapper::Unshare("/usr/bin/unshare".into())
        .prefix(job, false, false)
        .unwrap();
    assert!(a.iter().any(|x| x == "--net"));
}

proptest::proptest! {
    /// Any bytes: a frame, the end, or a reason; never a panic.
    #[test]
    fn reading_frames_never_panics(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512)) {
        let mut r = &bytes[..];
        for _ in 0..4 {
            match read_frame(&mut r, 256) {
                Ok(Some(_)) => {}
                _ => break,
            }
        }
    }
}

#[test]
fn a_background_child_dies_with_a_program_that_exited_cleanly() {
    let job = JobDir::new().unwrap();
    let pidfile = job.path().join("bg.pid");
    // It sleeps longer than anything here waits: only a kill ends it in time.
    let script = format!(
        "sleep 120 >/dev/null 2>&1 </dev/null & echo $! > '{}'; echo done",
        pidfile.display()
    );
    let out = run_once(&sh(&job, &script, true), Vec::new(), 64, 64, &watch(10_000)).unwrap();
    assert_eq!(out.stdout, b"done\n");
    let pid: i32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut gone = false;
    for _ in 0..crate::test_clock::polls(10) {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        if stat.is_empty() || stat.contains(") Z ") {
            gone = true;
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    assert!(gone, "the background process outlived its program");
}

#[test]
fn closing_a_session_keeps_what_it_wrote_last() {
    // The program writes its last log line only once its input has ended:
    // `close` must wait for it rather than read the log and kill at once.
    let job = JobDir::new().unwrap();
    let launch = sh(&job, "cat >/dev/null; sleep 0.1; echo late >&2", true);
    let session = Session::start(&launch, 1024).unwrap();
    let log = session.close(Duration::from_secs(5));
    assert_eq!(log.bytes, b"late\n");
}

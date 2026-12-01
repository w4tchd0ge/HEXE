//! S6: actions that use a stored credential.

use super::*;
use crate::creds::{CredKind, CredentialId, CredentialRef};

const NXC: &str = r#"
[[actions]]
id = "u.nxc.shares"
label = "shares"
tool = "nxc"
class = "active"
match = { port = [445] }
args = ["smb", "{ip}", "-u", "{creds.user}", "-d", "{creds.domain}", "-p", "{creds.file}", "--shares"]
"#;

fn cred(n: u8, user: &str, domain: &str, hosts: &[&str]) -> CredentialRef {
    CredentialRef {
        id: CredentialId::from_bytes([n; 16]),
        label: format!("cred {n}"),
        kind: CredKind::Password,
        username: user.into(),
        domain: domain.into(),
        key_file: None,
        hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    }
}

#[test]
fn rows_list_credentials_hinted_first_and_each_is_checked() {
    let reg = user(NXC).unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.10"], &[]);
    let smb = service("microsoft-ds", 445, false);
    let refs = [
        cred(1, "", "", &[]),
        cred(2, "admin", "CORP", &["192.0.2.10"]),
        cred(3, "guest", "", &[]),
    ];
    let mut env = fx.env(&AlwaysAllow);
    env.creds = CredEnv {
        unavailable: None,
        refs: &refs,
        picked: None,
    };
    let rows = reg.actions_for(&smb, &h, &env);
    let row = rows.iter().find(|r| r.def.id == "u.nxc.shares").unwrap();
    assert_eq!(row.blocked_reason, None, "one of them can run");
    let ids: Vec<u8> = row
        .credentials
        .iter()
        .map(|c| c.id.to_string().as_bytes()[1] - b'0')
        .collect();
    assert_eq!(ids, [2, 1, 3], "hinted first, then in order");
    assert!(row.credentials[0].for_host);
    assert_eq!(row.credentials[0].who, "CORP\\admin");
    assert!(matches!(
        row.credentials[1].blocked_reason,
        Some(BlockReason::CredentialUnusable { .. })
    ));
    assert!(row.credentials[1]
        .blocked_reason
        .as_ref()
        .unwrap()
        .to_string()
        .contains("no user name"));
    assert!(row.credentials[2]
        .blocked_reason
        .as_ref()
        .unwrap()
        .to_string()
        .contains("no domain"));

    // Unavailable keychain and empty store: the row says why.
    env.creds = CredEnv {
        unavailable: Some("no D-Bus session bus"),
        refs: &refs,
        picked: None,
    };
    let rows = reg.actions_for(&smb, &h, &env);
    let row = rows.iter().find(|r| r.def.id == "u.nxc.shares").unwrap();
    assert!(row.credentials.is_empty());
    let why = row.blocked_reason.as_ref().unwrap().to_string();
    assert!(why.contains("keychain is unavailable: no D-Bus"), "{why}");
    env.creds = CredEnv::NONE;
    let rows = reg.actions_for(&smb, &h, &env);
    let row = rows.iter().find(|r| r.def.id == "u.nxc.shares").unwrap();
    assert_eq!(row.blocked_reason, Some(BlockReason::NoCredentials));
}

#[test]
fn the_argv_holds_markers_and_names_never_the_secret() {
    let reg = user(NXC).unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.10"], &[]);
    let smb = service("microsoft-ds", 445, false);
    let refs = [cred(2, "admin", "CORP", &[])];
    let mut env = fx.env(&AlwaysAllow);
    env.creds = CredEnv {
        unavailable: None,
        refs: &refs,
        picked: Some(refs[0].id),
    };
    let p = reg.prepare("u.nxc.shares", &h, &smb, &env).unwrap();
    assert_eq!(
        p.spec().args,
        [
            "smb",
            "192.0.2.10",
            "-u",
            "admin",
            "-d",
            "CORP",
            "-p",
            crate::creds::FILE_MARKER,
            "--shares"
        ]
    );
    let c = p.credential().unwrap();
    assert_eq!(c.file_args, [7]);
    assert!(c.argv_args.is_empty());
    assert!(p.display_command().contains("-p '«cred-file:cred 2»'"));
    assert!(!p.secret_in_argv());

    // A picked id that is gone, or a hand-edited user name with a dash.
    env.creds.picked = Some(CredentialId::from_bytes([9; 16]));
    assert_eq!(
        reg.prepare("u.nxc.shares", &h, &smb, &env)
            .unwrap_err()
            .reason,
        BlockReason::CredentialNotFound
    );
    let bad = [cred(4, "-oX", "CORP", &[])];
    env.creds = CredEnv {
        unavailable: None,
        refs: &bad,
        picked: Some(bad[0].id),
    };
    assert!(matches!(
        reg.prepare("u.nxc.shares", &h, &smb, &env)
            .unwrap_err()
            .reason,
        BlockReason::CredentialUnusable { .. }
    ));
}

#[test]
fn the_trust_key_changes_with_the_credential() {
    let reg = user(NXC).unwrap();
    let mut fx = Fixture::new(&reg);
    let h = host(&["192.0.2.10"], &[]);
    let smb = service("microsoft-ds", 445, false);
    let refs = [cred(2, "admin", "CORP", &[]), cred(3, "other", "CORP", &[])];
    let key = |fx: &Fixture, n: usize| {
        let mut env = fx.env(&AlwaysAllow);
        env.creds = CredEnv {
            unavailable: None,
            refs: &refs,
            picked: Some(refs[n].id),
        };
        reg.prepare("u.nxc.shares", &h, &smb, &env).unwrap()
    };
    let a = key(&fx, 0);
    let b = key(&fx, 1);
    assert_eq!(a.fingerprint(), b.fingerprint(), "same definition");
    assert_ne!(
        a.trust_key(),
        b.trust_key(),
        "another credential asks again"
    );
    assert!(fx.trusted.trust(a.action_id(), a.trust_key(), a.class()));
    assert!(!key(&fx, 0).needs_command_confirmation());
    assert!(key(&fx, 1).needs_command_confirmation());
}

#[test]
fn a_secret_in_argv_always_asks_and_never_offers_dont_ask() {
    let reg = user(
        r#"
        [[actions]]
        id = "u.argv"
        label = "argv"
        tool = "nxc"
        class = "active"
        match = { any = true }
        args = ["smb", "{ip}", "-u", "{creds.user}", "-p", "{creds.password}"]
        secret_in_argv = true
        "#,
    )
    .unwrap();
    let mut fx = Fixture::new(&reg);
    let h = host(&["192.0.2.10"], &[]);
    let smb = service("microsoft-ds", 445, false);
    let refs = [cred(2, "admin", "", &[])];
    let mut env = fx.env(&AlwaysAllow);
    env.creds = CredEnv {
        unavailable: None,
        refs: &refs,
        picked: Some(refs[0].id),
    };
    let p = reg.prepare("u.argv", &h, &smb, &env).unwrap();
    assert!(p.secret_in_argv());
    assert!(!p.may_offer_dont_ask());
    assert_eq!(p.spec().args[5], crate::creds::SECRET_MARKER);
    assert!(
        p.display_command().ends_with("-p '«cred:cred 2»'"),
        "{}",
        p.display_command()
    );
    fx.trusted.trust(p.action_id(), p.trust_key(), p.class());
    let mut env = fx.env(&AlwaysAllow);
    env.creds = CredEnv {
        unavailable: None,
        refs: &refs,
        picked: Some(refs[0].id),
    };
    assert!(reg
        .prepare("u.argv", &h, &smb, &env)
        .unwrap()
        .needs_command_confirmation());
}

#[test]
fn config_refuses_unsafe_credential_templates() {
    for (args, extra, want) in [
        (r#"["{ip}", "{creds.password}"]"#, "", "secret_in_argv"),
        (
            r#"["{ip}", "{creds.file}:{creds.password}"]"#,
            "secret_in_argv = true",
            "at most one",
        ),
        (r#"["{ip}"]"#, r#"secret_env = "PATH""#, "secret_env"),
        (r#"["{ip}"]"#, r#"secret_env = "ld_x""#, "secret_env"),
        (r#"["{ip}"]"#, "secret_in_argv = true", "never use"),
    ] {
        let text = format!(
            "[[actions]]\nid = \"u.x\"\nlabel = \"x\"\ntool = \"x\"\nclass = \"active\"\n\
             match = {{ any = true }}\nargs = {args}\n{extra}\n"
        );
        let e = user(&text).unwrap_err();
        assert!(e.message.contains(want), "{args} {extra}: {e}");
    }
    let env_only = "[[actions]]\nid = \"u.x\"\nlabel = \"x\"\ntool = \"x\"\nclass = \"active\"\n\
                    match = { any = true }\nargs = [\"{ip}\"]\nsecret_env = \"SMBPASS\"\n";
    let reg = user(env_only).unwrap();
    assert!(reg.get("u.x").unwrap().needs_credential());
}

/// S7: `cred_kinds` keeps an NTLM hash away from nxc's `-p` and a
/// password away from `-H`: only matching credentials are offered, and a
/// mismatched pick is refused with a reason.
#[test]
fn builtin_share_actions_take_only_their_credential_kind() {
    let reg = ActionRegistry::builtin().unwrap();
    let fx = Fixture::new(&reg);
    let h = host(&["192.0.2.20"], &[]);
    let smb = service("microsoft-ds", 445, false);
    let mut hash = cred(2, "alice", "CORP", &[]);
    hash.kind = CredKind::NtlmHash;
    let refs = [cred(1, "alice", "CORP", &[]), hash];
    let mut env = fx.env(&AlwaysAllow);
    env.creds = CredEnv {
        unavailable: None,
        refs: &refs,
        picked: None,
    };
    let rows = reg.actions_for(&smb, &h, &env);
    let row = |id: &str| rows.iter().find(|r| r.def.id == id).unwrap();
    let ids =
        |id: &str| -> Vec<CredentialId> { row(id).credentials.iter().map(|c| c.id).collect() };
    assert_eq!(ids("smb.nxc.shares.password"), [refs[0].id]);
    assert_eq!(ids("smb.nxc.shares.hash"), [refs[1].id]);

    // The password goes to -p as a file, the hash to -H, never in argv.
    for (id, pick, flag) in [
        ("smb.nxc.shares.password", refs[0].id, "-p"),
        ("smb.nxc.shares.hash", refs[1].id, "-H"),
    ] {
        env.creds.picked = Some(pick);
        let p = reg.prepare(id, &h, &smb, &env).unwrap();
        let args = &p.spec().args;
        let at = args.iter().position(|a| a == flag).unwrap();
        assert_eq!(args[at + 1], crate::creds::FILE_MARKER);
        assert!(!p.secret_in_argv());
        assert!(
            p.display_command().contains("«cred-file:cred "),
            "{}",
            p.display_command()
        );
        assert_eq!(p.credential().unwrap().file_args, [at + 1]);
    }

    // A mismatched pick is refused.
    env.creds.picked = Some(refs[0].id);
    let e = reg
        .prepare("smb.nxc.shares.hash", &h, &smb, &env)
        .unwrap_err();
    assert!(e.reason.to_string().contains("takes no password"), "{e}");

    // No credential of the kind: the row says which kind to add.
    let only_pw = [cred(1, "alice", "CORP", &[])];
    env.creds = CredEnv {
        unavailable: None,
        refs: &only_pw,
        picked: None,
    };
    let rows = reg.actions_for(&smb, &h, &env);
    let r = rows
        .iter()
        .find(|r| r.def.id == "smb.nxc.shares.hash")
        .unwrap();
    assert!(r.credentials.is_empty());
    assert_eq!(
        r.blocked_reason
            .as_ref()
            .map(ToString::to_string)
            .as_deref(),
        Some("needs a stored NTLM hash credential · add one in Target › Credentials")
    );

    // UX §15.17 #2: no credentials at all still names the kind.
    env.creds = CredEnv {
        unavailable: None,
        refs: &[],
        picked: None,
    };
    let rows = reg.actions_for(&smb, &h, &env);
    let r = rows
        .iter()
        .find(|r| r.def.id == "smb.nxc.shares.hash")
        .unwrap();
    assert_eq!(
        r.blocked_reason,
        Some(BlockReason::NoCredentialsOfKind(vec![CredKind::NtlmHash]))
    );
}

/// UX §15.17 #1: `Run ▸` keeps definition order within a class (the SMB
/// workflow), not label byte order.
#[test]
fn smb_rows_keep_the_file_order() {
    let reg = ActionRegistry::builtin().unwrap();
    let smb = service("microsoft-ds", 445, false);
    let labels: Vec<&str> = reg
        .matching(&smb)
        .iter()
        .filter(|d| d.tool == "nxc")
        .map(|d| d.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            "nxc: host info",
            "nxc: signing check",
            "nxc: null session",
            "nxc: guest session",
            "nxc: shares (null session)",
            "nxc: shares (password)",
            "nxc: shares (NTLM hash)",
        ]
    );
}

#[test]
fn cred_kinds_config_is_checked() {
    for (extra, want) in [
        ("cred_kinds = []", "is empty"),
        ("cred_kinds = [\"cookie\"]", "cred_kinds entries"),
    ] {
        let text = format!(
            "[[actions]]\nid = \"u.x\"\nlabel = \"x\"\ntool = \"x\"\nclass = \"active\"\n\
             match = {{ any = true }}\nargs = [\"{{ip}}\", \"{{creds.file}}\"]\n{extra}\n"
        );
        let e = user(&text).unwrap_err();
        assert!(e.message.contains(want), "{extra}: {e}");
    }
    let text = "[[actions]]\nid = \"u.x\"\nlabel = \"x\"\ntool = \"x\"\nclass = \"active\"\n\
                match = { any = true }\nargs = [\"{ip}\"]\ncred_kinds = [\"password\"]\n";
    assert!(user(text)
        .unwrap_err()
        .message
        .contains("uses no credential"));
    let a = "[[actions]]\nid = \"u.x\"\nlabel = \"x\"\ntool = \"x\"\nclass = \"active\"\n\
             match = { any = true }\nargs = [\"{ip}\", \"{creds.file}\"]\n";
    let b = format!("{a}cred_kinds = [\"ntlm-hash\"]\n");
    let fa = user(a).unwrap().get("u.x").unwrap().fingerprint.clone();
    let fb = user(&b).unwrap().get("u.x").unwrap().fingerprint.clone();
    assert_ne!(fa, fb, "the kinds are part of the fingerprint");
}

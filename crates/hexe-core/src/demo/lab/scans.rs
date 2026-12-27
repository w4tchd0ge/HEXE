//! What nmap, sslscan and subfinder would have printed about the example
//! engagement's network, for the ordinary importers. Only names under
//! `acme.example` and addresses reserved for documentation (RFC 5737,
//! RFC 3849); the one real address is the demo shop's on loopback.

use std::net::SocketAddr;

/// The networks the example engagement is about.
pub const NETWORKS: [&str; 3] = ["192.0.2.0/24", "198.51.100.0/24", "2001:db8::/32"];

/// The web front's address (the sslscan report is about it).
pub(super) const WEB: &str = "192.0.2.10";

/// `port/proto state service|product|version|extra`.
type Port = &'static str;

struct Machine {
    ip: &'static str,
    ip6: Option<&'static str>,
    name: &'static str,
    os: &'static str,
    ports: &'static [Port],
}

const MACHINES: &[Machine] = &[
    Machine {
        ip: WEB,
        ip6: Some("2001:db8::10"),
        name: "www.acme.example",
        os: "Linux 5.15",
        ports: &[
            "22/tcp filtered ssh|||",
            "80/tcp open http|nginx|1.22.1|",
            "443/tcp open https|nginx|1.22.1|",
            "8443/tcp closed https-alt|||",
        ],
    },
    Machine {
        ip: "192.0.2.20",
        ip6: None,
        name: "fs01.acme.example",
        os: "Microsoft Windows Server 2019",
        ports: &[
            "135/tcp open msrpc|Microsoft Windows RPC||",
            "139/tcp open netbios-ssn|Microsoft Windows netbios-ssn||",
            "445/tcp open microsoft-ds|||",
            "3389/tcp filtered ms-wbt-server|||",
            "5985/tcp open http|Microsoft HTTPAPI httpd|2.0|SSDP/UPnP",
        ],
    },
    Machine {
        ip: "192.0.2.25",
        ip6: Some("2001:db8::25"),
        name: "mail.acme.example",
        os: "Linux 6.1",
        ports: &[
            "25/tcp open smtp|Postfix smtpd||",
            "110/tcp closed pop3|||",
            "143/tcp open imap|Dovecot imapd||",
            "587/tcp open submission|Postfix smtpd||",
            "993/tcp open imaps|Dovecot imapd||",
        ],
    },
    Machine {
        ip: "192.0.2.30",
        ip6: None,
        name: "nas01.acme.example",
        os: "Linux 4.4",
        ports: &[
            "21/tcp open ftp|vsftpd|3.0.3|",
            "22/tcp open ssh|OpenSSH|8.2p1|protocol 2.0",
            "111/tcp open rpcbind||2-4|RPC #100000",
            "2049/tcp open nfs||3-4|RPC #100003",
            "5000/tcp open http|nginx||",
        ],
    },
    Machine {
        ip: "192.0.2.40",
        ip6: None,
        name: "db01.acme.example",
        os: "Linux 6.1",
        ports: &[
            "22/tcp open ssh|OpenSSH|9.2p1|protocol 2.0",
            "1433/tcp filtered ms-sql-s|||",
            "3306/tcp closed mysql|||",
            "5432/tcp open postgresql|PostgreSQL DB|15.0 - 15.3|",
        ],
    },
    Machine {
        ip: "192.0.2.61",
        ip6: None,
        name: "printer-2f.acme.example",
        os: "",
        ports: &[
            "80/tcp open http|||",
            "515/tcp open printer|||",
            "9100/tcp open jetdirect|||",
        ],
    },
    Machine {
        ip: "198.51.100.53",
        ip6: None,
        name: "ns1.acme.example",
        os: "",
        ports: &[
            "22/tcp filtered ssh|||",
            "53/tcp open domain|ISC BIND|9.18.12|",
            "53/udp open domain|ISC BIND|9.18.12|",
        ],
    },
];

fn port_xml(spec: &str) -> Option<String> {
    let mut cols = spec.splitn(3, ' ');
    let (port, proto) = cols.next()?.split_once('/')?;
    let state = cols.next()?;
    let mut svc = cols.next()?.split('|');
    let name = svc.next()?;
    let mut attrs = String::new();
    for (key, value) in ["product", "version", "extrainfo"].iter().zip(svc) {
        if !value.is_empty() {
            attrs.push_str(&format!(" {key}=\"{value}\""));
        }
    }
    let tunnel = if name == "https" || name == "imaps" {
        " tunnel=\"ssl\""
    } else {
        ""
    };
    let reason = match state {
        "open" => "syn-ack",
        "closed" => "conn-refused",
        _ => "no-response",
    };
    Some(format!(
        "<port protocol=\"{proto}\" portid=\"{port}\"><state state=\"{state}\" reason=\"{reason}\" \
reason_ttl=\"0\"/><service name=\"{name}\"{attrs}{tunnel} method=\"probed\" conf=\"10\"/></port>\n"
    ))
}

fn host_xml(ip: &str, ip6: Option<&str>, name: &str, os: &str, ports: &str, at: i64) -> String {
    let six = ip6
        .map(|a| format!("<address addr=\"{a}\" addrtype=\"ipv6\"/>\n"))
        .unwrap_or_default();
    let names = if name.is_empty() {
        String::new()
    } else {
        format!("<hostname name=\"{name}\" type=\"PTR\"/>\n")
    };
    let os = if os.is_empty() {
        String::new()
    } else {
        format!("<os><osmatch name=\"{os}\" accuracy=\"96\" line=\"1\"></osmatch></os>\n")
    };
    format!(
        "<host starttime=\"{at}\" endtime=\"{end}\"><status state=\"up\" reason=\"syn-ack\" \
reason_ttl=\"0\"/>\n<address addr=\"{ip}\" addrtype=\"ipv4\"/>\n{six}<hostnames>\n{names}\
</hostnames>\n<ports>{ports}</ports>\n{os}</host>\n",
        end = at + 41
    )
}

fn report(args: &str, hosts: &str, up: usize, at: i64) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE nmaprun>\n\
<nmaprun scanner=\"nmap\" args=\"{args}\" start=\"{at}\" version=\"7.94\" xmloutputversion=\"1.05\">\n\
{hosts}<runstats><finished time=\"{end}\" elapsed=\"64.00\" exit=\"success\"/>\
<hosts up=\"{up}\" down=\"0\" total=\"{up}\"/></runstats>\n</nmaprun>\n",
        end = at + 64
    )
    .into_bytes()
}

/// The network scan somebody ran before this engagement's project began.
pub(super) fn network(at: i64) -> Vec<u8> {
    let hosts: String = MACHINES
        .iter()
        .map(|m| {
            let ports: String = m.ports.iter().filter_map(|p| port_xml(p)).collect();
            host_xml(m.ip, m.ip6, m.name, m.os, &ports, at)
        })
        .collect();
    let args = "nmap -sV -O -oX example-nmap.xml 192.0.2.0/24 198.51.100.53";
    report(args, &hosts, MACHINES.len(), at)
}

/// The scan of the demo shop itself.
pub(super) fn shop(shop: SocketAddr, at: i64) -> Vec<u8> {
    let ports = format!(
        "<port protocol=\"tcp\" portid=\"{}\"><state state=\"open\" reason=\"syn-ack\" \
reason_ttl=\"0\"/><service name=\"http\" product=\"Acme demo shop\" version=\"2.4\" \
method=\"probed\" conf=\"10\"/></port>\n",
        shop.port()
    );
    let host = host_xml(&shop.ip().to_string(), None, "", "", &ports, at);
    let args = format!("nmap -sV -p {} -oX - {}", shop.port(), shop.ip());
    report(&args, &host, 1, at)
}

/// subfinder's `-oJ` lines.
pub(super) fn names() -> String {
    [
        "www",
        "mail",
        "ns1",
        "shop-staging",
        "vpn",
        "git",
        "careers",
    ]
    .iter()
    .map(|n| {
        format!(
            "{{\"host\":\"{n}.acme.example\",\"input\":\"acme.example\",\"source\":\"example\"}}\n"
        )
    })
    .collect()
}

/// sslscan's `--xml=-` report on the web front: one old protocol, a
/// certificate that has expired.
pub(super) fn tls() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<document title=\"SSLScan Results\" version=\"2.0.15\">\n\
 <ssltest host=\"{WEB}\" sniname=\"www.acme.example\" port=\"443\">\n\
  <protocol type=\"ssl\" version=\"3\" enabled=\"0\" />\n\
  <protocol type=\"tls\" version=\"1.0\" enabled=\"1\" />\n\
  <protocol type=\"tls\" version=\"1.2\" enabled=\"1\" />\n\
  <protocol type=\"tls\" version=\"1.3\" enabled=\"1\" />\n\
  <renegotiation supported=\"0\" secure=\"1\" />\n\
  <compression supported=\"0\" />\n\
  <cipher status=\"preferred\" sslversion=\"TLSv1.3\" bits=\"256\" cipher=\"TLS_AES_256_GCM_SHA384\" id=\"0x1302\" strength=\"strong\" />\n\
  <cipher status=\"accepted\" sslversion=\"TLSv1.2\" bits=\"128\" cipher=\"ECDHE-RSA-AES128-GCM-SHA256\" id=\"0xC02F\" strength=\"strong\" />\n\
  <cipher status=\"accepted\" sslversion=\"TLSv1.0\" bits=\"112\" cipher=\"DES-CBC3-SHA\" id=\"0x000A\" strength=\"medium\" />\n\
  <certificates>\n   <certificate type=\"short\">\n\
    <signature-algorithm>sha256WithRSAEncryption</signature-algorithm>\n\
    <pk error=\"false\" type=\"RSA\" bits=\"2048\" />\n\
    <subject>www.acme.example</subject>\n\
    <altnames>DNS:www.acme.example, DNS:shop-staging.acme.example</altnames>\n\
    <issuer>Acme Example CA (made up)</issuer>\n\
    <self-signed>false</self-signed>\n\
    <not-valid-before>Aug 11 00:00:00 2025 GMT</not-valid-before>\n\
    <not-valid-after>Aug 11 00:00:00 2026 GMT</not-valid-after>\n\
    <expired>true</expired>\n\
   </certificate>\n  </certificates>\n </ssltest>\n</document>\n"
    )
}

/// ffuf's `-of json` report on the shop: paths the recorded session never
/// asks for, so the Map shows them as found by a tool only.
pub(super) fn paths(shop: SocketAddr) -> String {
    let origin = format!("http://{}:{}", shop.ip(), shop.port());
    let host = format!("{}:{}", shop.ip(), shop.port());
    let hits: Vec<serde_json::Value> = [
        ("backup", 200, 118, "text/html"),
        ("api/v2/health", 503, 57, "application/json"),
        ("legacy/export", 403, 210, "text/html"),
        ("api/v1/export.old", 401, 96, "text/plain"),
        ("static/uploads", 301, 0, "text/html"),
    ]
    .iter()
    .enumerate()
    .map(|(i, (word, status, length, kind))| {
        serde_json::json!({
            "input": { "FUZZ": word }, "position": i + 1, "status": status,
            "length": length, "words": length / 9, "lines": length / 30,
            "content-type": kind, "redirectlocation": "", "resultfile": "",
            "url": format!("{origin}/{word}"), "host": host,
        })
    })
    .collect();
    serde_json::json!({
        "commandline": format!("ffuf -u {origin}/FUZZ -w common.txt -of json"),
        "time": "2026-11-16T10:20:00+00:00",
        "results": hits,
        "config": {},
    })
    .to_string()
}

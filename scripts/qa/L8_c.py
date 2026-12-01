"""Quoted-header-name variants: which leak into the project DB."""
exec(open(__import__("os").path.join(__import__("os").path.dirname(__import__("os").path.abspath(__file__)), "L8_lib.py")).read())
PORT = freeport()
h = l8boot(24, 80)
nmap_xml(J + "/scan.xml", [(PORT, "http", False)])
to_services(h); import_file(h, J + "/scan.xml")
B = "http://127.0.0.1:%d" % PORT
V = {
 "Q1_dq_inner": r'''-H '"X-Auth-Token": Q1VAL' ''',
 "Q2_esc": r'''-H "\"X-Auth-Token\": Q2VAL" ''',
 "Q3_sq_in_dq": r'''-H "'X-Auth-Token': Q3VAL" ''',
 "Q4_name_quoted_only": r'''-H "\"Authorization\": Q4VAL" ''',
 "Q5_spaces": r'''-H "X-Session-Token :  Q5VAL" ''',
 "Q6_tab": "-H $'X-Session-Token:\\tQ6VAL' ",
 "Q7_lowercase": r'''-H "x-session-token: Q7VAL" ''',
 "Q8_noSpace_eq": r'''-H=X-Session-Token:Q8VAL ''',
 "Q9_cookie_hdr": r'''-H "Cookie: a=Q9VAL" ''',
 "Q10_cookieeq": r'''-cookie=sid=Q10VAL ''',
 "Q11_data_json": r'''-d '{"password":"Q11VAL"}' ''',
 "Q12_dataraw": r'''-d "token=Q12VAL" ''',
 "Q13_query_url": r'''-u http://127.0.0.1:1/FUZZ?access_token=Q13VAL&x=1 ''',
 "Q14_Hjoined": r'''-HX-Session-Token:Q14VAL ''',
 "Q15_fragment": r'''-u http://127.0.0.1:1/FUZZ#Q15VAL ''',
 "Q16_ua": r'''-H "User-Agent: Q16VAL" ''',
 "Q17_bearer_val": r'''-H "X-Foo: Bearer Q17VAL" ''',
 "Q18_jwt": r'''-H "X-Foo: eyJhbGciOiJIUzI1NiJ9.Q18VAL.sig" ''',
 "Q19_dd": r'''--header "X-Session-Token: Q19VAL" ''',
 "Q20_data_raw": r'''--data-raw "secret=Q20VAL" ''',
 "Q21_replay_proxy": r'''-replay-proxy http://u:Q21VAL@127.0.0.1:8080 ''',
}
cmd = "ffuf -w /x " + " ".join(V.values())
ffuf_json(J + "/q.json", cmd, [B + "/admin"])
prompt_import(h, J + "/q.json", 2.0)
h.send(b"\x11", .5); h.send(b"\r", 1.5)
blob = scan_db_bytes()
for k, v in V.items():
    tok = [t for t in re.findall(r"Q\d+VAL", v)]
    for t in tok:
        print(k, t, "LEAK" if t.encode() in blob else "ok")

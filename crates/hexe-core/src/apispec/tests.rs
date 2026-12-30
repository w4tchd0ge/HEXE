//! What a description becomes, and what a hostile one cannot do.

use proptest::prelude::*;
use serde_json::json;

use super::example::{MAX_KEPT, MAX_PARAM, MAX_PARAM_TEXT, MAX_STEPS};
use super::*;
use crate::recast::template::UrlSpot;

const YAML: &str = r##"
openapi: 3.0.3
info: {title: Shop API, version: "1.10"}
servers:
  - url: https://{env}.shop.example:{port}/v1
    variables:
      env: {default: api}
      port: {default: 8443}
  - url: /v1
security:
  - bearer: []
paths:
  /users/{id}:
    parameters:
      - {name: id, in: path, required: true, schema: {type: integer}, example: 42}
    get:
      summary: One user
      parameters:
        - {name: fields, in: query, schema: {type: array, items: {type: string}}, example: [name, mail]}
        - {name: X-Trace, in: header, schema: {type: string, format: uuid}}
      responses:
        "200": {description: ok, content: {application/json: {}}}
    put:
      security: [{key: []}]
      requestBody:
        content:
          application/xml: {schema: {type: string}}
          application/json:
            schema: {$ref: "#/components/schemas/User"}
      responses: {}
  /login:
    post:
      security: []
      requestBody:
        content:
          application/x-www-form-urlencoded:
            schema:
              type: object
              properties:
                user: {type: string, default: "a b&c"}
                pass: {type: string, format: password}
  /avatar:
    post:
      servers: [{url: https://files.shop.example}]
      requestBody:
        content:
          multipart/form-data:
            schema:
              type: object
              properties:
                file: {type: string, format: binary}
                note: {type: string}
components:
  securitySchemes:
    bearer: {type: http, scheme: bearer}
    key: {type: apiKey, in: header, name: X-API-Key}
  schemas:
    User:
      type: object
      properties:
        id: {type: integer, readOnly: true}
        name: {type: string, example: Ada}
        role: {type: string, enum: [user, admin]}
        manager: {$ref: "#/components/schemas/User"}
        tags: {type: array, items: {type: string}}
        address: {$ref: "https://schemas.example/address.json"}
"##;

fn op<'a>(d: &'a ApiDescription, method: &str, path: &str) -> &'a Operation {
    d.operations
        .iter()
        .find(|o| o.method == method && o.path == path)
        .unwrap()
}

fn built(d: &ApiDescription, method: &str, path: &str) -> (String, Vec<String>) {
    let o = op(d, method, path);
    let spot = UrlSpot::for_url(&format!("https://shop.example/v1{path}"), None).unwrap();
    let b = build(method, &spot, &o.sketch);
    let text = String::from_utf8(b.request.as_bytes().to_vec()).unwrap();
    let points = b
        .points
        .iter()
        .map(|r| text[r.clone()].to_owned())
        .collect();
    (text, points)
}

#[test]
fn a_yaml_description_becomes_ready_requests() {
    let d = parse(YAML.as_bytes()).unwrap();
    assert_eq!(
        (d.title.as_str(), d.version.as_str(), d.format.as_str()),
        ("Shop API", "1.10", "OpenAPI 3.0.3")
    );
    assert_eq!(d.servers, ["https://api.shop.example:8443/v1", "/v1"]);
    assert_eq!(d.operations.len(), 4);
    assert_eq!(op(&d, "GET", "/users/{id}").summary, "One user");
    assert_eq!((d.notes.remote_refs, d.notes.own_servers), (1, 1));

    let (get, points) = built(&d, "GET", "/users/{id}");
    assert_eq!(
        get,
        "GET /v1/users/42?fields=name&fields=mail HTTP/1.1\r\nHost: shop.example\r\n\
         Accept: application/json\r\nAuthorization: Bearer TOKEN_HERE\r\n\
         X-Trace: 00000000-0000-4000-8000-000000000001\r\n\r\n"
    );
    assert_eq!(points, ["42", "name", "mail"]);

    let (put, points) = built(&d, "PUT", "/users/{id}");
    let (head, body) = put.split_once("\r\n\r\n").unwrap();
    assert!(head.contains("\r\nX-API-Key: API_KEY_HERE\r\n"), "{head}");
    assert!(!head.contains("Authorization"), "{head}");
    assert!(head.ends_with(&format!("Content-Length: {}", body.len())));
    // The cycle and the remote part are left out, not guessed.
    assert_eq!(
        serde_json::from_str::<Value>(body).unwrap(),
        json!({"name":"Ada","role":"user","tags":["string"]})
    );
    assert_eq!(points, ["42", "Ada", "user", "string"]);

    let (login, points) = built(&d, "POST", "/login");
    assert!(
        login.ends_with("\r\n\r\nuser=a%20b%26c&pass=password"),
        "{login}"
    );
    assert!(!login.contains("Authorization"));
    assert_eq!(points, ["a%20b%26c", "password"]);

    let (avatar, points) = built(&d, "POST", "/avatar");
    assert!(
        avatar.contains("name=\"file\"; filename=\"example.txt\""),
        "{avatar}"
    );
    assert_eq!(points, ["string", "string"]);
}

#[test]
fn json_and_openapi_3_1() {
    let d = parse(
        json!({
            "openapi": "3.1.0",
            "info": {"title": "T"},
            "paths": {
                "/a b/{user id}": {"post": {
                    "parameters": [
                        {"name":"user id","in":"path","schema":{"type":["null","string"],"examples":["x/y"]}},
                        {"name":"f","in":"query","style":"deepObject","schema":{"type":"object","properties":{"n":{"const":7}}}},
                        {"name":"sid","in":"cookie","schema":{"type":"string"}}
                    ],
                    "requestBody": {"$ref":"#/components/requestBodies/B"}
                }}
            },
            "components": {"requestBodies": {"B": {"content": {"application/json": {
                "schema": {"allOf":[{"type":"object","properties":{"a":{"type":"boolean"}}},
                                    {"oneOf":[{"type":"null"},{"type":"object","properties":{"b":{"type":"number","minimum":5}}}]}]}
            }}}}}
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    let (text, points) = built(&d, "POST", "/a%20b/{user%20id}");
    assert!(
        text.starts_with("POST /v1/a%20b/x%2Fy?f%5Bn%5D=7 HTTP/1.1\r\n"),
        "{text}"
    );
    assert!(text.contains("\r\nCookie: sid=string\r\n"), "{text}");
    let body = text.split_once("\r\n\r\n").unwrap().1;
    assert_eq!(
        serde_json::from_str::<Value>(body).unwrap(),
        json!({"a":true,"b":5})
    );
    assert_eq!(points, ["x%2Fy", "7", "true", "5"]);
}

#[test]
fn swagger_2_in_both_forms() {
    let text = r##"
swagger: 2.0
info: {title: Old, version: 1}
host: old.example
basePath: /api
schemes: [http, https, ws]
consumes: [application/json]
securityDefinitions: {q: {type: apiKey, in: query, name: key}}
security: [{q: []}]
paths:
  /pets:
    get:
      parameters:
        - {name: ids, in: query, type: array, items: {type: integer}, collectionFormat: csv, default: [1, 2]}
    post:
      parameters:
        - {in: body, name: pet, schema: {$ref: "#/definitions/Pet"}}
  /upload:
    post:
      consumes: [multipart/form-data]
      parameters:
        - {in: formData, name: doc, type: file}
        - {in: formData, name: n, type: integer, minimum: 3}
definitions:
  Pet: {type: object, properties: {name: {type: string}}}
"##;
    let yaml = parse(text.as_bytes()).unwrap();
    let as_json = yaml::parse(text).unwrap().to_string();
    assert_eq!(parse(as_json.as_bytes()).unwrap(), yaml);
    // UTF-16 with a byte order mark is a file from Windows, not junk.
    let mut wide = vec![0xff, 0xfe];
    wide.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(parse(&wide).unwrap(), yaml);

    assert_eq!(yaml.format, "Swagger 2.0");
    assert_eq!(
        yaml.servers,
        ["http://old.example/api", "https://old.example/api"]
    );
    let (get, points) = built(&yaml, "GET", "/pets");
    assert!(
        get.starts_with("GET /v1/pets?key=API_KEY_HERE&ids=1%2C2 HTTP"),
        "{get}"
    );
    assert_eq!(points, ["1%2C2"]);
    assert!(built(&yaml, "POST", "/pets")
        .0
        .ends_with("{\n  \"name\": \"string\"\n}"));
    let up = built(&yaml, "POST", "/upload").0;
    assert!(up.contains("name=\"doc\"; filename="), "{up}");
    assert!(up.contains("name=\"n\"\r\n\r\n3\r\n"), "{up}");
}

#[test]
fn no_value_of_the_file_adds_a_header_line() {
    let bad = "x\r\nEvil: 1\u{0}";
    let d = parse(
        json!({
            "openapi": "3.0.0",
            "security": [{"k": []}, {}],
            "components": {"securitySchemes": {"k": {"type":"apiKey","in":"header","name":"A\r\nEvil"}}},
            "paths": {"/p/{a}\r\nEvil: 1": {"post": {
                "parameters": [
                    {"name":"a","in":"path","example":bad},
                    {"name":bad,"in":"query","example":bad},
                    {"name":"X-Ok","in":"header","example":bad},
                    {"name":bad,"in":"header","example":"1"},
                    {"name":"Host","in":"header","example":"evil"},
                    {"name":"Content-Length","in":"header","example":"0"},
                    {"name":"Transfer-Encoding","in":"header","example":"chunked"},
                    {"name":"c","in":"cookie","example":bad}
                ],
                "requestBody": {"content": {
                    "application/json\r\nEvil: 1": {"example": 1},
                    "text/plain": {"example": bad}
                }}
            }}}
        })
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    let o = &d.operations[0];
    let spot = UrlSpot::for_url(&format!("http://a.example{}", o.path), None).unwrap();
    let b = build(o.method, &spot, &o.sketch);
    let text = String::from_utf8(b.request.as_bytes().to_vec()).unwrap();
    let head = text.split_once("\r\n\r\n").unwrap().0;
    assert!(!head.contains("\nEvil"), "{head}");
    let names: Vec<&str> = head
        .lines()
        .skip(1)
        .filter_map(|l| l.split(':').next())
        .collect();
    assert_eq!(
        names,
        [
            "Host",
            "Accept",
            "X-Ok",
            "Cookie",
            "Content-Type",
            "Content-Length"
        ]
    );
    assert!(head.contains("Host: a.example"));
}

/// A cast fills `{{name}}` from the project's variables: a file that asks
/// for one would have the user send a secret to its server.
#[test]
fn a_file_cannot_name_a_project_variable() {
    let v = "a{{token}}b{{{token}}}";
    for media in ["application/json", "text/plain", "application/xml"] {
        let doc = json!({"openapi":"3.0.0","paths":{"/{{token}}/{{token}/{{x": {"post": {
            "parameters": [
                {"name":"token","in":"path","example":v},
                {"name":"{{token}}","in":"query","example":v},
                {"name":"X-A","in":"header","example":v},
                {"name":"{{token}}","in":"cookie","example":v}
            ],
            "requestBody": {"content": {media: {"example": {"k": v}}}}
        }}}});
        let d = parse(doc.to_string().as_bytes()).unwrap();
        let o = &d.operations[0];
        let spot = UrlSpot::for_url(&format!("http://a.example{}", o.path), None).unwrap();
        let b = build(o.method, &spot, &o.sketch);
        let text = String::from_utf8(b.request.as_bytes().to_vec()).unwrap();
        assert!(!text.contains("{{"), "{text}");
        if media == "application/json" {
            let body = text.split_once("\r\n\r\n").unwrap().1;
            assert_eq!(serde_json::from_str::<Value>(body).unwrap()["k"], v);
        }
    }
}

#[test]
fn schemas_that_fan_out_cost_a_fixed_amount() {
    // Each schema has ten properties of every schema: 10^8 leaves unbounded.
    let mut schemas = serde_json::Map::new();
    for i in 0..10 {
        let props: serde_json::Map<_, _> = (0..10)
            .map(|j| {
                (
                    format!("p{j}"),
                    json!({"$ref": format!("#/components/schemas/S{j}")}),
                )
            })
            .collect();
        schemas.insert(format!("S{i}"), json!({"properties": props}));
    }
    let mut paths = serde_json::Map::new();
    for i in 0..6_000 {
        let body =
            json!({"content":{"application/json":{"schema":{"$ref":"#/components/schemas/S0"}}}});
        paths.insert(format!("/{i}"), json!({"post": {"requestBody": body}}));
    }
    let doc = json!({"openapi":"3.0.0","paths":paths,"components":{"schemas":schemas}});
    let t = std::time::Instant::now();
    let d = parse(doc.to_string().as_bytes()).unwrap();
    assert_eq!(d.operations.len(), MAX_OPERATIONS);
    assert_eq!(d.notes.over_cap, 1_000);
    assert!(t.elapsed().as_secs() < 60, "{:?}", t.elapsed());
}

/// Control and bidi characters of a path never reach the Map as such.
#[test]
fn a_path_is_plain_printable_text() {
    let path = "/a\u{1b}[31m\u{202e}\n\u{7}é/{i\u{1b}d}";
    let doc = json!({"openapi":"3.0.0","paths":{path: {"get": {}}}});
    let d = parse(doc.to_string().as_bytes()).unwrap();
    let got = &d.operations[0].path;
    assert!(got.bytes().all(|b| b.is_ascii_graphic()), "{got:?}");
    assert!(got.starts_with("/a%1B"), "{got:?}");
}

/// Schemas that hold each other, and a parameter that is itself, end.
#[test]
fn ref_cycles_end() {
    let d = parse(
        json!({"openapi":"3.0.0","paths":{"/a": {"post": {
            "parameters": [{"$ref": "#/components/parameters/P"}],
            "requestBody": {"content": {"application/json": {
                "schema": {"$ref": "#/components/schemas/A"}}}}
        }}},"components":{
            "parameters": {"P": {"$ref": "#/components/parameters/P"}},
            "schemas": {
                "A": {"properties": {"n": {"example": 1}, "b": {"$ref": "#/components/schemas/B"}}},
                "B": {"properties": {"a": {"$ref": "#/components/schemas/A"}}}
            }}})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    let (text, _) = built(&d, "POST", "/a");
    assert!(
        text.contains("\"n\":1") || text.contains("\"n\": 1"),
        "{text}"
    );
    assert!(text.len() < 500, "{text}");
}

/// Nesting over the limit is refused in both notations.
#[test]
fn deep_nesting_is_refused() {
    let n = MAX_DEPTH + 10;
    let json = format!("{}{}", "[".repeat(n), "]".repeat(n));
    assert_eq!(parse(json.as_bytes()), Err(ApiSpecError::TooDeep));
    let yaml = "- ".repeat(n);
    assert_eq!(parse(yaml.as_bytes()), Err(ApiSpecError::TooDeep));
}

/// A `$ref` to a file that exists or an address that listens is counted;
/// neither is opened.
#[test]
fn a_remote_ref_reads_no_file_and_opens_no_connection() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("part.json");
    std::fs::write(&file, r#"{"example":"CANARY-FROM-DISK"}"#).unwrap();
    let net = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    net.set_nonblocking(true).unwrap();
    let port = net.local_addr().unwrap().port();
    let path = file.to_string_lossy();
    let refs = [
        path.to_string(),
        format!("file://{path}"),
        format!("{path}#/example"),
        format!("http://127.0.0.1:{port}/part.json"),
    ];
    let params: Vec<_> = refs
        .iter()
        .enumerate()
        .map(|(i, r)| json!({"name": format!("q{i}"), "in": "query", "schema": {"$ref": r}}))
        .collect();
    let doc = json!({"openapi":"3.0.0","paths":{"/a": {"get": {"parameters": params}}}});
    let d = parse(doc.to_string().as_bytes()).unwrap();
    assert_eq!(d.notes.remote_refs, refs.len());
    assert!(!format!("{d:?}").contains("CANARY"));
    let err = net.accept().unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::WouldBlock);
}

/// The memory a sketch holds: its text, and the strings themselves.
fn held(s: &Sketch) -> usize {
    let one = std::mem::size_of::<String>();
    let pairs = s.query.iter().chain(&s.headers);
    s.path.iter().map(|v| v.capacity() + one).sum::<usize>()
        + pairs
            .map(|(k, v)| k.capacity() + v.capacity() + 2 * one)
            .sum::<usize>()
        + s.body.as_ref().map_or(0, String::capacity)
}

/// `doc` read, with what it cost, after checking what every file must keep
/// to: the text held for all operations and for each, and the work.
fn bounded(doc: &Value) -> (ApiDescription, Spent) {
    let (d, spent) = read(doc).unwrap();
    let sketches: usize = d.operations.iter().map(|o| held(&o.sketch)).sum();
    let paths: usize = d.operations.iter().map(|o| o.path.len()).sum();
    // `1` for a path value and a request's own headers are always kept.
    let fixed = d.operations.len() * 4 * 1024;
    assert!(sketches <= MAX_KEPT + fixed, "{sketches} bytes held");
    assert!(paths <= d.operations.len() * MAX_PATH);
    for o in &d.operations {
        let n = held(&o.sketch);
        // Twice: a string may hold room it does not use.
        assert!(n <= 2 * (MAX_PARAM_TEXT + 20 * 1024), "{n} bytes in one");
    }
    assert!(spent.steps <= MAX_STEPS && spent.kept <= MAX_KEPT);
    (d, spent)
}

/// One example used by every property of a schema used by every parameter:
/// 31 KB that became 780 MB.
#[test]
fn a_shared_example_is_kept_once_per_limit_not_per_use() {
    let props: serde_json::Map<_, _> = (0..499)
        .map(|i| (format!("p{i}"), json!({"$ref": "#/components/schemas/E"})))
        .collect();
    let params: Vec<_> = (0..100)
        .map(|i| {
            json!({"name": format!("X-{i}"), "in": "header",
                        "schema": {"$ref": "#/components/schemas/S"}})
        })
        .collect();
    let doc = json!({"openapi":"3.0.0","paths":{"/a": {"get": {"parameters": params}}},
    "components":{"schemas":{
        "S": {"properties": props},
        "E": {"type": "string", "example": "x".repeat(16 * 1024)}
    }}});
    assert!(doc.to_string().len() < 50_000);
    let (d, _) = bounded(&doc);
    let o = &d.operations[0];
    assert!(held(&o.sketch) < 2 * MAX_PARAM_TEXT, "{}", held(&o.sketch));
    // The first ones are there, the others are counted.
    let kept = o.sketch.headers.len() - 1;
    assert!(kept > 0, "{:?}", d.notes);
    assert_eq!(kept + d.notes.params_left_out, 100);
    assert!(o
        .sketch
        .headers
        .iter()
        .all(|(_, v)| v.len() <= 8 * MAX_PARAM));
    assert!(d.notes.incomplete);
}

/// One path item with long examples used by many paths: 1.6 MB that ran out
/// of 5 GB.
#[test]
fn a_shared_path_item_costs_its_text_once_per_limit_not_per_path() {
    let params = |len: usize| -> Vec<_> {
        (0..100)
            .map(|i| json!({"name": format!("q{i}"), "in": "query", "example": "x".repeat(len)}))
            .collect()
    };
    for len in [16 * 1024, MAX_PARAM, 0] {
        let mut item = json!({"parameters": params(len)});
        for (key, _) in METHODS {
            item[key] = json!({});
        }
        let paths: serde_json::Map<_, _> = (0..625)
            .map(|i| (format!("/{i}"), json!({"$ref": "#/components/pathItems/I"})))
            .collect();
        let doc = json!({"openapi":"3.1.0","paths":paths,"components":{"pathItems":{"I":item}}});
        let (d, spent) = bounded(&doc);
        assert_eq!(d.operations.len(), 625 * METHODS.len());
        assert_eq!(d.notes.incomplete, len > 0, "{len}");
        let kept: usize = d.operations.iter().map(|o| o.sketch.query.len()).sum();
        assert_eq!(kept + d.notes.params_left_out, d.operations.len() * 100);
        assert!(!d.operations[0].sketch.query.is_empty());
        if len == MAX_PARAM {
            assert!(spent.kept > MAX_KEPT / 2, "charged: {spent:?}");
        }
    }
}

/// Examples and choices that do not fit are looked at on every visit of
/// their schema: 153 KB that took 26 seconds.
#[test]
fn examples_that_do_not_fit_are_work_too() {
    let long = json!(vec![0; 501]);
    let nested = json!([vec![0; 400], vec![0; 400]]);
    for (key, big) in [
        ("examples", &long),
        ("enum", &long),
        ("examples", &nested),
        ("enum", &nested),
    ] {
        let props: serde_json::Map<_, _> = (0..499)
            .map(|i| (format!("p{i}"), json!({"$ref": "#/components/schemas/E"})))
            .collect();
        let paths: serde_json::Map<_, _> = (0..500)
            .map(|i| {
                let body = json!({"content":{"application/json":{
                    "schema":{"$ref":"#/components/schemas/S"}}}});
                (format!("/{i}"), json!({"post": {"requestBody": body}}))
            })
            .collect();
        let doc = json!({"openapi":"3.0.0","paths":paths,"components":{"schemas":{
            "S": {"properties": props},
            "E": {"type": "string", key: vec![big; 50]}
        }}});
        let (d, spent) = bounded(&doc);
        // Each visit costs its 50 looks, so the budget ends the reading.
        assert_eq!(spent.steps, MAX_STEPS);
        assert!(d.notes.incomplete);
        assert_eq!(d.operations.len(), 500);
        let first = d.operations[0].sketch.body.as_deref().unwrap();
        assert!(first.contains("\"p0\": \"string\""), "{first}");
    }
}

/// A path of nothing but parameters: 9.8 MB that became 2.4 GB.
#[test]
fn a_long_path_and_its_parameters_are_limited() {
    let methods = METHODS.map(|(k, _)| format!("    {k}: {{}}\n")).concat();
    let text = |path: &str| {
        format!("openapi: 3.0.0\npaths:\n  ? \"{path}\"\n  :\n{methods}  /b: {{get: {{}}}}\n")
    };
    let d = parse(text(&format!("/{}", "{}".repeat(4_900_000))).as_bytes()).unwrap();
    assert_eq!((d.operations.len(), d.notes.long_paths), (1, 8));
    // Escapes count: what is stored is what is limited.
    let d = parse(text(&format!("/{}", "é".repeat(MAX_PATH / 4))).as_bytes()).unwrap();
    assert_eq!((d.operations.len(), d.notes.long_paths), (1, 8));

    let path = format!("/{}", "{}".repeat(1_000));
    let (d, _) = bounded(&yaml::parse(&text(&path)).unwrap());
    assert_eq!((d.operations.len(), d.notes.long_paths), (9, 0));
    assert_eq!(d.operations[0].sketch.path.len(), MAX_PARAMS);
    assert_eq!(d.notes.params_left_out, 8 * 900);

    // One long value, used by every parameter of the path.
    let doc = json!({"openapi":"3.0.0","paths":{format!("/{}", "{a}".repeat(100)): {"get": {
        "parameters": [{"name":"a","in":"path","example":"x".repeat(MAX_PARAM)}]}}}});
    let (d, _) = bounded(&doc);
    let values = &d.operations[0].sketch.path;
    assert_eq!((values.len(), values[0].len()), (100, MAX_PARAM));
    assert_eq!(values[99], "1");
    assert!(d.notes.params_left_out > 80);

    // Parameters: the operation's and the path item's count together.
    let some = |from: usize| -> Vec<_> {
        (from..from + 80)
            .map(|i| json!({"name": format!("q{i}"), "in": "query"}))
            .collect()
    };
    let doc = json!({"openapi":"3.0.0","paths":{"/a": {
        "parameters": some(40), "get": {"parameters": some(0)}}}});
    let (d, _) = bounded(&doc);
    assert_eq!(d.operations[0].sketch.query.len(), MAX_PARAMS);
    assert_eq!(d.notes.params_left_out, 20);
}

/// Other text and lists that every operation can point at.
#[test]
fn nothing_shared_is_worked_through_for_every_operation() {
    let long = "s".repeat(1_000_000);
    let blank = " ".repeat(1_000_000);
    let read_only: serde_json::Map<_, _> = (0..20_000)
        .map(|i| (format!("r{i}"), json!({"readOnly": true})))
        .collect();
    let item = |schema: Value, media: &str| json!({"post": {"summary": blank, "requestBody": {"content": {media: {"schema": schema}}}}});
    let read = |item: Value, more: Value| {
        let paths: serde_json::Map<_, _> = (0..MAX_OPERATIONS)
            .map(|i| (format!("/{i}"), json!({"$ref": "#/components/pathItems/I"})))
            .collect();
        let mut doc =
            json!({"openapi":"3.1.0","paths":paths,"components":{"pathItems":{"I":item}}});
        for (k, v) in more.as_object().into_iter().flatten() {
            doc["components"][k] = v.clone();
        }
        doc["security"] = json!([{"k": [], (long.clone()): []}]);
        let (d, spent) = bounded(&doc);
        assert_eq!(d.operations.len(), MAX_OPERATIONS);
        assert_eq!(d.operations[0].summary, "");
        (d, spent)
    };
    // A long scheme name, and a long element name.
    let schemes = json!({"securitySchemes": {"k": {"type": "http", "scheme": long}}});
    let xml = json!({"type": "string", "xml": {"name": long}, "properties": {"a": {}}});
    let (d, _) = read(item(xml, "application/xml"), schemes);
    let body = d.operations[0].sketch.body.as_deref().unwrap();
    assert!(body.contains("<item><a>"), "{body}");
    // Properties a request does not send, and parts that say nothing.
    for schema in [
        json!({"properties": read_only}),
        json!({"allOf": vec![json!(false); 20_000]}),
        json!({"$ref": format!("https://a.example/{long}")}),
    ] {
        let (d, spent) = read(item(schema, "application/json"), json!({}));
        assert!(d.notes.incomplete);
        assert!(spent.steps > MAX_STEPS / 4, "{spent:?}");
    }
}

/// When examples used up the work, path items behind a `$ref` still open.
#[test]
fn no_operation_is_lost_to_costly_examples() {
    let mut paths = serde_json::Map::new();
    for i in 0..3_000 {
        paths.insert(format!("/{i}"), json!({"$ref": "#/components/pathItems/I"}));
    }
    let big = json!([vec![0; 400], vec![0; 400]]);
    let props: Vec<_> = (0..100)
        .map(|i| {
            json!({"name": format!("q{i}"), "in": "query",
                        "examples": {"a": {"value": big}}, "schema": {"enum": [big, 1]}})
        })
        .collect();
    let doc = json!({"openapi":"3.1.0","paths":paths,
        "components":{"pathItems":{"I":{"get": {"parameters": props}}}}});
    let (d, spent) = bounded(&doc);
    assert_eq!((d.operations.len(), spent.steps), (3_000, MAX_STEPS));
    assert_eq!(d.notes.items_left_out, 0);
    // One costly operation takes its share and no more.
    let mut doc = doc;
    let post = json!({"requestBody": {"content": {"application/json": {
        "schema": {"properties": {"a": {"example": "kept"}}}}}}});
    let first = doc["paths"]["/0"].clone();
    doc["paths"] = json!({"/0": first, "/1": {"post": post}});
    let (d, spent) = bounded(&doc);
    assert!(
        d.notes.incomplete && spent.steps < MAX_STEPS / 50,
        "{spent:?}"
    );
    let body = d.operations[1].sketch.body.as_deref();
    assert_eq!(body, Some("{\n  \"a\": \"kept\"\n}"));
    // A chain of references for each of many paths is work as well.
    let mut items = serde_json::Map::new();
    for i in 0..30 {
        items.insert(
            format!("I{i}"),
            json!({"$ref": format!("#/components/pathItems/I{}", i + 1)}),
        );
    }
    items.insert("I30".into(), json!({"get": {}}));
    let paths: serde_json::Map<_, _> = (0..20_000)
        .map(|i| {
            (
                format!("/{i}"),
                json!({"$ref": "#/components/pathItems/I0"}),
            )
        })
        .collect();
    let doc = json!({"openapi":"3.1.0","paths":paths,"components":{"pathItems":items}});
    let (d, _) = bounded(&doc);
    assert_eq!(d.operations.len(), MAX_OPERATIONS);
    assert!(d.notes.items_left_out > 0);
    let known = d.operations.len() + d.notes.over_cap + d.notes.items_left_out;
    assert_eq!(known, 20_000);
}

/// A large description as real ones are, with shared parameters, schemas,
/// answers and errors, comes in whole and far from the limits.
#[test]
fn a_large_ordinary_description_is_read_completely() {
    let r = |kind: &str, name: String| json!({"$ref": format!("#/components/{kind}/{name}")});
    let mut schemas = serde_json::Map::new();
    for i in 0..300usize {
        let mut props = serde_json::Map::new();
        for j in 0..18 {
            let v = match j % 6 {
                0 => json!({"type": "integer", "description": "An amount.", "example": 7}),
                1 => json!({"type": "string", "format": "date-time"}),
                2 => json!({"type": "string", "enum": ["open", "paid", "void"]}),
                3 => json!({"type": "string", "example": "A value as people write it"}),
                4 => json!({"type": "boolean", "default": false}),
                _ => json!({"type": ["string", "null"], "maxLength": 200}),
            };
            props.insert(format!("field_{j}"), v);
        }
        if i > 0 {
            props.insert("parent".into(), r("schemas", format!("S{}", i / 4)));
            props.insert(
                "lines".into(),
                json!({"type":"array","items": r("schemas", format!("S{}", i % 5))}),
            );
        }
        schemas.insert(format!("S{i}"), json!({"type":"object","properties":props}));
    }
    let mut paths = serde_json::Map::new();
    for i in 0..250 {
        let body = json!({"required": true, "content": {"application/json": {"schema": r("schemas", format!("S{}", i % 300))}}});
        let ok = json!({"200": {"description": "ok", "content": {"application/json": {"schema": r("schemas", format!("S{i}"))}}},
                        "404": r("responses", "NotFound".into())});
        paths.insert(format!("/v1/things{i}/{{id}}"), json!({
            "parameters": [r("parameters", "Id".into()), r("parameters", "Trace".into())],
            "get": {"summary": "One", "responses": ok, "parameters": [r("parameters", "Limit".into()), r("parameters", "Page".into())]},
            "put": {"summary": "Replace", "responses": ok, "requestBody": body},
            "patch": {"summary": "Change", "responses": ok, "requestBody": body},
            "delete": {"summary": "Remove", "responses": ok}
        }));
    }
    let doc = json!({"openapi":"3.1.0","info":{"title":"Large","version":"1"},"paths":paths,
        "security":[{"bearer":[]}],
        "components":{"schemas":schemas,
            "securitySchemes":{"bearer":{"type":"http","scheme":"bearer"}},
            "responses":{"NotFound":{"description":"no"}},
            "parameters":{
                "Id":{"name":"id","in":"path","required":true,"schema":{"type":"string","format":"uuid"}},
                "Trace":{"name":"X-Trace","in":"header","schema":{"type":"string"}},
                "Limit":{"name":"limit","in":"query","schema":{"type":"integer","default":20}},
                "Page":{"name":"page","in":"query","schema":{"type":"integer","minimum":1}}}}});
    let (d, spent) = bounded(&doc);
    assert_eq!(d.operations.len(), 1_000);
    assert_eq!(d.notes, Notes::default());
    for o in &d.operations {
        let s = &o.sketch;
        assert_eq!(s.path, ["00000000-0000-4000-8000-000000000001"]);
        assert!(s.headers.iter().any(|(n, _)| n == "X-Trace"));
        assert!(s.headers.iter().any(|(n, _)| n == "Authorization"));
        assert_eq!(s.query.len(), if o.method == "GET" { 2 } else { 0 });
        let body = matches!(o.method, "PUT" | "PATCH");
        assert_eq!(s.body.is_some(), body);
        assert!(s.body.as_ref().is_none_or(|b| b.contains("\"field_17\"")));
    }
    assert!(
        spent.steps < MAX_STEPS / 3 && spent.kept < MAX_KEPT / 3,
        "{spent:?}"
    );
}

#[test]
fn refs_and_files_that_lead_nowhere() {
    let d = parse(
        json!({"openapi":"3.0.0","paths":{
            "/a": {"$ref": "#/paths/~1a"},
            "/b": {"$ref": "other.yaml#/b"},
            "/c": {"get": {"parameters": [{"$ref":"#/nope"}, {"$ref":"http://x.example/p"}]}},
            "c": {"get": {}},
            "/c#frag": {"get": {}}
        }})
        .to_string()
        .as_bytes(),
    )
    .unwrap();
    assert_eq!(d.operations.len(), 1);
    assert_eq!(
        (d.notes.remote_refs, d.notes.broken_refs, d.notes.unusable),
        (2, 1, 2)
    );
    let err = |s: &str| parse(s.as_bytes()).unwrap_err();
    assert_eq!(err(" \n"), ApiSpecError::Empty);
    assert_eq!(err("{\"info\":{}}"), ApiSpecError::NotADescription);
    assert_eq!(err("<html></html>"), ApiSpecError::NotADescription);
    assert_eq!(err("swagger: '1.2'"), ApiSpecError::Version("1.2".into()));
    assert_eq!(err("openapi: 3.0.0\npaths: {}"), ApiSpecError::NoOperations);
    assert!(matches!(err("{\"a\": \n]"), ApiSpecError::Syntax(m) if m.contains("line 2")));
    assert_eq!(parse(&[0xff, 0x00, 0xc3]), Err(ApiSpecError::NotText));
    assert_eq!(
        parse(&vec![b' '; MAX_FILE + 1]),
        Err(ApiSpecError::TooLarge)
    );
    assert!(!err(&"[".repeat(5_000)).to_string().is_empty());
    let wide = format!("{{\"a\":[{}0]}}", "0,".repeat(MAX_NODES));
    assert_eq!(err(&wide), ApiSpecError::TooManyValues);
    let maps = format!("{{\"a\":[{}0]}}", "{},".repeat(MAX_NODES / 3));
    assert_eq!(err(&maps), ApiSpecError::TooManyValues);
}

#[test]
fn server_addresses_are_offered_best_first() {
    let s = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let from = Some("http://127.0.0.1:8080/docs/openapi.json");
    assert_eq!(
        server_choices(&s(&["https://api.example/v1/", "/v2"]), from),
        [
            "http://127.0.0.1:8080/v1",
            "https://api.example/v1",
            "http://127.0.0.1:8080/v2"
        ]
    );
    assert_eq!(
        server_choices(&s(&["../v3"]), from),
        ["http://127.0.0.1:8080/v3"]
    );
    assert_eq!(server_choices(&[], from), ["http://127.0.0.1:8080"]);
    assert_eq!(
        server_choices(&s(&["/v1", "//cdn.example/x"]), None),
        ["https:///v1", "https://cdn.example/x"]
    );
    assert!(server_choices(&[], None).is_empty());
}

proptest! {
    #[test]
    fn any_bytes_are_an_answer_or_an_error(b in proptest::collection::vec(any::<u8>(), 0..400)) {
        let _ = parse(&b);
    }

    #[test]
    fn any_yaml_like_text_is_an_answer_or_an_error(
        s in "(openapi: 3\\.0\\.0\n)?(paths:\n)?([ ]{0,4}(/a|get|- |\\? |&x |\\*x|<<|\\$ref|[a-z{}\\[\\],'\"|>#%!~]{1,6}):?( |\n)){0,40}"
    ) {
        let _ = parse(s.as_bytes());
    }

    /// Whatever strings a file holds, the request has one head with only
    /// the header lines hexe wrote, and points inside it that are apart.
    #[test]
    fn hostile_strings_stay_inside_their_place(
        path in "\\PC{0,20}", name in any::<String>(), value in any::<String>(), media in any::<String>(),
    ) {
        let doc = json!({
            "openapi": "3.0.0",
            "paths": {format!("/{path}{{{name}}}"): {"post": {
                "parameters": [
                    {"name":name,"in":"path","example":value},
                    {"name":name,"in":"query","example":value},
                    {"name":name,"in":"header","example":value},
                    {"name":"X-V","in":"header","example":value},
                    {"name":name,"in":"cookie","example":value}
                ],
                "requestBody": {"content": {media: {"example": {name.clone(): value}}}}
            }}}
        });
        let d = parse(doc.to_string().as_bytes()).unwrap();
        let o = &d.operations[0];
        let Ok(spot) = UrlSpot::for_url(&format!("http://a.example{}", o.path), None) else {
            return Ok(());
        };
        let b = build(o.method, &spot, &o.sketch);
        let raw = b.request.as_bytes();
        let end = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = std::str::from_utf8(&raw[..end]).unwrap();
        prop_assert!(head.starts_with("POST /"));
        prop_assert_eq!(head.lines().next().unwrap().split(' ').count(), 3);
        prop_assert!(head.split("\r\n").count() <= 8, "{}", head);
        prop_assert!(!raw.windows(2).any(|w| w == b"{{"));
        prop_assert!(!head.replace("\r\n", "").contains(|c: char| c.is_control()));
        let len = raw.len() - end - 4;
        let counted = head.contains(&format!("Content-Length: {len}"));
        prop_assert!(counted || o.sketch.body.is_none());
        let mut at = 0;
        for p in &b.points {
            prop_assert!(p.start >= at && p.start < p.end && p.end <= raw.len());
            at = p.end;
        }
    }
}

//! QA-2644: a check's parameters keep the order the author declared.

use hexe_core::scanner::{Check, NoFileResolver};

#[test]
fn params_keep_their_declared_order() {
    let src = br#"
[check]
id = "order"
name = "Order"
kind = "single"
severity = "info"
contexts = ["param.value"]
payloads = ["{{params.zeta}}{{params.alpha}}{{params.mid}}"]

[check.params.zeta]
label = "Zeta"
[check.params.alpha]
label = "Alpha"
[check.params.mid]
label = "Mid"

[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
"#;
    let check = Check::from_toml(src, &NoFileResolver).expect("loads");
    let names: Vec<&str> = check.params().iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["zeta", "alpha", "mid"]);
}

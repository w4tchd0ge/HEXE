//! The SC2 passive fixtures (plan §5), one module per family. Every check
//! has a TP (P1), a safe twin (P2), its traps (P3) and variants (P4); the
//! `passive_tests!` macro adds P5 (dedup) and P6 (zero egress). Values are
//! benign; key-shaped tokens are built at run time (`crate::passive::fake*`).

pub mod adversarial;
pub mod cookies;
pub mod cors;
pub mod disclosure;
pub mod headers;
pub mod mixed;
pub mod secrets;
pub mod sr8;

use crate::passive::PassiveFixture;

/// Every passive fixture.
pub fn all() -> Vec<PassiveFixture> {
    let mut v = Vec::new();
    v.extend(headers::all());
    v.extend(mixed::all());
    v.extend(cookies::all());
    v.extend(cors::all());
    v.extend(disclosure::all());
    v.extend(secrets::all());
    v.extend(adversarial::all());
    v.extend(sr8::all());
    v
}

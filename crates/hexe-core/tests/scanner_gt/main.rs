//! Ground-truth harness for the scanner checks (Phase SC, plan
//! `docs/design/scanner-checks-plan.md` §2–§4): one fixture server with an
//! in-scope app and an out-of-scope listener on 127.0.0.1, a catalogue of
//! fixtures per check (TP, safe twin, FP traps, FN variants, N/A with a
//! reason), the T1–T9 assertions, the `IssueBook` dedup acceptance cases and
//! the `scanner_scorecard` report. Payloads and markers are benign `hexe…`
//! strings only; nothing leaves loopback.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod apps;
mod assert;
mod catalogue;
mod checks;
mod dedup;
mod demo_shop;
mod fixture;
mod passive;
mod passive_adv;
mod passive_engine;
mod passive_review;
mod req;
mod scorecard;
mod server;

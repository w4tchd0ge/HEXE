//! The tool's output: a text report and an optional JSON document.
//!
//! Both are built from [`InputReport`] alone, which holds counts, sizes,
//! timings and labels: no corpus byte can reach either.

use std::fmt::Write as _;
use std::time::Duration;

use serde_json::{json, Value};

use super::measure::{Sizes, HASH_KEY, MSG_CELL_COST, MSG_INDEX_COST, ROW_COST};
use super::InputReport;

/// A byte count for people: `B`, `KiB` or `MiB`.
pub fn size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KIB {
        format!("{bytes} B")
    } else if b < KIB * KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{:.2} MiB", b / KIB / KIB)
    }
}

/// A duration in milliseconds.
fn ms(d: Duration) -> String {
    let v = d.as_secs_f64() * 1000.0;
    if v < 10.0 {
        format!("{v:.2}")
    } else {
        format!("{v:.1}")
    }
}

fn millis(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// `part` as a percentage of `whole`.
fn pct(part: u64, whole: u64) -> String {
    if whole == 0 {
        "-".to_owned()
    } else {
        format!("{:.1}%", part as f64 * 100.0 / whole as f64)
    }
}

/// `whole / part` as a ratio.
fn ratio(whole: u64, part: u64) -> String {
    if part == 0 {
        "-".to_owned()
    } else {
        format!("{:.2}x", whole as f64 / part as f64)
    }
}

/// An average piece size: `256` or `4K`.
fn avg(bytes: usize) -> String {
    if bytes >= 1024 && bytes.is_multiple_of(1024) {
        format!("{}K", bytes / 1024)
    } else {
        bytes.to_string()
    }
}

/// The size model, as the report states it.
pub fn model_text() -> String {
    format!(
        "size model (estimate): a blob/piece row = payload + {HASH_KEY} B hash key + {ROW_COST} B row and \
         hash-index cells;\n  layouts 1-2: a message is named by its {HASH_KEY} B hash (recipes) plus \
         {MSG_INDEX_COST} B in a hash index; layouts 3-4: a message's\n  recipe is its piece row ids as \
         LEB128 varints with runs of consecutive ids folded (pieces::encode_ids),\n  stored per message \
         row; every message reference costs {MSG_CELL_COST} B of row cell. Layout 2 splits a packed\n  \
         blob between heads and bodies pro rata. The entries_fts head copy is listed apart."
    )
}

fn layout_row(out: &mut String, name: &str, s: &Sizes, current: u64) {
    let _ = writeln!(
        out,
        "  {name:<28} {:>11} {:>11} {:>11} {:>11} {:>11}  {:>7}",
        size(s.heads),
        size(s.bodies),
        size(s.recipes),
        size(s.overhead),
        size(s.total()),
        ratio(current, s.total()),
    );
}

/// The text report of one input.
pub fn text(r: &InputReport) -> String {
    let mut out = String::new();
    let b = &r.base;
    let _ = writeln!(out, "== {} ==", r.label);
    for w in &r.warnings {
        let _ = writeln!(out, "warning: {w}");
    }
    let _ = writeln!(
        out,
        "schema v{} · {} rows · {} messages · {} distinct messages · {} logical",
        r.schema,
        b.rows,
        b.messages,
        b.blobs,
        size(b.logical_bytes)
    );
    let _ = writeln!(
        out,
        "bodies of distinct messages: text {} ({}) · binary {} ({}) · none {} · compressed on the wire or by format {} ({})",
        b.text_bodies.0,
        size(b.text_bodies.1),
        b.binary_bodies.0,
        size(b.binary_bodies.1),
        b.empty_bodies,
        b.wire_compressed.0,
        size(b.wire_compressed.1),
    );

    let _ = writeln!(out, "\nstored bytes (avg = text/binary body piece average)");
    let _ = writeln!(
        out,
        "  {:<28} {:>11} {:>11} {:>11} {:>11} {:>11}  {:>7}",
        "layout", "heads", "bodies", "recipes", "overhead", "total", "vs 1"
    );
    let current = b.current.total();
    layout_row(&mut out, "1 current (blobs)", &b.current, current);
    layout_row(&mut out, "2 blobs + zstd", &b.current_zstd, current);
    for l in &r.layouts {
        let name = format!("3 pieces       {}/{}", avg(l.avg_text), avg(l.avg_binary));
        layout_row(&mut out, &name, &l.raw, current);
    }
    for l in &r.layouts {
        let name = format!("4 pieces+zstd  {}/{}", avg(l.avg_text), avg(l.avg_binary));
        layout_row(&mut out, &name, &l.zstd, current);
    }
    let _ = writeln!(
        out,
        "  layout 2 compresses {} of {} blobs",
        b.blobs_zstd, b.blobs
    );
    let unique_heads = r.layouts.first().map_or(0, |l| l.unique_head_bytes);
    let _ = writeln!(
        out,
        "  head index: all heads (entries_fts copy today) {} · unique header lines {} ({})",
        size(b.head_index),
        size(unique_heads),
        ratio(b.head_index, unique_heads),
    );
    let _ = writeln!(
        out,
        "  layout 1 with the head copy: {}",
        size(current + b.head_index)
    );

    let _ = writeln!(
        out,
        "\npieces (shared = referenced more than once; dedup = logical bytes / distinct piece bytes)"
    );
    let _ = writeln!(
        out,
        "  {:<9} {:>9} {:>8} {:>9} {:>16} {:>20} {:>7} {:>9}",
        "avg", "pieces", "head", "body", "shared (count)", "shared (bytes)", "dedup", "zstd'd"
    );
    for l in &r.layouts {
        let _ = writeln!(
            out,
            "  {:<9} {:>9} {:>8} {:>9} {:>8} {:>7} {:>11} {:>8} {:>7} {:>9}",
            format!("{}/{}", avg(l.avg_text), avg(l.avg_binary)),
            l.pieces,
            l.head_pieces,
            l.body_pieces,
            l.shared_pieces,
            pct(l.shared_pieces, l.pieces),
            size(l.shared_bytes),
            pct(l.shared_bytes, l.unique_bytes),
            format!("{:.2}x", l.dedup_ratio),
            l.zstd_pieces,
        );
    }

    let _ = writeln!(
        out,
        "\ndirty pieces: body pieces referenced exactly once whose two immediate neighbours in their\n\
         recipe are both shared pieces; dirty runs: maximal runs of once-referenced body pieces between\n\
         two shared pieces (a dirty piece is a run of one). `of 3` = their raw bytes as a share of layout\n\
         3's stored body bytes; `of 4` = their bytes after zstd as a share of layout 4's stored body bytes."
    );
    let _ = writeln!(
        out,
        "  {:<9} {:>9} {:>11} {:>7} {:>11} {:>7} {:>9} {:>11} {:>7} {:>11} {:>7}",
        "avg",
        "pieces",
        "bytes",
        "of 3",
        "zstd bytes",
        "of 4",
        "runs",
        "bytes",
        "of 3",
        "zstd bytes",
        "of 4"
    );
    for l in &r.layouts {
        let d = &l.dirty;
        let _ = writeln!(
            out,
            "  {:<9} {:>9} {:>11} {:>7} {:>11} {:>7} {:>9} {:>11} {:>7} {:>11} {:>7}",
            format!("{}/{}", avg(l.avg_text), avg(l.avg_binary)),
            d.pieces,
            size(d.bytes),
            pct(d.bytes, l.raw.bodies),
            size(d.stored_bytes),
            pct(d.stored_bytes, l.zstd.bodies),
            d.runs,
            size(d.run_bytes),
            pct(d.run_bytes, l.raw.bodies),
            size(d.run_stored_bytes),
            pct(d.run_stored_bytes, l.zstd.bodies),
        );
    }

    let _ = writeln!(
        out,
        "\ntimings, ms (median of the runs; machine-dependent)\n  reassemble every message of every row: layout 1 {} · layout 2 {} (packing all blobs took {})",
        ms(b.reassemble),
        ms(b.reassemble_zstd),
        ms(b.pack_time)
    );
    let _ = writeln!(
        out,
        "  {:<9} {:>12} {:>12} {:>12} {:>12}",
        "avg", "reassemble 3", "reassemble 4", "cut+hash", "pack"
    );
    for l in &r.layouts {
        let _ = writeln!(
            out,
            "  {:<9} {:>12} {:>12} {:>12} {:>12}",
            format!("{}/{}", avg(l.avg_text), avg(l.avg_binary)),
            ms(l.reassemble),
            ms(l.reassemble_zstd),
            ms(l.cut_time),
            ms(l.pack_time),
        );
    }

    let _ = writeln!(
        out,
        "\nsearch: full scan (find_ci over every row's request and response, layout 1) against the\n\
         piece scan in two passes: the distinct head-line pieces are scanned and every row is tried on\n\
         its head lines; only the body pieces named by rows still undecided are scanned, and those rows\n\
         tried whole. A needle longer than 64 B is searched by a 64 B slice of it and each candidate\n\
         checked whole. Pieces are decoded and scanned on {} worker thread(s). Both searches return the\n\
         same rows for every needle below (checked). zstd ms includes the decode time in brackets,\n\
         which is summed over the workers (it can exceed the wall time).",
        r.workers
    );
    if let Some((plain, automaton)) = r.engine_speed {
        let _ = writeln!(
            out,
            "  byte scan of the distinct pieces, one thread, all needles: find_ci {plain:.0} MiB/s · \
             automaton (used by the piece scan) {automaton:.0} MiB/s"
        );
    }
    for (i, n) in r.needles.iter().enumerate() {
        let _ = writeln!(
            out,
            "  [{}] {} · {} B · {} rows match · full scan {} in {} ms",
            i + 1,
            n.label,
            n.len,
            n.hits,
            size(n.full_bytes),
            ms(n.full_time)
        );
    }
    let _ = writeln!(
        out,
        "  {:<9} {:>3} {:>11} {:>9} {:>10} {:>8} {:>9} {:>18}",
        "avg", "#", "scanned", "pieces", "undecided", "checked", "ms", "zstd ms (decode)"
    );
    for (s, l) in r.layouts.iter().enumerate() {
        for (i, n) in r.needles.iter().enumerate() {
            let Some(p) = n.pieces.get(s) else { continue };
            let _ = writeln!(
                out,
                "  {:<9} {:>3} {:>11} {:>9} {:>10} {:>8} {:>9} {:>18}",
                format!("{}/{}", avg(l.avg_text), avg(l.avg_binary)),
                i + 1,
                size(p.bytes),
                p.pieces,
                p.undecided,
                p.verified,
                ms(p.time),
                format!("{} ({})", ms(p.time_zstd), ms(p.decode_time)),
            );
        }
        // The setting's totals against the full scan's.
        let sum = |f: &dyn Fn(&super::measure::PieceScanResult) -> Duration| -> Duration {
            r.needles
                .iter()
                .filter_map(|n| n.pieces.get(s))
                .map(f)
                .sum()
        };
        let full: Duration = r.needles.iter().map(|n| n.full_time).sum();
        let _ = writeln!(
            out,
            "  {:<9} all needles: full scan {} ms · piece scan {} ms · pieces+zstd {} ms",
            format!("{}/{}", avg(l.avg_text), avg(l.avg_binary)),
            ms(full),
            ms(sum(&|p| p.time)),
            ms(sum(&|p| p.time_zstd)),
        );
    }
    end_to_end(&mut out, r);
    templates(&mut out, r);
    out
}

/// `new` against `old` as a signed percentage of `old`.
fn change(new: u64, old: u64) -> String {
    if old == 0 {
        "-".to_owned()
    } else {
        format!("{:+.1}%", (new as f64 - old as f64) * 100.0 / old as f64)
    }
}

/// The real cost of one piece row in a prototype file of `file` bytes:
/// what the file holds beyond payload and recipe bytes, per piece (row,
/// hash key, refcount, index cell, the recipe table's rows, page slack).
fn file_per_piece(file: u64, s: &super::measure::PieceStats) -> String {
    let payload = s.zstd.heads + s.zstd.bodies + s.zstd.recipes;
    match file.checked_sub(payload) {
        Some(rest) if s.pieces > 0 => format!("{}", rest / s.pieces),
        _ => "-".to_owned(),
    }
}

/// The "template refinement (PS4)" section, when it was measured.
fn templates(out: &mut String, r: &InputReport) {
    if r.templates.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "\ntemplate refinement (PS4): layout 4 where each run of body pieces that would be new is split at\n\
         the exact difference from the same place of the previous message of the same endpoint (method +\n\
         host + path without query; responses, `+req` also requests): template pieces inside the common\n\
         prefix/suffix are reused, the rest of the prefix/suffix becomes one new piece when it is at least\n\
         `min` bytes (else it joins the middle). Compared with layout 4 at the same piece sizes (the PS3\n\
         layout). `file` = prototype pieces+zstd file after VACUUM, with the store's per-row hash key,\n\
         refcount and hash index. Every needle returned the same rows as the full scan (checked)."
    );
    let _ = writeln!(
        out,
        "  {:<14} {:>8} {:>10} {:>10} {:>9} {:>9} {:>10} {:>8} {:>11} {:>8} {:>12}",
        "layout",
        "pieces",
        "bodies",
        "recipes",
        "overhead",
        "total",
        "vs PS3",
        "dirty",
        "file",
        "vs PS3",
        "file B/piece"
    );
    let base_file = |s: usize| {
        r.files
            .as_ref()
            .and_then(|f| f.prototypes.get(s))
            .map(|p| p.1)
    };
    let mut seen = Vec::new();
    for t in &r.templates {
        let Some(l) = r.layouts.get(t.base) else {
            continue;
        };
        if !seen.contains(&t.base) {
            seen.push(t.base);
            let _ = writeln!(
                out,
                "  {:<14} {:>8} {:>10} {:>10} {:>9} {:>9} {:>10} {:>8} {:>11} {:>8} {:>12}",
                format!("PS3 {}/{}", avg(l.avg_text), avg(l.avg_binary)),
                l.pieces,
                size(l.zstd.bodies),
                size(l.zstd.recipes),
                size(l.zstd.overhead),
                size(l.zstd.total()),
                "",
                pct(l.dirty.stored_bytes, l.zstd.bodies),
                base_file(t.base).map_or_else(|| "-".to_owned(), size),
                "",
                base_file(t.base).map_or_else(|| "-".to_owned(), |f| file_per_piece(f, l)),
            );
        }
        let s = &t.stats;
        let Some(x) = &s.template else { continue };
        let per_row = t
            .file
            .map_or_else(|| "-".to_owned(), |f| file_per_piece(f, s));
        let _ = writeln!(
            out,
            "  {:<14} {:>8} {:>10} {:>10} {:>9} {:>9} {:>10} {:>8} {:>11} {:>8} {:>12}",
            format!(
                "min {}{}",
                x.min_split,
                if x.requests { " +req" } else { "" }
            ),
            s.pieces,
            size(s.zstd.bodies),
            size(s.zstd.recipes),
            size(s.zstd.overhead),
            size(s.zstd.total()),
            change(s.zstd.total(), l.zstd.total()),
            pct(s.dirty.stored_bytes, s.zstd.bodies),
            t.file.map_or_else(|| "-".to_owned(), size),
            match (t.file, base_file(t.base)) {
                (Some(f), Some(b)) => change(f, b),
                _ => "-".to_owned(),
            },
            per_row,
        );
    }
    let _ = writeln!(
        out,
        "  what the refinement did, and its cost (regions: runs of new body pieces in messages with a\n  \
         template; refine ms: anchors, comparisons and hashing, inside cut ms; compared: template bytes\n  \
         the store would read back; map: the endpoint map, {} B an endpoint + {} B a body piece;\n  \
         cache: the endpoints' last bodies, if kept in memory instead)",
        super::template::MAP_ENDPOINT_COST,
        super::template::MAP_PIECE_COST
    );
    let _ = writeln!(
        out,
        "  {:<14} {:>12} {:>8} {:>8} {:>16} {:>16} {:>10} {:>10} {:>9} {:>9} {:>9} {:>9} {:>10}",
        "layout",
        "refined msgs",
        "regions",
        "refined",
        "reused",
        "split",
        "middles",
        "compared",
        "cut ms",
        "refine ms",
        "endpoints",
        "map",
        "cache"
    );
    for t in &r.templates {
        let s = &t.stats;
        let Some(x) = &s.template else { continue };
        let _ = writeln!(
            out,
            "  {:<14} {:>12} {:>8} {:>8} {:>16} {:>16} {:>10} {:>10} {:>9} {:>9} {:>9} {:>9} {:>10}",
            format!(
                "min {}{}",
                x.min_split,
                if x.requests { " +req" } else { "" }
            ),
            format!("{}/{}", x.messages_refined, x.messages),
            x.regions,
            x.refined,
            format!("{} ({})", x.reused.0, size(x.reused.1)),
            format!("{} ({})", x.split.0, size(x.split.1)),
            size(x.middle_bytes),
            size(x.compared_bytes),
            ms(s.cut_time),
            ms(x.refine_time),
            x.endpoints,
            size(x.map_bytes),
            size(x.body_cache_bytes),
        );
    }
    let _ = writeln!(
        out,
        "  reassembly and search, ms (in memory: every message of every row; piece scan over all needles,\n  \
         layout 4 with decoding; file: the prototype file's scan with 1 worker / {} workers)",
        r.workers
    );
    let _ = writeln!(
        out,
        "  {:<14} {:>12} {:>12} {:>12} {:>14} {:>14}",
        "layout",
        "reassemble 4",
        "pack",
        "scan zstd",
        "file · 1 w",
        format!("file · {} w", r.workers)
    );
    let mut seen = Vec::new();
    for t in &r.templates {
        if !seen.contains(&t.base) {
            seen.push(t.base);
            if let Some(l) = r.layouts.get(t.base) {
                let scan: Duration = r
                    .needles
                    .iter()
                    .filter_map(|n| n.pieces.get(t.base))
                    .map(|p| p.time_zstd)
                    .sum();
                let file = |many: bool| -> String {
                    let times: Vec<Duration> = r
                        .needles
                        .iter()
                        .filter_map(|n| n.files.get(t.base))
                        .map(|f| {
                            if many {
                                f.zstd_many.time
                            } else {
                                f.zstd_one.time
                            }
                        })
                        .collect();
                    if times.is_empty() {
                        "-".to_owned()
                    } else {
                        ms(times.into_iter().sum())
                    }
                };
                let _ = writeln!(
                    out,
                    "  {:<14} {:>12} {:>12} {:>12} {:>14} {:>14}",
                    format!("PS3 {}/{}", avg(l.avg_text), avg(l.avg_binary)),
                    ms(l.reassemble_zstd),
                    ms(l.pack_time),
                    ms(scan),
                    file(false),
                    file(true),
                );
            }
        }
        let s = &t.stats;
        let Some(x) = &s.template else { continue };
        let scan: Duration = t.scans.iter().map(|p| p.time_zstd).sum();
        let file = |many: bool| -> String {
            if t.files.is_empty() {
                "-".to_owned()
            } else {
                ms(t.files
                    .iter()
                    .map(|f| if many { f.1.time } else { f.0.time })
                    .sum())
            }
        };
        let _ = writeln!(
            out,
            "  {:<14} {:>12} {:>12} {:>12} {:>14} {:>14}",
            format!(
                "min {}{}",
                x.min_split,
                if x.requests { " +req" } else { "" }
            ),
            ms(s.reassemble_zstd),
            ms(s.pack_time),
            ms(scan),
            file(false),
            file(true),
        );
    }
}

/// The SQLite full scan's time per needle, when the input is a file.
fn sql_times(out: &mut String, r: &InputReport) {
    if r.needles.iter().any(|n| n.sql_full_time.is_some()) {
        let _ = writeln!(out, "  SQLite full scan on the input file, ms:");
        for (i, n) in r.needles.iter().enumerate() {
            if let Some(t) = n.sql_full_time {
                let _ = writeln!(out, "    [{}] {} ms ({} rows)", i + 1, ms(t), n.hits);
            }
        }
    } else {
        let _ = writeln!(
            out,
            "  (the input is not a database file: no SQLite full scan to time)"
        );
    }
}

/// The "search end to end (SQLite)" section, when it was measured.
fn end_to_end(out: &mut String, r: &InputReport) {
    let Some(files) = &r.files else { return };
    let _ = writeln!(
        out,
        "\nsearch end to end (SQLite): the store's body-search query run by SQLite on the input file\n\
         (messages JOIN blobs, hexe_icontains = find_ci) against the two-pass piece scan from a\n\
         prototype piece database (head-line pieces read, unpacked and scanned, rows tried on their\n\
         head lines; then the body pieces the undecided rows name, and those rows whole). Each side runs\n\
         once untimed first; the operating system's page cache is warm for both; SQLite's own cache is\n\
         its default size. Every scan returned the same rows as the in-memory full scan (checked)."
    );
    let _ = writeln!(out, "  real file sizes (prototypes after VACUUM):");
    if let Some(input) = files.input {
        let _ = writeln!(
            out,
            "    input file, page_count * page_size (also holds entries, head index, indexes): {}",
            size(input)
        );
    }
    let Some(blob_layout) = files.blob_layout else {
        let _ = writeln!(
            out,
            "    (no prototype files for this input: building them writes temporary copies of its\n     \
             pieces into the scratch directory, which needs --db-scratch for a database you name)"
        );
        sql_times(out, r);
        return;
    };
    let _ = writeln!(
        out,
        "    today's layout rebuilt from the measured rows (blobs + messages + indexes): {} (model: {})",
        size(blob_layout),
        size(r.base.current.total())
    );
    let _ = writeln!(
        out,
        "    {:<9} {:>13} {:>13} {:>8} {:>13} {:>13} {:>8}",
        "avg", "3 pieces", "model", "vs blobs", "4 pieces+zstd", "model", "vs blobs"
    );
    for (l, &(raw, zstd)) in r.layouts.iter().zip(&files.prototypes) {
        let _ = writeln!(
            out,
            "    {:<9} {:>13} {:>13} {:>8} {:>13} {:>13} {:>8}",
            format!("{}/{}", avg(l.avg_text), avg(l.avg_binary)),
            size(raw),
            size(l.raw.total()),
            ratio(blob_layout, raw),
            size(zstd),
            size(l.zstd.total()),
            ratio(blob_layout, zstd),
        );
    }
    sql_times(out, r);
    let _ = writeln!(
        out,
        "  piece scan from the prototype files, ms, with 1 worker and with {} workers (zstd files: the\n  \
         decode time, summed over the workers, in brackets)\n  {:<9} {:>3} {:>11} {:>10} {:>10} {:>18} {:>18}",
        r.workers,
        "avg",
        "#",
        "SQLite full",
        "3 · 1 w",
        format!("3 · {} w", r.workers),
        "4 zstd · 1 w",
        format!("4 zstd · {} w", r.workers),
    );
    let full_ms = |t: Option<Duration>| t.map_or_else(|| "-".to_owned(), ms);
    let both = |t: &super::FileTime| format!("{} ({})", ms(t.time), ms(t.decode));
    for (s, l) in r.layouts.iter().enumerate() {
        let name = format!("{}/{}", avg(l.avg_text), avg(l.avg_binary));
        let mut full = Duration::ZERO;
        let mut sums = [Duration::ZERO; 4];
        for (i, n) in r.needles.iter().enumerate() {
            let Some(f) = n.files.get(s) else { continue };
            full += n.sql_full_time.unwrap_or_default();
            let times = [f.raw_one, f.raw_many, f.zstd_one, f.zstd_many];
            for (sum, t) in sums.iter_mut().zip(times) {
                *sum += t.time;
            }
            let _ = writeln!(
                out,
                "  {name:<9} {:>3} {:>11} {:>10} {:>10} {:>18} {:>18}",
                i + 1,
                full_ms(n.sql_full_time),
                ms(f.raw_one.time),
                ms(f.raw_many.time),
                both(&f.zstd_one),
                both(&f.zstd_many),
            );
        }
        let [raw_one, raw_many, zstd_one, zstd_many] = sums;
        let _ = writeln!(
            out,
            "  {name:<9} all needles: SQLite full scan {} ms · pieces file {} ms (1 w), {} ms ({w} w) · \
             pieces+zstd file {} ms (1 w), {} ms ({w} w)",
            ms(full),
            ms(raw_one),
            ms(raw_many),
            ms(zstd_one),
            ms(zstd_many),
            w = r.workers,
        );
    }
}

fn sizes_json(s: &Sizes) -> Value {
    json!({
        "heads": s.heads,
        "bodies": s.bodies,
        "recipes": s.recipes,
        "overhead": s.overhead,
        "total": s.total(),
    })
}

/// The JSON document of one input: numbers and labels only.
pub fn to_json(r: &InputReport) -> Value {
    let b = &r.base;
    let layouts: Vec<Value> = r
        .layouts
        .iter()
        .map(|l| {
            json!({
                "avg_text": l.avg_text,
                "avg_binary": l.avg_binary,
                "pieces": l.pieces,
                "head_pieces": l.head_pieces,
                "body_pieces": l.body_pieces,
                "piece_refs": l.piece_refs,
                "shared_pieces": l.shared_pieces,
                "shared_bytes": l.shared_bytes,
                "unique_bytes": l.unique_bytes,
                "unique_head_bytes": l.unique_head_bytes,
                "zstd_pieces": l.zstd_pieces,
                "dedup_ratio": l.dedup_ratio,
                "pieces_raw": sizes_json(&l.raw),
                "pieces_zstd": sizes_json(&l.zstd),
                "dirty_pieces": l.dirty.pieces,
                "dirty_bytes": l.dirty.bytes,
                "dirty_runs": l.dirty.runs,
                "dirty_run_bytes": l.dirty.run_bytes,
                "dirty_stored_bytes": l.dirty.stored_bytes,
                "dirty_run_stored_bytes": l.dirty.run_stored_bytes,
                "cut_ms": millis(l.cut_time),
                "pack_ms": millis(l.pack_time),
                "reassemble_ms": millis(l.reassemble),
                "reassemble_zstd_ms": millis(l.reassemble_zstd),
            })
        })
        .collect();
    let needles: Vec<Value> = r
        .needles
        .iter()
        .map(|n| {
            let pieces: Vec<Value> = n
                .pieces
                .iter()
                .zip(&r.layouts)
                .map(|(p, l)| {
                    json!({
                        "avg_text": l.avg_text,
                        "avg_binary": l.avg_binary,
                        "hits": p.hits,
                        "bytes_scanned": p.bytes,
                        "pieces_scanned": p.pieces,
                        "rows_undecided_by_heads": p.undecided,
                        "candidates_checked": p.verified,
                        "ms": millis(p.time),
                        "zstd_ms": millis(p.time_zstd),
                        "zstd_decode_ms": millis(p.decode_time),
                    })
                })
                .collect();
            let files: Vec<Value> = n
                .files
                .iter()
                .zip(&r.layouts)
                .map(|(f, l)| {
                    json!({
                        "avg_text": l.avg_text,
                        "avg_binary": l.avg_binary,
                        "pieces_file_1_worker_ms": millis(f.raw_one.time),
                        "pieces_file_ms": millis(f.raw_many.time),
                        "pieces_zstd_file_1_worker_ms": millis(f.zstd_one.time),
                        "pieces_zstd_file_1_worker_decode_ms": millis(f.zstd_one.decode),
                        "pieces_zstd_file_ms": millis(f.zstd_many.time),
                        "pieces_zstd_file_decode_ms": millis(f.zstd_many.decode),
                    })
                })
                .collect();
            json!({
                "sqlite_full_scan_ms": n.sql_full_time.map(millis),
                "piece_scan_from_file": files,
                "label": n.label,
                "len": n.len,
                "hits": n.hits,
                "full_scan_bytes": n.full_bytes,
                "full_scan_ms": millis(n.full_time),
                "piece_scan": pieces,
            })
        })
        .collect();
    let templates: Vec<Value> = r
        .templates
        .iter()
        .filter_map(|t| {
            let s = &t.stats;
            let x = s.template.as_ref()?;
            let base = r.layouts.get(t.base)?;
            Some(json!({
                "avg_text": s.avg_text,
                "avg_binary": s.avg_binary,
                "min_split": x.min_split,
                "requests": x.requests,
                "pieces": s.pieces,
                "body_pieces": s.body_pieces,
                "pieces_zstd": sizes_json(&s.zstd),
                "ps3_pieces": base.pieces,
                "ps3_pieces_zstd": sizes_json(&base.zstd),
                "dirty_stored_bytes": s.dirty.stored_bytes,
                "file_bytes": t.file,
                "ps3_file_bytes": r.files.as_ref().and_then(|f| f.prototypes.get(t.base)).map(|p| p.1),
                "messages": x.messages,
                "messages_refined": x.messages_refined,
                "regions": x.regions,
                "regions_templated": x.templated,
                "regions_refined": x.refined,
                "reused_pieces": x.reused.0,
                "reused_bytes": x.reused.1,
                "split_pieces": x.split.0,
                "split_bytes": x.split.1,
                "middle_bytes": x.middle_bytes,
                "compared_bytes": x.compared_bytes,
                "endpoints": x.endpoints,
                "map_bytes": x.map_bytes,
                "body_cache_bytes": x.body_cache_bytes,
                "cut_ms": millis(s.cut_time),
                "refine_ms": millis(x.refine_time),
                "pack_ms": millis(s.pack_time),
                "reassemble_zstd_ms": millis(s.reassemble_zstd),
                "scan_zstd_ms": t.scans.iter().map(|p| millis(p.time_zstd)).collect::<Vec<_>>(),
                "file_1_worker_ms": t.files.iter().map(|f| millis(f.0.time)).collect::<Vec<_>>(),
                "file_ms": t.files.iter().map(|f| millis(f.1.time)).collect::<Vec<_>>(),
            }))
        })
        .collect();
    json!({
        "templates": templates,
        "input": r.label,
        "schema": r.schema,
        "warnings": r.warnings,
        "rows": b.rows,
        "messages": b.messages,
        "distinct_messages": b.blobs,
        "logical_bytes": b.logical_bytes,
        "text_bodies": { "count": b.text_bodies.0, "bytes": b.text_bodies.1 },
        "binary_bodies": { "count": b.binary_bodies.0, "bytes": b.binary_bodies.1 },
        "empty_bodies": b.empty_bodies,
        "wire_compressed_bodies": { "count": b.wire_compressed.0, "bytes": b.wire_compressed.1 },
        "head_index_bytes": b.head_index,
        "current": sizes_json(&b.current),
        "current_zstd": sizes_json(&b.current_zstd),
        "blobs_zstd": b.blobs_zstd,
        "reassemble_ms": millis(b.reassemble),
        "reassemble_zstd_ms": millis(b.reassemble_zstd),
        "blob_pack_ms": millis(b.pack_time),
        "sweep": layouts,
        "needles": needles,
        "workers": r.workers,
        "byte_scan_find_ci_mib_s": r.engine_speed.map(|s| s.0),
        "byte_scan_automaton_mib_s": r.engine_speed.map(|s| s.1),
        "files": r.files.as_ref().map(|f| {
            let prototypes: Vec<Value> = f
                .prototypes
                .iter()
                .zip(&r.layouts)
                .map(|(&(raw, zstd), l)| {
                    json!({
                        "avg_text": l.avg_text,
                        "avg_binary": l.avg_binary,
                        "pieces_file_bytes": raw,
                        "pieces_zstd_file_bytes": zstd,
                    })
                })
                .collect();
            json!({
                "input_file_bytes": f.input,
                "blob_layout_file_bytes": f.blob_layout,
                "prototypes": prototypes,
            })
        }),
    })
}

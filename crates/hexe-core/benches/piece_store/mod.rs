//! The piece-store measurement tool's logic (PS1/PS2).
//!
//! The bench binary (`benches/piece_store.rs`) is a thin command line over
//! this module; `tests/piece_store_measure.rs` includes the same files so
//! `cargo test` covers them (a `harness = false` bench runs no tests).
//!
//! - [`corpus`]: the seeded synthetic session and the example session,
//!   written into temporary history databases through the real store;
//! - [`load`]: the strictly read-only database reader;
//! - [`measure`]: the four layouts, reassembly and search timings;
//! - [`sqlite`]: search end to end through SQLite (the store's query on
//!   the input file; the piece scan from a prototype piece database);
//! - [`report`]: the text and JSON output;
//! - [`template`]: template refinement (PS4), a fifth layout.
//!
//! **Confidentiality.** For an input marked confidential (any database the
//! user names) only counts, sizes, ratios and timings leave this module:
//! needles are labelled by number and length, and no byte of the corpus is
//! printed, logged or written.

pub mod corpus;
pub mod load;
pub mod measure;
pub mod report;
pub mod sqlite;
pub mod template;

use std::path::Path;

use hexe_core::pieces::{CutParams, PackParams};

use self::load::Corpus;
use self::measure::{Baseline, FullScan, PieceScanResult, PieceStats};

/// A tool error, as text for the terminal (never carrying corpus bytes).
pub type Res<T> = Result<T, String>;

/// The default sweep of average text-body piece sizes.
pub const DEFAULT_AVGS: [usize; 5] = [256, 512, 1024, 2048, 4096];
/// The default byte budget of one input held in memory.
pub const DEFAULT_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// The piece sizes PS3 chose (text / binary average): the template-refined
/// layouts are cut with them and compared against them.
pub const DEFAULT_TEMPLATE_AVG: (usize, usize) = (4096, 16384);
/// The default sweep of the smallest new prefix or suffix piece.
pub const DEFAULT_TEMPLATE_MINS: [usize; 6] = [32, 64, 128, 256, 512, 1024];

/// The binary-body average that goes with a text-body average by default:
/// four times as large, at most 64 KiB.
pub const fn default_binary_avg(text: usize) -> usize {
    let four = text.saturating_mul(4);
    if four > 64 * 1024 {
        64 * 1024
    } else {
        four
    }
}

/// What to measure.
#[derive(Debug, Clone)]
pub struct Settings {
    /// The sweep: (text average, binary average) per setting.
    pub avgs: Vec<(usize, usize)>,
    /// The codec's thresholds.
    pub pack: PackParams,
    /// Timing runs per measurement (the median is reported).
    pub runs: usize,
    /// Worker threads of the parallel piece scans.
    pub workers: usize,
    /// The sweep setting the template-refined layouts (PS4) are cut with
    /// and compared against; `None` measures none.
    pub template_avg: Option<(usize, usize)>,
    /// The smallest new prefix or suffix piece, swept.
    pub template_mins: Vec<usize>,
    /// Per variant: refine requests too (`true`) or responses only.
    pub template_requests: Vec<bool>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            avgs: DEFAULT_AVGS
                .iter()
                .map(|&a| (a, default_binary_avg(a)))
                .collect(),
            pack: PackParams::default(),
            runs: 3,
            workers: hexe_core::pieces::default_workers(),
            template_avg: Some(DEFAULT_TEMPLATE_AVG),
            template_mins: DEFAULT_TEMPLATE_MINS.to_vec(),
            template_requests: vec![false, true],
        }
    }
}

/// A search needle and what the output may call it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needle {
    /// Shown in the output: for a confidential input this never holds the
    /// needle's text.
    pub label: String,
    /// The bytes searched for.
    pub bytes: Vec<u8>,
}

impl Needle {
    /// A needle of a generated corpus: the label may quote a short,
    /// printable needle.
    pub fn open(what: &str, bytes: Vec<u8>) -> Self {
        let printable = bytes.len() <= 32 && bytes.iter().all(|b| (0x20..0x7f).contains(b));
        let label = if printable {
            format!("{what} \"{}\"", String::from_utf8_lossy(&bytes))
        } else {
            what.to_owned()
        };
        Self { label, bytes }
    }
}

/// The needles for a confidential corpus: the user's, then needles
/// sampled from the corpus's own bytes at fixed places (short, medium,
/// long, longer than the largest piece average) and one random needle
/// that is expected to be absent. Labels carry a number and how the needle
/// was made, nothing else.
pub fn confidential_needles(corpus: &Corpus, given: &[Vec<u8>], longest_avg: usize) -> Vec<Needle> {
    let mut out: Vec<Needle> = Vec::new();
    let mut push = |how: &str, bytes: Vec<u8>| {
        if !bytes.is_empty() {
            let label = format!("needle {} ({how})", out.len() + 1);
            out.push(Needle { label, bytes });
        }
    };
    for g in given {
        push("given", g.clone());
    }
    let blobs = corpus.blobs.len();
    // (which fifth of the messages, length): taken from the middle of the
    // message at that position.
    let samples = [(1usize, 4usize), (2, 16), (3, 48), (4, 200)];
    for (fifth, len) in samples {
        let blob = corpus.blob((blobs * fifth / 5) as u32);
        let start = blob.len().saturating_sub(len) / 2;
        if let Some(bytes) = blob.get(start..start + len) {
            push("sampled", bytes.to_vec());
        }
    }
    // Longer than any piece: from the largest message that can hold it.
    let want = longest_avg + longest_avg / 4 + 1;
    if let Some(blob) = corpus.blobs.iter().max_by_key(|b| b.len()) {
        let start = blob.len().saturating_sub(want) / 2;
        if let Some(bytes) = blob.get(start..start + want) {
            push("sampled, longer than a piece", bytes.to_vec());
        }
    }
    let mut rng = corpus::Rng::new(0x6e65_6564_6c65);
    let random: Vec<u8> = (0..24).map(|_| (rng.next_u64() >> 56) as u8).collect();
    push("random, expected absent", random);
    out
}

/// One needle's results.
#[derive(Debug, Clone)]
pub struct NeedleReport {
    /// The needle's label.
    pub label: String,
    /// Its length in bytes.
    pub len: usize,
    /// Matching rows.
    pub hits: u64,
    /// Bytes the full scan looked at.
    pub full_bytes: u64,
    /// The full scan's median time.
    pub full_time: std::time::Duration,
    /// The piece scan, per sweep setting.
    pub pieces: Vec<PieceScanResult>,
    /// Today's body-search query run by SQLite on the input file.
    pub sql_full_time: Option<std::time::Duration>,
    /// The piece scan from the prototype files, per sweep setting.
    pub files: Vec<FileScan>,
}

/// One timing of a piece scan from a prototype file.
#[derive(Debug, Clone, Copy, Default)]
pub struct FileTime {
    /// Wall time.
    pub time: std::time::Duration,
    /// Time spent decoding, summed over the workers.
    pub decode: std::time::Duration,
}

/// One needle's piece scan from the prototype piece databases of one
/// sweep setting, with one worker and with the parallel worker count.
#[derive(Debug, Clone, Copy, Default)]
pub struct FileScan {
    /// Layout 3 file (raw pieces), one worker.
    pub raw_one: FileTime,
    /// Layout 3 file, parallel.
    pub raw_many: FileTime,
    /// Layout 4 file (packed pieces), one worker.
    pub zstd_one: FileTime,
    /// Layout 4 file, parallel.
    pub zstd_many: FileTime,
}

/// Real file sizes (see [`sqlite`]).
#[derive(Debug, Clone, Default)]
pub struct FileSizes {
    /// The input file's `page_count * page_size`, if it is a file.
    pub input: Option<u64>,
    /// Today's layout (`blobs` + `messages` + indexes) rebuilt from the
    /// measured rows, when a scratch directory was allowed.
    pub blob_layout: Option<u64>,
    /// Per sweep setting: layout 3 and layout 4 prototype files.
    pub prototypes: Vec<(u64, u64)>,
}

/// Everything measured for one input.
#[derive(Debug)]
pub struct InputReport {
    /// The input's label.
    pub label: String,
    /// The schema version of the file measured.
    pub schema: i64,
    /// Warnings from loading.
    pub warnings: Vec<String>,
    /// Corpus facts, layouts 1 and 2.
    pub base: Baseline,
    /// Layouts 3 and 4, per sweep setting.
    pub layouts: Vec<PieceStats>,
    /// Search results, per needle.
    pub needles: Vec<NeedleReport>,
    /// Real file sizes, when the end-to-end section was measured.
    pub files: Option<FileSizes>,
    /// Worker threads of the parallel piece scans.
    pub workers: usize,
    /// One thread's scan speed over the distinct pieces of the first sweep
    /// setting, MiB/s: `find_ci`, and the automaton the piece scan uses.
    pub engine_speed: Option<(f64, f64)>,
    /// Template-refined layouts (PS4), compared with the sweep setting
    /// they were cut with.
    pub templates: Vec<TemplateReport>,
}

/// Measures one corpus: the four layouts over the sweep, and every needle
/// by full scan and by piece scan. Fails when a layout does not reassemble
/// a message byte for byte or when the two searches disagree.
///
/// The end-to-end section ([`sqlite`]): when the corpus came from a file,
/// today's query is timed on it (read-only); with a `scratch` directory
/// prototype databases are built there (and removed again) and searched.
/// Without one, nothing of the corpus is written anywhere.
pub fn measure_corpus(
    corpus: &Corpus,
    needles: &[Needle],
    settings: &Settings,
    scratch: Option<&Path>,
) -> Res<InputReport> {
    let base = measure::baseline(corpus, &settings.pack, settings.runs)?;
    let scans: Vec<FullScan> = needles
        .iter()
        .map(|n| measure::full_scan(corpus, &n.bytes, settings.runs))
        .collect::<Res<_>>()?;
    let mut reports: Vec<NeedleReport> = needles
        .iter()
        .zip(&scans)
        .map(|(n, full)| NeedleReport {
            label: n.label.clone(),
            len: n.bytes.len(),
            hits: full.ids.len() as u64,
            full_bytes: full.bytes,
            full_time: full.time,
            pieces: Vec::new(),
            sql_full_time: None,
            files: Vec::new(),
        })
        .collect();
    // Today's layout rebuilt from the measured rows; the file is kept for
    // the whole-message scan of an input that has no such tables itself.
    let blob_layout = scratch
        .map(|dir| sqlite::blob_layout(corpus, dir))
        .transpose()?;
    let mut files = if scratch.is_some() || corpus.path.is_some() {
        Some(FileSizes {
            input: corpus
                .path
                .as_deref()
                .map(sqlite::file_pages_bytes)
                .transpose()?,
            blob_layout: blob_layout.as_ref().map(|(size, _)| *size),
            prototypes: Vec::new(),
        })
    } else {
        None
    };
    // The whole-message scan runs on the input file's own `blobs` tables. A
    // file in the piece layout (schema 9) has none: the scan then runs on
    // the rebuilt layout, and without a scratch directory not at all.
    let blob_file = match corpus.path.as_deref() {
        Some(path) if corpus.schema < 9 => Some(path),
        Some(_) => blob_layout.as_ref().map(|(_, path)| path.as_path()),
        None => None,
    };
    if let Some(path) = blob_file {
        for ((needle, full), report) in needles.iter().zip(&scans).zip(&mut reports) {
            let time = sqlite::sql_full_scan(corpus, path, &needle.bytes, full, settings.runs)
                .map_err(|e| format!("{} — {e}", needle.label))?;
            report.sql_full_time = Some(time);
        }
    }
    if let Some((_, path)) = &blob_layout {
        let _ = std::fs::remove_file(path);
    }
    let workers = settings.workers.max(1);
    let mut engine_speed = None;
    let mut layouts = Vec::new();
    let mut templates = Vec::new();
    for &(text, binary) in &settings.avgs {
        let params = CutParams::with_avgs(text, binary).map_err(|e| e.to_string())?;
        let pieced = measure::pieces(corpus, &base, &params, &settings.pack, settings.runs)?;
        for ((needle, full), report) in needles.iter().zip(&scans).zip(&mut reports) {
            let result = measure::piece_scan(&pieced, &needle.bytes, full, settings.runs, workers)
                .map_err(|e| format!("{} — {e}", needle.label))?;
            report.pieces.push(result);
        }
        if engine_speed.is_none() && !needles.is_empty() {
            let all: Vec<&[u8]> = needles.iter().map(|n| n.bytes.as_slice()).collect();
            engine_speed = Some(measure::engine_speed(&pieced, &all)?);
        }
        if let (Some(dir), Some(sizes)) = (scratch, files.as_mut()) {
            let raw = sqlite::Prototype::build(&pieced, dir, false)?;
            let zstd = sqlite::Prototype::build(&pieced, dir, true)?;
            sizes.prototypes.push((raw.size, zstd.size));
            for ((needle, full), report) in needles.iter().zip(&scans).zip(&mut reports) {
                let scan = |file: &sqlite::Prototype, workers: usize| {
                    file.scan(&needle.bytes, full, settings.runs, workers)
                        .map_err(|e| format!("{} — {e}", needle.label))
                };
                report.files.push(FileScan {
                    raw_one: scan(&raw, 1)?,
                    raw_many: scan(&raw, workers)?,
                    zstd_one: scan(&zstd, 1)?,
                    zstd_many: scan(&zstd, workers)?,
                });
            }
        }
        if settings.template_avg == Some((text, binary)) {
            templates.extend(measure_templates(
                corpus,
                &base,
                &params,
                settings,
                needles,
                &scans,
                scratch,
                layouts.len(),
            )?);
        }
        layouts.push(pieced.stats.clone());
    }
    Ok(InputReport {
        label: corpus.label.clone(),
        schema: corpus.schema,
        warnings: corpus.warnings.clone(),
        base,
        layouts,
        needles: reports,
        files,
        workers,
        engine_speed,
        templates,
    })
}

/// One template-refined layout (PS4) and what it is compared with.
#[derive(Debug)]
pub struct TemplateReport {
    /// Its numbers (`stats.template` is set).
    pub stats: PieceStats,
    /// The sweep setting (index into [`InputReport::layouts`]) it was cut
    /// with: the PS3 layout it is compared against.
    pub base: usize,
    /// Its prototype file (pieces + zstd, after `VACUUM`), when built.
    pub file: Option<u64>,
    /// Per needle: the in-memory piece scan.
    pub scans: Vec<PieceScanResult>,
    /// Per needle: the scan of its prototype file, one worker and many.
    pub files: Vec<(FileTime, FileTime)>,
}

/// Measures the template-refined layouts cut with `params` (sweep setting
/// `base`): sizes, reassembly, the in-memory piece scan of every needle
/// (asserted equal to the full scan) and, with a scratch directory, the
/// prototype file's size and scan.
#[allow(clippy::too_many_arguments)]
fn measure_templates(
    corpus: &Corpus,
    base_line: &Baseline,
    params: &CutParams,
    settings: &Settings,
    needles: &[Needle],
    scans: &[FullScan],
    scratch: Option<&Path>,
    base: usize,
) -> Res<Vec<TemplateReport>> {
    let workers = settings.workers.max(1);
    let mut out = Vec::new();
    for &requests in &settings.template_requests {
        for &min_split in &settings.template_mins {
            let t = template::TemplateParams {
                min_split,
                requests,
            };
            let pieced = template::pieces(
                corpus,
                base_line,
                params,
                &settings.pack,
                settings.runs,
                Some(t),
            )?;
            let mut report = TemplateReport {
                stats: pieced.stats.clone(),
                base,
                file: None,
                scans: Vec::new(),
                files: Vec::new(),
            };
            for (needle, full) in needles.iter().zip(scans) {
                let result =
                    measure::piece_scan(&pieced, &needle.bytes, full, settings.runs, workers)
                        .map_err(|e| format!("{} (template) — {e}", needle.label))?;
                report.scans.push(result);
            }
            if let Some(dir) = scratch {
                let zstd = sqlite::Prototype::build(&pieced, dir, true)?;
                report.file = Some(zstd.size);
                for (needle, full) in needles.iter().zip(scans) {
                    let scan = |workers: usize| {
                        zstd.scan(&needle.bytes, full, settings.runs, workers)
                            .map_err(|e| format!("{} (template) — {e}", needle.label))
                    };
                    report.files.push((scan(1)?, scan(workers)?));
                }
            }
            out.push(report);
        }
    }
    Ok(out)
}

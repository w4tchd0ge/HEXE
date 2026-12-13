//! Pieces: the building blocks of the piece store (Phase PS).
//!
//! A stored HTTP message becomes a *recipe*: an ordered list of references
//! to immutable, content-addressed *pieces*. Reassembly is concatenation,
//! so the raw bytes stay authoritative byte for byte.
//!
//! - [`chunk`]: the gear-hash content-defined chunker that cuts bodies;
//! - [`head`]: the head cutter, one piece per head line;
//! - [`recipe`]: a whole message cut into pieces ([`cut_message`]), the
//!   piece id ([`PieceId`]) and the recipe encoding (piece row ids as
//!   varints with runs);
//! - [`codec`]: the piece codec (zstd where it pays, raw otherwise);
//! - [`search`]: substring search over recipes without reassembling them
//!   ([`PieceSearcher`], [`RowSearch`]), equal to today's whole-message
//!   search;
//! - [`parallel`]: decoding and scanning stored pieces on worker threads
//!   ([`observe_stored`]);
//! - [`template`]: template refinement (PS4), cutting a new body region
//!   at the difference from the endpoint's previous response.
//!
//! Nothing here touches a database; the store (PS3) and the measurement
//! tool (`benches/piece_store.rs`) are built on these modules.
//!
//! **Untrusted input.** Every function takes arbitrary bytes: none panics,
//! and none creates an unbounded number of pieces from a hostile message
//! (line and piece-count caps in [`head`], a minimum piece size in
//! [`chunk`]).

pub mod chunk;
pub mod codec;
pub mod head;
pub mod parallel;
pub mod recipe;
pub mod search;
pub mod template;

pub use chunk::{chunks, ChunkParamError, ChunkParams, Chunks};
pub use codec::{pack, unpack, unpack_exact, Codec, CodecError, PackHint, PackParams};
pub use head::{head_end, head_lines, HeadLines};
pub use parallel::{
    default_workers, observe_stored, observe_stored_exact, ScanError, ScanOptions, ScanReport,
};
pub use recipe::{
    classify_body, cut_message, decode_ids, decode_recipe, decode_recipe_head, encode_ids,
    encode_recipe, BodyClass, CutMessage, CutParams, PieceId, PieceKind, PieceRef, RecipeError,
};
pub use search::{find_ci, Needle, PieceScan, PieceSearcher, RecipeRef, RowSearch, SearchStats};

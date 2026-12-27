//! External FOSS tool integration (spec §11).
//!
//! A [`Tool`] is an adapter around a command-line program: it knows how to
//! build the exact command for a [`ToolTarget`] ([`Tool::command`]), how to
//! parse the program's machine-readable output ([`Tool::parse`]) and how to
//! turn that into engine-level [`Discovery`]s ([`Tool::into_discoveries`]).
//!
//! Running is separate from adapting: [`ToolRunner::prepare`] builds the
//! command and asks a [`TargetPolicy`] whether the target may be hit, and
//! [`ToolRunner::spawn`] runs a [`CommandSpec`] asynchronously, streaming
//! output lines as [`ToolEvent`]s. Presence detection ([`detect`]) and
//! install hints let the UI explain how to get a missing tool.
//!
//! Users can add tools without code via [`GenericToolConfig`] entries
//! (`[tools.<id>]` in config) registered in a [`ToolRegistry`].

mod command;
mod discovery;
mod error;
mod ffuf;
mod generic;
mod nmap;
mod nxc;
mod nxc_dir;
pub mod nxc_ftp_ls;
pub mod nxc_nfs_ls;
pub mod nxc_roots;
mod policy;
mod presence;
mod registry;
mod retarget;
mod runner;
mod sslscan;
mod subfinder;
mod target;
pub mod term;

pub use command::{shell_quote, CommandSpec, OutputSource};
pub use discovery::{Discovery, DropReason, MAX_LINE_RESULTS};
pub use error::ToolError;
pub(crate) use ffuf::ffuf_flag;
pub use ffuf::{
    parse_ffuf_json, redact_ffuf_command_line, Ffuf, FfufHit, FfufReport, FUZZ_KEYWORD,
    MAX_FFUF_HITS,
};
pub use generic::{DiscoveryKind, GenericResult, GenericTool, GenericToolConfig, OutputFormat};
pub(crate) use nmap::cut as nmap_cut;
pub use nmap::{
    parse_nmap_xml, parse_nmap_xml_with, Nmap, NmapAddress, NmapHost, NmapHostname, NmapLimits,
    NmapOs, NmapPort, NmapRun, NmapScript, ENDS_EARLY as NMAP_ENDS_EARLY, MAX_NMAP_DEPTH,
    MAX_NMAP_HOSTS, MAX_NMAP_PORTS_PER_HOST, MAX_SCRIPT_OUTPUT, NMAP_DEFAULT_ARGS, NMAP_PORT_ARGS,
};
pub use nxc::{parse_nxc_smb, parse_nxc_smb_with, Nxc, NxcLimits, NxcReport};
pub use nxc_dir::{
    nxc_get_failure, nxc_transfer_failure, parse_nxc_dir, NxcDir, NxcDirLimits, NXC_DIR_TOOL,
};
pub use nxc_ftp_ls::{parse_nxc_ftp_ls, NxcFtpLs, NXC_FTP_LS_TOOL};
pub use nxc_nfs_ls::{parse_nxc_nfs_ls, NxcNfsLs, NXC_NFS_LS_TOOL};
pub use policy::{AlwaysAllow, AlwaysConfirm, Decision, TargetPolicy};
pub use presence::{detect, find_in_path, probe_version, Presence};
pub use registry::ToolRegistry;
pub use retarget::retargeting_args;
pub use runner::{
    Captured, Confirmation, ExitInfo, PreparedRun, RunCanceller, RunHandle, RunOutput,
    SpawnOptions, ToolEvent, ToolRunner, DEFAULT_CAPTURE_LIMIT, DEFAULT_KILL_GRACE,
    DEFAULT_MAX_LINE, JOB_TOKEN_VAR, MAX_LIVE, PROXY_ENV_VARS,
};
pub use sslscan::{
    parse_sslscan_xml, parse_sslscan_xml_with, Sslscan, SslscanLimits, SslscanReport,
};
pub use subfinder::{parse_subfinder_jsonl, Subfinder, SubfinderEntry, SubfinderReport};
pub use target::{CidrBlock, ToolTarget};

use std::fmt;
use std::path::PathBuf;

/// Operating system family, used to pick an install hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostOs {
    /// Linux distributions.
    Linux,
    /// macOS.
    MacOs,
    /// Windows.
    Windows,
    /// Anything else (BSDs, …).
    Other,
}

impl HostOs {
    /// The OS this binary was compiled for.
    pub fn current() -> Self {
        match std::env::consts::OS {
            "linux" => Self::Linux,
            "macos" => Self::MacOs,
            "windows" => Self::Windows,
            _ => Self::Other,
        }
    }
}

/// Per-run options a user can tweak before launching a tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolOptions {
    /// Absolute path to the binary (e.g. from [`detect`]); defaults to [`Tool::binary`].
    pub binary_path: Option<PathBuf>,
    /// Replaces the adapter's default arguments (not the output-format flags).
    pub args: Option<Vec<String>>,
    /// Appended after the default (or overridden) arguments.
    pub extra_args: Vec<String>,
    /// Wordlist path for fuzzers (required by ffuf).
    pub wordlist: Option<PathBuf>,
    /// Where tools that write results to a file should write them.
    pub output_file: Option<PathBuf>,
    /// Extra environment variables for the child process.
    pub env: Vec<(String, String)>,
}

/// Parsed, tool-specific output of a run.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ToolResult {
    /// nmap XML report.
    Nmap(NmapRun),
    /// ffuf JSON report.
    Ffuf(FfufReport),
    /// subfinder JSON-lines report.
    Subfinder(SubfinderReport),
    /// sslscan XML report.
    Sslscan(SslscanReport),
    /// NetExec (`nxc smb`) text report (S7).
    Nxc(NxcReport),
    /// One directory's listing on a remote tree (`nxc smb --dir`,
    /// `MAP-SRC`).
    Listing(Box<crate::rtree::Filed>),
    /// Output of a config-registered generic tool.
    Generic(GenericResult),
}

/// An adapter around an external command-line tool. Object-safe.
pub trait Tool: Send + Sync + fmt::Debug {
    /// Stable identifier (`nmap`, `ffuf`, config key for generic tools).
    fn id(&self) -> &str;
    /// Human-readable name for the UI.
    fn display_name(&self) -> &str;
    /// Executable name looked up on `PATH`.
    fn binary(&self) -> &str;
    /// How to install the tool on `os`, as a one-line command or sentence.
    fn install_hint(&self, os: HostOs) -> String;
    /// Arguments that make the tool print its version.
    fn version_args(&self) -> Vec<String> {
        vec!["--version".to_owned()]
    }
    /// Builds the exact command to run against `target`.
    fn command(&self, target: &ToolTarget, opts: &ToolOptions) -> Result<CommandSpec, ToolError>;
    /// Parses the tool's machine-readable output (see [`CommandSpec::output`]).
    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError>;
    /// Whether the output is one result per line, so that a last line
    /// without its line end is half a result when the run was cut off.
    fn line_based(&self) -> bool {
        false
    }
    /// Converts a parsed result into findings; foreign result kinds yield none.
    #[allow(clippy::wrong_self_convention)] // name fixed by the spec (§11)
    fn into_discoveries(&self, result: &ToolResult) -> Vec<Discovery>;
}

/// Program to run: the explicit override from `opts`, else the bare binary name.
pub(crate) fn program_for(tool: &dyn Tool, opts: &ToolOptions) -> PathBuf {
    opts.binary_path
        .clone()
        .unwrap_or_else(|| PathBuf::from(tool.binary()))
}

/// The user's `args` override, else `defaults`, followed by `extra_args`.
pub(crate) fn base_args(opts: &ToolOptions, defaults: &[&str]) -> Vec<String> {
    let mut args: Vec<String> = match &opts.args {
        Some(args) => args.clone(),
        None => defaults.iter().map(|s| (*s).to_owned()).collect(),
    };
    args.extend(opts.extra_args.iter().cloned());
    args
}

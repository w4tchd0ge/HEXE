//! Proxy history actions (B7): sorting, quick filters, annotations, column
//! visibility. They live in [`Action::History`](crate::action::Action) so the
//! palette lists each one with its live binding. Intercept queue commands
//! (B3) live in [`Action::Intercept`](crate::action::Action) the same way.

use hexe_core::history::Highlight;
use hexe_core::intercept::InterceptId;

/// A history table column, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HistoryColumn {
    /// Row id (`#`).
    Id,
    /// Host (with a non-default port).
    Host,
    /// Request method.
    Method,
    /// Path and query.
    Url,
    /// Response status.
    Status,
    /// Response length in bytes.
    Length,
    /// Response MIME kind.
    Mime,
    /// HTML title.
    Title,
    /// Whether the request went over TLS.
    Tls,
    /// Start time (UTC).
    Time,
    /// Upstream round trip.
    Duration,
    /// The tool that sent the request.
    Tool,
    /// User comment.
    Comment,
}

impl HistoryColumn {
    /// Every column in display order.
    pub const ALL: [HistoryColumn; 13] = [
        Self::Id,
        Self::Host,
        Self::Method,
        Self::Url,
        Self::Status,
        Self::Length,
        Self::Mime,
        Self::Title,
        Self::Tls,
        Self::Time,
        Self::Duration,
        Self::Tool,
        Self::Comment,
    ];

    /// Columns the history can be sorted by (see `table::sort_column`; a
    /// test keeps the two in sync).
    pub const SORTABLE: [HistoryColumn; 11] = [
        Self::Id,
        Self::Host,
        Self::Method,
        Self::Url,
        Self::Status,
        Self::Length,
        Self::Mime,
        Self::Title,
        Self::Time,
        Self::Duration,
        Self::Tool,
    ];

    /// Optional columns, highest priority first: at narrow widths they are
    /// dropped from the end of this list.
    pub const BY_PRIORITY: [HistoryColumn; 8] = [
        Self::Length,
        Self::Mime,
        Self::Time,
        Self::Title,
        Self::Duration,
        Self::Tls,
        Self::Tool,
        Self::Comment,
    ];

    /// Header text.
    pub fn header(self) -> &'static str {
        match self {
            Self::Id => "#",
            Self::Host => "Host",
            Self::Method => "Method",
            Self::Url => "URL",
            Self::Status => "Status",
            Self::Length => "Length",
            Self::Mime => "MIME",
            Self::Title => "Title",
            Self::Tls => "TLS",
            Self::Time => "UTC",
            Self::Duration => "Took",
            Self::Tool => "Tool",
            Self::Comment => "Comment",
        }
    }
}

/// A response status class for the quick filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StatusClass {
    /// 200–299.
    Success,
    /// 300–399.
    Redirect,
    /// 400–499.
    ClientError,
    /// 500–599.
    ServerError,
}

impl StatusClass {
    /// Chip label (`2xx`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Success => "2xx",
            Self::Redirect => "3xx",
            Self::ClientError => "4xx",
            Self::ServerError => "5xx",
        }
    }

    /// The status codes it covers.
    pub fn range(self) -> std::ops::RangeInclusive<u16> {
        match self {
            Self::Success => 200..=299,
            Self::Redirect => 300..=399,
            Self::ClientError => 400..=499,
            Self::ServerError => 500..=599,
        }
    }
}

/// One quick filter toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterToggle {
    /// Show only (or also) this status class.
    Status(StatusClass),
    /// Hide images, fonts, stylesheets, scripts and media.
    HideStatic,
    /// Apply the view's hide list (`[proxy] history_hide`; on in a fresh
    /// Proxy history, playtest B8). Scripts are not on the default list.
    HideList,
    /// Only requests with query or body parameters.
    HasParams,
    /// Only in-scope requests.
    InScope,
    /// Cycle the MIME filter (all, HTML, JSON, …).
    MimeNext,
    /// Only rows from the last five minutes (`since:5m`; playtest E2).
    Since,
    /// Only the newest rows (`last:500`; playtest E2).
    Last,
    /// Clear every filter, including the text.
    Clear,
    /// Back to how the view opens: every filter the user set is cleared
    /// and the view's hide list is applied again (a view without one:
    /// the same as [`Self::Clear`]).
    Reset,
}

impl FilterToggle {
    /// Every toggle, in palette order.
    pub const ALL: [FilterToggle; 13] = [
        Self::Status(StatusClass::Success),
        Self::Status(StatusClass::Redirect),
        Self::Status(StatusClass::ClientError),
        Self::Status(StatusClass::ServerError),
        Self::HideStatic,
        Self::HideList,
        Self::HasParams,
        Self::InScope,
        Self::MimeNext,
        Self::Since,
        Self::Last,
        Self::Clear,
        Self::Reset,
    ];
}

/// Something the user can do to the Proxy history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HistoryAction {
    /// Sort by the next column (wrapping), ascending.
    SortNextColumn,
    /// Reverse the sort direction.
    ToggleSortDir,
    /// Sort by this column; again on the same column reverses (header
    /// click, header menu; bindable for the sortable columns).
    SortBy(HistoryColumn),
    /// Toggle a quick filter.
    Filter(FilterToggle),
    /// Cycle the selected row's highlight colour (then none).
    HighlightNext,
    /// Cycle the selected row's highlight colour backwards (from none to
    /// the last colour).
    HighlightPrev,
    /// Set the selected row's highlight colour (`None` clears it; the row
    /// menu's Highlight submenu).
    SetHighlight(Option<Highlight>),
    /// Edit the selected row's comment.
    Comment,
    /// Delete the selected row (asks first).
    Delete,
    /// Select the newest row and follow new traffic.
    Newest,
    /// Show or hide an optional column.
    ToggleColumn(HistoryColumn),
    /// Lens shell (U3): open the menu of the folded columns (a crumb's
    /// click on the context line).
    CrumbMenu,
    /// Lens shell (U3): draw a folded (constant) column again, or fold it
    /// again.
    Unfold(HistoryColumn),
    /// Lens shell (U3): copy a folded column's value.
    CopyFolded(HistoryColumn),
    /// Lens shell (U3, QA-1667): scroll so this row (index in the list) is
    /// in view, the selection unchanged (a minimap cell's click; not
    /// bindable, like the intercept queue's item buttons).
    #[allow(dead_code)] // the minimap is a scroll bar since playtest A3
    ScrollTo(u64),
    /// Completes the filter field's half-typed field name (playtest E9):
    /// the first field it can be.
    Complete,
    /// Completes the half-typed field name with [`Field::ALL`] entry `n`
    /// (a click on the filter note's suggestion; not bindable).
    ///
    /// [`Field::ALL`]: hexe_core::history::filter_lang::Field::ALL
    CompleteWith(u8),
}

impl HistoryAction {
    /// Every bindable history action, in palette order.
    pub fn all() -> Vec<HistoryAction> {
        let mut v = vec![
            Self::SortNextColumn,
            Self::ToggleSortDir,
            Self::HighlightNext,
            Self::HighlightPrev,
            Self::Comment,
            Self::Delete,
            Self::Newest,
        ];
        v.extend(
            Highlight::ALL
                .into_iter()
                .map(Some)
                .chain([None])
                .map(Self::SetHighlight),
        );
        v.extend(HistoryColumn::SORTABLE.into_iter().map(Self::SortBy));
        v.extend(FilterToggle::ALL.into_iter().map(Self::Filter));
        v.extend(
            HistoryColumn::BY_PRIORITY
                .into_iter()
                .map(Self::ToggleColumn),
        );
        v.push(Self::Complete);
        v.push(Self::CrumbMenu);
        v.extend(super::lens_list::FOLDABLE.into_iter().map(Self::Unfold));
        v.extend(super::lens_list::FOLDABLE.into_iter().map(Self::CopyFolded));
        v
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        use FilterToggle as F;
        use HistoryColumn as C;
        use StatusClass as S;
        match self {
            Self::SortNextColumn => ("history.sort_next_column", "Sort history by next column"),
            Self::ToggleSortDir => ("history.toggle_sort_dir", "Reverse history sort order"),
            Self::SortBy(c) => match c {
                C::Id => ("history.sort.id", "Sort history by #"),
                C::Host => ("history.sort.host", "Sort history by Host"),
                C::Method => ("history.sort.method", "Sort history by Method"),
                C::Url => ("history.sort.url", "Sort history by URL"),
                C::Status => ("history.sort.status", "Sort history by Status"),
                C::Length => ("history.sort.length", "Sort history by Length"),
                C::Mime => ("history.sort.mime", "Sort history by MIME"),
                C::Title => ("history.sort.title", "Sort history by Title"),
                C::Time => ("history.sort.time", "Sort history by Time (UTC)"),
                C::Duration => ("history.sort.duration", "Sort history by Took"),
                C::Tool => ("history.sort.tool", "Sort history by Tool"),
                C::Tls | C::Comment => ("history.sort_by", "Sort history by column"),
            },
            Self::SetHighlight(h) => match h {
                Some(Highlight::Red) => ("history.highlight.red", "Highlight history item red"),
                Some(Highlight::Orange) => {
                    ("history.highlight.orange", "Highlight history item orange")
                }
                Some(Highlight::Yellow) => {
                    ("history.highlight.yellow", "Highlight history item yellow")
                }
                Some(Highlight::Green) => {
                    ("history.highlight.green", "Highlight history item green")
                }
                Some(Highlight::Cyan) => ("history.highlight.cyan", "Highlight history item cyan"),
                Some(Highlight::Blue) => ("history.highlight.blue", "Highlight history item blue"),
                Some(Highlight::Pink) => ("history.highlight.pink", "Highlight history item pink"),
                Some(Highlight::Magenta) => (
                    "history.highlight.magenta",
                    "Highlight history item magenta",
                ),
                Some(Highlight::Gray) => ("history.highlight.gray", "Highlight history item gray"),
                None => ("history.highlight.none", "Remove history item highlight"),
            },
            Self::Filter(F::Status(S::Success)) => {
                ("history.filter.2xx", "Toggle history filter: 2xx responses")
            }
            Self::Filter(F::Status(S::Redirect)) => {
                ("history.filter.3xx", "Toggle history filter: 3xx responses")
            }
            Self::Filter(F::Status(S::ClientError)) => {
                ("history.filter.4xx", "Toggle history filter: 4xx responses")
            }
            Self::Filter(F::Status(S::ServerError)) => {
                ("history.filter.5xx", "Toggle history filter: 5xx responses")
            }
            Self::Filter(F::HideStatic) => (
                "history.filter.hide_static",
                "Toggle history filter: hide static assets",
            ),
            Self::Filter(F::HideList) => (
                "history.filter.hide_list",
                "Toggle history filter: hide page assets (the hide list)",
            ),
            Self::Filter(F::HasParams) => (
                "history.filter.has_params",
                "Toggle history filter: only with parameters",
            ),
            Self::Filter(F::InScope) => (
                "history.filter.in_scope",
                "Toggle history filter: only in scope",
            ),
            Self::Filter(F::MimeNext) => ("history.filter.mime_next", "Cycle history MIME filter"),
            Self::Filter(F::Since) => (
                "history.filter.since",
                "Toggle history filter: last 5 minutes (since:5m)",
            ),
            Self::Filter(F::Last) => (
                "history.filter.last",
                "Toggle history filter: newest 500 (last:500)",
            ),
            Self::Filter(F::Clear) => ("history.filter.clear", "Clear history filters"),
            Self::Filter(F::Reset) => (
                "history.filter.reset",
                "Reset history filters (as the view opens)",
            ),
            Self::HighlightNext => (
                "history.highlight_next",
                "Highlight history item (next colour)",
            ),
            Self::HighlightPrev => (
                "history.highlight_prev",
                "Highlight history item (previous colour)",
            ),
            Self::Comment => ("history.comment", "Comment on history item"),
            Self::Delete => ("history.delete", "Delete history item"),
            Self::Newest => ("history.newest", "Select newest history item"),
            Self::ToggleColumn(c) => match c {
                C::Length => (
                    "history.column.length",
                    "Show or hide history column: Length",
                ),
                C::Mime => ("history.column.mime", "Show or hide history column: MIME"),
                C::Title => ("history.column.title", "Show or hide history column: Title"),
                C::Tls => ("history.column.tls", "Show or hide history column: TLS"),
                C::Time => (
                    "history.column.time",
                    "Show or hide history column: Time (UTC)",
                ),
                C::Duration => (
                    "history.column.duration",
                    "Show or hide history column: Took",
                ),
                C::Tool => ("history.column.tool", "Show or hide history column: Tool"),
                C::Comment => (
                    "history.column.comment",
                    "Show or hide history column: Comment",
                ),
                C::Id | C::Host | C::Method | C::Url | C::Status => {
                    ("history.column", "Show or hide history column")
                }
            },
            Self::CrumbMenu => ("history.crumb_menu", "Open folded columns menu"),
            Self::Unfold(c) => match c {
                C::Host => ("history.unfold.host", "Show or fold history column: Host"),
                C::Method => (
                    "history.unfold.method",
                    "Show or fold history column: Method",
                ),
                C::Status => (
                    "history.unfold.status",
                    "Show or fold history column: Status",
                ),
                C::Length => ("history.unfold.size", "Show or fold history column: Size"),
                C::Mime => ("history.unfold.type", "Show or fold history column: Type"),
                C::Tls => ("history.unfold.tls", "Show or fold history column: TLS"),
                C::Tool => ("history.unfold.tool", "Show or fold history column: Tool"),
                _ => ("history.unfold", "Show or fold history column"),
            },
            Self::CopyFolded(c) => match c {
                C::Host => ("history.copy_folded.host", "Copy folded value: Host"),
                C::Method => ("history.copy_folded.method", "Copy folded value: Method"),
                C::Status => ("history.copy_folded.status", "Copy folded value: Status"),
                C::Length => ("history.copy_folded.size", "Copy folded value: Size"),
                C::Mime => ("history.copy_folded.type", "Copy folded value: Type"),
                C::Tls => ("history.copy_folded.tls", "Copy folded value: TLS"),
                C::Tool => ("history.copy_folded.tool", "Copy folded value: Tool"),
                _ => ("history.copy_folded", "Copy folded value"),
            },
            Self::ScrollTo(_) => ("history.scroll_to", "Scroll history to a row"),
            Self::Complete => (
                "history.filter.complete",
                "Complete the filter's field name",
            ),
            Self::CompleteWith(_) => (
                "history.filter.complete_with",
                "Complete the filter with a field",
            ),
        }
    }
}

/// A WebSockets history column (roles-tables): the sort key and the
/// heading, in display order. Every column sorts; the default (Id,
/// ascending) reproduces the order the table has always shown (oldest
/// first). `pub` as the other command-carried column enums are:
/// `InterceptCmd::WsSortBy` carries it into the crate-wide `Action`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WsCol {
    /// The message id (`#`).
    Id,
    /// The connection (the upgrade request's row).
    Conn,
    /// Direction (to server / to client).
    Dir,
    /// The frame's opcode.
    Type,
    /// Payload length.
    Length,
    /// When it was relayed (UTC).
    Time,
    /// The flags word.
    Flags,
    /// The connection's URL.
    Url,
}

impl WsCol {
    /// Every column, in display order.
    pub const ALL: [WsCol; 8] = [
        WsCol::Id,
        WsCol::Conn,
        WsCol::Dir,
        WsCol::Type,
        WsCol::Length,
        WsCol::Time,
        WsCol::Flags,
        WsCol::Url,
    ];

    /// The column's key among the header's and cells' siblings.
    pub const fn key(self) -> &'static str {
        match self {
            WsCol::Id => "id",
            WsCol::Conn => "conn",
            WsCol::Dir => "dir",
            WsCol::Type => "type",
            WsCol::Length => "length",
            WsCol::Time => "time",
            WsCol::Flags => "flags",
            WsCol::Url => "url",
        }
    }

    /// The column's heading.
    pub const fn label(self) -> &'static str {
        match self {
            WsCol::Id => "#",
            WsCol::Conn => "Conn",
            WsCol::Dir => "Dir",
            WsCol::Type => "Type",
            WsCol::Length => "Length",
            WsCol::Time => "UTC",
            WsCol::Flags => "Flags",
            WsCol::Url => "URL",
        }
    }
}

/// Something the user can do to the intercept queue (B3) beyond the
/// top-level Forward / Drop / Toggle intercept actions. Lives in
/// [`Action::Intercept`](crate::action::Action) so the palette lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InterceptCmd {
    /// Forward every queued message (edits included); intercept stays on.
    ForwardAll,
    /// Turn response interception on or off.
    ToggleResponses,
    /// Turn the `Content-Length` update of an edited message on forward on
    /// or off (`[proxy] intercept_update_content_length`, saved).
    ToggleAutoLength,
    /// The app flipped that switch: the view mirrors `on` (not bindable).
    SetAutoLength(bool),
    /// Go to Proxy and show the intercept view.
    ShowIntercept,
    /// Go to Proxy and show the HTTP history.
    ShowHistory,
    /// Go to Proxy and show the WebSockets history (B5).
    ShowWebSockets,
    /// Turn intercepting WebSocket messages to the server on or off.
    ToggleWsToServer,
    /// Turn intercepting WebSocket messages to the client on or off.
    ToggleWsToClient,
    /// WebSockets history: cycle the direction filter (both, to server,
    /// to client).
    WsDirection,
    /// WebSockets history: cycle the message type filter (all, data,
    /// control).
    WsKind,
    /// WebSockets history: only edited or dropped messages.
    WsEditedOnly,
    /// WebSockets history: show the message as text or hex.
    WsHex,
    /// WebSockets history: clear every filter.
    WsClearFilters,
    /// WebSockets history: sort the message table by this column; again on
    /// the same column reverses (a heading press; roles-tables — click and
    /// palette only, no chord).
    WsSortBy(WsCol),
    /// Forward this queue item (a button carries the id it was drawn for,
    /// so a release after the queue moved on fires nothing; not bindable).
    ForwardItem(InterceptId),
    /// Drop this queue item (button; not bindable).
    DropItem(InterceptId),
    /// Forward all, from the toolbar button drawn at this queue generation:
    /// if the queue changed since, nothing happens (not bindable).
    ForwardAllAt(u64),
    /// Turn intercept on (`true`) or off, from the toolbar button drawn in
    /// the other state: if the state already changed, nothing happens (not
    /// bindable).
    SetEnabled(bool),
    /// A message rule's view chip (UA2, EDITOR-03): this view on the
    /// request (`false`) or the response pane, whichever is focused (a
    /// click carries its pane; not bindable).
    PaneView {
        /// The response pane, else the request.
        response: bool,
        /// The view.
        view: crate::action::ViewCmd,
    },
}

impl InterceptCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<InterceptCmd> {
        vec![
            Self::ForwardAll,
            Self::ToggleResponses,
            Self::ToggleAutoLength,
            Self::ShowIntercept,
            Self::ShowHistory,
        ]
    }

    /// The WebSocket commands (B5), listed after the HTTP history actions.
    pub fn ws_all() -> Vec<InterceptCmd> {
        let mut v = vec![
            Self::ShowWebSockets,
            Self::ToggleWsToServer,
            Self::ToggleWsToClient,
            Self::WsDirection,
            Self::WsKind,
            Self::WsEditedOnly,
            Self::WsHex,
            Self::WsClearFilters,
        ];
        v.extend(WsCol::ALL.iter().map(|c| Self::WsSortBy(*c)));
        v
    }

    /// True for the commands that bring the Proxy view to the front.
    pub fn shows_view(self) -> bool {
        matches!(
            self,
            Self::ShowIntercept | Self::ShowHistory | Self::ShowWebSockets
        )
    }

    /// True for the commands of the WebSockets history view (they show it
    /// when run from elsewhere).
    pub fn ws_view(self) -> bool {
        matches!(
            self,
            Self::WsDirection
                | Self::WsKind
                | Self::WsEditedOnly
                | Self::WsHex
                | Self::WsClearFilters
                | Self::WsSortBy(_)
        )
    }

    /// True if running the command brings Proxy to the front.
    pub fn shows_proxy(self) -> bool {
        self.shows_view() || self.ws_view()
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            Self::ForwardAll => ("proxy.forward_all", "Forward all intercepted messages"),
            Self::ToggleResponses => ("proxy.intercept_responses", "Toggle intercepting responses"),
            Self::ToggleAutoLength => (
                "proxy.intercept_update_content_length",
                "Toggle updating Content-Length on forward",
            ),
            Self::SetAutoLength(_) => (
                "proxy.intercept_set_update_content_length",
                "Set updating Content-Length on forward",
            ),
            Self::ShowIntercept => ("proxy.show_intercept", "Go to Proxy intercept"),
            Self::ShowHistory => ("proxy.show_history", "Go to Traffic › proxy"),
            Self::ShowWebSockets => ("proxy.show_websockets", "Go to Proxy WebSockets history"),
            Self::ToggleWsToServer => (
                "proxy.intercept_ws_to_server",
                "Toggle intercepting WebSocket messages to the server",
            ),
            Self::ToggleWsToClient => (
                "proxy.intercept_ws_to_client",
                "Toggle intercepting WebSocket messages to the client",
            ),
            Self::WsDirection => ("websockets.direction", "Cycle WebSockets direction filter"),
            Self::WsKind => ("websockets.kind", "Cycle WebSockets message type filter"),
            Self::WsEditedOnly => (
                "websockets.edited",
                "Only edited or dropped WebSocket messages",
            ),
            Self::WsHex => ("websockets.hex", "Toggle WebSocket message hex view"),
            Self::WsClearFilters => ("websockets.clear", "Clear WebSockets filters"),
            Self::WsSortBy(c) => match c {
                WsCol::Id => ("websockets.sort.id", "Sort messages by #"),
                WsCol::Conn => ("websockets.sort.conn", "Sort messages by connection"),
                WsCol::Dir => ("websockets.sort.dir", "Sort messages by direction"),
                WsCol::Type => ("websockets.sort.type", "Sort messages by type"),
                WsCol::Length => ("websockets.sort.length", "Sort messages by length"),
                WsCol::Time => ("websockets.sort.time", "Sort messages by time"),
                WsCol::Flags => ("websockets.sort.flags", "Sort messages by flags"),
                WsCol::Url => ("websockets.sort.url", "Sort messages by URL"),
            },
            Self::ForwardItem(_) => ("proxy.forward_item", "Forward intercepted message"),
            Self::DropItem(_) => ("proxy.drop_item", "Drop intercepted message"),
            Self::ForwardAllAt(_) => ("proxy.forward_all_at", "Forward all intercepted messages"),
            Self::SetEnabled(_) => ("proxy.intercept_set", "Turn intercept on or off"),
            // The request's chip is `View: …` on its own pane: the same id
            // and title, so help, the palette and the tutorial's anchors
            // name it so. The response's chips have ids of their own, so a
            // tutorial anchor on `view.raw` lights the request's chip, not
            // the response's drawn after it (UA2 QA).
            Self::PaneView {
                response: true,
                view: crate::action::ViewCmd::Raw,
            } => ("view.response_raw", "Response view: raw"),
            Self::PaneView {
                response: true,
                view: crate::action::ViewCmd::Hex,
            } => ("view.response_hex", "Response view: hex"),
            Self::PaneView { view, .. } => view.meta(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_columns_partition() {
        let all = HistoryAction::all();
        let ids: HashSet<_> = all.iter().map(|a| a.meta().0).collect();
        assert_eq!(ids.len(), all.len());
        for a in &all {
            assert!(a.meta().0.starts_with("history."));
        }
    }
}

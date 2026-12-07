"""Small VT/xterm screen emulator for the harness (standard library only).

Handles what a ratatui/crossterm app writes: cursor movement, erase, insert/
delete, scroll regions, the alternate screen, autowrap, wide (East Asian
Wide/Fullwidth) characters and combining marks. SGR colours and attributes
are tracked per cell (`Screen.styles()`, `describe_style`, `digest`).
Terminal queries are answered the way xterm answers them
(see `Screen.replies`).
"""

import codecs
import re
import unicodedata

CSI_RE = re.compile(r"\x1b\[([0-?]*)([ -/]*)([@-~])")


def char_width(ch):
    """Cells a character takes (0 for combining/zero-width, 2 for wide)."""
    o = ord(ch)
    if o == 0x200D or o == 0xFE0F or 0x200B <= o <= 0x200F:
        return 0
    if unicodedata.combining(ch) or unicodedata.category(ch) in ("Mn", "Me", "Cf"):
        return 0
    if unicodedata.east_asian_width(ch) in ("W", "F"):
        return 2
    return 1


# ---- styles ----------------------------------------------------------------
# A cell style is a tuple (fg, bg, flags, ul): fg/bg are None (terminal
# default), an int 0..255 (palette index) or a "#rrggbb" string; flags is a
# bitmask of the SGR attributes below; ul is the underline style (1 single,
# 2 double, 3 curly, 4 dotted, 5 dashed; 0 none).
BOLD, DIM, ITALIC, UNDERLINE, BLINK, REVERSE, HIDDEN, STRIKE = (1, 2, 4, 8, 16, 32, 64, 128)
FLAG_NAMES = [(BOLD, "bold"), (DIM, "dim"), (ITALIC, "italic"), (UNDERLINE, "underline"),
              (BLINK, "blink"), (REVERSE, "reverse"), (HIDDEN, "hidden"), (STRIKE, "strike")]
UL_NAMES = {2: "double", 3: "curly", 4: "dotted", 5: "dashed"}
DEFAULT_STYLE = (None, None, 0, 0)
ANSI16 = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
          "bright-black", "bright-red", "bright-green", "bright-yellow", "bright-blue",
          "bright-magenta", "bright-cyan", "bright-white"]


def palette_hex(n):
    """xterm's 256-colour palette entry n (16..255) as #rrggbb."""
    if n < 232:
        n -= 16
        lv = [0, 95, 135, 175, 215, 255]
        r, g, b = lv[n // 36], lv[(n // 6) % 6], lv[n % 6]
    else:
        r = g = b = 8 + 10 * (n - 232)
    return "#%02x%02x%02x" % (r, g, b)


def colour_name(c):
    """A colour as a 16-colour name, '#rrggbb' or 'default'."""
    if c is None:
        return "default"
    if isinstance(c, int):
        return ANSI16[c] if c < 16 else palette_hex(c)
    return c


def flag_words(flags, ul=0):
    """Attribute names set in `flags` (underline style named if not single)."""
    out = []
    for bit, name in FLAG_NAMES:
        if flags & bit:
            if bit == UNDERLINE and ul in UL_NAMES:
                name = "underline(%s)" % UL_NAMES[ul]
            out.append(name)
    return out


def describe_style(st, rel=None):
    """Words for a style; with `rel`, only what differs from `rel`."""
    fg, bg, flags, ul = st
    rfg, rbg, rflags, rul = rel if rel is not None else DEFAULT_STYLE
    parts = []
    on = flag_words(flags & ~rflags, ul)
    if flags & rflags & UNDERLINE and ul != rul:
        on += flag_words(UNDERLINE, ul)
    if on:
        parts.append("+".join(on))
    off = flag_words(rflags & ~flags)
    if off:
        parts.append("+".join("no-" + w for w in off))
    if fg != rfg:
        parts.append("fg=" + colour_name(fg))
    if bg != rbg:
        parts.append("bg=" + colour_name(bg))
    return " ".join(parts)


class Buffer:
    def __init__(self, rows, cols):
        self.rows, self.cols = rows, cols
        self.g = [[" "] * cols for _ in range(rows)]
        self.a = [[DEFAULT_STYLE] * cols for _ in range(rows)]

    def blank_row(self):
        return [" "] * self.cols

    def blank_attrs(self, st=DEFAULT_STYLE):
        return [st] * self.cols

    def resize(self, rows, cols):
        g, a = [], []
        for y in range(rows):
            row = self.g[y] if y < len(self.g) else []
            row = (row + [" "] * cols)[:cols]
            if cols and row[-1] == "":  # cut a wide char in half
                row[-1] = " "
            g.append(row)
            arow = self.a[y] if y < len(self.a) else []
            a.append((arow + [DEFAULT_STYLE] * cols)[:cols])
        self.g, self.a, self.rows, self.cols = g, a, rows, cols


class Screen:
    """Terminal state. `feed(bytes)` updates it; `replies` collects answers."""

    def __init__(self, rows, cols, kitty=False, background="0000/0000/0000",
                 foreground="ffff/ffff/ffff"):
        self.rows, self.cols = rows, cols
        self.kitty_supported = kitty
        self.bg, self.fg = background, foreground
        self.main = Buffer(rows, cols)
        self.alt = Buffer(rows, cols)
        self.buf = self.main
        self.alt_active = False
        self.decoder = codecs.getincrementaldecoder("utf-8")(errors="replace")
        self.pending = ""
        self.replies = []
        self.reset_modes()

    # ---- state -------------------------------------------------------------
    def reset_modes(self):
        self.x = self.y = 0
        self.wrap_pending = False
        self.top, self.bottom = 0, self.rows - 1
        self.saved = (0, 0)
        self.saved_main = (0, 0)
        self.cursor_visible = True
        self.app_cursor = False  # DECCKM
        self.autowrap = True
        self.mouse = set()  # 1000/1002/1003/1006 ...
        self.bracketed_paste = False
        self.focus_events = False
        self.kitty_stack = []  # pushed kitty keyboard flags
        self.title = ""
        self.pen = DEFAULT_STYLE  # current SGR state
        self.saved_pen = DEFAULT_STYLE

    def erase_style(self):
        """Style of erased cells: the current background only (xterm BCE)."""
        return (None, self.pen[1], 0, 0)

    @property
    def kitty_flags(self):
        return self.kitty_stack[-1] if self.kitty_stack else 0

    def resize(self, rows, cols):
        self.rows, self.cols = rows, cols
        self.main.resize(rows, cols)
        self.alt.resize(rows, cols)
        self.top, self.bottom = 0, rows - 1
        self.x = min(self.x, cols - 1)
        self.y = min(self.y, rows - 1)
        self.wrap_pending = False

    # ---- output ------------------------------------------------------------
    def lines(self):
        """The grid as strings; a wide char's second cell is omitted."""
        return ["".join(c for c in row if c != "") for row in self.buf.g]

    def cells(self):
        return [list(row) for row in self.buf.g]

    def styles(self):
        """Per-cell styles, same shape as `cells()`."""
        return [list(row) for row in self.buf.a]

    # ---- input -------------------------------------------------------------
    def feed(self, data):
        self.pending += self.decoder.decode(data)
        s = self.pending
        i, n = 0, len(s)
        while i < n:
            ch = s[i]
            if ch == "\x1b":
                used = self._escape(s, i)
                if used is None:  # incomplete: wait for more bytes
                    break
                i += used
                continue
            if ch < " " or ch == "\x7f":
                self._control(ch)
                i += 1
                continue
            if 0x80 <= ord(ch) < 0xA0:  # C1 controls: ignore
                i += 1
                continue
            self._print(ch)
            i += 1
        self.pending = s[i:]
        if len(self.pending) > 65536:  # runaway unterminated string
            self.pending = ""

    def _control(self, ch):
        if ch == "\r":
            self.x = 0
            self.wrap_pending = False
        elif ch in "\n\x0b\x0c":
            self._linefeed()
        elif ch == "\b":
            if self.wrap_pending:
                self.wrap_pending = False
            elif self.x > 0:
                self.x -= 1
        elif ch == "\t":
            self.x = min(((self.x // 8) + 1) * 8, self.cols - 1)
            self.wrap_pending = False

    def _linefeed(self):
        self.wrap_pending = False
        if self.y == self.bottom:
            self._scroll_up(1)
        elif self.y < self.rows - 1:
            self.y += 1

    def _reverse_index(self):
        if self.y == self.top:
            self._scroll_down(1)
        elif self.y > 0:
            self.y -= 1

    def _scroll_up(self, n):
        g, a = self.buf.g, self.buf.a
        for _ in range(min(n, self.bottom - self.top + 1)):
            del g[self.top]
            g.insert(self.bottom, self.buf.blank_row())
            del a[self.top]
            a.insert(self.bottom, self.buf.blank_attrs(self.erase_style()))

    def _scroll_down(self, n):
        g, a = self.buf.g, self.buf.a
        for _ in range(min(n, self.bottom - self.top + 1)):
            del g[self.bottom]
            g.insert(self.top, self.buf.blank_row())
            del a[self.bottom]
            a.insert(self.top, self.buf.blank_attrs(self.erase_style()))

    def _print(self, ch):
        w = char_width(ch)
        g = self.buf.g
        if w == 0:
            # combining: attach to the previous cell
            px, py = (self.x - 1, self.y) if not self.wrap_pending else (self.x, self.y)
            if px >= 0 and g[py][px] == "" and px > 0:
                px -= 1
            if px >= 0:
                g[py][px] += ch
            return
        if self.wrap_pending and self.autowrap:
            self.x = 0
            self._linefeed()
        self.wrap_pending = False
        if w == 2 and self.x == self.cols - 1:
            if self.autowrap:
                g[self.y][self.x] = " "
                self.buf.a[self.y][self.x] = self.pen
                self.x = 0
                self._linefeed()
            else:
                return
        row = g[self.y]
        # overwriting half of a wide char clears the other half
        if row[self.x] == "" and self.x > 0:
            row[self.x - 1] = " "
        if w == 1 and self.x + 1 < self.cols and row[self.x + 1] == "":
            row[self.x + 1] = " "
        row[self.x] = ch
        arow = self.buf.a[self.y]
        arow[self.x] = self.pen
        if w == 2:
            if self.x + 2 < self.cols and row[self.x + 2] == "":
                row[self.x + 2] = " "
            row[self.x + 1] = ""
            arow[self.x + 1] = self.pen
        if self.x + w >= self.cols:
            self.x = self.cols - 1
            self.wrap_pending = True
        else:
            self.x += w

    # ---- escapes -----------------------------------------------------------
    def _escape(self, s, i):
        """Handles the escape at s[i]; returns chars used or None if incomplete."""
        if i + 1 >= len(s):
            return None
        c = s[i + 1]
        if c == "[":
            m = CSI_RE.match(s, i)
            if not m:
                # incomplete or malformed: wait unless clearly garbage
                tail = s[i + 2:i + 64]
                if re.fullmatch(r"[0-?]*[ -/]*", tail) and len(tail) < 62:
                    return None
                return 2
            self._csi(m.group(1), m.group(2), m.group(3))
            return m.end() - i
        if c in "]P_^X":  # OSC / DCS / APC / PM / SOS: string until ST or BEL
            j = i + 2
            while True:
                k_bel = s.find("\x07", j) if c == "]" else -1
                k_st = s.find("\x1b\\", j)
                ends = [k for k in (k_bel, k_st) if k >= 0]
                if not ends:
                    return None
                k = min(ends)
                body = s[i + 2:k]
                if c == "]":
                    self._osc(body)
                elif c == "P":
                    self._dcs(body)
                return k - i + (1 if k == k_bel else 2)
        if c in "()*+-./":  # charset designation
            return 3 if i + 2 < len(s) else None
        if c == "#":
            return 3 if i + 2 < len(s) else None
        if c == "7":
            self.saved = (self.x, self.y)
            self.saved_pen = self.pen
        elif c == "8":
            self.x, self.y = self.saved
            self.pen = self.saved_pen
            self.wrap_pending = False
        elif c == "D":
            self._linefeed()
        elif c == "E":
            self.x = 0
            self._linefeed()
        elif c == "M":
            self._reverse_index()
        elif c == "c":
            self.main = Buffer(self.rows, self.cols)
            self.alt = Buffer(self.rows, self.cols)
            self.buf = self.main
            self.alt_active = False
            self.reset_modes()
        return 2

    def _osc(self, body):
        num, _, arg = body.partition(";")
        if num in ("0", "2"):
            self.title = arg
        elif num in ("10", "11") and arg == "?":
            col = self.fg if num == "10" else self.bg
            self.replies.append("\x1b]%s;rgb:%s\x1b\\" % (num, col))

    def _dcs(self, body):
        pass  # XTGETTCAP etc.: xterm answers only with allowTcapOps; ignore

    def _csi(self, params, inter, final):
        priv = params[:1] if params[:1] in ("?", ">", "<", "=") else ""
        p = params[len(priv):]
        nums = []
        for part in p.split(";") if p else []:
            sub = part.split(":")[0]
            nums.append(int(sub) if sub.isdigit() else 0)

        def arg(k, default=1):
            v = nums[k] if k < len(nums) else 0
            return v if v else default

        if inter:
            return  # DECSCUSR (" q"), etc.
        if priv == "?":
            if final in "hl":
                for m in nums:
                    self._dec_mode(m, final == "h")
            elif final == "u":  # kitty keyboard query
                if self.kitty_supported:
                    self.replies.append("\x1b[?%du" % self.kitty_flags)
            elif final == "n" and nums and nums[0] == 6:
                self.replies.append("\x1b[?%d;%dR" % (self.y + 1, self.x + 1))
            return
        if priv == ">":
            if final == "u":  # kitty push
                if self.kitty_supported:
                    self.kitty_stack.append(nums[0] if nums else 0)
                    self.kitty_stack = self.kitty_stack[-16:]
            elif final == "c":  # DA2
                self.replies.append("\x1b[>41;390;0c")
            return
        if priv == "<":
            if final == "u" and self.kitty_supported:  # kitty pop
                for _ in range(arg(0)):
                    if self.kitty_stack:
                        self.kitty_stack.pop()
            return
        if priv == "=":
            if final == "u" and self.kitty_supported:
                flags = nums[0] if nums else 0
                if self.kitty_stack:
                    self.kitty_stack[-1] = flags
                else:
                    self.kitty_stack.append(flags)
            return
        g = self.buf.g
        if final in "Hf":
            self.y = min(max(arg(0) - 1, 0), self.rows - 1)
            self.x = min(max(arg(1) - 1, 0), self.cols - 1)
            self.wrap_pending = False
        elif final == "A":
            self.y = max(self.y - arg(0), self.top if self.y >= self.top else 0)
            self.wrap_pending = False
        elif final in "Be":
            self.y = min(self.y + arg(0), self.bottom if self.y <= self.bottom else self.rows - 1)
            self.wrap_pending = False
        elif final in "Ca":
            self.x = min(self.x + arg(0), self.cols - 1)
            self.wrap_pending = False
        elif final == "D":
            self.x = max(self.x - arg(0), 0)
            self.wrap_pending = False
        elif final == "E":
            self.y = min(self.y + arg(0), self.rows - 1)
            self.x = 0
        elif final == "F":
            self.y = max(self.y - arg(0), 0)
            self.x = 0
        elif final in "G`":
            self.x = min(max(arg(0) - 1, 0), self.cols - 1)
            self.wrap_pending = False
        elif final == "d":
            self.y = min(max(arg(0) - 1, 0), self.rows - 1)
            self.wrap_pending = False
        elif final == "J":
            mode = nums[0] if nums else 0
            es = self.erase_style()
            if mode == 0:
                self._erase_line(self.y, self.x, self.cols)
                for y in range(self.y + 1, self.rows):
                    g[y] = self.buf.blank_row()
                    self.buf.a[y] = self.buf.blank_attrs(es)
            elif mode == 1:
                for y in range(0, self.y):
                    g[y] = self.buf.blank_row()
                    self.buf.a[y] = self.buf.blank_attrs(es)
                self._erase_line(self.y, 0, self.x + 1)
            else:
                for y in range(self.rows):
                    g[y] = self.buf.blank_row()
                    self.buf.a[y] = self.buf.blank_attrs(es)
        elif final == "K":
            mode = nums[0] if nums else 0
            if mode == 0:
                self._erase_line(self.y, self.x, self.cols)
            elif mode == 1:
                self._erase_line(self.y, 0, self.x + 1)
            else:
                self._erase_line(self.y, 0, self.cols)
        elif final == "X":
            self._erase_line(self.y, self.x, min(self.x + arg(0), self.cols))
        elif final == "@":
            row, arow, es = g[self.y], self.buf.a[self.y], self.erase_style()
            n = min(arg(0), self.cols - self.x)
            g[self.y] = (row[:self.x] + [" "] * n + row[self.x:])[:self.cols]
            self.buf.a[self.y] = (arow[:self.x] + [es] * n + arow[self.x:])[:self.cols]
        elif final == "P":
            row, arow, es = g[self.y], self.buf.a[self.y], self.erase_style()
            n = min(arg(0), self.cols - self.x)
            g[self.y] = row[:self.x] + row[self.x + n:] + [" "] * n
            self.buf.a[self.y] = arow[:self.x] + arow[self.x + n:] + [es] * n
        elif final == "L":
            if self.top <= self.y <= self.bottom:
                a, es = self.buf.a, self.erase_style()
                for _ in range(min(arg(0), self.bottom - self.y + 1)):
                    del g[self.bottom]
                    g.insert(self.y, self.buf.blank_row())
                    del a[self.bottom]
                    a.insert(self.y, self.buf.blank_attrs(es))
        elif final == "M":
            if self.top <= self.y <= self.bottom:
                a, es = self.buf.a, self.erase_style()
                for _ in range(min(arg(0), self.bottom - self.y + 1)):
                    del g[self.y]
                    g.insert(self.bottom, self.buf.blank_row())
                    del a[self.y]
                    a.insert(self.bottom, self.buf.blank_attrs(es))
        elif final == "S":
            self._scroll_up(arg(0))
        elif final == "T" and len(nums) <= 1:
            self._scroll_down(arg(0))
        elif final == "r":
            top = arg(0) - 1
            bottom = arg(1, self.rows) - 1
            if 0 <= top < bottom < self.rows:
                self.top, self.bottom = top, bottom
            else:
                self.top, self.bottom = 0, self.rows - 1
            self.x = self.y = 0
            self.wrap_pending = False
        elif final == "s" and not nums:
            self.saved = (self.x, self.y)
            self.saved_pen = self.pen
        elif final == "u" and not nums:
            self.x, self.y = self.saved
        elif final == "n":
            if nums and nums[0] == 5:
                self.replies.append("\x1b[0n")
            elif nums and nums[0] == 6:
                self.replies.append("\x1b[%d;%dR" % (self.y + 1, self.x + 1))
        elif final == "c" and (not nums or nums[0] == 0):
            # DA1 as xterm (VT220 class, ANSI colour); no Sixel attribute
            self.replies.append("\x1b[?62;22c")
        elif final == "m":
            self._sgr(p)
        # "t" (window ops; xterm disallows reports by default), "q": ignored

    def _sgr(self, p):
        """Applies an SGR parameter string (`;` params, `:` sub-params)."""
        fg, bg, flags, ul = self.pen
        groups = ([[int(x) if x.isdigit() else None for x in part.split(":")]
                   for part in p.split(";")] if p else [[0]])
        i = 0

        def colour(grp):
            """Extended colour (38/48/58) from a colon group or the next params."""
            nonlocal i
            if len(grp) > 1:  # 38:5:n or 38:2:[colourspace]:r:g:b
                sub = grp[1:]
                if sub[0] == 5 and len(sub) > 1 and sub[1] is not None:
                    return min(sub[1], 255)
                if sub[0] == 2:
                    rgb = [v or 0 for v in sub[1:]]
                    rgb = rgb[-3:] if len(rgb) >= 3 else (rgb + [0, 0, 0])[:3]
                    return "#%02x%02x%02x" % tuple(min(v, 255) for v in rgb)
                return None
            rest = groups[i:]
            kind = rest[0][0] if rest else None
            if kind == 5 and len(rest) > 1:
                i += 2
                return min(rest[1][0] or 0, 255)
            if kind == 2 and len(rest) > 3:
                i += 4
                return "#%02x%02x%02x" % tuple(min(r[0] or 0, 255) for r in rest[1:4])
            i = len(groups)  # malformed: ignore the rest
            return None

        while i < len(groups):
            grp = groups[i]
            c = grp[0] or 0
            i += 1
            if c == 0:
                fg, bg, flags, ul = DEFAULT_STYLE
            elif c == 1:
                flags |= BOLD
            elif c == 2:
                flags |= DIM
            elif c == 3:
                flags |= ITALIC
            elif c == 4:
                style = grp[1] if len(grp) > 1 and grp[1] is not None else 1
                if style == 0:
                    flags &= ~UNDERLINE
                    ul = 0
                else:
                    flags |= UNDERLINE
                    ul = style
            elif c in (5, 6):
                flags |= BLINK
            elif c == 7:
                flags |= REVERSE
            elif c == 8:
                flags |= HIDDEN
            elif c == 9:
                flags |= STRIKE
            elif c == 21:
                flags |= UNDERLINE
                ul = 2
            elif c == 22:
                flags &= ~(BOLD | DIM)
            elif c == 23:
                flags &= ~ITALIC
            elif c == 24:
                flags &= ~UNDERLINE
                ul = 0
            elif c == 25:
                flags &= ~BLINK
            elif c == 27:
                flags &= ~REVERSE
            elif c == 28:
                flags &= ~HIDDEN
            elif c == 29:
                flags &= ~STRIKE
            elif 30 <= c <= 37:
                fg = c - 30
            elif c == 38:
                fg = colour(grp)
            elif c == 39:
                fg = None
            elif 40 <= c <= 47:
                bg = c - 40
            elif c == 48:
                bg = colour(grp)
            elif c == 49:
                bg = None
            elif c == 58:  # underline colour: parsed, not tracked
                colour(grp)
            elif 90 <= c <= 97:
                fg = c - 90 + 8
            elif 100 <= c <= 107:
                bg = c - 100 + 8
        self.pen = (fg, bg, flags, ul)

    def _erase_line(self, y, x0, x1):
        row, arow, es = self.buf.g[y], self.buf.a[y], self.erase_style()
        if x0 > 0 and row[x0] == "":
            row[x0 - 1] = " "
            arow[x0 - 1] = es
        if x1 < self.cols and row[x1] == "":
            row[x1] = " "
            arow[x1] = es
        for x in range(x0, x1):
            row[x] = " "
            arow[x] = es
        self.wrap_pending = False

    def _dec_mode(self, m, on):
        if m == 1:
            self.app_cursor = on
        elif m == 7:
            self.autowrap = on
        elif m == 25:
            self.cursor_visible = on
        elif m in (47, 1047, 1049):
            if on and not self.alt_active:
                if m == 1049:
                    self.saved_main = (self.x, self.y)
                self.alt = Buffer(self.rows, self.cols)
                self.buf = self.alt
                self.alt_active = True
            elif not on and self.alt_active:
                self.buf = self.main
                self.alt_active = False
                if m == 1049:
                    self.x, self.y = self.saved_main
        elif m in (9, 1000, 1001, 1002, 1003, 1005, 1006, 1015, 1016):
            if on:
                self.mouse.add(m)
            else:
                self.mouse.discard(m)
        elif m == 1004:
            self.focus_events = on
        elif m == 2004:
            self.bracketed_paste = on


# ---- attribute digest --------------------------------------------------------
SALIENT = BOLD | ITALIC | UNDERLINE | REVERSE | STRIKE | DIM | BLINK
DIGEST_ROW_RUNS = 8      # runs shown per row before eliding plain colour runs
DIGEST_MAX_LINES = 45    # digest lines before eliding the rest
DIGEST_REPEAT_ROWS = 4   # a run on this many rows in the same columns is listed once
DIGEST_AREA_RECTS = 6    # rectangles listed per background area


def _runs(chars, sts):
    """Maximal runs of one style in a row: [(x0, x1, style, text)]."""
    out = []
    x, n = 0, len(chars)
    while x < n:
        st = sts[x]
        x1 = x
        while x1 + 1 < n and sts[x1 + 1] == st:
            x1 += 1
        out.append((x, x1, st, "".join(chars[x:x1 + 1])))
        x = x1 + 1
    return out


def _dominant(styles):
    count = {}
    for st in styles:
        count[st] = count.get(st, 0) + 1
    return max(count.items(), key=lambda kv: kv[1])[0] if count else DEFAULT_STYLE


def _visible_change(st, rel, text):
    """Would a sighted user see this run differ from `rel`?"""
    if st == rel:
        return False
    if text.strip():
        return True
    # blank cells: only background, reverse, underline and strike show
    return st[1] != rel[1] or bool((st[2] ^ rel[2]) & (REVERSE | UNDERLINE | STRIKE))


def _snippet(text, limit=24):
    t = text.strip()
    if not t:
        return ""
    if len(t) > limit:
        t = t[:limit - 1] + "…"
    return ' "%s"' % t


def _cols(x0, x1):
    return "c%d" % x0 if x0 == x1 else "c%d-%d" % (x0, x1)


def _run_words(st, ref):
    """A run's style for the digest: attributes absolute, fg only if it
    differs from its area's usual text colour (bg is the area's)."""
    words = flag_words(st[2], st[3])
    parts = ["+".join(words)] if words else []
    if st[0] != ref[0]:
        parts.append("fg=" + colour_name(st[0]))
    if st[1] != ref[1]:
        parts.append("bg=" + colour_name(st[1]))
    return " ".join(parts)


def _shows(st, ref, text):
    """Would a sighted user see this run differ from its area's usual style?"""
    if st == ref:
        return False
    if text.strip():
        return st[0] != ref[0] or st[2] != ref[2] or st[3] != ref[3]
    # blank cells: only reverse, underline and strike show
    return bool(st[2] & (REVERSE | UNDERLINE | STRIKE))


def digest(cells, styles, mode="digest"):
    """Attribute lines for a screen. mode: 'digest' (compact) or 'full'."""
    if mode == "full":
        out = ["attributes (full): every run not in the terminal default style, "
               "absolute; cN-M = columns"]
        for y, (chars, sts) in enumerate(zip(cells, styles)):
            parts = ["%s %s%s" % (_cols(x0, x1), describe_style(st), _snippet(t, 60))
                     for x0, x1, st, t in _runs(chars, sts) if st != DEFAULT_STYLE]
            if parts:
                out.append("r%d %s" % (y, "; ".join(parts)))
        return out
    allst = [st for row in styles for st in row]
    base = _dominant(allst)
    # each background colour is an "area"; its usual style is the most common
    # style among its cells, and runs inside it are described against that
    by_bg = {}
    for st in allst:
        by_bg.setdefault(st[1], []).append(st)
    ref = {bg: _dominant(sts) for bg, sts in by_bg.items()}
    ref[base[1]] = base
    out = ["attributes (digest): base %s · area = cells with their own background "
           "(its usual text style in parentheses) · runs: text styled unlike its area; "
           "attributes are absolute, fg/bg only when unlike the area"
           % (describe_style(base) or "terminal default")]
    lines = []  # (rowspec, body)
    # areas: per background colour, row spans merged into rectangles
    for bg, rst in ref.items():
        if bg == base[1]:
            continue
        rects = []  # [y0, y1, x0, x1, text]
        for y, (chars, sts) in enumerate(zip(cells, styles)):
            x = 0
            while x < len(sts):
                if sts[x][1] != bg:
                    x += 1
                    continue
                x1 = x
                while x1 + 1 < len(sts) and sts[x1 + 1][1] == bg:
                    x1 += 1
                for r in rects:
                    if r[1] == y - 1 and r[2] == x and r[3] == x1:
                        r[1] = y
                        break
                else:
                    rects.append([y, y, x, x1, "".join(chars[x:x1 + 1])])
                x = x1 + 1
        rects.sort(key=lambda r: (r[3] - r[2] + 1) * (r[1] - r[0] + 1), reverse=True)
        kept = sorted(rects[:DIGEST_AREA_RECTS])  # the largest, in screen order
        shown = ["%s %s%s" % ("r%d" % r[0] if r[0] == r[1] else "r%d-%d" % (r[0], r[1]),
                              _cols(r[2], r[3]), _snippet(r[4]) if r[0] == r[1] else "")
                 for r in kept]
        if len(rects) > DIGEST_AREA_RECTS:
            shown.append("+%d smaller" % (len(rects) - DIGEST_AREA_RECTS))
        extra = describe_style((rst[0], None, rst[2], rst[3]), (None, None, 0, 0))
        lines.append(("area bg=%s%s:" % (colour_name(bg), " (%s)" % extra if extra else ""),
                      ", ".join(shown)))
    # runs, relative to their area
    rows = []
    for y, (chars, sts) in enumerate(zip(cells, styles)):
        rows.append((y, [r for r in _runs(chars, sts) if _shows(r[2], ref[r[2][1]], r[3])]))
    # a run in the same columns and style on many rows (a muted id column, a
    # pane border) is listed once for all of them
    seen, texts = {}, {}
    for y, runs in rows:
        for x0, x1, st, t in runs:
            key = (x0, x1, _run_words(st, ref[st[1]]))
            seen.setdefault(key, []).append(y)
            texts.setdefault(key, []).append(t.strip())
    repeated = {k: ys for k, ys in seen.items() if len(ys) >= DIGEST_REPEAT_ROWS}
    by_rows = {}
    for (x0, x1, desc), ys in sorted(repeated.items()):
        ts = texts[(x0, x1, desc)]
        shown = ""
        if (all(0 < len(t) <= 3 for t in ts) and len(set(ts)) > 1
                and any(c.isalnum() for t in ts for c in t)):
            # short and varying (shortcut letters, codes): name them in row order
            shown = " " + ",".join('"%s"' % t for t in ts[:12]) + ("…" if len(ts) > 12 else "")
        by_rows.setdefault(tuple(ys), []).append("%s %s%s" % (_cols(x0, x1), desc, shown))
    for ys, parts in sorted(by_rows.items()):
        lines.append(("%s (same on each)" % _rowset(ys), "; ".join(parts)))
    body_lines = []
    for y, runs in rows:
        runs = [r for r in runs if (r[0], r[1], _run_words(r[2], ref[r[2][1]])) not in repeated]
        salient = [r for r in runs if r[2][2] & SALIENT]
        dropped, extra = [], 0
        if len(runs) > DIGEST_ROW_RUNS:
            dropped = [r for r in runs if r not in salient]
            runs = salient
        if len(runs) > DIGEST_ROW_RUNS:
            extra = len(runs) - DIGEST_ROW_RUNS
            runs = runs[:DIGEST_ROW_RUNS]
        parts = ["%s %s%s" % (_cols(x0, x1), _run_words(st, ref[st[1]]), _snippet(t))
                 for x0, x1, st, t in runs]
        if dropped:
            parts.append("+%d fg-colour runs c%d-%d" % (len(dropped), dropped[0][0], dropped[-1][1]))
        if extra:
            parts.append("+%d more styled runs" % extra)
        if parts:
            body_lines.append((y, "; ".join(parts)))
    merged = []  # consecutive rows with the same body share a line
    for y, body in body_lines:
        if merged and merged[-1][2] == body and merged[-1][1] == y - 1:
            merged[-1][1] = y
        else:
            merged.append([y, y, body])
    lines += [("r%d" % y0 if y0 == y1 else "r%d-%d" % (y0, y1), body) for y0, y1, body in merged]
    out += ["%s %s" % kv for kv in lines[:DIGEST_MAX_LINES]]
    if len(lines) > DIGEST_MAX_LINES:
        out.append("… %d more lines elided (--attrs full shows all)"
                   % (len(lines) - DIGEST_MAX_LINES))
    return out


def _rowset(ys):
    """Rows as compact ranges: r2-9,11-21."""
    spans = []
    for y in ys:
        if spans and spans[-1][1] == y - 1:
            spans[-1][1] = y
        else:
            spans.append([y, y])
    return "r" + ",".join("%d" % a if a == b else "%d-%d" % (a, b) for a, b in spans)


def describe_cell(cells, styles, col, row):
    """One cell's full style, plus the run of identical style around it."""
    chars, sts = cells[row], styles[row]
    ch, note = chars[col], ""
    if ch == "" and col > 0:
        note = " (right half of the wide character at c%d)" % (col - 1)
        ch = chars[col - 1]
    fg, bg, flags, ul = st = sts[col]
    x0 = x1 = col
    while x0 > 0 and sts[x0 - 1] == st:
        x0 -= 1
    while x1 + 1 < len(sts) and sts[x1 + 1] == st:
        x1 += 1
    cps = " ".join("U+%04X" % ord(c) for c in ch)
    pal = lambda c: " (palette %d)" % c if isinstance(c, int) else ""  # noqa: E731
    return ["cell c%d r%d: %r %s%s" % (col, row, ch, cps, note),
            "  fg: %s%s" % (colour_name(fg), pal(fg)),
            "  bg: %s%s" % (colour_name(bg), pal(bg)),
            "  attributes: %s" % (", ".join(flag_words(flags, ul)) or "none"),
            "  same style: %s on row %d%s" % (_cols(x0, x1), row,
                                              _snippet("".join(chars[x0:x1 + 1]), 60))]

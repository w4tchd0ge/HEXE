"""Keyspec -> bytes, as xterm sends them (legacy), or as kitty sends them when
the app has pushed kitty keyboard flags (only if the session was started with
--kitty, because plain xterm does not support that protocol).

Every function returns (bytes, warnings).
"""

NAMED = {
    "enter": "enter", "return": "enter", "ret": "enter", "cr": "enter",
    "esc": "esc", "escape": "esc",
    "tab": "tab", "backtab": "backtab",
    "backspace": "backspace", "bs": "backspace", "bksp": "backspace",
    "space": "space", "spc": "space",
    "up": "up", "down": "down", "left": "left", "right": "right",
    "home": "home", "end": "end",
    "pgup": "pgup", "pageup": "pgup", "prior": "pgup",
    "pgdn": "pgdn", "pagedown": "pgdn", "next": "pgdn",
    "insert": "insert", "ins": "insert",
    "delete": "delete", "del": "delete",
    "plus": "+", "minus": "-", "comma": ",", "period": ".", "dot": ".",
    "slash": "/", "backslash": "\\", "semicolon": ";", "lt": "<", "gt": ">",
}
MODS = {"ctrl": 4, "control": 4, "c": 4, "alt": 2, "meta": 2, "m": 2, "a": 2,
        "shift": 1, "s": 1}
# xterm: shifted punctuation of a US layout (shift+key -> produced char)
SHIFTED = dict(zip("`1234567890-=[]\\;',./", "~!@#$%^&*()_+{}|:\"<>?"))

ARROW = {"up": "A", "down": "B", "right": "C", "left": "D", "home": "H", "end": "F"}
TILDE = {"insert": 2, "delete": 3, "pgup": 5, "pgdn": 6,
         "f5": 15, "f6": 17, "f7": 18, "f8": 19, "f9": 20, "f10": 21, "f11": 23, "f12": 24,
         # xterm's VT220-style F13..F20 (what crossterm decodes as F13..F20)
         "f13": 25, "f14": 26, "f15": 28, "f16": 29, "f17": 31, "f18": 32, "f19": 33, "f20": 34}
SS3 = {"f1": "P", "f2": "Q", "f3": "R", "f4": "S"}
# kitty functional key numbers
KITTY_FN = {"f%d" % n: 57376 + n - 13 for n in range(13, 36)}
KITTY_CODE = {"enter": 13, "tab": 9, "backspace": 127, "esc": 27, "space": 32}


class KeyError_(ValueError):
    pass


def parse(spec):
    """'ctrl+shift+p' -> (mods bitmask, key). key: one char or a NAMED value or fN."""
    if spec in ("+", "-"):
        return 0, spec
    parts = spec.split("+")
    # trailing '+' key, e.g. "ctrl++"
    if spec.endswith("++"):
        parts = parts[:-2] + ["+"]
    key = parts[-1]
    mods = 0
    for p in parts[:-1]:
        b = MODS.get(p.lower())
        if b is None:
            raise KeyError_("unknown modifier %r in %r" % (p, spec))
        mods |= b
    low = key.lower()
    if low in NAMED:
        key = NAMED[low]
    elif len(low) >= 2 and low[0] == "f" and low[1:].isdigit() and 1 <= int(low[1:]) <= 35:
        key = low
    elif len(key) == 1:
        pass
    else:
        raise KeyError_("unknown key %r in %r" % (key, spec))
    if len(key) == 1 and key.isalpha() and key.isupper():
        mods |= 1
        key = key.lower()
    return mods, key


def encode(spec, kitty_flags=0, app_cursor=False):
    mods, key = parse(spec)
    if kitty_flags:
        return encode_kitty(mods, key, kitty_flags, spec)
    return encode_legacy(mods, key, app_cursor, spec)


def encode_legacy(mods, key, app_cursor, spec):
    warn = []
    shift, alt, ctrl = mods & 1, mods & 2, mods & 4
    m = 1 + mods  # xterm modifier parameter
    if key in ARROW:
        f = ARROW[key]
        if mods:
            return ("\x1b[1;%d%s" % (m, f)).encode(), warn
        return (("\x1bO" if app_cursor else "\x1b[") + f).encode(), warn
    if key in SS3:
        if mods:
            return ("\x1b[1;%d%s" % (m, SS3[key])).encode(), warn
        return ("\x1bO" + SS3[key]).encode(), warn
    if key in TILDE:
        n = TILDE[key]
        if mods and n >= 25:
            warn.append("xterm sends no modifier with %s; sent plain %s" % (key, key))
            return ("\x1b[%d~" % n).encode(), warn
        if mods:
            return ("\x1b[%d;%d~" % (n, m)).encode(), warn
        return ("\x1b[%d~" % n).encode(), warn
    if key.startswith("f") and len(key) > 1:
        raise KeyError_("%s cannot be sent by a legacy xterm (no encoding above F20); "
                        "start the session with --kitty" % key)
    prefix = b"\x1b" if alt else b""
    if key == "enter":
        if shift or ctrl:
            warn.append("legacy terminal: %s is indistinguishable from enter" % spec)
        return prefix + b"\r", warn
    if key == "tab":
        if ctrl:
            warn.append("legacy terminal: ctrl+tab is indistinguishable from tab")
        return prefix + (b"\x1b[Z" if shift else b"\t"), warn
    if key == "backtab":
        return prefix + b"\x1b[Z", warn
    if key == "backspace":
        if shift:
            warn.append("legacy terminal: shift+backspace is indistinguishable from backspace")
        return prefix + (b"\x08" if ctrl else b"\x7f"), warn
    if key == "esc":
        if mods & ~2:
            warn.append("legacy terminal: modifiers on esc are lost")
        return prefix + b"\x1b", warn
    if key == "space":
        key = " "
    ch = key
    if shift and not ch.isalpha():
        if ch in SHIFTED:
            ch = SHIFTED[ch]
        elif ch == " ":
            warn.append("legacy terminal: shift+space is indistinguishable from space")
        else:
            warn.append("legacy terminal: shift is lost on %r" % ch)
    elif shift:
        ch = ch.upper()
    if ctrl:
        c = ctrl_byte(ch)
        if c is None:
            warn.append("legacy terminal: ctrl is lost on %r; sent %r" % (ch, ch))
            data = ch.encode()
        else:
            if shift and key.isalpha():
                warn.append("legacy terminal: %s is indistinguishable from ctrl+%s "
                            "(start with --kitty to send it distinctly)" % (spec, key))
            data = bytes([c])
        return prefix + data, warn
    return prefix + ch.encode(), warn


def ctrl_byte(ch):
    """The byte xterm sends for ctrl+ch, or None."""
    c = ch.lower()
    if "a" <= c <= "z":
        return ord(c) & 0x1F
    table = {" ": 0, "@": 0, "2": 0, "[": 0x1B, "3": 0x1B, "\\": 0x1C, "4": 0x1C,
             "]": 0x1D, "5": 0x1D, "^": 0x1E, "6": 0x1E, "_": 0x1F, "7": 0x1F, "-": 0x1F,
             "/": 0x1F, "8": 0x7F, "?": 0x7F}
    return table.get(ch)


def encode_kitty(mods, key, flags, spec):
    """kitty keyboard protocol (CSI u), honouring the pushed flags."""
    warn = []
    all_keys = bool(flags & 8)
    alt_keys = bool(flags & 4)
    text_on = bool(flags & 16)
    m = 1 + mods
    modpart = ";%d" % m if mods else ""
    if key in ARROW:
        f = ARROW[key]
        return ("\x1b[1;%d%s" % (m, f) if mods else "\x1b[" + f).encode(), warn
    if key in SS3:
        return ("\x1b[1;%d%s" % (m, SS3[key]) if mods else "\x1b[" + SS3[key]).encode(), warn
    if key in TILDE and TILDE[key] < 25:
        n = TILDE[key]
        return ("\x1b[%d;%d~" % (n, m) if mods else "\x1b[%d~" % n).encode(), warn
    if key in KITTY_FN:
        return ("\x1b[%d%su" % (KITTY_FN[key], modpart)).encode(), warn
    if key == "backtab":
        mods |= 1
        key = "tab"
        m = 1 + mods
        modpart = ";%d" % m
    if key in KITTY_CODE:
        code = KITTY_CODE[key]
        if key == "space":
            key = " "
        else:
            if not mods and not all_keys and key in ("enter", "tab", "backspace"):
                return {"enter": b"\r", "tab": b"\t", "backspace": b"\x7f"}[key], warn
            return ("\x1b[%d%su" % (code, modpart)).encode(), warn
    ch = key
    unshift = {v: k for k, v in SHIFTED.items()}
    if ch in unshift:  # a US-layout shifted char: kitty reports base key + shift
        ch = unshift[ch]
        mods |= 1
        m = 1 + mods
        modpart = ";%d" % m
    shift_only_text = not (mods & ~1)
    produced = (SHIFTED.get(ch, ch) if not ch.isalpha() else ch.upper()) if mods & 1 else ch
    if not all_keys and shift_only_text:
        return produced.encode(), warn  # plain text needs no escape
    base = ord(ch)
    keypart = str(base)
    if alt_keys and mods & 1 and produced != ch:
        keypart += ":%d" % ord(produced)
    text = ""
    if text_on and shift_only_text:
        text = ";%d" % ord(produced)
        if not modpart:
            modpart = ";1"
    return ("\x1b[%s%s%su" % (keypart, modpart, text)).encode(), warn


def text_bytes(s, kitty_flags=0):
    """A run of plain text. Legacy: the UTF-8 bytes. kitty (all keys as
    escapes): one CSI u per char, with associated text."""
    if not kitty_flags & 8:
        return s.encode(), []
    out = b""
    for ch in s:
        if ch == "\n":
            out += encode_kitty(0, "enter", kitty_flags, "enter")[0]
            continue
        low = ch.lower() if ch.isalpha() and ch.isupper() else ch
        base = None
        for k, v in SHIFTED.items():
            if v == ch:
                base = k
        if ch.isalpha() and ch.isupper():
            out += encode_kitty(1, low, kitty_flags, ch)[0]
        elif base is not None:
            out += encode_kitty(1, base, kitty_flags, ch)[0]
        elif ord(ch) < 128:
            out += encode_kitty(0, ch, kitty_flags, ch)[0]
        else:  # non-ASCII: key code = the char, text = the char
            out += ("\x1b[%d;1;%du" % (ord(ch), ord(ch))).encode()
    return out, []

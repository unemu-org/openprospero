"""Small readers of C and Python source for tools/contracts (op-5xv.2): comments and string
literals masked, preprocessor conditionals tracked, call arguments split. Not a parser: enough
for the few shapes the checks need (MODULE_DEPEND lines, ENOSYS probe defines, the name of a
test check), and every shape they cannot read is refused by the caller, not skipped.

mask() keeps the text's length and line structure: comment characters become spaces (newlines
stay), the characters inside a string or character literal become spaces (the quotes stay). A
regular expression run over the masked text finds only code, and its offsets index the
original text.
"""
import re


def mask(text, lang):
    """`text` with comments and literal contents blanked; lang is "c" or "py"."""
    return scan(text, lang)[0]


def comment_starts(text, lang="c"):
    """The offsets at which a comment opens in code (not inside a string or another
    comment)."""
    return scan(text, lang)[1]


def scan(text, lang):
    """(masked text, offsets where a comment opens)."""
    out, starts = list(text), []
    i, n = 0, len(text)

    def blank(a, b):
        for k in range(a, b):
            if out[k] != "\n":
                out[k] = " "

    while i < n:
        c = text[i]
        if lang == "c" and text.startswith("//", i) or lang == "py" and c == "#":
            starts.append(i)
            j = text.find("\n", i)
            j = n if j < 0 else j
            blank(i, j)
            i = j
        elif lang == "c" and text.startswith("/*", i):
            starts.append(i)
            j = text.find("*/", i + 2)
            j = n if j < 0 else j + 2
            blank(i, j)
            i = j
        elif c in "\"'":
            q = text[i:i + 3] if lang == "py" and text[i:i + 3] in ('"""', "'''") else c
            j = i + len(q)
            while j < n and not text.startswith(q, j):
                if text[j] == "\\":
                    j += 1
                elif text[j] == "\n" and len(q) == 1:
                    break
                j += 1
            end = min(j, n)
            blank(i + len(q), end)
            i = end + (len(q) if text.startswith(q, end) else 0)
        else:
            i += 1
    return "".join(out), starts


def join_continuations(text):
    """Lines with backslash-newline continuations joined, so a directive is one line."""
    return re.sub(r"\\\n", "", text)


def line_depths(masked):
    """For each line of masked C text (no joining, so indexes are line numbers): (depth,
    directive). depth is the number of open preprocessor conditionals around the line (#if,
    #ifdef, #ifndef ... #endif; #else and #elif stay inside); a directive line, and each
    backslash continuation of one, counts at the depth outside it."""
    depth, out, cont = 0, [], False
    for line in masked.split("\n"):
        if cont:
            out.append((depth, True))
        else:
            m = re.match(r"\s*#\s*(\w*)", line)
            if m:
                d = m.group(1)
                if d == "endif":
                    depth = max(depth - 1, 0)
                out.append((depth, True))
                if d in ("if", "ifdef", "ifndef"):
                    depth += 1
            else:
                out.append((depth, False))
        cont = line.endswith("\\") and (cont or out[-1][1])
    return out


def guard_depth(masked, depths):
    """1 when the text is wrapped in an include guard (its first directive `#ifndef X`, the next
    one `#define X`, and the `#endif` that closes the first is its last directive), else 0: the
    guard is not a condition on what the header says."""
    lines = masked.split("\n")
    directives = [i for i, (_, d) in enumerate(depths) if d]
    if len(directives) < 3:
        return 0
    a = re.match(r"\s*#\s*ifndef\s+(\w+)\s*$", lines[directives[0]])
    b = re.match(r"\s*#\s*define\s+(\w+)\s*$", lines[directives[1]])
    c = re.match(r"\s*#\s*endif\b", lines[directives[-1]])
    if not (a and b and c and a.group(1) == b.group(1)):
        return 0
    for i in directives[1:-1]:  # the guard's #endif must be the last: nothing closes it earlier
        if depths[i][0] == 0:
            return 0
    return 1


def unconditional_lines(masked):
    """The lines of masked C text outside every preprocessor conditional (#if, #ifdef,
    #ifndef ... #endif, with #else and #elif inside them)."""
    depth, out = 0, []
    for line in join_continuations(masked).split("\n"):
        m = re.match(r"\s*#\s*(\w+)", line)
        if m:
            d = m.group(1)
            if d in ("if", "ifdef", "ifndef"):
                depth += 1
            elif d == "endif":
                depth = max(depth - 1, 0)
            continue
        if depth == 0:
            out.append(line)
    return out


def call_args(text, masked, open_paren):
    """The top-level arguments of the call whose `(` is at open_paren: a list of
    (original, masked) slices, stripped; None when the parentheses do not close."""
    depth, start, args = 0, open_paren + 1, []
    for k in range(open_paren, len(masked)):
        c = masked[k]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0:
                args.append((text[start:k].strip(), masked[start:k].strip()))
                return args
        elif c == "," and depth == 1:
            args.append((text[start:k].strip(), masked[start:k].strip()))
            start = k + 1
    return None


ESCAPES = {"n": "\n", "t": "\t", "\\": "\\", '"': '"', "'": "'", "0": "\0", "r": "\r"}


def string_literal(original, masked, quotes='"'):
    """The value of an argument that is exactly one plain string literal (no prefix, no
    concatenation, no macro), or None. Simple escapes only; any other escape gives None."""
    m = re.fullmatch(r"([" + quotes + r"])[^\"']*\1", masked)
    if not m:
        return None
    body, out, i = original[1:-1], [], 0
    while i < len(body):
        if body[i] == "\\":
            if i + 1 >= len(body) or body[i + 1] not in ESCAPES:
                return None
            out.append(ESCAPES[body[i + 1]])
            i += 2
        else:
            out.append(body[i])
            i += 1
    return "".join(out)


C_INT = re.compile(r"(0[xX][0-9a-fA-F]+|0[0-7]*|[1-9][0-9]*)[uUlL]{0,3}")


def c_int(text):
    """A C integer constant (decimal, 0x hexadecimal, 0 octal, u/l suffixes), or None."""
    m = C_INT.fullmatch(text)
    if not m:
        return None
    v = m.group(1)
    return int(v, 16) if v[:2] in ("0x", "0X") else int(v, 8) if v.startswith("0") else int(v)


SECTION = re.compile(r"/\* -{8,} \[([A-Z]+)\] (.*?)\s*(?:\*/)?\s*$")
ENUM = re.compile(r"\benum\b\s*(?:\w+\s*)?\{([^{}]*)\}")


def enum_constants(text):
    """{name: (value or None, section tag, section title)} of every enumerator in C text, in the
    section whose header comes before it; ("", "") before the first header.

    A section header (orbsdk abi/orbis_abi.h's style) is a comment that opens in code at column
    0, outside every preprocessor conditional but the file's include guard, on a line `/* ------ [TAG] title`; the same text
    in prose, in a string or under #if is not one. An enum inside a conditional does not count.
    The value is None when it is not one C integer constant (an expression, another
    enumerator); a name given twice keeps None."""
    masked, starts = scan(text, "c")
    depths = line_depths(masked)
    base = guard_depth(masked, depths)
    line_of = [0] * (len(text) + 1)
    n = 0
    for i, ch in enumerate(text):
        line_of[i] = n
        if ch == "\n":
            n += 1
    line_of[len(text)] = n
    sections = []
    for pos in starts:
        if pos and text[pos - 1] != "\n":
            continue
        if depths[line_of[pos]][0] != base:
            continue
        end = text.find("\n", pos)
        m = SECTION.match(text[pos:len(text) if end < 0 else end])
        if m:
            sections.append((pos, m.group(1), m.group(2)))
    out = {}
    for m in ENUM.finditer(masked):
        if depths[line_of[m.start()]][0] != base:
            continue
        tag, title = "", ""
        for pos, t, ti in sections:
            if pos < m.start():
                tag, title = t, ti
        for item in m.group(1).split(","):
            item = item.strip()
            if not item:
                continue
            name, eq, value = item.partition("=")
            name = name.strip()
            if not re.fullmatch(r"[A-Za-z_]\w*", name):
                continue
            v = c_int(value.strip()) if eq else None
            out[name] = (None, tag, title) if name in out else (v, tag, title)
    return out

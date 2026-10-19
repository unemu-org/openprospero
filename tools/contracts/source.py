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
    out = list(text)
    i, n = 0, len(text)

    def blank(a, b):
        for k in range(a, b):
            if out[k] != "\n":
                out[k] = " "

    while i < n:
        c = text[i]
        if lang == "c" and text.startswith("//", i) or lang == "py" and c == "#":
            j = text.find("\n", i)
            j = n if j < 0 else j
            blank(i, j)
            i = j
        elif lang == "c" and text.startswith("/*", i):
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
    return "".join(out)


def join_continuations(text):
    """Lines with backslash-newline continuations joined, so a directive is one line."""
    return re.sub(r"\\\n", "", text)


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

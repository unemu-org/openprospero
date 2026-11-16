"""Lossless M3t capture transport over the existing framed serial RESULTS port.

FreeBSD base gzip and b64encode produce one checked, sealed envelope. The host
accepts exactly one gzip member, including its CRC/length trailer, before exposing
any bytes to an observer. No raw fallback is allowed for compressed steps.
"""
import base64
import binascii
import re
import shlex
import zlib


MAGIC = 'F3-CAPTURE-GZIP-BASE64-1'
END = MAGIC + '-END'


class CaptureError(RuntimeError):
    """A public-safe failure, with no private payload in the exception text."""


def command(cmd):
    """Spool stdout AND stderr, then encode; never mask gzip failure in a pipe.

    M3t commands already run each observer in its own shell and collect DTrace
    stderr into stdout. Capture the whole command too, retaining startup/cleanup
    diagnostics and public staging errors. Preserve even a failed command's text
    for the existing observer to judge. Only successful encoding writes END.
    """
    return ("(umask 077; "
            "f3_capture_dir=$(mktemp -d /tmp/f3-capture.XXXXXXXX) || exit 1; "
            "trap 'rm -rf \"$f3_capture_dir\"' EXIT; "
            "trap 'exit 1' HUP INT TERM; "
            f"sh -c {shlex.quote(cmd)} > \"$f3_capture_dir/raw\" 2>&1; "
            "gzip -1 -n -c \"$f3_capture_dir/raw\" > \"$f3_capture_dir/capture.gz\" "
            "|| { echo 'F3-CAPTURE-ERROR gzip'; exit 1; }; "
            f"printf '%s\\n' {MAGIC}; "
            "b64encode \"$f3_capture_dir/capture.gz\" capture.gz "
            "|| { echo 'F3-CAPTURE-ERROR b64encode'; exit 1; }; "
            f"printf '%s\\n' {END})")


def decode(body):
    """Decode a step_frame body to original bytes, or fail without partial output."""
    lines = body.split('\n')
    if (len(lines) < 6 or lines[:2] != [MAGIC, 'begin-base64 600 capture.gz']
            or lines[-3:] != ['====', END, '']):
        raise CaptureError('capture transport FAIL: incomplete or invalid envelope')
    payload = lines[2:-3]
    if any(not line or len(line) > 76 or len(line) % 4
           or re.fullmatch(r'[A-Za-z0-9+/=]+', line) is None for line in payload):
        raise CaptureError('capture transport FAIL: invalid base64 framing')
    encoded = ''.join(payload)
    try:
        compressed = base64.b64decode(encoded, validate=True)
        if base64.b64encode(compressed).decode('ascii') != encoded:
            raise ValueError('noncanonical base64')
    except (ValueError, binascii.Error):
        raise CaptureError('capture transport FAIL: invalid base64 payload') from None
    try:
        stream = zlib.decompressobj(16 + zlib.MAX_WBITS)
        raw = stream.decompress(compressed)
        if not stream.eof or stream.unused_data or stream.unconsumed_tail:
            raise ValueError('incomplete or trailing gzip data')
    except (ValueError, zlib.error):
        raise CaptureError('capture transport FAIL: corrupt, truncated or trailing gzip data') from None
    return raw


def encode(raw):
    """Host archive encoding in the same sealed format as FreeBSD b64encode."""
    import gzip
    payload = base64.b64encode(gzip.compress(raw, mtime=0)).decode('ascii')
    return '\n'.join([MAGIC, 'begin-base64 600 capture.gz',
                      *(payload[i:i+76] for i in range(0, len(payload), 76)),
                      '====', END, ''])

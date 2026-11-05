#!/usr/bin/env python3
"""Measure a private QEMU WAV, including sparse loop-title bursts.

MEASURED output describes the file, not retail latency. A local sine match
does not identify its producer; correlate its position with the title logs.
Stdlib only; no waveform or original audio is saved in the repository.
"""
import argparse
import array
import heapq
import json
import math
from pathlib import Path
import struct
import sys
import wave


def recover(source, destination):
    """Recover only QEMU's exact unfinalized PCM header, into a new file."""
    destination = Path(destination).resolve()
    if destination.is_relative_to(Path(__file__).resolve().parents[2]):
        raise ValueError('recovered audio must stay outside the repository')
    with open(source, 'rb') as original:
        header = original.read(44)
        expected = (b'RIFF', 0, b'WAVE', b'fmt ', 16, 1, 2, 48000,
                    192000, 4, 16, b'data', 0)
        if len(header) != 44 or struct.unpack('<4sI4s4sIHHIIHH4sI', header) != expected:
            raise ValueError('recovery requires the exact unfinalized QEMU WAV header')
        original.seek(0, 2)
        length = original.tell() - 44
        if length <= 0 or length % 4 or length > 0xffffffff - 36:
            raise ValueError('recovery requires complete stereo frames fitting a RIFF file')
        original.seek(44)
        with destination.open('xb') as output, wave.open(output, 'wb') as wav:
            wav.setparams((2, 2, 48000, 0, 'NONE', 'not compressed'))
            while chunk := original.read(1024 * 1024):
                wav.writeframesraw(chunk)
    return destination


def projection(samples, rate, frequency):
    """Fraction of demeaned energy explained by a fitted sine and cosine."""
    mean = sum(samples) / len(samples)
    values = [value - mean for value in samples]
    energy = sum(value * value for value in values)
    if energy == 0:
        return 0.0
    c = [math.cos(2 * math.pi * frequency * i / rate) for i in range(len(values))]
    s = [math.sin(2 * math.pi * frequency * i / rate) for i in range(len(values))]
    cc, ss, cs = sum(x*x for x in c), sum(x*x for x in s), sum(x*y for x,y in zip(c,s))
    xc, xs = sum(x*y for x,y in zip(values,c)), sum(x*y for x,y in zip(values,s))
    return (ss*xc*xc - 2*cs*xc*xs + cc*xs*xs) / ((cc*ss-cs*cs)*energy)


def measure(path, start=0.0, end=None):
    if not math.isfinite(start) or (end is not None and not math.isfinite(end)):
        raise ValueError('analysis interval must be finite')
    candidates = []
    active = 0
    peak = 0
    max_rms = 0.0
    nonzero_channel_samples = 0
    first = last = None
    with wave.open(str(path), 'rb') as wav:
        rate, channels, width, frames = (wav.getframerate(), wav.getnchannels(),
                                         wav.getsampwidth(), wav.getnframes())
        if width != 2 or channels != 2 or rate != 48000:
            raise ValueError('expected the capture policy: 48000 Hz stereo S16 PCM')
        begin, stop = int(start * rate), min(frames, int(end * rate) if end is not None else frames)
        if begin < 0 or stop <= begin:
            raise ValueError('empty or invalid analysis interval')
        wav.setpos(begin)
        position = begin
        while position < stop:
            requested = min(256, stop-position)
            data = wav.readframes(requested)
            if len(data) != requested * channels * width:
                raise ValueError('truncated PCM extent')
            block = array.array('h', data)
            if sys.byteorder != 'little':
                block.byteswap()
            peak = max(peak, max(map(abs, block), default=0))
            nonzero_channel_samples += sum(value != 0 for value in block)
            count = len(block) // channels
            if count < 128:
                break
            for channel in range(channels):
                values = tuple(block[channel::channels])
                rms = math.sqrt(sum(x*x for x in values) / count)
                max_rms = max(max_rms, rms)
                if rms < 8:
                    continue
                score = projection(values, rate, 1000)
                # ASSUMED screening threshold, reported explicitly; retain
                # multiple windows so a louder menu sound cannot hide tone.
                if score >= .8:
                    active += 1
                    first = position if first is None else first
                    last = position + count
                    item = (score, rms, position, channel, values)
                    heapq.heappush(candidates, item)
                    if len(candidates) > 16:
                        heapq.heappop(candidates)
            position += count
    best = max(candidates, default=None)
    result = dict(classification='MEASURED file analysis', rate=rate, channels=channels,
                  sample_bits=width*8, duration_seconds=frames/rate,
                  analyzed_start_seconds=begin/rate, analyzed_end_seconds=stop/rate,
                  matching_channel_windows=active, window_frames=256,
                  peak_s16=peak, max_rms_s16=max_rms,
                  nonzero_channel_samples=nonzero_channel_samples,
                  first_match_seconds=first/rate if first is not None else None,
                  last_match_seconds=last/rate if last is not None else None,
                  screening='ASSUMED RMS >= 8 S16 units and 1 kHz fitted energy >= 0.8',
                  tone_detected=bool(best))
    if best:
        score, rms, position, channel, values = best
        frequency = max(range(900, 1101), key=lambda hz: projection(values, rate, hz))
        result.update(best_frequency_hz=frequency, best_1khz_energy_fraction=score,
                      best_rms_s16=rms, best_at_seconds=position/rate, best_channel=channel)
    return result


def activity(path, start=0.0, end=None, window_seconds=1.0):
    """Measure all-channel RMS/peak and exact all-channel digital silence.

    ASSUMED verdict policy: an active file with >=100 ms of contiguous
    silence (including leading/trailing silence) has gaps. A zero crossing
    alone is not a gap. This does not measure underruns or identify a source.
    """
    if (not math.isfinite(start) or (end is not None and not math.isfinite(end)) or
            not math.isfinite(window_seconds) or not 0 < window_seconds <= 60):
        raise ValueError('analysis interval must be finite; window must be in (0, 60] seconds')
    windows = []
    longest = run = nonzero = 0
    with wave.open(str(path), 'rb') as wav:
        rate, channels, width, frames = (wav.getframerate(), wav.getnchannels(),
                                         wav.getsampwidth(), wav.getnframes())
        if width != 2 or channels != 2 or rate != 48000:
            raise ValueError('expected the capture policy: 48000 Hz stereo S16 PCM')
        begin = int(start * rate)
        stop = min(frames, int(end * rate) if end is not None else frames)
        window_frames = int(window_seconds * rate)
        if begin < 0 or stop <= begin or window_frames < 1:
            raise ValueError('empty or invalid analysis interval/window')
        wav.setpos(begin)
        position = begin
        while position < stop:
            count = min(window_frames, stop - position)
            data = wav.readframes(count)
            if len(data) != count * channels * width:
                raise ValueError('truncated PCM extent')
            values = array.array('h', data)
            if sys.byteorder != 'little':
                values.byteswap()
            local_run = local_longest = 0
            for left, right in zip(values[::2], values[1::2]):
                if left == 0 and right == 0:
                    run += 1
                    local_run += 1
                    longest = max(longest, run)
                    local_longest = max(local_longest, local_run)
                else:
                    nonzero += 1
                    run = local_run = 0
            windows.append(dict(start_seconds=position / rate, end_seconds=(position + count) / rate,
                                rms_s16=math.sqrt(sum(x*x for x in values) / len(values)),
                                peak_s16=max(map(abs, values)),
                                longest_silence_seconds=local_longest / rate))
            position += count
    return dict(classification='MEASURED file activity', rate=rate, channels=channels,
                sample_bits=width * 8, duration_seconds=frames / rate,
                analyzed_start_seconds=begin / rate, analyzed_end_seconds=stop / rate,
                window_seconds=window_frames / rate, windows=windows,
                longest_silence_seconds=longest / rate,
                screening='ASSUMED gaps: >=100 ms of exact all-channel digital silence, including edges',
                verdict='silent' if nonzero == 0 else 'gaps' if longest >= rate / 10 else 'active')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('wav')
    parser.add_argument('--start', type=float, default=0)
    parser.add_argument('--end', type=float)
    parser.add_argument('--recover-to', help='recover a zero-length QEMU header into a NEW private file')
    parser.add_argument('--activity', action='store_true', help='measure activity and digital silence instead of a 1 kHz match')
    parser.add_argument('--window-seconds', type=float, default=1.0, help='activity window in seconds (default 1, at most 60)')
    args = parser.parse_args()
    try:
        path = recover(args.wav, args.recover_to) if args.recover_to else args.wav
        result = (activity(path, args.start, args.end, args.window_seconds) if args.activity else
                  measure(path, args.start, args.end))
        if args.recover_to:
            result['recovered_from'] = str(args.wav)
            result['recovery'] = 'MEASURED PCM extent; rebuilt RIFF/data lengths, original unchanged'
    except (ValueError, OSError, EOFError, wave.Error) as error:
        parser.exit(2, f'WAV: {error}\n')
    print(json.dumps(result, indent=2))
    if args.activity:
        print(f'MEASURED activity: {result["verdict"]}; longest digital silence '
              f'{result["longest_silence_seconds"]:.6f} s')
        return 1 if result['verdict'] == 'silent' else 0
    return 0 if result['tone_detected'] else 1


if __name__ == '__main__':
    sys.exit(main())

#!/usr/bin/env python3
"""Check Apple speech on generated AIFF files only. No microphone, UI or saved boards.

Structural checks (words, intervals and silence) always fail on invalid output.
Word error rate and estimated starts are measurements, with an optional exact-text check.
"""
import argparse
from array import array
import json
from pathlib import Path
import random
import re
import statistics
import subprocess
import sys
import tempfile
import time
import wave

MAC = Path(__file__).resolve().parents[2] / "macos/VoiceSketch"
RATE = 16_000
LINES = (
    "Move this green button here.",
    "Actually, undo that.",
    "Keep this one under billing.",
    "The left box is the shopping cart.",
)


def tokens(text):
    return re.findall("[a-z0-9]+", text.lower())


def errors(expected, heard):
    """Unit-cost word substitutions, deletions and insertions."""
    row = list(range(len(heard) + 1))
    for i, word in enumerate(expected, 1):
        new = [i]
        for j, result in enumerate(heard, 1):
            new.append(min(row[j] + 1, new[-1] + 1, row[j-1] + (word != result)))
        row = new
    return row[-1]


def make_audio(directory, wpm):
    # Separate utterances give us known time landmarks independent of the model.
    samples = bytearray(b"\0\0" * (RATE // 2 if wpm else RATE * 3))
    starts = {}
    spoken = 0
    for i, sentence in enumerate(LINES if wpm else ()):
        source = directory / f"source-{wpm}-{i}.wav"
        subprocess.run(["/usr/bin/say", "-v", "Samantha", "-r", str(wpm), "-o", str(source),
                        "--file-format=WAVE", "--data-format=LEI16@16000", sentence],
                       check=True, timeout=30)
        with wave.open(str(source), "rb") as f:
            if (f.getframerate(), f.getsampwidth(), f.getnchannels()) != (RATE, 2, 1):
                raise ValueError("Expected 16 kHz mono PCM from say")
            pcm = array("h", f.readframes(f.getnframes()))
        # Use the first audible sample as the approximate sentence start.
        first = next(idx for idx, sample in enumerate(pcm) if abs(sample) >= 256)
        last = next(idx for idx in reversed(range(len(pcm))) if abs(pcm[idx]) >= 256)
        starts[tokens(sentence)[0]] = round((len(samples) // 2 + first) * 1000 / RATE)
        spoken += last - first + 1
        samples.extend(pcm.tobytes())
        samples.extend(b"\0\0" * (RATE * 3 // 4))
    wav = directory / f"{wpm}.wav"
    path = wav.with_suffix(".aiff")
    with wave.open(str(wav), "wb") as output:
        output.setparams((1, 2, RATE, 0, "NONE", "PCM"))
        output.writeframes(samples)
    subprocess.run(["/usr/bin/afconvert", "-f", "AIFF", "-d", "BEI16", str(wav), str(path)],
                   check=True, timeout=30)
    return path, len(samples) / (2 * RATE), spoken / RATE, starts


def check(cues, seconds, starts):
    def interval(item, prev, lower, upper):
        a, b = item["from_ms"], item["to_ms"]
        if not (type(a) is int and type(b) is int and lower <= prev <= a <= b <= upper):
            raise ValueError(f"Unordered or out-of-range timing {prev=} {a=} {b=} {lower=} {upper=}")
        return a, b

    if not isinstance(cues, list):
        raise ValueError("Expected a JSON array of final speech segments")
    if not starts and cues:
        raise ValueError("The recognizer produced words in pure silence")
    if starts and not cues:
        raise ValueError("No final speech segments returned")
    prev_end = 0
    heard = []
    offsets, raw = {}, {}
    for cue in cues:
        start, prev_end = interval(cue, prev_end, 0, round(seconds * 1000))
        word_end = start
        timed = []
        for word in cue["words"]:
            a, word_end = interval(word, word_end, start, prev_end)
            source = word.get("source_from_ms", a)
            if not start <= source <= a or (timed and source != a):
                raise ValueError("Invalid source time or unexpected mid-sentence edit")
            value = word["text"]
            timed.append(value)
            for token in tokens(value):
                if token in starts:
                    offsets.setdefault(token, a - starts[token])
                    raw.setdefault(token, source - starts[token])
        if not timed or tokens("".join(timed)) != tokens(cue["text"]):
            raise ValueError("Final text is missing matching word timestamps")
        heard.extend(tokens(cue["text"]))
    return heard, offsets, raw


def check_noise(binary, directory, seconds, starts):
    """An audible noise floor must disable trimming even if ASR still works."""
    rng = random.Random(18)
    with wave.open(str(directory / "180.wav"), "rb") as f:
        samples = array("h", f.readframes(f.getnframes()))
    for i, sample in enumerate(samples):
        samples[i] = min(32767, max(-32768, round(sample + rng.gauss(0, 328))))
    path = directory / "noisy.wav"
    with wave.open(str(path), "wb") as output:
        output.setparams((1, 2, RATE, 0, "NONE", "PCM"))
        output.writeframes(samples.tobytes())
    cues = json.loads(subprocess.check_output([str(binary), "--transcribe", str(path)], timeout=180))
    check(cues, seconds, starts)
    if any("source_from_ms" in w for c in cues for w in c["words"]):
        raise ValueError("Unexpected onset adjustment in stationary noise")
    print("Speech with -40 dBFS synthetic white noise retained its original timing.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, default=MAC / "build" / "Grapho.app")
    parser.add_argument("--runs", type=int, default=2, help="fresh processes per speaking rate")
    parser.add_argument("--require-verbatim", action="store_true",
                        help="also fail on any word substitution, insertion or deletion")
    args = parser.parse_args()
    binary = args.app.expanduser().resolve() / "Contents" / "MacOS" / "VoiceSketch"
    if args.runs < 1 or not binary.is_file():
        parser.error("Build Voice Sketch first and choose a positive run count")
    expected = tokens(" ".join(LINES))
    n = mistakes = 0
    print("Reference:", " ".join(LINES))
    wall = duration = speech = 0
    offsets, source_offsets = [], []
    with tempfile.TemporaryDirectory(prefix="voicesketch-qa-") as tmp:
        for wpm in (130, 180, 240, 0):
            path, length, spoken, starts = make_audio(Path(tmp), wpm)
            for run in range(1, (args.runs if wpm else 1) + 1):
                before = time.perf_counter()
                proc = subprocess.run([str(binary), "--transcribe", str(path)],
                                      check=True, timeout=180, stdout=subprocess.PIPE)
                elapsed = time.perf_counter() - before
                result, delta, raw = check(json.loads(proc.stdout), length, starts)
                if not wpm:
                    print(f"silence={length:.1f}s words=0 elapsed={elapsed:.3f}s")
                    continue
                diff = errors(expected, result)
                n += len(expected)
                mistakes += diff
                offsets.extend(map(abs, delta.values()))
                source_offsets.extend(map(abs, raw.values()))
                wall += elapsed
                duration += length
                speech += spoken
                print(f"{wpm} wpm #{run} audio={length:.3f}s elapsed={elapsed:.3f}s "
                      f"RTF={elapsed / length:.3f} WER={diff}/{len(expected)} "
                      f"sentence_onset_delta_ms={json.dumps(delta)}", flush=True)
                if diff:
                    print("  heard:", " ".join(result))
            if wpm == 180:
                check_noise(binary, Path(tmp), length, starts)
    print(f"WER={mistakes}/{n} ({mistakes/n:.1%}), {wall:.3f}s wall / {duration:.3f}s audio "
          f"= {wall/duration:.3f} RTF ({wall/speech:.3f} excluding gaps).")
    if offsets:
        print(f"Matched {len(offsets)}/{3 * args.runs * len(LINES)} sentence starts. "
              f"Source absolute onset error median={statistics.median(source_offsets):g} ms, "
              f"max={max(source_offsets)} ms. Adjusted median={statistics.median(offsets):g} ms, "
              f"max={max(offsets)} ms.")
    print("Each timed file includes a fresh process and model setup. RTF excludes synthesis and "
          "the separate silence and noise tests. Repeats may benefit from OS caches.")
    if mistakes:
        print(f"Recognition differed from the reference by {mistakes} word edits.")
    return int(args.require_verbatim and mistakes > 0)


if __name__ == "__main__":
    sys.exit(main())

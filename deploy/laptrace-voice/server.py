#!/usr/bin/env python3
"""laptrace-voice: the race engineer's voice and ears (laptrace #33, #57).

A small HTTP sidecar around Kokoro-82M (speech) and faster-whisper (listening):

    POST /speak  {"text": "Box this lap.", "voice": "am_michael", "speed": 1.0}
                 -> audio/wav (24 kHz mono 16-bit), header X-Synth-Ms = synthesis time
    POST /transcribe  body = audio (wav, webm/opus, ogg: anything PyAV/ffmpeg reads)
                 -> {"text": "...", "ms": 312, "audio_s": 2.9}
    GET  /health -> {"ok": true, "device": "...", "voices": [...], "whisper": "small.en"}

Every phrase is cached on disk (sha1 of voice|speed|text), so the messages the
engineer repeats ("Box this lap.", "Five minutes left.") come back instantly
after the first time. Runs on the CUDA device given by --gpu (a PCI bus order
index; on a two-GPU PC, the card the game does not use), or on the CPU.

    server.py --port 8422 [--gpu 0 | --cpu] [--cache DIR] [--whisper small.en | --whisper none]
"""

import argparse
import hashlib
import io
import json
import os
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

VOICES = ["am_michael", "bm_george", "am_adam", "bm_lewis", "af_heart", "bf_emma"]
DEFAULT_VOICE = "am_michael"
SAMPLE_RATE = 24000
MAX_TEXT = 300
MAX_AUDIO = 4 * 1024 * 1024  # ~a minute of webm/opus; push-to-talk questions are seconds

args = None
pipelines = {}  # lang code -> KPipeline
lock = threading.Lock()
device = "cpu"
whisper = None  # faster_whisper.WhisperModel, or None when --whisper none
whisper_lock = threading.Lock()


def parse_args():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("--port", type=int, default=8422)
    p.add_argument("--host", default="127.0.0.1")
    p.add_argument("--gpu", type=int, default=0, help="CUDA device, PCI bus order (default 0)")
    p.add_argument("--cpu", action="store_true", help="run on the CPU")
    p.add_argument("--cache", default=os.path.expanduser("~/.cache/laptrace-voice"))
    # small.en on the 3070 Ti (2026-11-30): median 284 ms, max 497 ms for 2-2.5 s questions
    # (base.en 256/402 ms, tiny.en 188/203 ms); ~0.5 GB of VRAM.
    p.add_argument("--whisper", default="small.en", help="faster-whisper model for /transcribe, or 'none'")
    return p.parse_args()


def pipeline(voice):
    """Kokoro's pipeline for the voice's language: 'a' American, 'b' British."""
    from kokoro import KPipeline

    lang = "b" if voice.startswith("b") else "a"
    if lang not in pipelines:
        pipelines[lang] = KPipeline(lang_code=lang, repo_id="hexgrad/Kokoro-82M", device=device)
    return pipelines[lang]


def synth(text, voice, speed):
    import numpy as np
    import soundfile as sf

    with lock:
        parts = [audio for _, _, audio in pipeline(voice)(text, voice=voice, speed=speed) if audio is not None]
    pcm = np.concatenate([p.cpu().numpy() if hasattr(p, "cpu") else p for p in parts]) if parts else np.zeros(1200)
    buf = io.BytesIO()
    sf.write(buf, pcm, SAMPLE_RATE, format="WAV", subtype="PCM_16")
    return buf.getvalue()


def cached(text, voice, speed):
    """(wav, synth_ms, hit)."""
    key = hashlib.sha1(f"{voice}|{speed:.2f}|{text}".encode()).hexdigest()
    path = os.path.join(args.cache, key[:2], key + ".wav")
    if os.path.exists(path):
        with open(path, "rb") as f:
            return f.read(), 0.0, True
    t0 = time.perf_counter()
    wav = synth(text, voice, speed)
    ms = (time.perf_counter() - t0) * 1000
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = path + ".tmp"
    with open(tmp, "wb") as f:
        f.write(wav)
    os.replace(tmp, path)
    return wav, ms, False


# Words the engineer is asked about: biases Whisper toward racing vocabulary
# ("gap" not "gab", "P" positions, "box").
PROMPT = "Gap ahead? Gap behind? How much fuel? Laps of fuel. Last lap. Best lap. What position? Laps left. Time left. How am I doing?"


def preload_cuda12():
    """ctranslate2 (faster-whisper) is built against CUDA 12's cuBLAS while torch
    brings CUDA 13: load the nvidia-cublas-cu12 wheel's libraries by full path so
    ctranslate2's dlopen("libcublas.so.12") finds them without LD_LIBRARY_PATH."""
    import ctypes
    import glob
    import site

    if os.name == "nt":
        # Windows (#263): ctranslate2 loads cublas64_12.dll / cudnn by name. torch's
        # CUDA 12 wheels carry them in torch\lib, the nvidia-* wheels in nvidia\*\bin.
        for d in site.getsitepackages():
            for lib in glob.glob(os.path.join(d, "torch", "lib")) + glob.glob(os.path.join(d, "nvidia", "*", "bin")):
                os.add_dll_directory(lib)
                os.environ["PATH"] = lib + os.pathsep + os.environ.get("PATH", "")
        return
    for d in site.getsitepackages():
        for lib in ("libcublasLt.so.12", "libcublas.so.12"):
            for path in glob.glob(os.path.join(d, "nvidia", "cublas", "lib", lib)):
                ctypes.CDLL(path, mode=ctypes.RTLD_GLOBAL)


def load_whisper(name):
    from faster_whisper import WhisperModel

    if device == "cuda":
        preload_cuda12()

    compute = "float16" if device == "cuda" else "int8"
    return WhisperModel(name, device=device, compute_type=compute)


def transcribe(audio):
    """(text, ms, audio_s) for an encoded audio file's bytes."""
    t0 = time.perf_counter()
    with whisper_lock:
        segments, info = whisper.transcribe(
            io.BytesIO(audio), language="en", beam_size=1, vad_filter=True,
            initial_prompt=PROMPT, condition_on_previous_text=False, without_timestamps=True,
        )
        text = " ".join(s.text.strip() for s in segments).strip()
    return text, (time.perf_counter() - t0) * 1000, float(info.duration)


class Handler(BaseHTTPRequestHandler):
    def _json(self, code, obj):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/health":
            self._json(200, {"ok": True, "device": device, "voices": VOICES, "whisper": args.whisper if whisper else None})
        else:
            self._json(404, {"error": "not found"})

    def do_POST(self):
        if self.path == "/transcribe":
            return self.do_transcribe()
        if self.path != "/speak":
            return self._json(404, {"error": "not found"})
        try:
            n = int(self.headers.get("Content-Length", "0"))
            req = json.loads(self.rfile.read(n) or b"{}")
            text = str(req.get("text", "")).strip()[:MAX_TEXT]
            voice = req.get("voice") or DEFAULT_VOICE
            speed = float(req.get("speed") or 1.0)
        except (ValueError, TypeError) as e:
            return self._json(400, {"error": f"bad request: {e}"})
        if not text:
            return self._json(400, {"error": "no text"})
        if voice not in VOICES:
            return self._json(400, {"error": f"unknown voice {voice}", "voices": VOICES})
        speed = min(1.5, max(0.7, speed))
        try:
            wav, ms, hit = cached(text, voice, speed)
        except Exception as e:  # a synthesis failure must not take the sidecar down
            return self._json(500, {"error": str(e)})
        self.send_response(200)
        self.send_header("Content-Type", "audio/wav")
        self.send_header("Content-Length", str(len(wav)))
        self.send_header("X-Synth-Ms", f"{ms:.0f}")
        self.send_header("X-Cache", "hit" if hit else "miss")
        self.end_headers()
        self.wfile.write(wav)

    def do_transcribe(self):
        if whisper is None:
            return self._json(503, {"error": "transcription is off (--whisper none, or Whisper failed to load: see the laptrace-voice log)"})
        n = int(self.headers.get("Content-Length", "0") or 0)
        if n <= 0:
            return self._json(400, {"error": "no audio"})
        if n > MAX_AUDIO:
            return self._json(413, {"error": "audio too long"})
        audio = self.rfile.read(n)
        try:
            text, ms, dur = transcribe(audio)
        except Exception as e:  # undecodable audio must not take the sidecar down
            return self._json(400, {"error": f"could not read the audio: {e}"})
        self._json(200, {"text": text, "ms": round(ms), "audio_s": round(dur, 2)})

    def log_message(self, fmt, *a):
        pass


def main():
    global args, device, whisper
    args = parse_args()
    if not args.cpu:
        # CUDA numbers devices fastest-first by default; --gpu counts in PCI bus order instead.
        os.environ.setdefault("CUDA_DEVICE_ORDER", "PCI_BUS_ID")
        os.environ.setdefault("CUDA_VISIBLE_DEVICES", str(args.gpu))
    import torch

    if not args.cpu and torch.cuda.is_available():
        device = "cuda"
        name = torch.cuda.get_device_name(0)
    else:
        device, name = "cpu", "cpu"
    t0 = time.perf_counter()
    synth("Radio check.", DEFAULT_VOICE, 1.0)  # load the model and warm up
    synth("Radio check.", "bm_george", 1.0)  # and the British pipeline
    if args.whisper != "none":
        # Push-to-talk is an extra: if Whisper cannot load, keep the voice running.
        try:
            whisper = load_whisper(args.whisper)
            transcribe(synth("Radio check.", DEFAULT_VOICE, 1.0))  # load the kernels now, not on the first question
        except Exception as e:
            whisper = None
            print(f"laptrace-voice: push-to-talk off, Whisper did not load: {e}", file=sys.stderr, flush=True)
    print(f"laptrace-voice: {name}, warm in {time.perf_counter() - t0:.1f} s, http://{args.host}:{args.port}", file=sys.stderr, flush=True)
    ThreadingHTTPServer((args.host, args.port), Handler).serve_forever()


if __name__ == "__main__":
    main()

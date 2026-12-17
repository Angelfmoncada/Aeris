"""PCM helpers (signed 16-bit little-endian mono) without third-party dependencies."""

from __future__ import annotations

import io
import math
import sys
import wave
from array import array


def samples(pcm: bytes) -> array[int]:
    data = array("h")
    data.frombytes(pcm[: len(pcm) - (len(pcm) % 2)])
    if sys.byteorder == "big":
        data.byteswap()
    return data


def rms_db(pcm: bytes) -> float:
    """RMS level in dBFS (-100 for silence)."""
    data = samples(pcm)
    if not data:
        return -100.0
    mean_square = sum(s * s for s in data) / len(data)
    if mean_square <= 0:
        return -100.0
    return 10.0 * math.log10(mean_square / (32768.0 * 32768.0))


def to_wav(pcm: bytes, sample_rate: int) -> bytes:
    buf = io.BytesIO()
    with wave.open(buf, "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(sample_rate)
        wav.writeframes(pcm)
    return buf.getvalue()


def duration_ms(pcm: bytes, sample_rate: int) -> float:
    return len(pcm) / 2 / sample_rate * 1000.0


class PcmAligner:
    """Keeps byte streams aligned to whole 16-bit samples and emits fixed-size chunks."""

    def __init__(self, chunk_bytes: int) -> None:
        self.chunk_bytes = chunk_bytes - (chunk_bytes % 2)
        self._buf = bytearray()

    def push(self, data: bytes) -> list[bytes]:
        self._buf.extend(data)
        out: list[bytes] = []
        while len(self._buf) >= self.chunk_bytes:
            out.append(bytes(self._buf[: self.chunk_bytes]))
            del self._buf[: self.chunk_bytes]
        return out

    def flush(self) -> bytes:
        usable = len(self._buf) - (len(self._buf) % 2)
        data = bytes(self._buf[:usable])
        self._buf.clear()
        return data

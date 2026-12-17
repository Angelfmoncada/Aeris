"""Energy-based voice activity detection with an adaptive noise floor and hangover."""

from __future__ import annotations

from dataclasses import dataclass, field

from aeris_engine.voice.audio import rms_db


@dataclass
class EnergyVad:
    sample_rate: int = 16000
    frame_ms: int = 20
    margin_db: float = 10.0
    min_level_db: float = -50.0
    min_speech_ms: int = 120
    hangover_ms: int = 700
    noise_db: float = -60.0
    speaking: bool = False
    _pending: bytes = field(default=b"", repr=False)
    _above_ms: int = 0
    _below_ms: int = 0
    last_db: float = -100.0

    @property
    def frame_bytes(self) -> int:
        return self.sample_rate * self.frame_ms // 1000 * 2

    def threshold(self) -> float:
        return max(self.noise_db + self.margin_db, self.min_level_db)

    def process(self, pcm: bytes) -> list[str]:
        """Feed audio; returns events in order: 'start' when speech begins, 'end' after the hangover."""
        events: list[str] = []
        data = self._pending + pcm
        size = self.frame_bytes
        offset = 0
        while offset + size <= len(data):
            frame = data[offset : offset + size]
            offset += size
            level = rms_db(frame)
            self.last_db = level
            loud = level > self.threshold()
            if not self.speaking:
                if loud:
                    self._above_ms += self.frame_ms
                    if self._above_ms >= self.min_speech_ms:
                        self.speaking = True
                        self._below_ms = 0
                        events.append("start")
                else:
                    self._above_ms = 0
                    # Track the noise floor only while nobody is speaking.
                    self.noise_db = min(-30.0, max(-75.0, 0.95 * self.noise_db + 0.05 * level))
            else:
                if loud:
                    self._below_ms = 0
                else:
                    self._below_ms += self.frame_ms
                    if self._below_ms >= self.hangover_ms:
                        self.speaking = False
                        self._above_ms = 0
                        events.append("end")
        self._pending = data[offset:]
        return events

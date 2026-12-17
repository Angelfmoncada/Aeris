"""Binary media frames: magic 'AM' | version | kind | header_len (u32 BE) | JSON header | payload."""

from __future__ import annotations

import json
import struct
from dataclasses import dataclass
from enum import IntEnum
from typing import Any

MAGIC = b"AM"
VERSION = 1
PREFIX = struct.Struct(">2sBBI")
MAX_HEADER_BYTES = 16 * 1024
MAX_FRAME_BYTES = 16 * 1024 * 1024


class MediaKind(IntEnum):
    SCREEN_FRAME = 1
    AUDIO_IN = 2
    AUDIO_OUT = 3


class MediaError(ValueError):
    pass


@dataclass(frozen=True)
class MediaFrame:
    kind: MediaKind
    header: dict[str, Any]
    payload: bytes


def encode(kind: MediaKind, header: dict[str, Any], payload: bytes) -> bytes:
    raw = json.dumps(header, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    if len(raw) > MAX_HEADER_BYTES:
        raise MediaError("media header too large")
    total = PREFIX.size + len(raw) + len(payload)
    if total > MAX_FRAME_BYTES:
        raise MediaError("media frame too large")
    return PREFIX.pack(MAGIC, VERSION, int(kind), len(raw)) + raw + payload


def decode(data: bytes) -> MediaFrame:
    if len(data) < PREFIX.size:
        raise MediaError("media frame too short")
    if len(data) > MAX_FRAME_BYTES:
        raise MediaError("media frame too large")
    magic, version, kind, header_len = PREFIX.unpack_from(data, 0)
    if magic != MAGIC:
        raise MediaError("bad media magic")
    if version != VERSION:
        raise MediaError(f"unsupported media version {version}")
    try:
        media_kind = MediaKind(kind)
    except ValueError as exc:
        raise MediaError(f"unknown media kind {kind}") from exc
    if header_len > MAX_HEADER_BYTES or PREFIX.size + header_len > len(data):
        raise MediaError("bad media header length")
    start = PREFIX.size
    try:
        header = json.loads(data[start : start + header_len].decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise MediaError("media header is not valid JSON") from exc
    if not isinstance(header, dict):
        raise MediaError("media header must be an object")
    return MediaFrame(media_kind, header, bytes(data[start + header_len :]))

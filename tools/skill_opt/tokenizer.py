"""Deterministic cl100k_base token counter using cached local BPE ranks."""
from __future__ import annotations

import os
import pathlib

_VENV_CACHE = pathlib.Path(__file__).resolve().parent / ".venv" / "tiktoken_cache"
if _VENV_CACHE.exists():
    os.environ.setdefault("TIKTOKEN_CACHE_DIR", str(_VENV_CACHE))

import tiktoken

_ENC = tiktoken.get_encoding("cl100k_base")


def count_tokens(text: str) -> int:
    return len(_ENC.encode(text or ""))

"""Model spec strings ('provider:model'): vendor names and aliases. No dependencies, so settings can use it."""

from __future__ import annotations

from dataclasses import dataclass

ALIASES = {
    "google": "gemini",
    "openai_compatible": "compatible",
    "openai-compatible": "compatible",
    "lm_studio": "lmstudio",
    "lm-studio": "lmstudio",
    "claude": "anthropic",
}
VENDORS = ("openai", "anthropic", "gemini", "openrouter", "ollama", "lmstudio", "compatible", "mock")


@dataclass(frozen=True)
class ModelSpec:
    vendor: str
    model: str

    def __str__(self) -> str:
        return f"{self.vendor}:{self.model}"


def parse_spec(spec: str) -> ModelSpec:
    vendor, sep, model = spec.strip().partition(":")
    vendor = ALIASES.get(vendor.lower(), vendor.lower())
    if not sep or vendor not in VENDORS:
        raise ValueError(f"unknown model spec '{spec}'; expected one of {', '.join(VENDORS)} followed by ':model'")
    if not model and vendor != "mock":
        raise ValueError(f"model spec '{spec}' is missing the model name")
    return ModelSpec(vendor, model or "demo")

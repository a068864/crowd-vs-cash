"""Sanctioned pi CLI LLM backend + SkillOpt model-router bridge.

Executes model calls via `pi.cmd` on `qwen-token-plan-individual` without
touching raw credential files or exceeding Windows command-line length limits.
"""
from __future__ import annotations

import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import threading
import time
from contextlib import contextmanager
from typing import Any

from tools.skill_opt.tokenizer import count_tokens

DEFAULT_PROVIDER = "qwen-token-plan-individual"
PI_SAMPLING_EXT_PATH = pathlib.Path(__file__).resolve().with_name("pi_sampling_ext.js")

_LOCK = threading.Lock()
_TRACKER: dict[str, dict[str, int]] = {}
_TLS = threading.local()


@contextmanager
def target_sampling_context(
    *,
    temperature: float | None = None,
    max_tokens: int | None = None,
    use_json_mode: bool = False,
):
    """Thread-local sampling options passed through `skillopt.model.chat_target` to `pi_chat`."""
    prev_opts = getattr(_TLS, "sampling_opts", None)
    _TLS.sampling_opts = {
        "temperature": temperature,
        "max_tokens": max_tokens,
        "use_json_mode": use_json_mode,
    }
    _TLS.last_meta = {}
    try:
        yield
    finally:
        _TLS.sampling_opts = prev_opts


def get_last_target_meta() -> dict[str, Any]:
    return dict(getattr(_TLS, "last_meta", None) or {})


def _pi_command_prefix() -> list[str]:
    pi_cmd = shutil.which("pi.cmd") or shutil.which("pi")
    if pi_cmd:
        npm_dir = os.path.dirname(pi_cmd)
        cli_js = os.path.join(npm_dir, "node_modules", "@earendil-works", "pi-coding-agent", "dist", "bundle", "cli.js")
        if os.path.isfile(cli_js):
            node_local = os.path.join(npm_dir, "node.exe")
            node_exe = node_local if os.path.isfile(node_local) else (shutil.which("node") or "node")
            return [node_exe, cli_js]
        return [pi_cmd]
    return ["pi.cmd"]


def _record_usage(stage: str, prompt_text: str, completion_text: str) -> dict[str, int]:
    ptok = count_tokens(prompt_text)
    ctok = count_tokens(completion_text)
    with _LOCK:
        st = _TRACKER.setdefault(stage, {"calls": 0, "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0})
        st["calls"] += 1
        st["prompt_tokens"] += ptok
        st["completion_tokens"] += ctok
        st["total_tokens"] += ptok + ctok
    return {"prompt_tokens": ptok, "completion_tokens": ctok, "total_tokens": ptok + ctok}


def get_pi_token_summary() -> dict[str, dict[str, int]]:
    with _LOCK:
        out = {k: dict(v) for k, v in _TRACKER.items()}
    tot = {"calls": 0, "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}
    for v in out.values():
        for fk in tot:
            tot[fk] += v[fk]
    out["_total"] = tot
    return out


def reset_pi_token_summary() -> None:
    with _LOCK:
        _TRACKER.clear()


def _parse_pi_json_output(stdout: str) -> tuple[str, str | None]:
    """Extract assistant text and stopReason from `pi --mode json` NDJSON output."""
    raw = (stdout or "").strip()
    if not raw:
        return "", None
    last_msg: dict[str, Any] | None = None
    for line in reversed(raw.splitlines()):
        ln = line.strip()
        if not ln.startswith("{"):
            continue
        try:
            ev = json.loads(ln)
        except json.JSONDecodeError:
            continue
        if not isinstance(ev, dict):
            continue
        etype = ev.get("type")
        if etype == "agent_end" and isinstance(ev.get("messages"), list):
            for m in reversed(ev["messages"]):
                if isinstance(m, dict) and m.get("role") == "assistant":
                    last_msg = m
                    break
            if last_msg is not None:
                break
        elif etype in {"turn_end", "message_end"} and isinstance(ev.get("message"), dict):
            m = ev["message"]
            if m.get("role") == "assistant":
                last_msg = m
                break
    if last_msg is None:
        return raw, None
    parts: list[str] = []
    content = last_msg.get("content")
    if isinstance(content, list):
        for blk in content:
            if isinstance(blk, dict) and blk.get("type") == "text" and isinstance(blk.get("text"), str):
                parts.append(blk["text"])
    elif isinstance(content, str):
        parts.append(content)
    text = "".join(parts).strip()
    stop_reason = last_msg.get("stopReason")
    return text, (str(stop_reason) if stop_reason is not None else None)


def pi_chat(
    model: str,
    system: str,
    user: str,
    *,
    provider: str = DEFAULT_PROVIDER,
    stage: str = "custom",
    timeout: int = 90,
    retries: int = 3,
    temperature: float | None = None,
    max_tokens: int | None = None,
    use_json_mode: bool = False,
    return_meta: bool = False,
) -> tuple[str, dict[str, int]] | tuple[str, dict[str, int], dict[str, Any]]:
    """Invoke `pi.cmd -p` with temp-file system/user prompts and backoff retries."""
    prefix = _pi_command_prefix()
    last_err: Exception | None = None
    for attempt in range(retries):
        try:
            with tempfile.TemporaryDirectory() as td:
                sys_file = os.path.join(td, "sys.txt")
                usr_file = os.path.join(td, "usr.txt")
                with open(sys_file, "w", encoding="utf-8") as sf:
                    sf.write(system or "You are a precise analytical assistant.")
                with open(usr_file, "w", encoding="utf-8") as uf:
                    uf.write(user)
                cmd = prefix + [
                    "-p",
                    "--no-session",
                    "--no-tools",
                    "--no-mcp",
                    "--no-extensions",
                    "--no-skills",
                    "--no-context-files",
                    "--no-approve",
                    "--thinking",
                    "off",
                    "--provider",
                    provider,
                    "--model",
                    model,
                    "--system-prompt",
                    sys_file,
                ]
                env = dict(os.environ)
                if (temperature is not None or max_tokens is not None) and PI_SAMPLING_EXT_PATH.is_file():
                    cmd.extend(["-e", str(PI_SAMPLING_EXT_PATH)])
                    if temperature is not None:
                        env["CVC_PI_TEMPERATURE"] = str(float(temperature))
                    else:
                        env.pop("CVC_PI_TEMPERATURE", None)
                    if max_tokens is not None and max_tokens > 0:
                        env["CVC_PI_MAX_TOKENS"] = str(int(max_tokens))
                    else:
                        env.pop("CVC_PI_MAX_TOKENS", None)
                if use_json_mode:
                    cmd.extend(["--mode", "json"])
                cmd.append(f"@{usr_file}")
                proc = subprocess.run(
                    cmd,
                    stdin=subprocess.DEVNULL,
                    capture_output=True,
                    text=True,
                    encoding="utf-8",
                    errors="replace",
                    timeout=timeout,
                    env=env,
                )
                if proc.returncode != 0:
                    err_msg = (proc.stderr or proc.stdout or "").strip()[:300]
                    raise RuntimeError(f"pi CLI failed ({model}, rc={proc.returncode}): {err_msg}")
                stop_reason: str | None = None
                if use_json_mode:
                    text, stop_reason = _parse_pi_json_output(proc.stdout or "")
                else:
                    text = (proc.stdout or "").strip()
                if not text and stop_reason != "length":
                    raise RuntimeError(f"pi CLI returned empty output ({model})")
                usage = _record_usage(stage, (system or "") + "\n" + user, text)
                meta = {"stop_reason": stop_reason}
                _TLS.last_meta = meta
                if return_meta:
                    return text, usage, meta
                return text, usage
        except Exception as exc:  # noqa: BLE001
            last_err = exc
            if attempt + 1 < retries:
                time.sleep(min(2**attempt, 8))
    raise RuntimeError(f"pi_chat failed after {retries} retries ({model}): {last_err}")


def extract_strict_json(raw: str) -> dict[str, Any]:
    """Parse strict JSON object, tolerating optional markdown code fences."""
    text = (raw or "").strip()
    if text.startswith("```"):
        text = re.sub(r"^```(?:json)?\s*", "", text)
        text = re.sub(r"\s*```$", "", text)
    try:
        obj = json.loads(text)
        if isinstance(obj, dict):
            return obj
    except json.JSONDecodeError:
        pass
    m = re.search(r"\{[\s\S]*\}", text)
    if m:
        obj = json.loads(m.group(0))
        if isinstance(obj, dict):
            return obj
    raise ValueError(f"Could not extract JSON object from: {text[:240]!r}")


def pi_chat_json(
    model: str,
    system: str,
    user: str,
    *,
    stage: str = "json",
    timeout: int = 120,
    retries: int = 3,
) -> dict[str, Any]:
    last_err: Exception | None = None
    cur_user = user
    for attempt in range(retries):
        text, _ = pi_chat(model, system, cur_user, stage=stage, timeout=timeout, retries=2)
        try:
            return extract_strict_json(text)
        except Exception as exc:  # noqa: BLE001
            last_err = exc
            cur_user = user + "\n\nREMINDER: Output ONLY a single valid JSON object with no markdown fences or extra prose."
    raise RuntimeError(f"pi_chat_json failed ({model}): {last_err}")


def install_skillopt_pi_bridge(optimizer_model: str, target_model: str) -> None:
    """Route skillopt's `qwen_chat` backend calls through `pi_chat`."""
    import skillopt.model as smodel
    from skillopt.model import qwen_backend

    def _flatten_messages(messages: list[dict[str, Any]]) -> tuple[str, str]:
        sys_parts: list[str] = []
        usr_parts: list[str] = []
        for m in messages:
            role = m.get("role", "user")
            content = str(m.get("content") or "")
            if role == "system":
                sys_parts.append(content)
            else:
                usr_parts.append(f"[{role}]\n{content}" if len(messages) > 2 else content)
        return "\n\n".join(sys_parts), "\n\n".join(usr_parts)

    def _chat_opt(system: str, user: str, max_completion_tokens: int = 16384, retries: int = 3, stage: str = "optimizer", reasoning_effort: str | None = None, timeout: float | None = None):
        del max_completion_tokens, reasoning_effort
        model = qwen_backend.OPTIMIZER_CONFIG.deployment or optimizer_model
        return pi_chat(model, system, user, stage=stage, timeout=int(timeout or 120), retries=max(1, min(retries, 3)))

    def _chat_tgt(system: str, user: str, max_completion_tokens: int = 16384, retries: int = 3, stage: str = "target", reasoning_effort: str | None = None, timeout: float | None = None):
        del reasoning_effort
        model = qwen_backend.TARGET_CONFIG.deployment or target_model
        opts = getattr(_TLS, "sampling_opts", None) or {}
        temp = opts.get("temperature")
        max_tok = opts.get("max_tokens")
        if max_tok is None and max_completion_tokens:
            max_tok = int(max_completion_tokens)
        use_json = bool(opts.get("use_json_mode", False))
        return pi_chat(
            model,
            system,
            user,
            stage=stage,
            timeout=int(timeout or 180),
            retries=max(1, min(retries, 3)),
            temperature=temp,
            max_tokens=max_tok,
            use_json_mode=use_json,
        )

    def _chat_opt_msgs(messages: list[dict[str, Any]], max_completion_tokens: int = 16384, retries: int = 3, stage: str = "optimizer", reasoning_effort: str | None = None, *, tools=None, tool_choice=None, return_message: bool = False, timeout: float | None = None):
        del tools, tool_choice, return_message
        sys_t, usr_t = _flatten_messages(messages)
        return _chat_opt(sys_t, usr_t, max_completion_tokens, retries, stage, reasoning_effort, timeout)

    def _chat_tgt_msgs(messages: list[dict[str, Any]], max_completion_tokens: int = 16384, retries: int = 3, stage: str = "target", reasoning_effort: str | None = None, *, tools=None, tool_choice=None, return_message: bool = False, timeout: float | None = None):
        del tools, tool_choice, return_message
        sys_t, usr_t = _flatten_messages(messages)
        return _chat_tgt(sys_t, usr_t, max_completion_tokens, retries, stage, reasoning_effort, timeout)

    qwen_backend.chat_optimizer = _chat_opt
    qwen_backend.chat_target = _chat_tgt
    qwen_backend.chat_optimizer_messages = _chat_opt_msgs
    qwen_backend.chat_target_messages = _chat_tgt_msgs
    qwen_backend.get_token_summary = get_pi_token_summary
    qwen_backend.reset_token_tracker = reset_pi_token_summary
    smodel.set_optimizer_backend("qwen_chat")
    smodel.set_target_backend("qwen_chat")
    smodel.set_optimizer_deployment(optimizer_model)
    smodel.set_target_deployment(target_model)

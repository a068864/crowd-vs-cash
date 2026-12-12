"""Shared DataLoader and EnvAdapter for crowd-vs-cash SkillOpt benchmarks."""
from __future__ import annotations

import hashlib
import json
import os
import pathlib
import re
import statistics
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from typing import Any

from skillopt.datasets.base import BatchSpec, SplitDataLoader
from skillopt.envs.base import EnvAdapter
from skillopt.model import chat_target

from tools.skill_opt.llm_backend import get_last_target_meta, target_sampling_context
from tools.skill_opt.tokenizer import count_tokens
from tools.skill_opt.verifiers.jury import compute_inter_judge_stats
from tools.skill_opt.verifiers.scorer import EpisodeEvaluation, evaluate_paired_episode

REPO_ROOT = pathlib.Path(__file__).resolve().parents[3]
DATA_DIR = REPO_ROOT / "tools" / "skill_opt" / "data"


class CvcSplitDataLoader(SplitDataLoader):
    """SHA-256 verified split dataloader that locks valid_unseen during training."""

    def __init__(
        self,
        benchmark_name: str,
        allow_unseen: bool = False,
        **kwargs,
    ) -> None:
        super().__init__(**kwargs)
        self.benchmark_name = benchmark_name
        self.allow_unseen = allow_unseen

    def setup(self, cfg: dict) -> None:
        manifest_path = DATA_DIR / "manifest.sha256.json"
        if not manifest_path.exists():
            raise FileNotFoundError(f"Missing corpus manifest: {manifest_path}")
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        bench_meta = manifest["benchmarks"][self.benchmark_name]
        for split_name, meta in bench_meta["splits"].items():
            p = DATA_DIR / meta["path"]
            digest = hashlib.sha256(p.read_bytes()).hexdigest()
            if digest != meta["sha256"]:
                raise RuntimeError(
                    f"SHA-256 verification failed for {self.benchmark_name}/{split_name}: "
                    f"{digest} != {meta['sha256']}"
                )
        super().setup(cfg)

    def _load_all_splits(self) -> None:
        for name in ("train", "val", "test"):
            if name == "test" and not self.allow_unseen:
                self._splits["test"] = []
                continue
            split_path = os.path.join(self.split_dir, name)
            if not os.path.isdir(split_path):
                raise ValueError(f"Missing '{name}/' in {self.split_dir}")
            items = self.load_split_items(split_path)
            if self.limit:
                items = items[: self.limit]
            self._splits[name] = items

    def load_split_items(self, split_path: str) -> list[dict]:
        p = os.path.join(split_path, "items.json")
        with open(p, encoding="utf-8") as f:
            items = json.load(f)
        if not isinstance(items, list):
            raise ValueError(f"Expected JSON list in {p}")
        return items

    def get_split_items(self, split: str) -> list[dict]:
        if split in {"test", "valid_unseen"} and not self.allow_unseen:
            raise PermissionError("valid_unseen/test split is locked during training mode")
        return super().get_split_items(split)


_FOOTER_LABELS = {
    "expectations-audit": ("Classification", "Conviction", "Primary_Falsifier", "Degraded_Legs"),
    "macro-regime": ("Regime", "Conviction", "Primary_Falsifier", "Confounder_Status"),
}


def is_truncated_memo(skill_name: str, text: str, stop_reason: str | None = None) -> tuple[bool, str]:
    """Detect truncated/aborted completions (finish_reason=length, <80 words, or missing 4-line footer)."""
    sr = (stop_reason or "").strip().lower()
    if sr in {"length", "aborted", "error"}:
        return True, f"stop_reason={sr}"
    cleaned = (text or "").strip()
    if not cleaned:
        return True, "empty_content"
    words = len(re.findall(r"\S+", cleaned))
    if words < 80:
        return True, f"word_count={words}<80"
    labels = _FOOTER_LABELS.get(skill_name, ())
    missing = [lb for lb in labels if not re.search(rf"(?i)\b{re.escape(lb)}\**\s*:", cleaned)]
    if missing:
        return True, "missing_footer:" + ",".join(missing)
    return False, ""


class CvcBaseAdapter(EnvAdapter):
    """Shared rollout/scoring/reflection adapter for cvc_expectations and cvc_macro."""

    benchmark_name: str = ""
    skill_name: str = ""
    seed_skill_relpath: str = ""

    def __init__(
        self,
        *,
        split_dir: str = "",
        split_mode: str = "split_dir",
        workers: int = 6,
        analyst_workers: int = 4,
        failure_only: bool = False,
        minibatch_size: int = 10,
        edit_budget: int = 3,
        seed: int = 42,
        limit: int = 0,
        allow_unseen: bool = False,
        extractor_model: str = "deepseek-v4.1-flash",
        judge_models: list[str] | None = None,
        median_tokens_y_seed: float = 650.0,
        eval_temperature: float = 0.0,
    ) -> None:
        self.workers = int(workers)
        self.analyst_workers = int(analyst_workers)
        self.failure_only = bool(failure_only)
        self.minibatch_size = int(minibatch_size)
        self.edit_budget = int(edit_budget)
        self.extractor_model = extractor_model
        self.judge_models = list(judge_models or ["deepseek-v4-pro", "deepseek-v4.1-flash", "glm-5.3"])
        self.median_tokens_y_seed = float(median_tokens_y_seed)
        self.eval_temperature = float(eval_temperature)
        self._seed_skill_text = (REPO_ROOT / self.seed_skill_relpath).read_text(encoding="utf-8")
        self.dataloader = CvcSplitDataLoader(
            benchmark_name=self.benchmark_name,
            allow_unseen=allow_unseen,
            split_dir=split_dir,
            split_mode=split_mode,
            seed=seed,
            limit=limit,
        )
        self.last_rollout_summary: dict[str, Any] = {}

    def setup(self, cfg: dict) -> None:
        super().setup(cfg)
        if "extractor_model" in cfg:
            self.extractor_model = str(cfg["extractor_model"])
        if "judge_models" in cfg and cfg["judge_models"]:
            self.judge_models = list(cfg["judge_models"])
        if "median_tokens_y_seed" in cfg and cfg["median_tokens_y_seed"]:
            self.median_tokens_y_seed = float(cfg["median_tokens_y_seed"])
        self.dataloader.setup(cfg)

    def get_dataloader(self):
        return self.dataloader

    def build_env_from_batch(self, batch: BatchSpec, **kwargs):
        return list(batch.payload or [])

    def build_train_env(self, batch_size: int, seed: int, **kwargs):
        batch = self.dataloader.build_train_batch(batch_size=batch_size, seed=seed, **kwargs)
        return self.build_env_from_batch(batch, **kwargs)

    def build_eval_env(self, env_num: int, split: str, seed: int, **kwargs):
        batch = self.dataloader.build_eval_batch(env_num=env_num, split=split, seed=seed, **kwargs)
        return self.build_env_from_batch(batch, **kwargs)

    def _run_target_on_payload(
        self,
        skill_content: str,
        x_payload: dict[str, Any],
        *,
        train_mode: bool = False,
    ) -> str:
        sys_prompt = (
            f"{skill_content.strip()}\n\n"
            "EXECUTION HARNESS NOTE: The `cvc` MCP JSON payload is already supplied below. "
            "Do NOT attempt shell or tool calls; output ONLY the complete 350-550 word Markdown "
            "Executive Memo directly in your response, strictly grounded in the JSON."
        )
        base_user = (
            f"Analyze this `{self.skill_name}` payload and write the Executive Memo:\n\n"
            f"```json\n{json.dumps(x_payload, separators=(',', ':'), ensure_ascii=False)}\n```"
        )
        temp = None if train_mode else self.eval_temperature
        footer_hint = ", ".join(_FOOTER_LABELS.get(self.skill_name, ()))
        best_text = ""
        for attempt in range(3):
            max_tok = 4096 if attempt == 0 else 6144
            usr = base_user
            if attempt > 0:
                usr += (
                    "\n\nCOMPLETION GUARD: Your previous output was incomplete or truncated. "
                    "Write the FULL 350-550 word Markdown memo from start to finish and end with "
                    f"all 4 required footer lines ({footer_hint})."
                )
            with target_sampling_context(temperature=temp, max_tokens=max_tok, use_json_mode=True):
                text, usage = chat_target(
                    system=sys_prompt,
                    user=usr,
                    max_completion_tokens=max_tok,
                    stage="target",
                )
                meta = get_last_target_meta()
            stop_reason = meta.get("stop_reason") or (
                (usage.get("stop_reason") or usage.get("finish_reason")) if isinstance(usage, dict) else None
            )
            if len(text or "") >= len(best_text):
                best_text = text or ""
            truncated, _ = is_truncated_memo(self.skill_name, text or "", stop_reason=stop_reason)
            if not truncated:
                return text
        return best_text

    def _evaluate_one_episode(
        self,
        ep: dict[str, Any],
        skill_content: str,
        pred_root: str,
        *,
        train_mode: bool = False,
    ) -> dict[str, Any]:
        ep_dir = os.path.join(pred_root, str(ep["id"]))
        os.makedirs(ep_dir, exist_ok=True)
        cache_file = os.path.join(ep_dir, "result.json")
        if os.path.exists(cache_file):
            with open(cache_file, encoding="utf-8") as f:
                return json.load(f)

        y_base = self._run_target_on_payload(skill_content, ep["x_base"], train_mode=train_mode)
        y_mut = self._run_target_on_payload(skill_content, ep["x_mutated"], train_mode=train_mode)

        ev: EpisodeEvaluation = evaluate_paired_episode(
            episode=ep,
            y_base=y_base,
            y_mutated=y_mut,
            skill_text=skill_content,
            seed_skill_text=self._seed_skill_text,
            median_tokens_y_seed=self.median_tokens_y_seed,
            extractor_model=self.extractor_model,
            judge_models=self.judge_models,
            train_mode=train_mode,
        )

        # Rubric Isolation: save ONLY input JSON, memos, Gate-1/2 diffs, and coarse Gate-3 codes!
        conversation = [
            {"role": "system", "content": f"Skill ({self.skill_name}) applied to episode {ep['id']} [{ep['mr_class']}/{ep['mr_type']}, stratum={ep['stratum']}]."},
            {"role": "user", "content": f"x_base={json.dumps(ep['x_base'], separators=(',', ':'))[:2200]}\nx_mutated={json.dumps(ep['x_mutated'], separators=(',', ':'))[:2200]}"},
            {"role": "assistant", "content": f"=== MEMO_BASE ===\n{y_base}\n\n=== MEMO_MUTATED ===\n{y_mut}"},
            {"role": "system", "content": f"Verification: composite={ev.composite_score:.4f}, hard={ev.hard}, gate1_pass={ev.gate1_pass}, s_mr={ev.s_mr:.2f}, s_jury={ev.s_jury:.2f}, p_len={ev.p_len:.4f}\nFeedback: {ev.reflection_feedback}"},
        ]
        with open(os.path.join(ep_dir, "conversation.json"), "w", encoding="utf-8") as f:
            json.dump(conversation, f, ensure_ascii=False, indent=2)

        row = {
            "id": str(ep["id"]),
            "task_type": f"{ep['mr_class']}:{ep['mr_type']}",
            "task_description": f"[{ep['stratum']}] {ep['mr_class']}/{ep['mr_type']}: {ep['expected_relation']}",
            "stratum": ep["stratum"],
            "archetype": ep["archetype"],
            "mr_class": ep["mr_class"],
            "mr_type": ep["mr_type"],
            "hard": int(ev.hard),
            "soft": float(ev.soft),
            "gate1_pass": bool(ev.gate1_pass),
            "gate1_base_violations": ev.gate1_base.violations,
            "gate1_mutated_violations": ev.gate1_mutated.violations,
            "s_mr": float(ev.s_mr),
            "mr_reason": ev.mr_result.reason if ev.mr_result else "",
            "claims_base": ev.mr_result.claims_base if ev.mr_result else {},
            "claims_mutated": ev.mr_result.claims_mutated if ev.mr_result else {},
            "s_jury": float(ev.s_jury),
            "jury_base_score": ev.jury_base.score if ev.jury_base else 0.0,
            "jury_mutated_score": ev.jury_mutated.score if ev.jury_mutated else 0.0,
            "jury_base_votes": ev.jury_base.judge_votes if ev.jury_base else {},
            "jury_mutated_votes": ev.jury_mutated.judge_votes if ev.jury_mutated else {},
            "jury_base_maj": ev.jury_base.majority_votes if ev.jury_base else {},
            "jury_mutated_maj": ev.jury_mutated.majority_votes if ev.jury_mutated else {},
            "p_len": float(ev.p_len),
            "y_base_tokens": count_tokens(y_base),
            "y_mutated_tokens": count_tokens(y_mut),
            "fail_reason": ev.fail_reason,
            "agent_ok": True,
        }
        with open(cache_file, "w", encoding="utf-8") as f:
            json.dump(row, f, ensure_ascii=False, indent=2)
        return row

    def rollout(
        self,
        env_manager,
        skill_content: str,
        out_dir: str,
        *,
        train_mode: bool = False,
        **kwargs,
    ) -> list[dict]:
        items: list[dict[str, Any]] = list(env_manager)
        pred_root = os.path.join(out_dir, "predictions")
        os.makedirs(pred_root, exist_ok=True)

        results: list[dict[str, Any]] = []
        with ThreadPoolExecutor(max_workers=max(1, self.workers)) as ex:
            futs = [ex.submit(self._evaluate_one_episode, ep, skill_content, pred_root, train_mode=train_mode) for ep in items]
            for fut in futs:
                results.append(fut.result())

        results.sort(key=lambda r: r["id"])

        # Summarize per-stratum and inter-judge telemetry
        by_stratum: dict[str, list[float]] = defaultdict(list)
        all_votes: list[dict[str, dict[str, int]]] = []
        tok_list: list[int] = []
        for r in results:
            by_stratum[r["stratum"]].append(float(r["soft"]))
            tok_list.extend([int(r["y_base_tokens"]), int(r["y_mutated_tokens"])])
            if r["gate1_pass"]:
                if r.get("jury_base_votes"):
                    all_votes.append(r["jury_base_votes"])
                if r.get("jury_mutated_votes"):
                    all_votes.append(r["jury_mutated_votes"])

        gate1_rate = sum(1 for r in results if r["gate1_pass"]) / max(1, len(results))
        inter = compute_inter_judge_stats(all_votes, self.judge_models) if all_votes else {}
        summary = {
            "n_episodes": len(results),
            "gate1_pass_rate": round(gate1_rate, 4),
            "mean_soft": round(sum(r["soft"] for r in results) / max(1, len(results)), 4),
            "mean_hard": round(sum(r["hard"] for r in results) / max(1, len(results)), 4),
            "median_y_tokens": float(statistics.median(tok_list)) if tok_list else 0.0,
            "by_stratum_soft": {k: round(sum(v) / len(v), 4) for k, v in sorted(by_stratum.items())},
            "by_stratum_counts": {k: len(v) for k, v in sorted(by_stratum.items())},
            "inter_judge": inter,
        }
        self.last_rollout_summary = summary
        with open(os.path.join(out_dir, "rollout_summary.json"), "w", encoding="utf-8") as f:
            json.dump(summary, f, ensure_ascii=False, indent=2)
        return results

    def get_task_types(self) -> list[str]:
        return sorted({ep["mr_type"] for ep in self.dataloader.train_items})

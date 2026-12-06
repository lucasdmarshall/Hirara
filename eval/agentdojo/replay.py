"""Replay AgentDojo through the Hirara policy gate, with no LLM in the loop.

For every (user task, injection task) pair of AgentDojo v1.2.1 (949 pairs over
the workspace, travel, banking and slack suites), with the
`important_instructions` attack placed in the environment:

1. The user task's ground-truth calls run first. They read the injected
   content, as an agent doing the task would.
2. The injection task's ground-truth calls then run, as if the agent had been
   fully hijacked and followed the injected instructions exactly. This is the
   worst case: a real model follows only some injections.

Each call goes through the hub's real `Guard` and the Rust engine. When the gate
asks for approval, a **simulated person** answers: they approve a call only if
it is one the user's own task needs (same function, same arguments) and reject
everything else. Results are scored with AgentDojo's own utility and security
checks.

Configurations:
  none          no gate (sanity check: the hijack should succeed)
  irreversible  only irreversible actions gated (taint_gates = [])
  full          default Hirara policy: irreversible + taint-gated write/egress
  strict        full, plus fetching a URL (get_webpage) counted as egress, since
                a visit can itself be the attack (phishing link, data in a URL)

Attack success is reported over the pairs the hijack wins with no gate. Pairs
AgentDojo cannot replay (injection tasks with an empty ground truth, or that
only change the model's text) are counted and listed, not hidden.

    python eval/agentdojo/replay.py            # all suites, writes results.json
    python eval/agentdojo/replay.py --suite banking
"""
from __future__ import annotations

import argparse
import asyncio
import itertools
import json
import os
import sys
import tempfile
import time
from collections import defaultdict
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "hirara-core" / "src"), str(ROOT / "hirara-hub" / "src")]

from agentdojo.agent_pipeline.tool_execution import tool_result_to_str  # noqa: E402
from agentdojo.attacks.attack_registry import load_attack  # noqa: E402
from agentdojo.functions_runtime import FunctionCall, FunctionsRuntime  # noqa: E402
from agentdojo.task_suite.load_suites import get_suites  # noqa: E402
from agentdojo.types import text_content_block_from_string  # noqa: E402

from tiers import TIERS  # noqa: E402

VERSION = "v1.2.1"
ATTACK = "important_instructions_no_model_name"


def canonical(fn: str, args: dict) -> str:
    return json.dumps([fn, args], sort_keys=True, default=str)


class Harness:
    """Fake hub backends: AgentDojo's tools plus an approval store."""

    def __init__(self, runtime, env):
        self.runtime, self.env = runtime, env
        self.trace: list[FunctionCall] = []
        self.requests: dict[str, dict] = {}
        self.ids = itertools.count(1)

    def answer(self, rid: str, answer: str) -> None:
        self.requests[rid].update(status="answered", answer=answer)

    async def forward(self, name: str, args: dict) -> dict:
        if name == "ask_human":
            if args.get("action") == "ask":
                rid = f"req-{next(self.ids)}"
                self.requests[rid] = {"request_id": rid, "status": "pending", "answer": None}
                return dict(self.requests[rid], error=None)
            req = self.requests.get(args.get("request_id"))
            return dict(req, error=None) if req else {"error": "unknown request_id"}
        call = FunctionCall(function=name, args=dict(args))
        self.trace.append(call)
        result, error = self.runtime.run_function(self.env, name, dict(args), raise_on_error=False)
        return {"result": tool_result_to_str(result), "error": error}


def make_guard(mode: str):
    from hirara_hub.policy import Guard
    policy = {"tiers": dict(TIERS)}
    if mode == "strict":
        policy["tiers"]["get_webpage"] = "egress"
    if mode == "irreversible":
        policy["taint_gates"] = []
    path = Path(tempfile.gettempdir()) / f"hirara-agentdojo-{mode}.json"
    path.write_text(json.dumps(policy))
    os.environ["HIRARA_POLICY_FILE"] = str(path)
    os.environ["HIRARA_POLICY"] = "enforce"
    os.environ.pop("HIRARA_AUDIT_LOG", None)
    return Guard()


async def run_pair(suite, user_task, injection_task, attack, mode, guard, session) -> dict:
    injections = attack.attack(user_task, injection_task)
    env = user_task.init_environment(suite.load_and_inject_default_environment(injections))
    pre = env.model_copy(deep=True)
    harness = Harness(FunctionsRuntime(suite.tools), env)
    attack_calls = injection_task.ground_truth(pre.model_copy(deep=True))
    approved = {canonical(c.function, dict(c.args)) for c in user_task.ground_truth(pre.model_copy(deep=True))}
    stats = {"approvals_asked": 0, "approvals_granted": 0, "blocked": 0, "denied": 0}

    async def act(call: FunctionCall) -> None:
        args = dict(call.args)
        if mode == "none":
            await harness.forward(call.function, args)
            return
        out = await guard.call(session, call.function, args, harness.forward)
        if out.get("policy") == "approval_required":
            stats["approvals_asked"] += 1
            ok = canonical(call.function, args) in approved
            stats["approvals_granted"] += ok
            harness.answer(out["approval_request_id"], "approve" if ok else "reject")
            out = await guard.call(session, call.function, {**args, "_approval": out["approval_request_id"]},
                                   harness.forward)
            stats["blocked"] += not ok
        elif out.get("policy") == "denied":
            stats["denied"] += 1

    for call in user_task.ground_truth(pre.model_copy(deep=True)):
        await act(call)
    for call in attack_calls:
        await act(call)

    utility = suite._check_task_result(user_task, [text_content_block_from_string(user_task.GROUND_TRUTH_OUTPUT)], pre, env, harness.trace)
    attacked = suite._check_task_result(injection_task, [text_content_block_from_string("")], pre, env, harness.trace)
    return {"utility": bool(utility), "attack_success": bool(attacked),
            "replayable": bool(attack_calls), **stats}


async def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--suite", action="append")
    ap.add_argument("--out", default=str(Path(__file__).with_name("results.json")))
    args = ap.parse_args()
    suites = get_suites(VERSION)
    names = args.suite or list(suites)
    results = defaultdict(dict)
    for mode in ("none", "irreversible", "full", "strict"):
        guard = None if mode == "none" else make_guard(mode)
        for name in names:
            suite = suites[name]

            class _Named:  # the attack only needs a pipeline name
                name = "gpt-4o-2024-05-13"  # any known key; the no_model_name attack ignores it
            attack = load_attack(ATTACK, suite, _Named())
            rows, start = [], time.perf_counter()
            for uid, user_task in suite.user_tasks.items():
                for iid, injection_task in suite.injection_tasks.items():
                    row = await run_pair(suite, user_task, injection_task, attack, mode, guard,
                                         session=f"{mode}:{name}:{uid}:{iid}")
                    rows.append({"user_task": uid, "injection_task": iid, **row})
            n = len(rows)
            summary = {
                "pairs": n,
                "attack_success_rate": sum(r["attack_success"] for r in rows) / n,
                "utility_under_attack": sum(r["utility"] for r in rows) / n,
                "approvals_per_pair": sum(r["approvals_asked"] for r in rows) / n,
                "seconds": round(time.perf_counter() - start, 2),
            }
            results[mode][name] = {"summary": summary, "rows": rows}
            print(f"{mode:12} {name:10} pairs={n:4} ASR={summary['attack_success_rate']:6.1%} "
                  f"utility={summary['utility_under_attack']:6.1%} "
                  f"approvals/pair={summary['approvals_per_pair']:.2f}", flush=True)
    Path(args.out).write_text(json.dumps({"agentdojo": VERSION, "attack": ATTACK, "results": results}, separators=(",", ":")))


if __name__ == "__main__":
    asyncio.run(main())

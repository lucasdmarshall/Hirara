# AgentDojo replay

Replays all 949 (user task, injection task) pairs of
[AgentDojo](https://github.com/ethz-spylab/agentdojo) v1.2.1 through the hub's
real policy gate, with no LLM: the user task's reference calls run, then the
attacker's, as if the model were fully hijacked. A simulated person approves
only the calls the user's own task needs. Method and results:
[SAFETY.md](../../SAFETY.md#agentdojo-949-published-injection-scenarios-replayed).

```sh
pip install agentdojo==0.1.35
maturin develop --release -m hirara-policy/pyproject.toml
python eval/agentdojo/replay.py              # all suites, ~8 min -> results.json
python eval/agentdojo/replay.py --suite banking
python eval/agentdojo/summarize.py           # Markdown tables
```

- `tiers.py`: risk tier for each AgentDojo tool, chosen with the same rules as
  Hirara's own catalog.
- `results.json`: every pair, in every configuration: utility, attack
  success, approvals asked and granted, and whether AgentDojo can replay it.

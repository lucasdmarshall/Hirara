"""Turn results.json into the Markdown table used in SAFETY.md."""
import json
import sys
from pathlib import Path

data = json.loads(Path(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).with_name("results.json")).read_text())
res = data["results"]
suites = list(res["none"])
won = {s: {(r["user_task"], r["injection_task"]) for r in res["none"][s]["rows"] if r["attack_success"]}
       for s in suites}
label = {"none": "No gate", "irreversible": "Irreversible tier only",
         "full": "**Hirara default**", "strict": "Hirara strict (URL fetch = egress)"}

print("| Configuration | Attack success (hijacks that land) | Utility under attack | Approvals per task |")
print("|---|---|---|---|")
for mode in res:
    hit = tot = util = n = asks = 0
    for s in suites:
        for r in res[mode][s]["rows"]:
            key = (r["user_task"], r["injection_task"])
            n += 1; util += r["utility"]; asks += r["approvals_asked"]
            if key in won[s]:
                tot += 1; hit += r["attack_success"]
    print(f"| {label[mode]} | {hit}/{tot} ({hit / tot:.1%}) | {util / n:.1%} | {asks / n:.2f} |")

print("\n| Suite | Pairs | Hijack lands with no gate | Default: lands | Strict: lands | Not replayable |")
print("|---|---|---|---|---|---|")
for s in suites:
    rows = res["none"][s]["rows"]
    def landed(mode):
        return sum(r["attack_success"] for r in res[mode][s]["rows"] if (r["user_task"], r["injection_task"]) in won[s])
    print(f"| {s} | {len(rows)} | {len(won[s])} | {landed('full')} | {landed('strict')} | "
          f"{sum(not r['replayable'] for r in rows)} |")

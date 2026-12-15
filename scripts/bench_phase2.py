#!/usr/bin/env python3
"""End-to-end timings for phase 2/3 candidates, with and without the Rust path.

Rust times are the real tool function (envelope included). Python times call
the same function with the native hook forced off.
"""

from __future__ import annotations

import json
import sqlite3
import statistics
import tempfile
import time
from pathlib import Path

from hirarafs.config import FsConfig
from hirarafs.search import file_list, file_search
from hiraraops.config import OpsConfig
from hiraraops.logs import application_logs
from hirarautil.schema import schema_validate
import hirarafs.search as search
import hiraraops.logs as logs
import hirarautil.schema as schema

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "docs" / "benchmarks" / "phase2.json"


def median_ns(fn, repeats: int) -> int:
    for _ in range(2):
        fn()
    samples = []
    for _ in range(repeats):
        start = time.perf_counter_ns()
        fn()
        samples.append(time.perf_counter_ns() - start)
    return int(statistics.median(samples))


def off(module, name, fn, repeats):
    real = getattr(module, name)
    setattr(module, name, lambda *a, **k: None)
    try:
        return median_ns(fn, repeats)
    finally:
        setattr(module, name, real)


def main() -> None:
    import shutil
    tree = Path(tempfile.mkdtemp(prefix="hirara-bench-"))
    for i in range(400):
        d = tree / f"pkg{i // 20}"
        d.mkdir(exist_ok=True)
        (d / f"f{i}.py").write_text(f"def f{i}():\n    return {i}\n# TODO item {i}\n" * 20)
    cfg = FsConfig(roots=(str(tree),), allow_any_path=False)
    log = tree / "app.log"
    log.write_text("".join(f"INFO line {i} ok\nERROR boom {i}\n" for i in range(80_000)))
    ops = OpsConfig(allow_any_path=True)
    rows = [{"id": i, "name": f"n{i}", "tags": ["a"] if i % 2 == 0 else ["b", "c"]} for i in range(4000)]
    spec = {
        "type": "array",
        "items": {
            "type": "object",
            "required": ["id", "name", "tags"],
            "properties": {
                "id": {"type": "integer"},
                "name": {"type": "string", "minLength": 1},
                "tags": {"type": "array", "items": {"type": "string"}},
            },
            "additionalProperties": False,
        },
    }
    db = tree / "t.sqlite"
    conn = sqlite3.connect(db)
    conn.execute("create table t (id integer, name text)")
    conn.executemany("insert into t values (?, ?)", ((i, f"n{i}") for i in range(20_000)))
    conn.commit()
    conn.close()

    cases = []

    def add(name, py_ns, rust_ns):
        cases.append({
            "name": name,
            "python_ns": py_ns,
            "rust_ns": rust_ns,
            "rust_over_python": round(py_ns / rust_ns, 3),
        })

    add("file_search_400_files",
        off(search, "_native_run", lambda: file_search("TODO", config=cfg), 5),
        median_ns(lambda: file_search("TODO", config=cfg), 5))
    add("file_list_recursive",
        off(search, "_native_run", lambda: file_list(str(tree), recursive=True, config=cfg), 5),
        median_ns(lambda: file_list(str(tree), recursive=True, config=cfg), 5))
    add("schema_validate_4000",
        off(schema, "_native_valid", lambda: schema_validate(rows, spec), 5),
        median_ns(lambda: schema_validate(rows, spec), 5))
    add("application_logs_160k_lines",
        off(logs, "_native_log_scan", lambda: application_logs(path=str(log), lines=50, pattern="ERROR", config=ops), 5),
        median_ns(lambda: application_logs(path=str(log), lines=50, pattern="ERROR", config=ops), 5))

    # Candidates left on Python. Timed once so the plan can say why.
    from hirarafs.reader import file_read
    from hirarautil.timecalc import date_calc, time_now
    from hiraradb.query import database_query
    from hiraradb.config import DbConfig
    big = tree / "big.txt"
    big.write_text("x" * 1_000_000)
    cases.append({"name": "file_read_1mb_python", "python_ns": median_ns(lambda: file_read(str(big), config=cfg), 5), "rust_ns": None, "rust_over_python": None})
    cases.append({"name": "time_now_python", "python_ns": median_ns(lambda: time_now(["UTC", "Asia/Yangon"]), 20), "rust_ns": None, "rust_over_python": None})
    cases.append({"name": "date_calc_python", "python_ns": median_ns(lambda: date_calc("add", date_value="2026-10-31T09:00", timezone_name="America/New_York", days=1), 20), "rust_ns": None, "rust_over_python": None})
    cases.append({"name": "sqlite_20k_python", "python_ns": median_ns(lambda: database_query("select id, name from t", path=str(db), config=DbConfig(allow_any_path=True, readonly=True)), 5), "rust_ns": None, "rust_over_python": None})

    import shutil
    shutil.rmtree(tree)
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps({"note": "Median, envelope included. rust_over_python above 1 is a Rust win.", "cases": cases}, indent=2) + "\n")
    for case in cases:
        rust = case["rust_ns"]
        print(f"{case['name']:32} py {case['python_ns']/1e6:8.2f} ms  rust {None if rust is None else round(rust/1e6, 2)}  x{case['rust_over_python']}")


if __name__ == "__main__":
    main()

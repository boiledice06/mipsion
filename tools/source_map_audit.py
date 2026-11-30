"""Independent Batch 80/current snapshots and Release timings. Standard library only."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("baseline_driver", type=Path)
    parser.add_argument("current_driver", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[1]
    args.output.mkdir(parents=True, exist_ok=True)
    corpus = args.output / "fixtures"
    corpus.mkdir(exist_ok=True)
    cases = []
    gnu = (root / "tests/fixtures/gnu-mips32r2.tsv").read_text(encoding="utf-8")
    all_forms = []
    for i, row in enumerate(gnu.splitlines()):
        if row.startswith("#"):
            continue
        _, statement = row.split("\t")
        all_forms.append(statement)
        cases.append((f"gnu-{i}", statement + "\ntarget:\n", 0))
    cases.append(("gnu-all", ".text\n" + "\n".join(all_forms) + "\ntarget:", 0))
    for name, source in [
        ("pseudos", "top: nop\nmove $t0,$t1\nb end\nbal top\nli $t0,-1\nla $t1,end\nend:nop"),
        ("unicode", '\ufeff\talpha: beta: Li $t0,1 # 😀\r\n.data\r\n.asciiz "é😀#;"\r\n.text\r\nnop'),
        ("mixed", '.data\na:.word x\n.text\n.word 0\nx:nop\n.data\n.align 2\n.byte 3\n.text\nli $t1, 1'),
        ("empty", ""),
        ("labels", "a: b:"),
        ("error", "nop\nj missing"),
        ("error-directive", "nop\n.word missing"),
        ("error-first", "bad $32\n.data\nnop"),
        ("error-overflow", ".space 0x10000001"),
    ]:
        for base in [0, 0x400000, 0xfffffffc, 1]:
            cases.append((f"{name}-{base}", source, base))
    results = []
    for name, source, base in cases:
        file = corpus / (name + ".s")
        file.write_bytes(source.encode("utf-8"))
        commands = [
            [str(args.baseline_driver), "snapshot", str(file), str(base)],
            [str(args.current_driver), "snapshot", str(file), str(base)],
            [str(args.current_driver), "snapshot", str(file), str(base), "metadata"],
        ]
        snapshots = [subprocess.check_output(cmd) for cmd in commands]
        for i, body in enumerate(snapshots):
            (corpus / f"{name}.{i}.txt").write_bytes(body)
        assert snapshots[0] == snapshots[1] == snapshots[2], name
        results.append({"fixture": name, "base": base, "source_bytes": len(source.encode()),
                        "snapshot_sha256": hashlib.sha256(snapshots[0]).hexdigest()})
    (args.output / "differential.json").write_text(json.dumps({
        "baseline": "16059d973ad069794e971938edf4785b59c42981",
        "cases": len(results), "passed": len(results), "results": results}, indent=2))
    for name, driver in [("baseline", args.baseline_driver), ("current", args.current_driver)]:
        (args.output / f"benchmark-{name}.csv").write_bytes(subprocess.check_output([str(driver)]))
    print(json.dumps({"differential_cases": len(results), "passed": len(results)}))

if __name__ == "__main__":
    main()

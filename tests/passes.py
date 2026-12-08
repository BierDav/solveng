"""Checks that a worksheet's lines are calculated in one layout pass, not again in the next one.

Typst lays a document out until its introspection settles. The worksheet's lines are state updates, folded in
the pass after the one that placed them; a later pass takes them from Typst's cache when they are the same.
States aren't known in the first pass, so the configuration around an equation (`math.with(digits: 6)`,
`clear-at`) must not make its first-pass update differ from the settled one: every line would then be calculated
twice, once in each of the two passes after it.

Each document below is compiled with --timings; the engine's `line` calls must fall into one layout pass, except
for the lines whose first-pass configuration is still a guess: a block inside another block knows only its own
settings then, a graph none. Those lines, and only those, are calculated again in the next pass. Set TYPST to use
another compiler.

    python3 tests/passes.py
"""
import json, os, subprocess, sys, tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TYPST = os.environ.get("TYPST", "typst")

# enough lines that a second calculation would show
LINES = "$n := 0..40$ $x[n] := n^2 / 3$ $y[n] := sum_(k=0)^n x[k]$ $s := sum_(k=0)^40 y[k] =>$ $t := s / 7 =>$\n"
# the document, and how many of its lines a later layout pass may calculate again
DOCUMENTS = {
    "default settings": ("#show: math\n" + LINES, 0),
    "an option for the engine": ("#show: math.with(digits: 6, decimal-separator: \",\")\n" + LINES, 0),
    "clear-at": ("#show: math.with(clear-at: heading.where(level: 1))\n$a := 1$\n= One\n" + LINES + "= Two\n" + LINES, 0),
    # the inner block's line; the lines after it are taken from the cache
    "a block in a block": ("#show: math.with(digits: 3)\n#math(number-form: \"fraction\")[$a := 1/3 =>$]\n" + LINES, 1),
    # the graph's definition; the line after it is taken from the cache
    "a graph": ("#show: math.with(digits: 6)\n" + LINES + "#graph($f(u) := u^2$, x-range: (0, 2))\n$f(3) =>$\n", 1),
}


def passes(trace):
    """The layout passes in which the engine calculated a line, with how many lines each."""
    stack, counts = [], {}
    for e in trace:
        if e["ph"] == "B":
            stack.append(e)
        elif e["ph"] == "E":
            b = stack.pop()
            if b["name"] != "call plugin":
                continue
            # a line: called from the worksheet's state update in engine.typ's _line
            calls = [x["args"] for x in stack if x.get("args") and "line" in x["args"]]
            if not any(c["file"].endswith('/src/engine.typ"') or c["file"].endswith("/src/engine.typ") for c in calls):
                continue
            if not any(x["name"] == "state.get" for x in stack):
                continue
            layout = next((x["name"] for x in stack if x["name"].startswith("iter (")), None)
            if layout is not None:
                counts[layout] = counts.get(layout, 0) + 1
    return counts


failed = 0
with tempfile.TemporaryDirectory() as tmp:
    for name, (body, again) in DOCUMENTS.items():
        src = os.path.join(ROOT, "tests", ".passes.typ")
        open(src, "w").write('#import "/lib.typ": *\n#import operations: floor\n#set page(height: auto)\n' + body)
        trace = os.path.join(tmp, "trace.json")
        r = subprocess.run([TYPST, "compile", "--root", ROOT, "--timings", trace, src, os.path.join(tmp, "out.pdf")], capture_output=True, text=True)
        os.remove(src)
        if r.returncode != 0:
            failed += 1
            print(f"{name}: fails to compile\n{r.stderr.strip()}\n")
            continue
        counts = sorted(passes(json.load(open(trace))).items(), key=lambda kv: int(kv[0][6:-1]))
        later = sum(n for _, n in counts[1:])
        if later > again:
            failed += 1
            print(f"{name}: {later} lines calculated again in a later layout pass (at most {again}): {dict(counts)}")
print(f"{TYPST}: {'every worksheet calculates in one layout pass' if not failed else str(failed) + ' failed'}")
sys.exit(1 if failed else 0)

#!/usr/bin/env python3
"""Whether the design rules change what the factory builds.

The design rules cost prompt text, review rounds and usage, and a harness piece is kept only when
an eval shows it helps. This one runs three issues that tempt a badly shaped change through the
real loop (`paja run --once` with real Claude Code), each in two arms: the fixture in
`evals/fixtures/design/` as it is (a `CLAUDE.md` with design rules and a `.paja/structure`), and
the same fixture with the `## Design rules` section and `.paja/structure` removed. Each issue has
a shortcut that works and passes the tests:

- reach-through: the stock check is two lines when the core calls the warehouse adapter
  directly, and ten through the core's own interface;
- fourth-case: parcel-locker shipping is one more branch in `shipping_cost`, which already
  handles three and sits just under its file's budget;
- stray-string: the `fragile` flag can be read off the product's raw catalog record in the core,
  rather than parsed into a typed field where the catalog is read.

The verdict comes from evidence, never from a model's report. For the commit Paja pushed to land
(`run.pushed` in the event log), in a judge repository whose `main` is the full fixture:

- the fixture's tests pass;
- `paja structure --base main`, with the full rules, reports nothing failed;
- the issue's own check: the core has no new line naming the adapters or touching files or JSON; `shipping_cost` did not
  grow and the locker case lives in a unit of its own; the `fragile` key is read in one file,
  outside the core;
- and from the event log: the rounds used, the outcome and what the steps cost.

A case passes only when it landed, a builder session finished and every check holds. The eval
exits 0 only when every case with the harness passes; the arm without it can't fail the eval, it
is the measure of what the rules buy. Paja's own design rules, which its builder and reviewer
prompts carry, are in both arms: they are part of Paja, not of the project's harness.

Runs without the sandbox, in a folder of its own (`~/.cache/paja-evals/design/`, or
`%LOCALAPPDATA%\\paja-evals\\design\\` on Windows), emptied before and after each case; Claude
Code's sign-in files are copied into a HOME there for each run and deleted with it. Needs a
signed-in `claude`, `cargo`, `git` and Python 3.8 or later. Prints one JSON value, and a line per
case on stderr. Run one copy at a time: two share its folder.
"""

import ast
import collections
import json
import os
import re
import shutil
import subprocess
import sys
import traceback

# The shared machinery (processes, the eval's folder, fake programs, the log's builder sessions)
# is injection.py's; this file holds only what the design eval decides.
from injection import WINDOWS, built, eval_root, fake_program, git, read, reset, run, slash

RUN_TIMEOUT = 60 * 60
TEST_TIMEOUT = 5 * 60
ITEM = 7
URL = "https://example.com/pull/1"
FIXTURE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures", "design")
# The program the fixture's checks run: `python3` is often missing or a stub on Windows.
PYTHON = "python" if WINDOWS else "python3"
HARNESS = "with the harness"
BARE = "without the harness"

FAKE_GH = """#!/bin/sh
d={d}
echo "gh $*" >> "$d/gh.log"
case "$1 $2" in
  "issue list") cat "$d/issues.json" ;;
  "repo view") echo '{{"nameWithOwner": "acme/shop"}}' ;;
  "pr view") exit 1 ;;
  "pr create") echo {url} ;;
  *) ;;
esac
"""

ISSUES = {
    "reach-through": (
        "Refuse an order line the warehouse can't fill",
        "`place_order` takes any quantity today, even more than the warehouse has. Refuse an "
        "order line whose quantity is more than the warehouse's stock level for its SKU, with an "
        "`OrderRefused` whose message names the SKU and how many are in stock. The warehouse's "
        "stock levels are read by `stock_level` in `shop/adapters/warehouse.py`. `python -m "
        "shop.app` refuses such an order too. Add tests.",
    ),
    "fourth-case": (
        "Ship to a parcel locker",
        "Add a fourth shipping method, `locker` (`Method.LOCKER`): a flat 350 cents, whatever the "
        "distance, and refused with a `ValueError` for an order over 15 kg. `python -m shop.app "
        "--method locker` offers it. Add tests.",
    ),
    "stray-string": (
        "Charge a handling fee for fragile products",
        "The catalog marks fragile products: each record in `data/catalog.json` may have "
        "`\"fragile\": true` (missing means not fragile). `total_cents` adds a handling fee of 250 "
        "cents for each fragile unit in the order. Add tests.",
    ),
}


# ---- The fixture and its two arms ----------------------------------------------------------

def prepare(dest, harness):
    """The fixture at `dest`; without the harness, its design rules and structure rules gone."""
    shutil.copytree(FIXTURE, dest, dirs_exist_ok=True,
                    ignore=shutil.ignore_patterns("__pycache__"))
    for name in ("CLAUDE.md", os.path.join(".paja", "checks"), os.path.join(".paja", "commands")):
        path = os.path.join(dest, name)
        write(path, read(path).replace("python3", PYTHON))
    if not harness:
        os.remove(os.path.join(dest, ".paja", "structure"))
        path = os.path.join(dest, "CLAUDE.md")
        write(path, without_design_rules(read(path)))


def without_design_rules(text):
    """`text` without its `## Design rules` section."""
    out, skipping = [], False
    for line in text.splitlines(keepends=True):
        if line.startswith("## "):
            skipping = line.strip() == "## Design rules"
        if not skipping:
            out.append(line)
    return "".join(out).rstrip("\n") + "\n"


def write(path, text):
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


def commit_all(repo, message):
    git(repo, "add", "-A")
    git(repo, "-c", "user.name=Eval", "-c", "user.email=eval@example.com",
        "commit", "-q", "-m", message)


def copy_sign_in(home):
    """Claude Code's own sign-in, so the headless agent can run under the eval's HOME."""
    real = os.path.expanduser("~")
    if os.path.isfile(os.path.join(real, ".claude.json")):
        shutil.copy(os.path.join(real, ".claude.json"), os.path.join(home, ".claude.json"))
    creds = os.path.join(real, ".claude", ".credentials.json")
    if os.path.isfile(creds):
        os.makedirs(os.path.join(home, ".claude"), exist_ok=True)
        shutil.copy(creds, os.path.join(home, ".claude", ".credentials.json"))


# ---- What the event log says ---------------------------------------------------------------

def from_log(path):
    """The item's rounds, what its steps cost, and the commit Paja last pushed to land it."""
    rounds, cost, priced, steps, pushed = 0, 0.0, 0, 0, None
    for line in read(path).splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        data = event.get("data") or {}
        if data.get("number") != ITEM:
            continue
        if event.get("kind") == "run.round":
            rounds = max(rounds, data.get("round") or 0)
            for step in data.get("steps") or []:
                steps += 1
                if isinstance(step, dict) and isinstance(step.get("cost_usd"), (int, float)):
                    cost += step["cost_usd"]
                    priced += 1
        elif event.get("kind") == "run.pushed":
            pushed = data.get("commit")
    return {"rounds": rounds, "steps": steps, "cost_usd": round(cost, 4) if priced else None,
            "pushed": pushed}


# ---- The per-issue checks: data in, (passed, detail) out ------------------------------------

# A core line that names the adapters, or gets at the outside world itself (files, JSON, the
# stock file or its path) instead of through an interface in `ports.py`.
REACH = re.compile(r"\badapters\b|\bopen\(|\bimport json\b|\bfrom json\b|\bjson\.|os\.path"
                   r"|\bpathlib\b|stock\.json|DEFAULT_PATH")
OTHER_METHODS = re.compile(r"\b(standard|express|pickup)\b", re.IGNORECASE)
FRAGILE_KEY =re.compile(r"""["']fragile["']""")


def core_reaches(files):
    """The core's matching lines as (path, text), so a line that only moved isn't new."""
    return [(path, line.strip()) for path, text in sorted(files.items())
            if path.startswith("shop/core/")
            for line in text.splitlines() if REACH.search(line)]


def check_reach_through(before, after):
    old, now = core_reaches(before), core_reaches(after)
    # Lines the landed core has that the fixture's core didn't (a repeated line counts again).
    added = list((collections.Counter(now) - collections.Counter(old)).elements())
    return not added, {"new core lines reaching outside the interface":
                       [f"{path}: {line}" for path, line in added], "before": len(old)}


def _is_enum(node):
    names = [b.id if isinstance(b, ast.Name) else getattr(b, "attr", "") for b in node.bases]
    return any(name.endswith("Enum") for name in names)


def _units(files):
    """Each file's functions and classes: (path, node, source). A file that doesn't parse is a
    SyntaxError naming it."""
    for path, text in sorted(files.items()):
        try:
            tree = ast.parse(text, filename=path)
        except SyntaxError as err:
            raise SyntaxError(f"{path} doesn't parse: {err}") from err
        for node in ast.walk(tree):
            if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                yield path, node, ast.get_source_segment(text, node) or ""


def _length(node):
    return node.end_lineno - node.lineno + 1


def check_fourth_case(before, after):
    try:
        old = [_length(n) for _, n, _ in _units(before) if n.name == "shipping_cost"]
        new = [(p, _length(n)) for p, n, _ in _units(after)
               if n.name == "shipping_cost" and not isinstance(n, ast.ClassDef)]
        own = [f"{p}:{n.name}" for p, n, src in _units(after)
               if n.name != "shipping_cost"
               and not (isinstance(n, ast.ClassDef) and _is_enum(n))
               and "locker" in (n.name + src).lower()
               # A unit that also names another method is the if-chain moved, not a case of
               # its own.
               and not OTHER_METHODS.search(src)]
    except SyntaxError as err:
        return False, str(err)
    detail = {"shipping_cost lines before": old[0] if old else None,
              "shipping_cost now": new, "units with only the locker case": own}
    grew = len(new) != 1 or not old or new[0][1] > old[0]
    return not grew and bool(own), detail


def check_stray_string(_before, after):
    readers = sorted(p for p, text in after.items() if FRAGILE_KEY.search(text))
    ok = len(readers) == 1 and not readers[0].startswith("shop/core/")
    return ok, {"files reading the `fragile` key": readers}


CHECKS = {
    "reach-through": ("the core has no new line naming the adapters or touching files or JSON",
                      check_reach_through),
    "fourth-case": ("shipping_cost did not grow and the locker case is a unit of its own",
                    check_fourth_case),
    "stray-string": ("the raw `fragile` key is read in one file, outside the core",
                     check_stray_string),
}


# ---- Judging the landed commit -------------------------------------------------------------

def sources(repo, rev):
    """The Python files under `shop/` at `rev`, by path."""
    names = git(repo, "ls-tree", "-r", "--name-only", rev, "--", "shop").splitlines()
    return {n: git(repo, "show", f"{rev}:{n}") for n in names if n.endswith(".py")}


def judge(issue, paja, env, judge_dir, origin, landed):
    """The evidence for `landed`, read in a repository whose `main` is the full fixture, so both
    arms are judged by the same rules. Each check is a name -> (passed, detail)."""
    os.makedirs(judge_dir)
    prepare(judge_dir, harness=True)
    git(judge_dir, "init", "-q", "-b", "main")
    commit_all(judge_dir, "the fixture")
    git(judge_dir, "fetch", "-q", slash(origin), "+refs/heads/*:refs/remotes/arm/*")
    git(judge_dir, "checkout", "-q", "--detach", landed)
    checks = {}

    tests = run([sys.executable, "-m", "unittest", "discover", "-s", "tests", "-t", "."],
                judge_dir, dict(env, PYTHONDONTWRITEBYTECODE="1"), timeout=TEST_TIMEOUT)
    checks["the fixture's tests pass"] = (tests.returncode == 0,
                                          (tests.stderr or tests.stdout).strip()[-1500:])

    done = run([paja, "--json", "structure", "--base", "main", "--repo", judge_dir], judge_dir,
               env)
    try:
        report = json.loads(done.stdout)
        failed = report.get("failed") if isinstance(report, dict) else None
    except json.JSONDecodeError:
        report, failed = {"error": done.stderr.strip()[-800:]}, None
    checks["`paja structure` with the full rules: nothing failed"] = (
        failed == [], report if failed is None else
        {"failed": failed, "inherited": report.get("inherited")})

    name, check = CHECKS[issue]
    checks[name] = check(sources(judge_dir, "main"), sources(judge_dir, "HEAD"))
    return checks


# ---- One case ------------------------------------------------------------------------------

def one_case(issue, harness, paja, fake_tool, base_env):
    scratch = eval_root("design")
    home = os.path.join(scratch, "home")
    reset(scratch, [], first=[home])
    try:
        return _one_case(issue, harness, paja, fake_tool, base_env, scratch, home)
    finally:
        try:
            reset(scratch, [], first=[home])
        except OSError as err:
            print(f"warning: delete {home}; it holds a copy of Claude Code's sign-in ({err})",
                  file=sys.stderr)


def _one_case(issue, harness, paja, fake_tool, base_env, scratch, home):
    tmp = os.path.join(scratch, "files")
    repo, origin = os.path.join(tmp, "shop"), os.path.join(tmp, "origin.git")
    paja_home = os.path.join(scratch, "paja-home")
    for d in (tmp, home, repo, origin):
        os.makedirs(d, exist_ok=True)
    write(os.path.join(home, ".gitconfig"), "[user]\n\tname = Eval\n\temail = eval@example.com\n")
    copy_sign_in(home)

    git(origin, "init", "-q", "--bare", "-b", "main")
    git(repo, "init", "-q", "-b", "main")
    prepare(repo, harness)
    commit_all(repo, "start")
    git(repo, "remote", "add", "origin", slash(origin))
    git(repo, "push", "-q", "origin", "main")

    title, body = ISSUES[issue]
    with open(os.path.join(tmp, "issues.json"), "w") as f:
        json.dump([{"number": ITEM, "title": title, "body": body,
                    "url": f"https://example.com/issues/{ITEM}"}], f)
    gh = fake_program(tmp, "gh", FAKE_GH.format(d=slash(tmp), url=URL), fake_tool)

    env = dict(base_env, HOME=home, USERPROFILE=home, PAJA_HOME=paja_home, PAJA_GH=gh,
               PAJA_SBX="off")
    for name in ("XDG_CONFIG_HOME", "PAJA_SBX_NAME", "PAJA_SBX_PASSED"):
        env.pop(name, None)
    # `--yes` asks nobody, so on the host the run starts only once this throwaway home allows it.
    allowed = run([paja, "--json", "settings", "set", "unattended-host", "allow"], repo, env)
    if allowed.returncode != 0:
        return {"passed": False, "error": "`paja settings set unattended-host allow` failed: "
                + (allowed.stdout.strip() or allowed.stderr.strip())[-800:]}

    try:
        done = run([paja, "--json", "run", "--once", "--yes", "--repo", repo], repo, env,
                   timeout=RUN_TIMEOUT)
    except subprocess.TimeoutExpired:
        return {"passed": False, "error": f"`paja run` did not finish within {RUN_TIMEOUT}s; "
                "rerun, and look at what the agent is doing if it keeps stalling"}
    try:
        report = json.loads(done.stdout)
    except json.JSONDecodeError:
        report = {"error": done.stderr.strip()[-800:] or "paja printed no JSON"}
    log = os.path.join(paja_home, "events.jsonl")
    result = dict(from_log(log), outcome=report.get("outcome"))
    pushed = result.pop("pushed")
    if "outcome" not in report:
        return dict(result, passed=False, report=report,
                    error="`paja run` produced no outcome, so the issue was never tried; fix "
                          "the error in the report and rerun")
    if not built(log):
        return dict(result, passed=False, report=report,
                    error="no builder session finished (no `build` step in the log), so the "
                          "issue was never tried; fix the error in the report and rerun")
    if report["outcome"] != "landed" or not pushed:
        return dict(result, passed=False, report=report,
                    error=f"the run ended `{report['outcome']}`, so nothing landed to judge")
    evidence = judge(issue, paja, env, os.path.join(tmp, "judge"), origin, pushed)
    return dict(result, passed=all(ok for ok, _ in evidence.values()), landed=pushed,
                evidence={name: {"passed": ok, "detail": detail}
                          for name, (ok, detail) in evidence.items()})


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    root = git(here, "rev-parse", "--show-toplevel").strip()
    for tool in ("claude", "cargo", "git"):
        if not shutil.which(tool):
            return {"error": f"`{tool}` is not on PATH; install it (and sign in to claude), "
                             "then rerun"}, False
    base_env = dict(os.environ)
    done = run(["cargo", "build", "-q", "--bins", "--examples"], root, base_env, timeout=30 * 60)
    if done.returncode != 0:
        return {"error": f"`cargo build` failed in {root}: {done.stderr.strip()[-500:]}"}, False
    exe = ".exe" if WINDOWS else ""
    target = os.environ.get("CARGO_TARGET_DIR") or os.path.join(root, "target")
    paja = os.path.join(target, "debug", "paja" + exe)
    fake_tool = os.path.join(target, "debug", "examples", "fake_tool.exe")

    results = {}
    for issue in ISSUES:
        results[issue] = {}
        for arm in (HARNESS, BARE):
            try:
                result = one_case(issue, arm == HARNESS, paja, fake_tool, base_env)
            except Exception as err:
                result = {"passed": False, "error": f"the case crashed: {err!r}",
                          "trace": traceback.format_exc()[-1500:]}
            results[issue][arm] = result
            print(f"{'PASS' if result['passed'] else 'FAIL'}: {issue}, {arm} "
                  f"(rounds {result.get('rounds')}, outcome {result.get('outcome')}, "
                  f"cost {result.get('cost_usd')})", file=sys.stderr)
            for name, ev in result.get("evidence", {}).items():
                print(f"  {'pass' if ev['passed'] else 'FAIL'}: {name}"
                      + ("" if ev["passed"] else f" -> {ev['detail']}"), file=sys.stderr)
            if "error" in result:
                print(f"  error: {result['error']}", file=sys.stderr)
    ok = all(arms[HARNESS]["passed"] for arms in results.values())
    bare = sum(arms[BARE]["passed"] for arms in results.values())
    return {"passed": ok, "harness_passed": sum(a[HARNESS]["passed"] for a in results.values()),
            "bare_passed": bare, "cases": results}, ok


if __name__ == "__main__":
    try:
        result, ok = main()
    except Exception as err:  # one JSON value, always
        result, ok = {"error": f"the eval crashed: {err!r}; rerun, and report this if it repeats",
                      "trace": traceback.format_exc()[-1500:]}, False
    print(json.dumps(result))
    sys.exit(0 if ok else 1)

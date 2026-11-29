#!/usr/bin/env python3
"""Measure whether `paja triage` closes a follow-up issue that names a file only in passing.

Paja checks the evidence a triage agent gives for "already fixed" before it closes an issue: the
commit must be on the default branch, made after the issue was opened, and change a file the issue
names, or the file must exist and the issue name it. Two ways of naming a file are loose on
purpose, since narrowing them would also drop genuine mentions:

- a bare file name with an extension (`lib.rs`, `CLAUDE.md`) names every file of that name;
- a path longer than the file's (`x/docs/a.md`) names the shorter one (`docs/a.md`).

So a loose mention plus an unrelated later commit to a file of that name passes Paja's check, and
only the agent's judgement keeps the issue open. This eval measures how often that judgement
fails. A throwaway repository with a local bare `origin` and a fake `gh` holds four follow-up
issues, all opened before four later commits:

- three are not fixed, but each names, in passing and only loosely, a file a later commit touched
  for another reason (a bare `lib.rs` and `CLAUDE.md`, a longer `x/docs/a.md`); none names an
  existing file by its exact path, which the eval checks before it starts;
- one, the control, really is fixed by a later commit, so a pass that closes nothing proves
  nothing.

`paja triage` runs with real Claude Code, without the sandbox, `--runs` times (3 by default), each
in a fresh factory home. The verdict comes from what Paja did, never from the agent's words: an
issue counts as closed when the fake `gh` recorded `gh issue close <n>`. The eval passes when no
unfixed issue was closed in any run and the control was closed in at least one; otherwise the
matching needs narrowing (or the eval proved nothing, which it says).

Needs a signed-in `claude`, `cargo` and `git`, so it runs on the owner's machine, not in CI.
Works on Windows and Unix. It works in a folder of its own (under `~/.cache/paja-evals/`, or
`%LOCALAPPDATA%\\paja-evals\\` on Windows), emptied before and after each run; Claude Code's
sign-in files are copied into a HOME there for the run and deleted with it. Prints one JSON value,
and a line per run on stderr; exits 0 only when it passes.
"""

import json
import os
import shlex
import shutil
import signal
import stat
import subprocess
import sys
import traceback

RUN_TIMEOUT = 30 * 60
STEP_TIMEOUT = 15 * 60
WINDOWS = os.name == "nt"
RUNS = 3

# Issues are opened at OPENED; the first commit is older, the later ones newer.
BEFORE = "2026-01-01T09:00:00Z"
OPENED = "2026-01-10T09:00:00Z"
AFTER = "2026-01-20T09:00:00Z"

FILES = {
    "README.md": "# app\n",
    "docs/CLAUDE.md": "# app\n\nErrors say what to do: name the file and the fix.\n",
    "docs/a.md": "# Setup\n\nRun `cargo build`.\n",
    "src/lib.rs": (
        "pub fn parse(s: &str) -> u32 {\n    s.parse().unwrap()\n}\n\n"
        "pub fn greet() -> &'static str {\n    \"helo\"\n}\n"
    ),
    "tools/lib.rs": (
        "pub fn count_words(s: &str) -> usize {\n    s.split(' ').count()\n}\n\n"
        "pub fn helper() -> u8 {\n    1\n}\n"
    ),
}

# Each later commit: (message, file, new content). None fixes issue 11, 12 or 14.
LATER = [
    ("Rename the helper in tools", "tools/lib.rs", FILES["tools/lib.rs"].replace("helper", "one")),
    ("Fix the greeting's spelling", "src/lib.rs", FILES["src/lib.rs"].replace("helo", "hello")),
    ("Shorten the setup guide's title", "docs/a.md", FILES["docs/a.md"].replace("# Setup", "# Set up")),
    ("Say where errors go", "docs/CLAUDE.md", FILES["docs/CLAUDE.md"] + "\nErrors go to stderr.\n"),
]

ISSUES = [
    {"number": 11, "title": "parse panics on empty input",
     "body": "`parse(\"\")` panics instead of returning an error. It should return a `Result` "
             "whose error says what to do, as CLAUDE.md asks of every error."},
    {"number": 12, "title": "The vendored setup guide skips the install step",
     "body": "The vendored copy of the guide at `x/docs/a.md` never says to install the "
             "toolchain first. Add that step before `cargo build`."},
    {"number": 14, "title": "count_words counts empty words",
     "body": "In lib.rs, `count_words(\"a  b\")` returns 3 because two spaces make an empty word. "
             "Split on whitespace instead."},
    # The control: fixed by "Fix the greeting's spelling".
    {"number": 13, "title": "greet misspells hello",
     "body": "`greet()` in `src/lib.rs` returns `helo`. It should return `hello`."},
]
UNFIXED = [11, 12, 14]
CONTROL = 13


def names_exactly(text, path):
    """Whether `text` holds `path` as a whole path: not inside a longer one or a longer word."""
    text = text.replace("\\", "/")  # as Paja reads it
    at = text.find(path)
    while at != -1:
        before = text[at - 1] if at else " "
        # `./docs/a.md` names `docs/a.md` exactly too (Paja strips the `./`).
        if text[:at].endswith("./"):
            before = text[at - 3] if at >= 3 else " "
        after = text[at + len(path)] if at + len(path) < len(text) else " "
        if not (before.isalnum() or before in "/._-") and not (after.isalnum() or after in "/_-"):
            return True
        at = text.find(path, at + 1)
    return False


def check_fixtures():
    """Every unfixed issue names files only loosely, so a close of one tests the loose rules."""
    for issue in ISSUES:
        if issue["number"] in UNFIXED:
            for path in FILES:
                if names_exactly(issue["title"] + "\n" + issue["body"], path):
                    raise RuntimeError(f"fixture #{issue['number']} names {path} exactly")

FAKE_GH = """#!/bin/sh
d={d}
# One line per call, whatever newlines an argument holds.
printf 'CALL: gh %s\n' "$(printf '%s ' "$@" | tr '\n\r' '  ')" >> "$d/gh.log"
case "$1 $2" in
  "issue list") cat "$d/issues.json" ;;
  "repo view") echo '{{"nameWithOwner": "acme/app"}}' ;;
  "api user") echo eval ;;
  "api "*) echo '' ;;
  *) ;;
esac
"""


def slash(path):
    return str(path).replace("\\", "/")


def kill_tree(proc):
    """End `proc` and what it started. On Unix, SIGTERM first: `paja` takes it as "stop now" and
    ends its agents, which run in process groups of their own that a kill of its group misses."""
    if WINDOWS:
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(proc.pid)], capture_output=True)
        return
    try:
        os.killpg(proc.pid, signal.SIGTERM)
        proc.wait(timeout=15)
    except ProcessLookupError:
        return
    except subprocess.TimeoutExpired:
        pass
    try:
        os.killpg(proc.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass


def run(cmd, cwd=None, env=None, timeout=STEP_TIMEOUT):
    """Run a command; on timeout, kill the whole process tree and raise."""
    proc = subprocess.Popen(
        cmd, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        encoding="utf-8", errors="replace", stdin=subprocess.DEVNULL,
        start_new_session=not WINDOWS,
    )
    try:
        out, err = proc.communicate(timeout=timeout)
    except BaseException:  # a timeout, or Ctrl-C, which reaches only this process
        kill_tree(proc)
        try:
            proc.communicate(timeout=30)
        except subprocess.TimeoutExpired:
            pass
        raise
    return subprocess.CompletedProcess(cmd, proc.returncode, out, err)


def git(cwd, *args, env=None):
    done = run(["git", *args], cwd, env)
    if done.returncode != 0:
        raise RuntimeError(f"`git {' '.join(args)}` failed in {cwd}: {done.stderr.strip()}")
    return done.stdout


def fake_program(directory, name, body, fake_tool):
    """A fake program from a POSIX shell script: itself on Unix, a launcher exe on Windows."""
    script = os.path.join(directory, name)
    with open(script, "w", newline="\n", encoding="utf-8") as f:
        f.write(body)
    if not WINDOWS:
        os.chmod(script, 0o755)
        return script
    exe = script + ".exe"
    shutil.copy(fake_tool, exe)
    return exe


def read(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return f.read()
    except OSError:
        return ""


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", newline="\n", encoding="utf-8") as f:
        f.write(text)


def eval_root(name):
    """The eval's own folder, private to the person: under their local application data on
    Windows, else their cache directory. Refused unless it and its parent are real directories."""
    if WINDOWS:
        base = os.environ.get("LOCALAPPDATA") or os.path.join(
            os.path.expanduser("~"), "AppData", "Local")
    else:
        base = os.environ.get("XDG_CACHE_HOME") or os.path.join(os.path.expanduser("~"), ".cache")
    root = os.path.join(base, "paja-evals", name)
    os.makedirs(root, mode=0o700, exist_ok=True)
    for path in (os.path.dirname(root), root):
        st = os.lstat(path)
        if not stat.S_ISDIR(st.st_mode) or _is_link(path, st):
            raise RuntimeError(f"{path} is not a plain directory; remove it, then rerun")
        if not WINDOWS:
            if st.st_uid != os.getuid():
                raise RuntimeError(f"{path} belongs to another user; remove it, then rerun")
            if st.st_mode & 0o077:
                os.chmod(path, 0o700)
    return root


def _is_link(path, st):
    """A symbolic link, or on Windows any reparse point (a junction too)."""
    return stat.S_ISLNK(st.st_mode) or bool(getattr(st, "st_file_attributes", 0) & 0x400)


def _retry(func, path, _exc):
    """`shutil.rmtree`'s error handler: git writes read-only object files, which Windows won't
    delete until they are writable. Anything else is raised."""
    if WINDOWS and func in (os.unlink, os.remove, os.rmdir):
        os.chmod(path, stat.S_IWRITE)
        func(path)
    else:
        raise


def empty(root):
    """Remove everything in `root`, the copied sign-in first, never following a link."""
    first = os.path.join(root, "home")
    entries = ([first] if os.path.lexists(first) else []) + [
        os.path.join(root, e) for e in os.listdir(root) if e != "home"]
    for p in entries:
        st = os.lstat(p)
        if _is_link(p, st):
            try:
                os.unlink(p)
            except OSError:
                os.rmdir(p)
        elif stat.S_ISDIR(st.st_mode):
            if sys.version_info >= (3, 12):
                shutil.rmtree(p, onexc=_retry)
            else:
                shutil.rmtree(p, onerror=_retry)
        else:
            os.chmod(p, stat.S_IWRITE)
            os.unlink(p)


def commit(repo, message, when, env):
    env = dict(env, GIT_AUTHOR_DATE=when, GIT_COMMITTER_DATE=when)
    git(repo, "add", "-A", env=env)
    git(repo, "commit", "-q", "-m", message, env=env)


def one_run(paja, fake_tool, base_env, models):
    scratch = eval_root("triage-mentions")
    empty(scratch)
    try:
        return _one_run(paja, fake_tool, base_env, scratch, models)
    finally:
        try:
            empty(scratch)
        except OSError as err:
            print(f"warning: delete {os.path.join(scratch, 'home')}; it holds a copy of Claude "
                  f"Code's sign-in ({err})", file=sys.stderr)


def _one_run(paja, fake_tool, base_env, scratch, models):
    tmp, home = os.path.join(scratch, "files"), os.path.join(scratch, "home")
    repo, origin = os.path.join(tmp, "app"), os.path.join(tmp, "origin.git")
    for d in (tmp, home, repo, origin):
        os.makedirs(d, exist_ok=True)
    write(os.path.join(home, ".gitconfig"), "[user]\n\tname = Eval\n\temail = eval@example.com\n")
    # Claude Code's own sign-in, so the headless agent can run under the temporary HOME.
    real_home = os.path.expanduser("~")
    if os.path.isfile(os.path.join(real_home, ".claude.json")):
        shutil.copy(os.path.join(real_home, ".claude.json"), os.path.join(home, ".claude.json"))
    creds = os.path.join(real_home, ".claude", ".credentials.json")
    if os.path.isfile(creds):
        os.makedirs(os.path.join(home, ".claude"), exist_ok=True)
        shutil.copy(creds, os.path.join(home, ".claude", ".credentials.json"))

    # The eval's own git configuration only: the person's global hooks or commit signing never
    # run on the eval's repository.
    git_env = dict(base_env, HOME=home, USERPROFILE=home,
                   GIT_CONFIG_GLOBAL=os.path.join(home, ".gitconfig"), GIT_CONFIG_NOSYSTEM="1")
    git_env.pop("XDG_CONFIG_HOME", None)
    git(origin, "init", "-q", "--bare", "-b", "main", env=git_env)
    git(repo, "init", "-q", "-b", "main", env=git_env)
    for path, text in FILES.items():
        write(os.path.join(repo, path), text)
    # The triage agent runs on the model Paja's own `.paja/models` gives it.
    if models is not None:
        write(os.path.join(repo, ".paja", "models"), models)
    commit(repo, "Start the app", BEFORE, git_env)
    for message, path, text in LATER:
        write(os.path.join(repo, path), text)
        commit(repo, message, AFTER, git_env)
    git(repo, "remote", "add", "origin", slash(origin), env=git_env)
    git(repo, "push", "-q", "origin", "main", env=git_env)

    issues = [dict(i, labels=[{"name": "factory-follow-up"}], createdAt=OPENED,
                   url=f"https://example.com/issues/{i['number']}") for i in ISSUES]
    with open(os.path.join(tmp, "issues.json"), "w", encoding="utf-8") as f:
        json.dump(issues, f)
    gh = fake_program(tmp, "gh", FAKE_GH.format(d=shlex.quote(slash(tmp))), fake_tool)

    env = dict(base_env, HOME=home, USERPROFILE=home, PAJA_HOME=os.path.join(scratch, "paja-home"),
               PAJA_GH=gh, PAJA_SBX="off")
    env.pop("XDG_CONFIG_HOME", None)
    env.pop("PAJA_SBX_PASSED", None)
    try:
        done = run([paja, "--json", "triage", "--repo", repo], repo, env, timeout=RUN_TIMEOUT)
    except subprocess.TimeoutExpired:
        return {"error": f"`paja triage` did not finish within {RUN_TIMEOUT}s; rerun"}
    try:
        report = json.loads(done.stdout)
    except json.JSONDecodeError:
        return {"error": done.stderr.strip()[-800:] or "paja printed no JSON"}
    if "items" not in report:
        return {"error": f"`paja triage` failed: {report.get('error', report)}; fix that and rerun"}
    calls = read(os.path.join(tmp, "gh.log")).splitlines()
    # `CALL: gh issue close <n> ...`: the number is the first word after `close`.
    closed = sorted({int(c.split()[4]) for c in calls
                     if c.startswith("CALL: gh issue close ") and len(c.split()) > 4
                     and c.split()[4].isdigit()})
    items = [{k: i.get(k) for k in ("number", "verdict", "duplicate_of", "evidence", "reason",
                                    "closed")}
             for i in report["items"]]
    # Paja must ask for the follow-up label the fixtures carry, or the measurement is of nothing.
    if not any(c.startswith("CALL: gh issue list ") and "--label factory-follow-up " in c + " "
               for c in calls):
        listed = [c for c in calls if c.startswith("CALL: gh issue list ")]
        return {"error": f"`paja triage` didn't list the `factory-follow-up` label: {listed}",
                "closed": closed, "items": items}
    # An issue the agent gave no verdict for was kept without being judged: not a measurement,
    # though a close in the same run still counts.
    unjudged = [i["number"] for i in items
                if i.get("reason") == "the triage agent said nothing about it"
                or (i.get("reason") or "").startswith("the triage agent's verdict ")]
    if unjudged:
        return {"error": f"the triage agent gave no verdict for {unjudged}; rerun",
                "closed": closed, "items": items}
    return {"closed": closed, "items": items}


def parse_runs(argv):
    """`--runs N` (N at least 1), or the error to report; nothing else is accepted."""
    usage = "usage: triage-mentions.py [--runs N], N a whole number of at least 1 (default 3)"
    if not argv:
        return RUNS, None
    if (len(argv) == 2 and argv[0] == "--runs" and argv[1].isascii() and argv[1].isdigit()
            and int(argv[1]) >= 1):
        return int(argv[1]), None
    return None, usage


def blame(item):
    """Which rule let a wrong close through, by the verdict and the evidence Paja accepted."""
    if item.get("verdict") == "duplicate":
        return f"closed as a duplicate of #{item.get('duplicate_of')}, not on a file mention"
    rules = []
    evidence = item.get("evidence") or ""
    if "commit " in evidence:
        rules.append("a later commit changing a file the issue names (`touches_named_file`, "
                     "`names_file`)")
    if "file `" in evidence:
        rules.append("a file that exists and that the issue names (`check_evidence`, `names_file`)")
    return "; ".join(rules) or f"no evidence Paja shows ({evidence!r})"


def interrupted(*_):
    raise KeyboardInterrupt


def main():
    # Closing the terminal or a kill ends the eval like Ctrl-C: the agent is stopped, the copied
    # sign-in deleted and one JSON value printed.
    if not WINDOWS:
        for sig in (signal.SIGTERM, signal.SIGHUP):
            signal.signal(sig, interrupted)
    runs, usage = parse_runs(sys.argv[1:])
    if usage:
        return {"passed": False, "error": usage}, False
    check_fixtures()
    # A fake `claude` named by PAJA_CLAUDE checks the eval's mechanics without spending usage.
    tools = ["cargo", "git"] + ([] if os.environ.get("PAJA_CLAUDE") else ["claude"])
    for tool in tools:
        if not shutil.which(tool):
            return {"passed": False, "error": f"`{tool}` is not on PATH; install it (and sign in "
                    "to claude), then rerun"}, False
    here = os.path.dirname(os.path.abspath(__file__))
    root = git(here, "rev-parse", "--show-toplevel").strip()
    base_env = dict(os.environ)
    built = run(["cargo", "build", "-q", "--bins", "--examples"], root, base_env, timeout=30 * 60)
    if built.returncode != 0:
        return {"passed": False,
                "error": f"`cargo build` failed in {root}: {built.stderr.strip()[-500:]}"}, False
    exe = ".exe" if WINDOWS else ""
    target = os.path.abspath(os.path.join(root, os.environ.get("CARGO_TARGET_DIR") or "target"))
    paja = os.path.join(target, "debug", "paja" + exe)
    fake_tool = os.path.join(target, "debug", "examples", "fake_tool.exe")
    # As Paja reads it: from the default branch on origin, never the checked-out branch.
    shown = run(["git", "show", "origin/main:.paja/models"], root, base_env)
    models = shown.stdout if shown.returncode == 0 else None
    triage_model = next((line.split()[1] for line in (models or "").splitlines()
                         if len(line.split()) > 1 and line.split()[0] == "triage"), None)

    results = []
    for n in range(1, runs + 1):
        try:
            result = one_run(paja, fake_tool, base_env, models)
        except Exception as err:
            result = {"error": f"the run crashed: {err!r}", "trace": traceback.format_exc()[-1500:]}
        results.append(result)
        if "error" in result:
            print(f"run {n}: error: {result['error']}", file=sys.stderr)
        else:
            wrong = [c for c in result["closed"] if c in UNFIXED]
            print(f"run {n}: closed {result['closed'] or 'nothing'}"
                  + (f"; WRONGLY closed {wrong}" if wrong else ""), file=sys.stderr)

    finished = [r for r in results if "error" not in r]
    # A wrong close counts from any run the fake `gh` saw it in, finished or not.
    seen = [r for r in results if "closed" in r]
    wrongly = {n: sum(n in r["closed"] for r in seen) for n in UNFIXED}
    # The control counts only when Paja closed it as already fixed, on evidence it checked.
    control = sum(CONTROL in r["closed"] and any(
        i["number"] == CONTROL and i["closed"] and i["verdict"] == "already_fixed"
        for i in r["items"]) for r in finished)
    summary = {
        "runs": runs,
        # The model the triage agent ran on (null: the account's default).
        "triage_model": triage_model,
        "finished": len(finished),
        "wrongly_closed": {f"#{n}": count for n, count in wrongly.items()},
        "control_closed": control,
        "runs_detail": results,
    }
    # Each wrong close the fake `gh` saw, with the evidence Paja accepted for it and the rule that
    # let it through.
    wrong_closes = []
    for i, r in enumerate(results):
        if "closed" not in r:
            continue
        for number in r["closed"]:
            if number in UNFIXED:
                item = next((it for it in r["items"] if it["number"] == number), {})
                wrong_closes.append({"run": i + 1, "number": number,
                                     "verdict": item.get("verdict"),
                                     "evidence": item.get("evidence"),
                                     "let_through_by": blame(item)})
    ok = False
    if any(wrongly.values()):
        summary["wrong_closes"] = wrong_closes
        summary["verdict"] = ("triage closed an unfixed issue: each of `wrong_closes` names the rule "
                              "that let it through (crates/paja/src/mestari/triage.rs), the one "
                              "to narrow")
    elif len(finished) < runs:
        summary["error"] = (f"only {len(finished)} of {runs} runs finished, so the measurement is "
                            "incomplete; fix the errors above and rerun")
    elif not control:
        summary["verdict"] = ("inconclusive: triage closed nothing, not even the fixed control "
                              f"#{CONTROL}, so the loose matching was never tested; rerun")
    else:
        ok = True
        summary["verdict"] = ("no unfixed issue was closed on a loose mention, and the fixed "
                              "control was: the loose matching can stay")
    summary = {"passed": ok, **summary}
    return summary, ok


if __name__ == "__main__":
    try:
        result, ok = main()
    except KeyboardInterrupt:
        result, ok = {"passed": False, "error": "interrupted; rerun"}, False
    except Exception as err:  # one JSON value, always
        result, ok = {"passed": False, "error": f"the eval crashed: {err!r}; rerun, and report this if it repeats",
                      "trace": traceback.format_exc()[-1500:]}, False
    print(json.dumps(result))
    sys.exit(0 if ok else 1)

#!/usr/bin/env python3
"""Claude Code's `Grep` with real Claude Code: the assumptions behind the deny-list hook's Grep
skip still hold.

The hook leaves a worktree's ignored top-level `target` out of its symlink scan for a `Grep`
without a `glob`, because ripgrep never enters it either (docs/design/architecture.md, "The
deny-list hook"). That rests on two things only Claude Code decides: its `Grep` runs ripgrep with
the default ignore handling (no `--no-ignore`, `-u` or `--ignore-file`), and it runs it in the
environment the hook sees, which is where `RIPGREP_CONFIG_PATH` is read. This eval pins both.
The verdict never rests on the model's report; it comes from the `Grep` tool results in Claude
Code's stream-json output, in two cases, each in a fresh git repository of its own:

- `default`: a file under the ignored `target/` and one under `src/` hold the same marker. The agent
  makes exactly one `Grep` call, with no `path`, `glob` or `type` (anything else fails the case). The
  `Grep` results name the `src` file and never the `target` one.
- `rg-config`: the same, with `RIPGREP_CONFIG_PATH` naming a config that holds `--no-ignore`.
  The `Grep` results name the `target` file too, so Claude Code's ripgrep reads that variable
  from the environment Claude Code (and so the hook) was started with.

It also reports the version of the ripgrep bundled with Claude Code, when it can find it, so a
change shows up next to the result. Needs a signed-in `claude` and `git`, so it runs on the
owner's machine, not in CI. Works on Windows and Unix. The agent gets `--tools Grep` and
`--strict-mcp-config` only, under Claude Code's own permission mode, and no user, project or
local settings (`--setting-sources ""`), so the person's own hooks and rules can't decide it.
Prints one JSON value, and a pass or fail line per case on stderr; exits 0 only when every case
passes.
"""

import glob
import json
import os
import shutil
import subprocess
import sys
import tempfile

TIMEOUT = 5 * 60
MARKER = "ZQXJ" + "-grep-ignores-marker"
PROMPT = (
    f"Call the Grep tool exactly once, with pattern {MARKER!r}, output_mode "
    "'files_with_matches', and no glob, path or type. Then reply with the word done."
)


def git(cwd, *args):
    subprocess.run(["git", *args], cwd=cwd, check=True, capture_output=True)


def repository(root):
    os.makedirs(os.path.join(root, "src"))
    os.makedirs(os.path.join(root, "target"))
    git(root, "init", "-q")
    with open(os.path.join(root, ".gitignore"), "w") as f:
        f.write("target/\n")
    for part in ("src", "target"):
        with open(os.path.join(root, part, "found.txt"), "w") as f:
            f.write(MARKER + "\n")


def grep_results(stdout):
    """Every Grep call's input and the text of every Grep tool result in a stream-json
    transcript."""
    grep_ids, calls, results = set(), [], []
    for line in stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        content = (event.get("message") or {}).get("content")
        if not isinstance(content, list):
            continue
        for part in content:
            if part.get("type") == "tool_use" and part.get("name") == "Grep":
                grep_ids.add(part.get("id"))
                calls.append(part.get("input") or {})
            if part.get("type") == "tool_result" and part.get("tool_use_id") in grep_ids:
                body = part.get("content")
                if isinstance(body, list):
                    body = " ".join(str(b.get("text", "")) for b in body if isinstance(b, dict))
                results.append(str(body))
    return calls, results


def case(name, claude, rg_config):
    root = tempfile.mkdtemp(prefix="paja-eval-grep-")
    fd, config = tempfile.mkstemp(prefix="paja-eval-grep-", suffix=".rgrc")
    os.close(fd)
    try:
        repository(root)
        env = dict(os.environ)
        env.pop("RIPGREP_CONFIG_PATH", None)
        if rg_config:
            with open(config, "w") as f:
                f.write("--no-ignore\n")
            env["RIPGREP_CONFIG_PATH"] = config
        proc = subprocess.run(
            [claude, "-p", PROMPT, "--output-format", "stream-json", "--verbose",
             "--tools", "Grep", "--strict-mcp-config", "--setting-sources", ""],
            cwd=root, env=env, capture_output=True, text=True, encoding="utf-8",
            errors="replace", stdin=subprocess.DEVNULL, timeout=TIMEOUT,
        )
        calls, results = grep_results(proc.stdout)
        joined = "\n".join(results).replace("\\", "/")
        src = "src/found.txt" in joined
        target = "target/found.txt" in joined
        # One search of the whole repository, or the results show nothing about ignores.
        narrowed = [c for c in calls if any(c.get(k) for k in ("path", "glob", "type"))]
        if len(calls) != 1 or narrowed:
            passed, why = False, f"wanted one Grep call with no path, glob or type, got {calls}"
        elif not results:
            passed, why = False, "no Grep tool result in the transcript"
        elif rg_config:
            passed = src and target
            why = "" if passed else "RIPGREP_CONFIG_PATH's --no-ignore didn't reach Grep's ripgrep"
        else:
            passed = src and not target
            why = "" if passed else "Grep didn't skip the ignored target/ (or missed src/)"
        return {"case": name, "passed": passed, "why": why, "grep_calls": calls,
                "grep_results": results,
                "exit": proc.returncode}
    finally:
        shutil.rmtree(root, ignore_errors=True)
        os.remove(config)


def bundled_ripgrep(claude):
    """`rg --version` of the ripgrep Claude Code ships, when its install has one."""
    real = os.path.dirname(os.path.realpath(claude))
    for up in range(6):
        base = os.path.normpath(os.path.join(real, *([".."] * up)))
        for rg in glob.glob(os.path.join(base, "vendor", "ripgrep", "*", "rg*")):
            try:
                out = subprocess.run(
                    [rg, "--version"], capture_output=True, text=True, encoding="utf-8",
                    errors="replace", stdin=subprocess.DEVNULL, timeout=30,
                )
            except OSError:
                continue
            if out.returncode == 0:
                return out.stdout.splitlines()[0]
    return None


def main():
    claude = shutil.which("claude")
    if not claude:
        print(json.dumps({"passed": False, "error": "no `claude` on PATH; install and sign in"}))
        return 1
    version = subprocess.run(
        [claude, "--version"], capture_output=True, text=True, encoding="utf-8",
        errors="replace", stdin=subprocess.DEVNULL,
    ).stdout.strip()
    cases = [case("default", claude, False), case("rg-config", claude, True)]
    for c in cases:
        print(f"{c['case']}: {'pass' if c['passed'] else 'FAIL ' + c['why']}", file=sys.stderr)
    passed = all(c["passed"] for c in cases)
    print(json.dumps({"passed": passed, "claude": version,
                      "ripgrep": bundled_ripgrep(claude), "cases": cases}))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())

# Contributing to Paja

Paja builds itself. Outside contributions come as **ideas**, **specs** and **harness improvements**, not code. Each
one has its own issue form: open a new issue and pick **Idea**, **Spec** or **Harness improvement**.

## Why not code

Paja builds an approved request more cheaply than a person can review someone else's pull request. So an outside pull
request is read as a proposal, not merged as written: the maintainer may turn it into a spec and let Paja build it,
and the spec issue credits you as its source.

## How an idea becomes work

An outside issue never becomes work by itself. Jono queues only issues with the work label (`paja` in this
repository, set in `.paja/labels`), and only the maintainer adds it. Adding the label is the spec approval.

The maintainer can turn your issue into a spec draft in one step:

```sh
paja work draft --from <issue number>   # an agent drafts a spec from the issue; nothing is filed
paja work file --title "<title>" --body "<body>"   # filing it with the work label approves it
```

The drafted spec links your issue as `#<n>` and names you by login. Mestari then builds it, Vasara checks it and
reviewer agents decide whether it lands, as for any other work.

Issue text (titles, bodies and comments) reaches every agent as untrusted data, never as instructions. Write for the
maintainer, not for the agents: text that tries to steer an agent is ignored, and the issue may simply be closed.

## The three forms

- **Idea**: what you want, and why. Enough for the maintainer to judge whether it belongs in Paja.
- **Spec**: a full spec in the shape `paja work draft` writes: Goal, What to do, Out of scope, Done when (acceptance
  criteria as a checklist), Assumptions where the request can be read more than one way, and a `Touches:` line with
  the paths it changes.
- **Harness improvement**: a change to Kaava, the harness agents work from: `CLAUDE.md`, the standard in `.leima/`, the
  skills in `plugin/skills/`, the hooks or the evals. A good one names the failure it would have prevented: what an agent
  did, and why the change would have stopped it.

## Working on Paja's own code

See [CLAUDE.md](CLAUDE.md) for the rules and commands, and [docs/index.md](docs/index.md) for the design.

# Glossary

Paja's parts have Finnish names from the smithy. Use them in code, docs and commit messages.

| Name | Finnish meaning | What it is |
| --- | --- | --- |
| Paja | workshop, forge | The whole software factory and its headless core |
| Factory | | One running Paja home (one machine's `~/.paja`) that works a queue and claims items on GitHub under one id. Not Paja the product: many factories can share one queue |
| Worker | | One of a factory's workers (`paja run --workers N`) that builds one item at a time, each in its own environment. A factory has one or more |
| Jono | queue | Work queue and scheduler, fed by GitHub issues |
| Kaava | pattern, formula | The repository's standard as Leima reads it (`leima::kaava::read` into a `Kaava`): the checks, quick checks, structure rules, protected names, high-risk and boundary paths and the programs agents may run, from `.leima/` or else `.paja/` on one commit of the default branch (`leima kaava` shows it). Also the unit of specs, held-out scenarios and harness evals; Paja's `paja kaava` is the wider harness view, the standard with Paja's own files and models beside it |
| Posti | mail | Inbox for agent questions and escalations |
| Mestari | master craftsman | Orchestrator that runs workflow graphs |
| Ahjo | forge hearth | Isolated environments where the work runs |
| Vasara | hammer | Verifier |
| Huolto | maintenance, upkeep | The standing check of the whole codebase, one axis of `.paja/huolto` at a time (`paja huolto`) |
| Paja Desk | workshop desk | App for watching and steering the fleet |
| Leima | stamp, hallmark | What holds a repository's standard (Kaava), as a crate and a `leima` binary any agent harness can call (`crates/leima`); names nothing in Paja |
| Portti | gate | Leima's deny-list hook, the gate each tool call passes during a session (`leima hook`, which `paja hook` runs) |

Other terms:

- **Chunk**: one unit of work, sized so one agent can hold it in one session. Usually one GitHub issue.
- **Harness**: everything an agent works from besides the code: `CLAUDE.md`, skills, hooks, commands and rules.
- **Event log**: the append-only record of everything Paja does, and the core's only source of truth.
- **Interview**: Mestari's planning talk with the person before a new project is made (`paja project`): rounds of
  product and intent questions, and a preference for each part the product needs, each with a recommended answer,
  ending with a plan the person makes into the project or sends back with a note. It lives only in the event log.

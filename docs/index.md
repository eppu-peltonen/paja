# Paja documentation

`docs/` holds Paja's design and its operator-facing prose. The table below routes each topic to the one file that
owns it. Instructions for agents working on Paja's own code live in [`../CLAUDE.md`](../CLAUDE.md).

| File | When to read |
| --- | --- |
| [`quickstart.md`](./quickstart.md) | You want Paja to build your own project: install, set it up, write the first issue and land it; or, with [Leima without the factory](./quickstart.md#leima-without-the-factory), hold your own Claude Code sessions to a standard with `leima init` and `leima doctor` |
| [`workflow.md`](./workflow.md) | You use Leima's skills (Taito) and want the steps from an idea to a landed change, which need a new session and why, and what you approve yourself |
| [`setup.md`](./setup.md) | You want to install Paja and start it, on Windows or Linux |
| [`safety.md`](./safety.md) | You are about to run Paja on your own machine and want to know what it can touch, how to limit it and how to undo it |
| [`usage.md`](./usage.md) | You want to know what a work item costs against your Claude plan, and how to lower it |
| [`troubleshooting.md`](./troubleshooting.md) | Paja printed an error, or you want to update or uninstall it |
| [`design/overview.md`](./design/overview.md) | You want to know what Paja is for and the principles every part follows |
| [`design/leima.md`](./design/leima.md) | You want to know why Paja is becoming Leima, what Leima is and the decisions behind it |
| [`design/leima-plan.md`](./design/leima-plan.md) | You want the order of the work and how the factory is archived |
| [`design/architecture.md`](./design/architecture.md) | You need the parts (Jono, Kaava, Posti, Mestari, Ahjo, Vasara), what each does and how they connect, or the map of where each concern lives in the source tree |
| [`design/workflow.md`](./design/workflow.md) | You want to follow one piece of work from an issue to verified code on `main` |
| [`design/landing.md`](./design/landing.md) | You need to know who decides whether a change lands, the risk tiers, and when a person is asked |
| [`design/canon.md`](./design/canon.md) | You are building or reviewing a change and need the design rules code is shaped by, and where Paja breaks them today |
| [`../archive/README.md`](../archive/README.md) | You want a part that was set aside: Paja Desk is archived in `archive/desk`, with its docs and design system in `archive/docs/` |
| [`design/build-order.md`](./design/build-order.md) | You want to know what gets built next and the exit test for each step |
| [`design/decisions.md`](./design/decisions.md) | You need a settled decision (language, work source, where workers run, budget) and why |
| [`glossary.md`](./glossary.md) | You met a Finnish part name and want its meaning |

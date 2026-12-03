# migate's documentation

Grouped by what you came for, in the way the Diátaxis framework sorts technical documentation: guides to get a task
done, reference to look something up, explanation to understand why, and records of what was tested.

## Guides

- [Setting up the sandbox](guides/sandbox.md): `[sandbox]` for SQLite, D1, PostgreSQL, Supabase and container images;
  files your repository does not hold; test frameworks that build their own database; production's engine version.
- [Accepting an intended change](guides/contract-markers.md): contract markers, trigger markers, and a project's own
  record and markers.
- [Checking production's history at release](guides/release-history.md): `migate history`.
- [Rehearsing on a copy of production](guides/rehearsal.md): `migate rehearse`, `[rehearsal]` and the data rule.
- [Releasing migate](releasing.md), and [the self-hosted CI runner](ci-runner.md).
- [Working on migate](agent-guide.md): for contributors and coding agents; the working loop, recipes, verification
  traps and when to ask the owner. The rules themselves are in [`AGENTS.md`](../AGENTS.md).

## Reference

- [What migate checks](checks.md): every check, and what its findings mean.
- Every rule, with what it risks and what it means: `migate rules`, or `migate rules MG105` for one.
- The migration tools migate knows, as data: [`crates/migrators/migrators/`](../crates/migrators/migrators/).

## Explanation

- [The product](product.md): the problem, who it is for, what it does, what it is not, and where it stands.
- [Architecture decision 0001: a hexagonal core](architecture-decisions/0001-hexagonal-core.md).
- [The research summary](research/README.md): the gap, the validation, the architecture, the stack, what is not
  verified, and the decisions taken.
  - [Validation](research/validation.md): is the problem real and weighty (41 classified incidents, kill criteria, the
    case against).
  - [Blind review](research/blind-review.md): a context-free review of the decisions, and the decisions taken after it.
  - The full reports: [gap](research/gap.md), [architecture](research/architecture.md), [stack](research/stack.md);
    [`research/bench/`](research/bench/): the benchmark sources and validation data.
  - [First pass](research/first-pass.md): the first round (landscape, 21 migrators' history tables), with corrections
    at the top.
- [The transcript](transcript.md): the conversation this project came from, with the first round's research reports in
  full.

## Records

- [End-to-end test records](end-to-end-testing/README.md): migate run on real projects and sample apps, by date.
- [The corpus](../corpus/README.md): other tools' test cases run through migate, and
  [real projects' release histories](../corpus/projects/README.md) replayed to count false alarms.

# Evidence

One file per task: `evidence/<TASK-ID>.md` (e.g. `evidence/T1.3.md`). A task in `docs/TASKS.md` may be ticked only when its evidence file exists and proves every "Done when" item (NFR-EVID-01..03).

Rules:
- Paste **real** command output. Trim long output with `[...]`; never paraphrase, round, estimate, or invent.
- Include the commit SHA that contains the code being evidenced.
- If something did not meet its target, say so and explain; that is still valid evidence.
- Machine info is required for any timing or performance number.

## Template

````markdown
# Evidence: <TASK-ID> — <task title>

- Date: YYYY-MM-DD
- Commit: <full SHA>
- Covers: <FR-…, NFR-…>
- Session(s): <Snn (k/n)> — a task split over sessions gets one "## Slice k/n — Snn" section per session, each with its own commands and output
- Machine (for timings): <CPU, cores, RAM, OS>; rustc <ver>; java <ver>

## Done when
- [x] <item 1 copied from TASKS.md> → proof: "Output: tests" below
- [x] <item 2> → proof: "Output: stress" below
- [ ] <item not met> → reason + ADR-NNN

## Commands run
```bash
<exact commands, in order>
```

## Output: <name>
```
<verbatim output, trimmed with [...]>
```

## Deviations / decisions
- <none> | ADR-NNN: <one line>

## Notes
- <anything a reviewer should know>
````

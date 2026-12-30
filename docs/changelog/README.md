# Changelog convention

Every change or add-on to this project gets its own Markdown file in this folder.

## File name

`NNNN-YYYY-MM-DD-short-title.md`

- `NNNN`: sequence number, 4 digits, never reused (0001, 0002, ...)
- `YYYY-MM-DD`: date of the change
- `short-title`: a few words in kebab-case

Example: `0002-2026-11-26-choose-tech-stack.md`

## Template

```markdown
# NNNN – Title

- **Date:** YYYY-MM-DD
- **Type:** setup | feature | fix | refactor | docs | decision | experiment
- **Status:** done | in progress | reverted

## Why
What problem or need triggered this change.

## What changed
Files, modules or components added / modified / removed.

## Decisions & alternatives
What was chosen, what was rejected, and why.

## How to test / verify
Commands or steps to check it works.

## Next steps
What this unlocks or what remains.
```

Keep entries short. A decision (e.g. choosing a library) deserves an entry as much as code does: it will feed the PFA report directly.

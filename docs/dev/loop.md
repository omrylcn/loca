# The work loop

How one piece of work passes what it learned to the next. [Lanes](lanes.md)
say which checks a change gets; this page says what knowledge moves, when,
and who moves it.

**Knowledge lives in the repository, not in an agent.** An agent starts
fresh, takes little and exact knowledge, and leaves proven knowledge behind.

| Step | Who | What happens |
|---|---|---|
| 1. Take | task agent | reads the [brief](brief.md), its area's [page](features/README.md) after `scripts/area-status.py <page>`, and the [lessons](lessons.md) of that area. A page marked OLD is a hint: the code decides. |
| 2. Build | one task agent | sees the new test fail first, then makes the change. It corrects the area's page in the same change when a sentence there is no longer true. |
| 3. Break | a fresh reviewer | gets the wanted behaviour and the diff, not the author's account. A finding counts when something was run to show it. No finding is a result. |
| 4. Leave | the same task agent, while it still remembers | answers: what misled you, where did the time go, which document was wrong or missing, what did you see and not touch, what would you tell the next one? At most three lessons. |
| 5. Keep | the lead | checks each answer, and gives it one home: a check that fails on the old mistake; else a line in the lessons; a decision or a trap goes to the area's page; a bug goes to the board. The rest is dropped. |
| 6. Release | the lead | every page whose area changed is compared with the code and gets its `Verified:` version. |
| 7. Look back | the lead, weekly | reads what closed: wasted gates, overrun budgets, repeated findings. One proposal, or none. |

## Rules that hold it together

- The second time a mistake happens it becomes a check, shown to fail on the
  old mistake. A lesson that came back was not read.
- Every sentence kept names what shows it: a file, a test, a change. What has
  no evidence is not kept.
- Correct a line in place. Never rewrite a page from its own summary: that
  loses the details it was kept for.
- Give an agent few things that fit the work, not everything we know.
- A new rule says what it should improve and is dropped when it does not.

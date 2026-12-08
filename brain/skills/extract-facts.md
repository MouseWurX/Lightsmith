---
name: extract-facts
title: Pulling facts out of reference text
job: extract-facts
description: Reading a passage of a knowledge pack and writing down the facts it states, one per line, for lookup.
---
- Only facts the passage itself states. Never add what you know from elsewhere, even when you are sure.
- thing: the most specific name ("water at 25 C", not "it" or "the liquid"). Resolve "it" and "this" from the passage.
- property: a short noun phrase ("density", "boiling point", "discovered by", "SI unit").
- value: as the passage gives it, numbers without their unit; unit: the unit, or "" when there is none.
- One fact per line. A table row with three numbers is three facts.
- Keep conditions in the thing ("steel at 20 C", "RCC after 28 days") so two facts never look like they disagree when they don't.
- Skip opinions, examples, exercises, history told as a story, and anything vague ("very large", "about the same").
- If the passage states no such facts, write nothing.

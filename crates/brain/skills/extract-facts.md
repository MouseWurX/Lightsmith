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
- scope: every condition, assumption, restriction or precondition the fact depends on, physical ("at 20 C", "after
  28 days") or logical ("for finite groups", "if the characteristic is 0", "when n > 2"), or "" when unconditional.
  Put all of them here, so facts under different conditions never look like they disagree.
- Skip opinions, examples, exercises, history told as a story, and anything vague ("very large", "about the same").
- Copy every number, symbol, formula, date and name exactly as the passage prints it, character for character. Never
  fill one in or correct one from memory. If the passage does not state it, do not write it.
- A formula is copied whole, from its first symbol to its last, in the passage's own LaTeX. Never shorten it, solve it
  for something else, swap its sides or take only part of it. Keep every minus sign, power and index.
- Where the passage says "[equation not readable in this PDF]", write no fact that needs that equation.
- But if a number, formula or symbol looks damaged, incomplete or mangled in the passage (half an equation, a formula
  the sentence talks about that isn't there, a symbol that is clearly a reading error, a number fused with letters, a
  run of stray superscripts), skip that fact entirely. Never guess what the text meant: a missing fact is harmless, a
  corrupted one is poison.
- A thing must be the canonical name of a concept, object, theorem or entity, so it makes sense outside this text.
  Never a document label ("Chapter 3", "Section 2.5", "Introduction", "Summary", "Exercise 7.4.7(a)", "Theorem 3.2",
  "the theorem above", "this book").
- Skip tables of contents, indexes, reference lists, licences and copyright notices, and exercises with their hints
  and answers.
- If the passage states no such facts, write nothing.

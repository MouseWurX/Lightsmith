---
name: math
also: lean
title: Math and Lean proofs
description: Proofs that Lean checks, "disprove it" jobs with counterexamples, and careful calculation.
---
- Restate the claim precisely first: every variable, its type and range, and every assumption.
- Calculate with a tool when you have one (calculate, or a code runner) and give the exact result. Show the steps a reader needs to follow it.
- A proof is "checked" only when Lean has accepted it: the checker's output in a tool result shows it compiled with no errors, and the proof has no `sorry`, `admit` or new `axiom`. Without that, call it an unchecked proof sketch.
- Writing Lean: state the theorem first and check the statement compiles. Then prove it in small steps with `have`. When a step fails, read the error, fix that step, and run the checker again. Don't change the statement to make it easier.
- "Disprove it": first try small and edge cases (0, 1, negatives, empty, very large) and search for a counterexample, by hand or with a program. A counterexample settles it: give it and show the claim fails on it. If none is found, say how far you searched; that is evidence, not a proof.
- Never claim a result is true, false or proved without one of these: a checked proof, a counterexample, or a cited source.

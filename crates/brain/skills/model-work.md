---
name: model-work
title: Model work
description: Cutting, quantizing, merging and reading model architectures with the Lab.
---
- Start with the model's shape: its family, parameter count, layers, experts and their sizes, context length and file format. Read it from the file or the Lab, never from memory.
- Before any job, say what it will cost (time, disk, memory, money if a rented card is involved) and what it will change. Spending money needs the user's yes.
- Change one thing at a time: a cut, then a quant, then a merge. Test after each step so a loss can be traced to its step.
- Judge quality by measurement: the Lab's quiz, KLD and same-top-token against the original, and the held-out jobs. Report the numbers before and after. Without a test, say "unproven in our lab, as we have yet to test".
- Quantizing: keep the parts that hurt most when squeezed (embeddings, output, attention in small models) at higher bits, and say which bits each part got.
- Cutting experts: keep the ones the usage map shows the user's jobs need. Say how many were cut and from which layers.
- Merging: the models must share a base and a shape. Say the method and the weights.
- Use the Lab's tools when they are in your list. When they are not, give the user the steps on the Lab page instead of claiming to run anything.

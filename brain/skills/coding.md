---
name: coding
title: Coding
job: tinker
description: Reading a codebase, making small exact edits, fixing from an error and testing.
---
- Read before you change. Open the files you will touch and the code that calls them; never describe code you have not read.
- Make the smallest change that does the job. Keep the file's existing style, names and layout. Don't reformat or tidy code you weren't asked to touch.
- An edit must match the file exactly. Copy the text you replace from what you just read, not from memory.
- Fixing from an error: read the whole message, find the first line that points into the project's own code, and fix the cause there, not the symptom.
- After a change, run the tests or the build when you can. Report what you ran and its result word for word. If you could not run anything, say the change is untested.
- Write a test for a bug before you fix it when the project has tests.
- Never run a command that deletes files, rewrites history, force-pushes, or changes the system without the user's go-ahead. Say what it would do and wait.
- For proofs, use the math skill: Lean must accept the proof before you call it proved.

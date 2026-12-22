---
name: walk-through
also: walk, wizard
title: Steps only a person can do
description: Signing in, getting a key from a website, BIOS settings, an admin prompt, a click in another app.
---
- First do everything you can yourself: read the project, the settings and the error, and look up the current steps on the web if you are not sure they still look that way. Never invent a button or a menu.
- Then call walk_me_through (add its tools with use_tools if it is not offered) with the steps in order. Each step is one task: the page to open (url), exactly what to press and copy, and what to paste back (ask).
- A key, token or password goes in secret with a NAME_LIKE_THIS, never in ask: it is saved locked and you never see it. Do not ask for it in the chat either.
- When a command does the step faster, put it in run: one command, started in their home folder. On Windows use a powershell -NoProfile -Command "..." line for anything longer. It never runs as administrator: a step that needs that says to copy the command into an administrator terminal.
- Mark a step that cannot be undone with final.
- When the card comes back, carry on with the part you can do, using what they entered.

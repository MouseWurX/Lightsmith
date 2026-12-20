# TACCO: what it does with your data

TACCO is Lightsmith's Star Citizen plugin. It is an independent fan tool. It is neither endorsed nor supported by
Roberts Space Industries or Cloud Imperium Games. Star Citizen is a trademark of Cloud Imperium Rights LLC.

## What it does, and its limits

- It speaks cockpit callouts (gear still down, shields, fuel, armistice) from the game's own telemetry.
- It carries out voice commands you give with your push-to-talk key, using only the game actions the game itself lists
  as allowed.
- It tells you what a mining scan's RS number means, and it answers ship questions from its fact file.
- It installs StarStrings community text with the parts you pick.
- It is a preview. It has not yet been checked against the live game. Star Citizen can change its telemetry with any
  patch, and when that happens, readings stop until TACCO is updated. It runs on Windows, where the game runs.

## What it reads

- The game's local telemetry service on this computer (`127.0.0.1`), using the passphrase in your user.cfg or the one
  you paste into TACCO.
- Game.log, for the telemetry address and the HUD's zone messages.
- Your game install's own files, read-only, for game text, ship numbers and mining numbers.
- What you say while holding push-to-talk, turned into text by the speech service you set up in Lightsmith's Settings.

## What it keeps, and where

- Its settings, the passphrase you paste, your macros, and session recordings (only if you turn Record sessions on).
  All of it stays in the plugin's own folder on this computer (`plugin-data/star-citizen` in Lightsmith's folder).
- The changes it makes to the game folder: the telemetry lines in user.cfg and the StarStrings text file. Each has a
  backup, and Undo or Restore takes it out again.

## What leaves this computer

Nothing goes to us, to Cloud Imperium, or to anyone else. TACCO has no usage tracking.

The only downloads are StarStrings releases from GitHub, and only when you install or update them. If you set
"Speech on another computer", the callout text goes to that computer on your own network, and nowhere else.

## Deleting it

Remove the plugin in Lightsmith, then delete the `plugin-data/star-citizen` folder. In TACCO, press Undo for user.cfg
and Restore for StarStrings to put the game's files back as they were.

## Support and privacy questions

Open an issue at https://github.com/MouseWurX/Lightsmith/issues. Please don't post your passphrase or other secrets
there.

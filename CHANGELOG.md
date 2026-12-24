# Changelog

## 0.4.2

- Plays the song you ask for, hears you better, and always says when it is done.
- "Play X by Y" goes straight to Spotify's quick search, without AI, and checks which song really started.
- When an NVIDIA model goes silent, another one gets the same question after 2.5 seconds; NUBI no longer waits for an answer that never ends.
- Clearer sound for the speech model, no more cut beginnings and endings, and it knows the names of your apps and artists.
- Apps that are minimized are found. Spotify, Discord and other apps like them can be read.
- Ctrl+Shift+Space opens NUBI when another program uses Ctrl+Alt+Space.

## 0.4.1

- Skips songs once, and works in the app you name, on any screen.
- Music and video go through Windows' own media controls: no clicking around, and NUBI tells you what plays now.
- NUBI goes to the app the request names and stays there, even if you click somewhere else meanwhile.
- A step is never repeated unless you ask for it; after each step NUBI is told what changed on the screen.
- Windows on another screen, also with a different scale, are found by app name instead of title.
- Clicks and typing stop when another window would get them.

## 0.4.0

- NUBI updates itself, and goes back if a new version doesn't start.

## 0.3.1

- The NVIDIA key is checked as soon as it is saved, and problems are explained.

## 0.3.0

- Rewritten in Rust, with liquid glass.

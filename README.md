# NUBI

**A little cloud in a top hat that uses your Windows PC for you.** Say its name, say what you want, watch it happen.

![NUBI in its different states](docs/states.png)

One file, about 11 MB, no installer. Written in Rust, with liquid glass that really bends what is behind it.

> Early version (0.4). It moves your mouse and types on your keyboard: keep an eye on it.

## Start

1. Download `NUBI.exe` from the [latest release](https://github.com/numbfede/NubiAI/releases/latest) and open it (Windows 10 version 2004 or later, or Windows 11). It isn't signed yet, so Windows may warn you the
   first time: **More info → Run anyway**.
2. Give it a brain, or both. Hover NUBI, click the settings drop, **Brain**:
   - **NVIDIA, free and fast:** paste an API key from [build.nvidia.com](https://build.nvidia.com).
   - **Claude, more precise:** install [Claude Code](https://code.claude.com), run `claude` once and sign in. It uses your plan.

The first start downloads a 32 MB model to hear its name. The first time you speak, a 190 MB one to understand you.

| | |
|---|---|
| Say **"NUBI, …"** | hands-free |
| Hold **Right Ctrl** | talk, release to send |
| Click NUBI, or **Ctrl + Alt + Space** (**Ctrl + Shift + Space** if that is taken) | type |
| **Esc Esc**, or the stop drop | stop everything |
| Move the mouse | NUBI waits until you're done |
| Drag NUBI | put it anywhere |

## How it works

- **The quick things need no AI:** opening apps and sites, volume, music, scrolling. In "open Spotify and play Queen",
  Spotify opens before the model answers.
- **Everything else is a loop:** read the window's buttons and text (UI Automation), let the model write steps, check
  each one, do it, look again. Steps run while the model is still writing.
- **Two brains.** The fast one drives. If it gets stuck, Claude takes over from where it got to.
- **It works in the app you name,** whichever screen it is on, and stays there if you click somewhere else meanwhile.
- **Once is enough:** the same step isn't repeated unless you ask for it.
- **Players are controlled directly,** through Windows' media controls: "skip the song on Spotify" touches no window.
- **It looks before saying "done".**

## The glass

`src/ui/glass.rs` draws it on the CPU: shapes melt into each other through a smooth distance field, the rim samples the
screen from further inside, red and blue bend by different amounts, and the tint turns light or dark with what is behind.
The live picture comes from the screen itself, with NUBI's window excluded from it, so NUBI doesn't show up in
recordings. To record it, turn on **Look → Visible in recordings**.

If the window doesn't show up on your PC, start `NUBI.exe --simple`.

## Safety

These rules are in code (`src/safety.rs`), not just in the prompt:

- Buttons that send, delete, pay, install and so on wait for your **yes**. So does Enter in chat apps, anything typed in
  a terminal, and clicks on things NUBI can't read.
- Password fields are refused, always.
- Only installed apps, web addresses and Windows settings pages can be opened.

They lower the risk, they don't remove it: a page can lie about what a button does.

## Privacy

Audio is transcribed on your PC and never leaves it. While NUBI waits for its name, anything that doesn't start with it
is thrown away. You can turn that off.

For each step, the text of the window in front, the names and titles of your other windows, what your music or video
player is playing, and sometimes a picture go to the brain you chose. Card numbers and common API keys are removed from the text, but not from pictures. **NVIDIA's free
endpoint is a trial service** for testing and evaluation, and its terms allow it to use what you send to improve its
models. Choose Claude before working on anything private. The NVIDIA key is encrypted by Windows for your user. The log in
`%APPDATA%\NUBI` keeps errors, not your requests. `artists.txt` next to it lists the artists you played, only to help
the speech model spell them: it stays on your PC, and you can delete it.

## Updates

NUBI looks for a new version on this repository's releases when it starts and every six hours, and changes over while
you aren't using it. The download has to match the checksum GitHub publishes. If the new version doesn't start, the old
one comes back. You can turn this off in **Look → Automatic updates**, or check by hand from the right-click menu.

To publish one: raise `version` in `Cargo.toml`, add a section to `CHANGELOG.md`, push, then
**Actions → build → Run workflow**.

## Something doesn't work?

Right-click NUBI, **Copy diagnostics**, and paste the result in an issue. It holds no key and nothing you asked for.

## Development

```
cargo build --release                          # on Windows, with CMake and LLVM installed
cargo test --release                           # anywhere: pretend desktop, Claude and NVIDIA
cargo run --release --example states           # draws every state to a picture
scripts/build-windows.sh                       # the exe, from Linux with MinGW
```

NUBI is an independent project, not affiliated with Anthropic, NVIDIA or Apple. Ideas from
[OpenUltron](https://github.com/codeWithNitish01/OpenUltron); the code is written from scratch.

## License

[MIT](LICENSE) © 2026 Federico Musso (numbfede). The Inter typeface is under the [SIL Open Font License](assets/OFL.txt).

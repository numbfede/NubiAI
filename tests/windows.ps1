# The whole of NUBI on a real Windows, with a pretend Spotify and a pretend NVIDIA. Usage: windows.ps1 <folder with NUBI.exe and fake_player.exe>
param([string]$from)
$ErrorActionPreference = "Stop"
$dir = "$env:APPDATA\NUBI"; $log = "$env:TEMP\player.txt"; $bad = 0
$nubi = (Get-ChildItem $from -Recurse -Filter NUBI.exe)[0].FullName
New-Item -ItemType Directory -Force "$env:TEMP\sp", $dir | Out-Null
Copy-Item (Get-ChildItem $from -Recurse -Filter fake_player.exe)[0].FullName "$env:TEMP\sp\Spotify.exe" -Force
Remove-Item $log -ErrorAction SilentlyContinue
'{"brain":"fast","fast_url":"http://127.0.0.1:8099/v1","language":"it","welcomed":true,"hands_free":false,"auto_update":false}' | Set-Content "$dir\config.json"
$env:NVIDIA_API_KEY = "nvapi-test"
Start-Process python -ArgumentList "$PSScriptRoot\fake_nvidia.py" -RedirectStandardOutput "$env:TEMP\nv.txt" -WindowStyle Hidden
$player = Start-Process "$env:TEMP\sp\Spotify.exe" -PassThru
Get-Process notepad -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Process notepad
Start-Sleep 5

# (Start-Process -Wait would also wait for whatever NUBI opens)
function Run($what) { $p = Start-Process $nubi -ArgumentList $what -PassThru; if (-not $p.WaitForExit(90000)) { $p.Kill(); "TOO SLOW: $what" } }
function Ask($text) {
  Clear-Content $log -ErrorAction SilentlyContinue; Remove-Item "$dir\ask.txt" -ErrorAction SilentlyContinue
  $t = Measure-Command { Run "--ask $text" | Out-Host }
  $script:took = $t.TotalSeconds
  $script:said = if (Test-Path "$dir\ask.txt") { (Get-Content "$dir\ask.txt" -Encoding utf8) -join "`n" } else { "" }
  $script:did = if (Test-Path $log) { (Get-Content $log -Encoding utf8) -join "`n" } else { "" }
  "`n### $text  ($([math]::Round($took, 1)) s)"; $said; "--- player"; $did
}
function Must($what, $ok) { if ($ok) { "  ok    $what" } else { "  WRONG $what"; $script:bad++ } }

Ask "manda avanti la canzone da spotify"
Must "skips exactly one song" (([regex]::Matches($did, "PLAYING")).Count -eq 1 -and $did -match "Bohemian")
Must "says it is done, and what plays" ($said -match "OK (Ecco f|F)atto! .*Bohemian Rhapsody")
Ask "riproduci siri di das supreme"
Must "plays the song" ($did -match "PLAYING SIRI" -and $did -match "search siri das supreme")
Must "says what plays" ($said -match "OK (Ecco f|F)atto! Ora suona .*SIRI.* thasup")
Must "types only in the search box" ($did -notmatch "stray")
Ask "metti in pausa spotify"
Must "pauses" ($did -match "PAUSED" -and $said -match "OK .*pausa")
Ask "riprendi la musica"
Must "plays again" ($did -match "PLAYING" -and $said -match "OK")
Ask "riproduci una cosa introvabile su spotify"
Must "doesn't claim a song that never started" ($said -match "OK Non ho trovato" -and $did -notmatch "PLAYING")
# out of sight, with Notepad in front
Add-Type -Name W -Namespace U -MemberDefinition '[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c); [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);'
$player.Refresh(); [U.W]::ShowWindow($player.MainWindowHandle, 6) | Out-Null; Start-Sleep 1
Ask "salta questa canzone su spotify"
Must "skips with Spotify minimized, and leaves it there" (([regex]::Matches($did, "PLAYING")).Count -eq 1 -and [U.W]::IsIconic($player.MainWindowHandle))
Ask "apri spotify e metti siri di tha supreme"
Must "finds a song with Spotify minimized" ($did -match "PLAYING SIRI" -and $said -match "OK (Ecco f|F)atto! Ora suona .*SIRI")
$pad = (Get-Process notepad)[0]; [U.W]::ShowWindow($pad.MainWindowHandle, 6) | Out-Null; Start-Sleep 1 # minimized too
Ask "scrivi latte nel blocco note"
Must "a silent model and an answer without an end cost little time" ($took -lt 12)
Must "says it is done" ($said -match "OK (Ecco f|F)atto! Ho scritto latte")
Run "--look notepad"
$note = (Get-Content "$dir\look.txt" -Encoding utf8) -join "`n"
Must "wrote it once, in Notepad" ($note -match '"latte"' -and $note -notmatch "lattelatte" -and $did -notmatch "stray")
if ($bad) { $note }
# closed: NUBI has to start it, wait for it, and only then search
Stop-Process $player; Start-Sleep 1
$lnk = (New-Object -ComObject WScript.Shell).CreateShortcut("$env:APPDATA\Microsoft\Windows\Start Menu\Programs\Spotify.lnk")
$lnk.TargetPath = "$env:TEMP\sp\Spotify.exe"; $lnk.Save(); Start-Sleep 6
Ask "fammi sentire siri di tha supreme su spotify"
Must "starts Spotify and plays the song" ($did -match "PLAYING SIRI" -and $said -match "OK (Ecco f|F)atto! Ora suona .*SIRI")
"`n--- nubi.log"; Get-Content "$dir\nubi.log" -ErrorAction SilentlyContinue; "--- requests"; Get-Content "$env:TEMP\nv.txt"
Get-Process Spotify -ErrorAction SilentlyContinue | Stop-Process
Remove-Item "$dir\config.json"; Remove-Item Env:NVIDIA_API_KEY
if ($bad) { throw "$bad checks failed" }

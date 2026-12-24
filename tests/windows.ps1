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
Start-Process notepad
Start-Sleep 5

function Ask($text) {
  Clear-Content $log -ErrorAction SilentlyContinue; Remove-Item "$dir\ask.txt" -ErrorAction SilentlyContinue
  $t = Measure-Command { Start-Process $nubi -ArgumentList "--ask $text" -Wait }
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
Ask "scrivi latte nel blocco note"
Must "a silent model and an answer without an end cost little time" ($took -lt 12)
Must "says it is done" ($said -match "OK (Ecco f|F)atto! Ho scritto latte")
Start-Process $nubi -ArgumentList "--look notepad" -Wait
$note = (Get-Content "$dir\look.txt" -Encoding utf8) -join "`n"
Must "wrote it once, in Notepad" ($note -match '"latte"' -and $note -notmatch "lattelatte" -and $did -notmatch "stray")
if ($bad) { $note }
"`n--- nubi.log"; Get-Content "$dir\nubi.log" -ErrorAction SilentlyContinue; "--- requests"; Get-Content "$env:TEMP\nv.txt"
Stop-Process $player -ErrorAction SilentlyContinue
Remove-Item "$dir\config.json"; Remove-Item Env:NVIDIA_API_KEY
if ($bad) { throw "$bad checks failed" }

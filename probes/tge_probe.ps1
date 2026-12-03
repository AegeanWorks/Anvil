param([string]$Model = 'E:\CodingWorkspace\AI-Models\Anvil-Models\adopt-current.gguf', [int]$Tokens = 48)
# Anvil command-probe adapter for Aegean TGE. Anvil supplies the item prompt in
# ANVIL_PROMPT; this script applies the SmolLM2 chat template, runs one greedy
# decode and prints the {"text","tok_s"} shape Anvil grades.
# Escaping is deliberately Anvil-compatible: its minimal JSON reader accepts
# \" \\ \/ \b \f \n \r \t and, since ADR-191, \uXXXX (with surrogate pairs),
# so non-ASCII output is safe; this escaper passes it through as raw UTF-8.
$ErrorActionPreference = 'Stop'
$Tge = 'E:\CodingWorkspace\ProgramFiles\AIKit\projects\aegean-tge\build\release\bin\tge.exe'
function Esc-Anvil([string]$Value) {
  $out = [System.Text.StringBuilder]::new()
  foreach ($ch in $Value.ToCharArray()) {
    $code = [int]$ch
    if ($ch -eq '"') { [void]$out.Append('\"') }
    elseif ($ch -eq '\') { [void]$out.Append('\\') }
    elseif ($code -eq 10) { [void]$out.Append('\n') }
    elseif ($code -eq 13) { [void]$out.Append('\r') }
    elseif ($code -eq 9) { [void]$out.Append('\t') }
    elseif ($code -lt 32) { [void]$out.Append(' ') }
    else { [void]$out.Append($ch) }
  }
  $out.ToString()
}
$prompt = $env:ANVIL_PROMPT
if (-not $prompt) { $prompt = '' }
$wrapped = "<|im_start|>user" + [char]10 + $prompt + "<|im_end|>" + [char]10 + "<|im_start|>assistant" + [char]10
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("tge-probe-$PID.txt")
try {
  [System.IO.File]::WriteAllText($tmp, $wrapped, [System.Text.UTF8Encoding]::new($false))
  $previous = $ErrorActionPreference
  $ErrorActionPreference = 'Continue'
  try { $raw = & $Tge generate --model $Model --prompt-file $tmp --n $Tokens --threads 8 --text 2>&1 | ForEach-Object { "$_" } }
  finally { $ErrorActionPreference = $previous }
  $joined = $raw -join [Environment]::NewLine
  $textMatch = [regex]::Match($joined, '(?ms)^text\s*:\s*(.*)$')
  $text = if ($textMatch.Success) { $textMatch.Groups[1].Value.TrimEnd() } else { '' }
  $speed = 0.0
  $decode = [regex]::Match($joined, 'decode\s*:\s*\d+ tokens in [\d.]+ ms \(([\d.]+) tok/s\)')
  if ($decode.Success) { $speed = [double]::Parse($decode.Groups[1].Value, [System.Globalization.CultureInfo]::InvariantCulture) }
  else {
    $prefill = [regex]::Match($joined, 'prefill\s*:\s*\d+ tokens in [\d.]+ ms \(([\d.]+) tok/s\)')
    if ($prefill.Success) { $speed = [double]::Parse($prefill.Groups[1].Value, [System.Globalization.CultureInfo]::InvariantCulture) }
  }
  $s = $speed.ToString([System.Globalization.CultureInfo]::InvariantCulture)
  [Console]::Out.Write('{"text":"' + (Esc-Anvil $text) + '","tok_s":' + $s + '}')
} finally {
  Remove-Item $tmp -ErrorAction SilentlyContinue
}

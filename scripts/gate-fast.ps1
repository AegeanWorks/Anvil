param(
  [string]$CandidateName = 'wave-nc1-base-l2-row3-scale05.gguf',
  [string]$OutName = 'runs/modelwaves/nc1-fast-gate.json',
  [switch]$SaveBaseline,
  [switch]$Persistent,
  [switch]$NoPersistent,
  [switch]$NoOverlap
)
. scripts/lib.ps1
$base = Join-Path $ModelsDir 'base-smollm2-135m-instruct-q8_0.gguf'
$cand = Join-Path $ModelsDir $CandidateName
$cache = Join-Path $Root 'runs\modelwaves\baseline-cache.json'
$gradingArgs = @('--grader','node probes/grade_checks.mjs','--rust-grading')
if (-not $NoPersistent) { $gradingArgs += @('--persistent-grading','--batch-grading'); if (-not $NoOverlap) { $gradingArgs += @('--overlap-grading') } } else { $gradingArgs += @('--batch-grading') }
$p1 = $null
if ($SaveBaseline) { $p1 = Start-Llama $base $IncumbentPort -Threads 8 -SlotCount 1 }
$p2 = Start-Llama $cand $CandidatePort -Threads 8 -SlotCount 1
try {
  $before = "http://127.0.0.1:$IncumbentPort/v1/chat/completions"
  $after = "http://127.0.0.1:$CandidatePort/v1/chat/completions"
  $mode = if ($SaveBaseline) { @('--before-http',$before,'--save-baseline',$cache) } else { @('--before-http',$before,'--reuse-before',$cache) }
  $out = Join-Path $Root $OutName
  Invoke-Anvil (@('gate','--exams','exam/v4-split') + $mode + @('--after-http',$after) + $gradingArgs + @('--jobs','1','--baseline-model',$base,'--out',$out,'--timeout-ms','300000')) | Select-Object -Last 2
  $r = Get-Content $out -Raw | ConvertFrom-Json
  Write-Output ("FAST_GATE baseline_source={0} verdict={1} pooled_p={2} items={3} complete={4}" -f $r.baseline_source,$r.verdict,$r.pooled_p,$r.items,$r.complete)
  foreach ($c in $r.categories) { Write-Output ("FAST_CAT {0} n={1} before={2} after={3} delta={4}" -f $c.category,$c.n,$c.before_pass,$c.after_pass,$c.delta_pp) }
  foreach ($c in $r.category_p) { Write-Output ("FAST_P {0} p={1}" -f $c.category,$c.p) }
} finally {
  if ($p1) { Stop-Llama $p1 }
  Stop-Llama $p2
}

# Compares two 32-bit float WAV renders sample by sample.
#
#   powershell -ExecutionPolicy Bypass -File compare-wavs.ps1 a.wav b.wav
#
# Says whether the audio is identical, and if not, where the first different
# sample is and how many differ, so that a difference of one unit in the last
# place can be told from a different sound (TECH_DEBT item 42).
param([Parameter(Mandatory)][string]$A, [Parameter(Mandatory)][string]$B)

function Read-DataChunk([string]$path) {
    $bytes = [System.IO.File]::ReadAllBytes($path)
    if ([System.Text.Encoding]::ASCII.GetString($bytes, 0, 4) -ne 'RIFF') { throw "$path is not a WAV file" }
    $pos = 12; $format = $null
    while ($pos + 8 -le $bytes.Length) {
        $id = [System.Text.Encoding]::ASCII.GetString($bytes, $pos, 4)
        $size = [BitConverter]::ToUInt32($bytes, $pos + 4)
        if ($id -eq 'fmt ') { $format = [BitConverter]::ToUInt16($bytes, $pos + 8), [BitConverter]::ToUInt16($bytes, $pos + 10), [BitConverter]::ToUInt16($bytes, $pos + 22) }
        if ($id -eq 'data') {
            $length = [Math]::Min([int64]$size, $bytes.Length - $pos - 8)
            return @{ Bytes = $bytes; Start = $pos + 8; Length = $length; Format = $format }
        }
        $pos += 8 + $size + ($size % 2)
    }
    throw "$path has no data chunk"
}

$x = Read-DataChunk $A; $y = Read-DataChunk $B
Write-Host "format A (tag, channels, bits): $($x.Format -join ', ')   B: $($y.Format -join ', ')"
if ($x.Format[0] -ne 3 -or $x.Format[2] -ne 32 -or $y.Format[0] -ne 3 -or $y.Format[2] -ne 32) {
    Write-Warning 'Both files should be 32-bit float WAV (render format 32-bit FP).'
}
if ($x.Length -ne $y.Length) { Write-Host "lengths differ: $($x.Length) and $($y.Length) bytes of audio" }
$frames = [int]([Math]::Min($x.Length, $y.Length) / 4)
$different = 0; $first = -1; $largest = 0.0
for ($i = 0; $i -lt $frames; $i++) {
    $p = [BitConverter]::ToSingle($x.Bytes, $x.Start + 4 * $i)
    $q = [BitConverter]::ToSingle($y.Bytes, $y.Start + 4 * $i)
    if ([BitConverter]::SingleToInt32Bits($p) -ne [BitConverter]::SingleToInt32Bits($q)) {
        $different++
        if ($first -lt 0) { $first = $i }
        $d = [Math]::Abs([double]$p - [double]$q)
        if ($d -gt $largest) { $largest = $d }
    }
}
if ($different -eq 0 -and $x.Length -eq $y.Length) { Write-Host 'IDENTICAL: every sample is the same, bit for bit.' }
else {
    $seconds = if ($first -ge 0) { '{0:N2}' -f ($first / ($x.Format[1] * 44100.0)) } else { '-' }
    Write-Host "DIFFERENT: $different of $frames samples differ; the first is sample $first (about $seconds s at 44.1 kHz); the largest difference is $largest."
}

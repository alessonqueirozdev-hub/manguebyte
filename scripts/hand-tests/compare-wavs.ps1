# Compares two 32-bit float WAV renders sample by sample.
#
#   powershell -ExecutionPolicy Bypass -File compare-wavs.ps1 a.wav b.wav
#
# Says whether the audio is identical, and if not, where the first different
# sample is and how many differ, so that a difference of one unit in the last
# place can be told from a different sound (TECH_DEBT item 42).
param([Parameter(Mandatory)][string]$A, [Parameter(Mandatory)][string]$B)

Add-Type -TypeDefinition @"
public static class WavDiff {
    // The number of samples that differ in their bits, the index of the first,
    // and the largest difference in value.
    public static double[] Compare(byte[] a, int startA, byte[] b, int startB, int samples) {
        double different = 0, first = -1, largest = 0;
        for (int i = 0; i < samples; i++) {
            int p = System.BitConverter.ToInt32(a, startA + 4 * i);
            int q = System.BitConverter.ToInt32(b, startB + 4 * i);
            if (p != q) {
                different++;
                if (first < 0) first = i;
                double d = System.Math.Abs((double)System.BitConverter.ToSingle(a, startA + 4 * i)
                                         - (double)System.BitConverter.ToSingle(b, startB + 4 * i));
                if (d > largest) largest = d;
            }
        }
        return new double[] { different, first, largest };
    }
}
"@

function Read-DataChunk([string]$path) {
    $bytes = [System.IO.File]::ReadAllBytes($path)
    if ([System.Text.Encoding]::ASCII.GetString($bytes, 0, 4) -ne 'RIFF') { throw "$path is not a WAV file" }
    $pos = 12; $format = $null
    while ($pos + 8 -le $bytes.Length) {
        $id = [System.Text.Encoding]::ASCII.GetString($bytes, $pos, 4)
        $size = [BitConverter]::ToUInt32($bytes, $pos + 4)
        if ($id -eq 'fmt ') {
            # tag, channels, rate, bits
            $format = @([int][BitConverter]::ToUInt16($bytes, $pos + 8), [int][BitConverter]::ToUInt16($bytes, $pos + 10),
                        [int][BitConverter]::ToUInt32($bytes, $pos + 12), [int][BitConverter]::ToUInt16($bytes, $pos + 22))
        }
        if ($id -eq 'data') {
            $length = [Math]::Min([int64]$size, $bytes.Length - $pos - 8)
            return @{ Bytes = $bytes; Start = [int]($pos + 8); Length = [int64]$length; Format = $format }
        }
        $pos += 8 + $size + ($size % 2)
    }
    throw "$path has no data chunk"
}

$x = Read-DataChunk $A; $y = Read-DataChunk $B
Write-Host "format A (tag, channels, rate, bits): $($x.Format -join ', ')   B: $($y.Format -join ', ')"
if ($x.Format[0] -ne 3 -or $x.Format[3] -ne 32 -or $y.Format[0] -ne 3 -or $y.Format[3] -ne 32) {
    Write-Warning 'Both files should be 32-bit float WAV (render format 32-bit FP).'
}
if ($x.Length -ne $y.Length) { Write-Host "lengths differ: $($x.Length) and $($y.Length) bytes of audio" }
$samples = [int]([Math]::Min($x.Length, $y.Length) / 4)
$result = [WavDiff]::Compare($x.Bytes, $x.Start, $y.Bytes, $y.Start, $samples)
$different = [int64]$result[0]; $first = [int64]$result[1]; $largest = $result[2]
if ($different -eq 0 -and $x.Length -eq $y.Length) { Write-Host 'IDENTICAL: every sample is the same, bit for bit.' }
else {
    $at = '-'
    if ($first -ge 0) { $at = '{0:N2} s' -f ($first / $x.Format[1] / $x.Format[2]) }
    Write-Host "DIFFERENT: $different of $samples samples differ; the first is sample $first (at $at); the largest difference is $largest."
}

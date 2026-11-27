$ErrorActionPreference = 'Stop'
try {
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
    $OutputEncoding = [System.Text.Encoding]::UTF8
} catch {}

$sb = 0
try { if (Confirm-SecureBootUEFI) { $sb = 1 } } catch {}
$uefi = 0
try {
    if ((bcdedit /enum '{current}' 2>$null | Out-String) -match 'winload\.efi') { $uefi = 1 }
} catch {}
$bl = 0
try { if ((Get-BitLockerVolume -MountPoint 'C:').ProtectionStatus -eq 'On') { $bl = 1 } } catch {}

$c = Get-Partition -DriveLetter C
$d = Get-Disk -Number $c.DiskNumber
$gpt = 0
if ($d.PartitionStyle -eq 'GPT') { $gpt = 1 }

$min = 0
try {
    $min = [int64](Get-PartitionSupportedSize -DiskNumber $c.DiskNumber -PartitionNumber $c.PartitionNumber).SizeMin
} catch {}

# 系统盘上可压缩的固定卷：盘符:可压缩GiB:总GiB
$vols = @()
foreach ($p in (Get-Partition -DiskNumber $c.DiskNumber | Sort-Object Offset)) {
    if (-not $p.DriveLetter) { continue }
    $v = Get-Volume -DriveLetter $p.DriveLetter -ErrorAction SilentlyContinue
    if (-not $v -or $v.DriveType -ne 'Fixed') { continue }
    if ($v.FileSystem -notin @('NTFS', 'ReFS')) { continue }
    try {
        $s = Get-PartitionSupportedSize -DiskNumber $c.DiskNumber -PartitionNumber $p.PartitionNumber
        $can = [Math]::Round(([int64]$p.Size - [int64]$s.SizeMin) / 1GB, 1)
        $size = [Math]::Round([int64]$p.Size / 1GB, 1)
        $vols += ('{0}:{1}:{2}' -f $p.DriveLetter, $can, $size)
    } catch {}
}

Write-Output "disk=$($c.DiskNumber)"
Write-Output "gpt=$gpt"
Write-Output "c_size=$([int64]$c.Size)"
Write-Output "c_min=$min"
Write-Output "vols=$($vols -join ',')"
Write-Output "secure_boot=$sb"
Write-Output "uefi=$uefi"
Write-Output "bitlocker=$bl"
Write-Output "model=$($d.FriendlyName)"

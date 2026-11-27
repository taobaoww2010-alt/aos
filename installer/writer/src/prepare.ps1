$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
# 输出统一为 UTF-8，避免 GUI 里中文乱码
try {
    [Console]::OutputEncoding = [System.Text.Encoding]::UTF8
    $OutputEncoding = [System.Text.Encoding]::UTF8
} catch {}

$SPACE = [int64]$env:AOS_SPACE_BYTES
$TEMP = [int64]$env:AOS_TEMP_BYTES
if ($SPACE -le 0 -or $TEMP -le 0) {
    Write-Output 'error=缺少空间参数'
    exit 1
}

function AlignDown([int64]$v, [int64]$a) {
    return [int64]([Math]::Floor($v / $a) * $a)
}

try {
    $c = Get-Partition -DriveLetter C
    $disk = Get-Disk -Number $c.DiskNumber
    if ($disk.PartitionStyle -ne 'GPT') { throw '系统盘不是 GPT 分区表，无法安全调整' }

    $sector = [int64]$disk.LogicalSectorSize
    if ($sector -le 0) { $sector = 512 }
    $align = [int64](1MB)
    $diskSize = [int64]$disk.Size
    $usableEnd = $diskSize - $align
    $need = $SPACE + $TEMP

    # 清掉上次失败留下的 AOSLIVE 临时分区，保证重试从干净的空闲区开始
    $parts = @(Get-Partition -DiskNumber $disk.Number | Sort-Object Offset)
    $stale = @()
    foreach ($p in $parts) {
        if (-not $p.DriveLetter) { continue }
        $v = Get-Volume -DriveLetter $p.DriveLetter -ErrorAction SilentlyContinue
        if ($v -and $v.FileSystemLabel -eq 'AOSLIVE') { $stale += $p }
    }
    foreach ($p in $stale) {
        Remove-Partition -DiskNumber $disk.Number -PartitionNumber $p.PartitionNumber -Confirm:$false
    }
    if ($stale.Count -gt 0) {
        Start-Sleep -Milliseconds 800
        $parts = @(Get-Partition -DiskNumber $disk.Number | Sort-Object Offset)
    }

    # 候选卷：系统盘上、有盘符、固定磁盘、NTFS/ReFS
    $cands = @()
    foreach ($p in $parts) {
        if (-not $p.DriveLetter) { continue }
        $vol = Get-Volume -DriveLetter $p.DriveLetter -ErrorAction SilentlyContinue
        if (-not $vol -or $vol.DriveType -ne 'Fixed') { continue }
        if ($vol.FileSystem -notin @('NTFS', 'ReFS')) { continue }

        $nextStart = $usableEnd
        foreach ($q in $parts) {
            $qo = [int64]$q.Offset
            if ($qo -ge ([int64]$p.Offset + [int64]$p.Size) -and $qo -lt $nextStart) { $nextStart = $qo }
        }
        $gap = $nextStart - ([int64]$p.Offset + [int64]$p.Size)

        try {
            $min = [int64](Get-PartitionSupportedSize -DiskNumber $disk.Number -PartitionNumber $p.PartitionNumber).SizeMin
        } catch {
            continue
        }
        $shrinkable = [int64]$p.Size - $min
        if ($shrinkable -lt 0) { $shrinkable = 0 }
        $delta = $need - $gap
        if ($delta -lt 0) { $delta = 0 }
        $cands += [pscustomobject]@{
            Letter     = [string]$p.DriveLetter
            Part       = $p.PartitionNumber
            Offset     = [int64]$p.Offset
            Size       = [int64]$p.Size
            Min        = $min
            Gap        = $gap
            Delta      = $delta
            Shrinkable = $shrinkable
        }
    }
    if ($cands.Count -eq 0) { throw '系统盘上没有可调整的 NTFS 分区' }

    $usable = @($cands | Where-Object { $_.Delta -le $_.Shrinkable })
    if ($usable.Count -eq 0) {
        $info = ($cands | ForEach-Object {
            "$($_.Letter) 盘可压缩 $([Math]::Round($_.Shrinkable / 1GB, 1)) GiB"
        }) -join '，'
        $want = [Math]::Ceiling($need / 1GB)
        throw "系统盘上可压缩空间不足：$info；AOS 需要约 $want GiB。请清理 C 盘/D 盘，或改用 U 盘安装（D 盘若是独立硬盘，暂不支持）。"
    }

    # 优先用 C 盘；C 盘不够时用最靠后的卷（通常是 D 盘）
    $pick = $usable | Where-Object { $_.Letter -eq 'C' } | Select-Object -First 1
    if (-not $pick) { $pick = $usable | Sort-Object Offset | Select-Object -Last 1 }

    # 分区变更前暂停选中卷的 BitLocker；Windows 下次启动会自动恢复
    try {
        $bv = Get-BitLockerVolume -MountPoint "$($pick.Letter):" -ErrorAction Stop
        if ($bv.ProtectionStatus -eq 'On') {
            Suspend-BitLocker -MountPoint "$($pick.Letter):" -RebootCount 2 -Confirm:$false -ErrorAction Stop | Out-Null
            Write-Output 'bitlocker=suspended'
        } else {
            Write-Output 'bitlocker=off'
        }
    } catch {
        try {
            manage-bde -protectors -disable "$($pick.Letter):" -rebootcount 2 | Out-Null
            Write-Output 'bitlocker=suspended-manage-bde'
        } catch {
            Write-Output 'bitlocker=unknown'
        }
    }

    $shrunk = 0
    if ($pick.Delta -gt 0) {
        $newSize = AlignDown ($pick.Size - $pick.Delta) $align
        if ($newSize -lt $pick.Min) { throw '压缩后分区小于允许的最小值' }
        Resize-Partition -DiskNumber $disk.Number -PartitionNumber $pick.Part -Size $newSize
        $shrunk = $pick.Size - $newSize
        Start-Sleep -Milliseconds 800
    }

    # 压缩后重新计算该分区右侧的空闲区
    $p = Get-Partition -DiskNumber $disk.Number -PartitionNumber $pick.Part
    $regionStart = [int64]$p.Offset + [int64]$p.Size
    $nextStart = $usableEnd
    foreach ($q in @(Get-Partition -DiskNumber $disk.Number)) {
        $qo = [int64]$q.Offset
        if ($qo -ge $regionStart -and $qo -lt $nextStart) { $nextStart = $qo }
    }
    if (($nextStart - $regionStart) -lt $need) { throw '压缩后空闲空间仍不足' }

    $tempOffset = AlignDown ($nextStart - $TEMP) $align
    $tempSize = $nextStart - $tempOffset
    $freeSize = $tempOffset - $regionStart
    if ($freeSize -lt $SPACE) { throw '预留的 AOS 空间不足' }

    $np = New-Partition -DiskNumber $disk.Number -Offset $tempOffset -Size $tempSize -AssignDriveLetter
    Start-Sleep -Milliseconds 600
    $np = Get-Partition -DiskNumber $disk.Number -PartitionNumber $np.PartitionNumber
    if (-not $np.DriveLetter) {
        Add-PartitionAccessPath -DiskNumber $disk.Number -PartitionNumber $np.PartitionNumber -AssignDriveLetter -PassThru | Out-Null
        Start-Sleep -Milliseconds 600
        $np = Get-Partition -DiskNumber $disk.Number -PartitionNumber $np.PartitionNumber
    }
    $drive = $np.DriveLetter
    if (-not $drive) { throw '临时分区没有分配到盘符' }

    Format-Volume -DriveLetter $drive -FileSystem FAT32 -NewFileSystemLabel 'AOSLIVE' -Confirm:$false -Force | Out-Null
    Start-Sleep -Milliseconds 600

    # ESP：固件默认引导路径所在分区；写 \EFI\BOOT\BOOTX64.EFI 与 NVRAM 项都要用它
    $esp = @(Get-Partition -DiskNumber $disk.Number |
        Where-Object { $_.GptType -eq '{c12a7328-f81f-11d2-ba4b-00a0c93ec93b}' }) | Select-Object -First 1
    if (-not $esp) { throw '系统盘上没有 EFI 系统分区（ESP）' }
    if (-not $esp.Guid) { throw '无法读取 ESP 分区 GUID' }
    $espVol = Get-Volume -Partition $esp -ErrorAction SilentlyContinue
    if ($espVol -and $espVol.FileSystem -and $espVol.FileSystem -ne 'FAT32') {
        throw "ESP 文件系统是 $($espVol.FileSystem)，需要 FAT32"
    }
    $espFree = if ($espVol) { [int64]$espVol.SizeRemaining } else { 0 }
    if ($espVol -and $espFree -lt 32MB) {
        throw "ESP 剩余空间只有 $([Math]::Round($espFree / 1MB)) MB，至少需要 32 MB"
    }

    Write-Output "esp_part=$($esp.PartitionNumber)"
    Write-Output "esp_offset=$([int64]$esp.Offset)"
    Write-Output "esp_size=$([int64]$esp.Size)"
    Write-Output "esp_guid=$($esp.Guid)"
    Write-Output "sector=$sector"
    Write-Output "source=$($pick.Letter)"
    Write-Output "disk=$($disk.Number)"
    Write-Output "drive=$drive"
    Write-Output "free_start=$([int64]($regionStart / $sector))"
    Write-Output "free_size=$([int64]($freeSize / $sector))"
    Write-Output "shrunk=$shrunk"
    Write-Output "c_size=$([int64]$p.Size)"
    Write-Output 'ok=1'
} catch {
    Write-Output "error=$($_.Exception.Message)"
    exit 1
}

<#
.SYNOPSIS
    从 fork 的 fork-latest 预发布 Release 下载 daozai.exe，并更新本地安装。

.DESCRIPTION
    默认下载地址：
    https://github.com/SHERfourteen/xiaotang-daozai/releases/download/fork-latest/daozai.exe
    仅支持 https://github.com/ 开头的地址。

    下载后会校验文件大小（必须大于 20MB）和 MZ 文件头，并与安装目录中的
    daozai.exe 比较 SHA256。需要更新时只结束 Path 位于安装目录内的 daozai
    进程，备份旧文件后覆盖、校验；失败时自动用备份还原。
    日志追加到 <InstallDir>\backup\update-local.log（仅实际更新时写入）。

.PARAMETER InstallDir
    岛仔安装目录。默认：$env:LOCALAPPDATA\Programs\Daozai

.PARAMETER ReleaseUrl
    下载地址，必须以 https://github.com/ 开头。

.PARAMETER CheckOnly
    只下载、校验并比较 SHA256，不替换文件、不结束或重启进程、不写入安装目录。

.PARAMETER NoRestart
    更新完成后不自动启动新版 daozai.exe。
#>
[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'Programs\Daozai'),
    [string]$ReleaseUrl = 'https://github.com/SHERfourteen/xiaotang-daozai/releases/download/fork-latest/daozai.exe',
    [switch]$CheckOnly,
    [switch]$NoRestart
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$script:UpdateLogPath = $null

function Write-UpdateLog {
    param([string]$Message)
    $line = '[{0}] {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Message
    if ($script:UpdateLogPath) {
        Add-Content -LiteralPath $script:UpdateLogPath -Value $line -Encoding UTF8 -ErrorAction Stop
    }
    Write-Host $Message
}

function Get-Sha256 {
    param([string]$Path)
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256 -ErrorAction Stop).Hash.ToLowerInvariant()
}

function Assert-ReleaseUrl {
    param([string]$Url)
    if (-not $Url.StartsWith('https://github.com/', [StringComparison]::OrdinalIgnoreCase)) {
        throw "ReleaseUrl 必须以 https://github.com/ 开头，已拒绝：$Url"
    }
}

function Get-DaozaiProcessesInDirectory {
    param([string]$DirectoryPrefix)
    $matched = @()
    $processes = @(Get-Process -Name 'daozai' -ErrorAction SilentlyContinue)
    foreach ($proc in $processes) {
        $processPath = $null
        try {
            $processPath = $proc.Path
        } catch {
            $processPath = $null
        }
        if ([string]::IsNullOrWhiteSpace($processPath)) {
            continue
        }

        $fullProcessPath = $null
        try {
            $fullProcessPath = [IO.Path]::GetFullPath($processPath)
        } catch {
            continue
        }

        if ($fullProcessPath.StartsWith($DirectoryPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            $matched += $proc
        }
    }
    return $matched
}

function Stop-DaozaiProcesses {
    param([object[]]$Processes)
    foreach ($proc in $Processes) {
        $processId = $proc.Id
        $processPath = $null
        try {
            $processPath = $proc.Path
        } catch {
            $processPath = $null
        }

        $exited = $false
        try {
            if ($proc.HasExited) {
                $exited = $true
            } elseif ($proc.CloseMainWindow()) {
                Write-UpdateLog "正在请求 daozai 正常退出（PID $processId）：$processPath"
                $exited = $proc.WaitForExit(5000)
            }
        } catch {
            $exited = $false
        }

        if (-not $exited) {
            try {
                if (-not $proc.HasExited) {
                    Write-UpdateLog "正常退出未完成，强制结束 daozai（PID $processId）。"
                    Stop-Process -Id $processId -Force -ErrorAction Stop
                    [void]$proc.WaitForExit(5000)
                }
            } catch {
                # 进程可能刚好已经退出，下面统一复查。
            }

            if (Get-Process -Id $processId -ErrorAction SilentlyContinue) {
                throw "无法结束 daozai 进程（PID $processId），请手动退出后重试。"
            }
            $exited = $true
        }

        if (-not $exited) {
            throw "daozai 进程（PID $processId）尚未退出，无法安全替换文件。"
        }
    }
}

try {
    if ([string]::IsNullOrWhiteSpace($InstallDir)) {
        throw 'InstallDir 不能为空。'
    }
    Assert-ReleaseUrl -Url $ReleaseUrl

    $installDirFull = [IO.Path]::GetFullPath($InstallDir)
    $installDirTrimmed = $installDirFull
    while ($installDirTrimmed.EndsWith('\') -or $installDirTrimmed.EndsWith('/')) {
        $installDirTrimmed = $installDirTrimmed.Substring(0, $installDirTrimmed.Length - 1)
    }
    $installPrefix = $installDirTrimmed + '\'
    $installedPath = Join-Path $installDirFull 'daozai.exe'
    $backupDir = Join-Path $installDirFull 'backup'

    if ($CheckOnly) {
        Write-Host "仅检查模式，安装目录：$installDirFull"
        Write-Host "下载地址：$ReleaseUrl"
    } else {
        New-Item -ItemType Directory -Path $backupDir -Force | Out-Null
        $script:UpdateLogPath = Join-Path $backupDir 'update-local.log'
        Write-UpdateLog '=== 开始检查并更新 fork 版本 ==='
        Write-UpdateLog "安装目录：$installDirFull"
        Write-UpdateLog "下载地址：$ReleaseUrl"
    }

    $tempBase = $env:TEMP
    if ([string]::IsNullOrWhiteSpace($tempBase)) {
        $tempBase = [IO.Path]::GetTempPath()
    }
    $downloadDir = Join-Path $tempBase 'daozai-fork-update'
    New-Item -ItemType Directory -Path $downloadDir -Force | Out-Null
    $downloadPath = Join-Path $downloadDir 'daozai.exe'
    if (Test-Path -LiteralPath $downloadPath) {
        Remove-Item -LiteralPath $downloadPath -Force -ErrorAction Stop
    }

    Write-UpdateLog '正在下载 daozai.exe ...'
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        Invoke-WebRequest -Uri $ReleaseUrl -OutFile $downloadPath -UseBasicParsing -MaximumRedirection 10 -ErrorAction Stop
    } catch {
        throw "下载失败：$($_.Exception.Message)"
    }
    if (-not (Test-Path -LiteralPath $downloadPath -PathType Leaf)) {
        throw '下载完成但未找到临时文件。'
    }

    $downloadItem = Get-Item -LiteralPath $downloadPath -ErrorAction Stop
    if ($downloadItem.Length -le 20MB) {
        throw "下载文件大小异常（$($downloadItem.Length) 字节），必须大于 20MB。"
    }

    [byte[]]$header = @(0, 0)
    $stream = [IO.File]::OpenRead($downloadPath)
    try {
        [void]$stream.Read($header, 0, 2)
    } finally {
        $stream.Dispose()
    }
    if (($header[0] -ne 0x4D) -or ($header[1] -ne 0x5A)) {
        throw '下载文件不是有效的 Windows 可执行文件（缺少 MZ 文件头）。'
    }
    Write-UpdateLog "下载完成并通过基础校验：$($downloadItem.Length) 字节，文件头 MZ。"

    $newHash = Get-Sha256 -Path $downloadPath
    $hasInstalled = Test-Path -LiteralPath $installedPath -PathType Leaf
    $installedHash = $null
    if ($hasInstalled) {
        $installedHash = Get-Sha256 -Path $installedPath
        if ($installedHash -eq $newHash) {
            Write-UpdateLog "already up to date（已是最新版本）。SHA256：$newHash"
            exit 0
        }
        Write-UpdateLog "发现可用更新：当前 SHA256=$installedHash，新文件 SHA256=$newHash"
    } elseif ($CheckOnly) {
        Write-UpdateLog '未找到已安装的 daozai.exe。'
    } else {
        Write-UpdateLog '未找到已安装的 daozai.exe，将按全新安装处理。'
    }

    if ($CheckOnly) {
        if ($hasInstalled) {
            Write-UpdateLog '仅检查：发现可用更新，未替换文件，未结束或重启进程。'
        } else {
            Write-UpdateLog '仅检查：检测到可安装版本（当前未安装），未写入安装目录，未结束或重启进程。'
        }
        exit 0
    }

    $targetProcesses = @(Get-DaozaiProcessesInDirectory -DirectoryPrefix $installPrefix)
    if ($targetProcesses.Count -eq 0) {
        Write-UpdateLog '未发现正在运行的安装目录内 daozai 进程。'
    } else {
        Stop-DaozaiProcesses -Processes $targetProcesses
        Write-UpdateLog '安装目录内的 daozai 进程已结束。'
    }

    $backupPath = $null
    if ($hasInstalled) {
        $backupName = 'daozai-{0}.exe' -f (Get-Date -Format 'yyyyMMdd-HHmmss')
        $backupPath = Join-Path $backupDir $backupName
        Copy-Item -LiteralPath $installedPath -Destination $backupPath -Force -ErrorAction Stop
        $backupHash = Get-Sha256 -Path $backupPath
        if ($backupHash -ne $installedHash) {
            throw "备份校验失败：期望 $installedHash，实际 $backupHash。"
        }
        Write-UpdateLog "已备份当前版本：$backupPath"
    } else {
        Write-UpdateLog '当前未安装旧版本，跳过备份。'
    }

    try {
        Copy-Item -LiteralPath $downloadPath -Destination $installedPath -Force -ErrorAction Stop
        $installedAfterHash = Get-Sha256 -Path $installedPath
        if ($installedAfterHash -ne $newHash) {
            throw "新安装文件 SHA256 校验失败：期望 $newHash，实际 $installedAfterHash。"
        }
        Write-UpdateLog "新版本已覆盖安装并通过 SHA256 校验：$installedPath"

        if ($NoRestart) {
            Write-UpdateLog '已指定 -NoRestart，不自动启动新版本。'
        } else {
            $started = Start-Process -FilePath $installedPath -WorkingDirectory $installDirFull -PassThru -ErrorAction Stop
            Write-UpdateLog "已启动新版本 daozai.exe（PID $($started.Id)）。"
        }
    } catch {
        $failureMessage = $_.Exception.Message

        if ($backupPath -and (Test-Path -LiteralPath $backupPath -PathType Leaf)) {
            try {
                Copy-Item -LiteralPath $backupPath -Destination $installedPath -Force -ErrorAction Stop
                $restoredHash = Get-Sha256 -Path $installedPath
                if ($installedHash -and ($restoredHash -ne $installedHash)) {
                    throw "还原后的 SHA256 与更新前不一致：期望 $installedHash，实际 $restoredHash。"
                }
                Write-UpdateLog "更新失败，已用备份还原旧版本：$backupPath"
            } catch {
                $rollbackMessage = $_.Exception.Message
                throw "更新失败：$failureMessage；还原旧版本也失败：$rollbackMessage"
            }
            throw "更新失败，已还原旧版本：$failureMessage"
        }

        if (-not $hasInstalled -and (Test-Path -LiteralPath $installedPath -PathType Leaf)) {
            try {
                Remove-Item -LiteralPath $installedPath -Force -ErrorAction Stop
                Write-UpdateLog '更新失败，已移除未完成安装的新文件。'
            } catch {
                $cleanupMessage = $_.Exception.Message
                throw "更新失败：$failureMessage；清理未完成安装的新文件也失败：$cleanupMessage"
            }
        }
        throw "更新失败：$failureMessage"
    }

    Write-UpdateLog '更新完成。'
    exit 0
} catch {
    $errorMessage = $_.Exception.Message
    if ($script:UpdateLogPath) {
        try {
            $line = '[{0}] {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), "错误：$errorMessage"
            Add-Content -LiteralPath $script:UpdateLogPath -Value $line -Encoding UTF8 -ErrorAction Stop
        } catch {
            # 日志写入失败不应覆盖原始错误。
        }
    }
    Write-Host "错误：$errorMessage" -ForegroundColor Red
    exit 1
}

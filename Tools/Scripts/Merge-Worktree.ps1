<#
.SYNOPSIS
    一键安全合并隔离 git worktree（支持主仓 + client 子模块「先内后外」合并、自动处理分叉与 gitlink 冲突、验签后清理）。

.EXAMPLE
    # 交互式选择当前存在的 worktree 并一键合并 + 清理
    .\Tools\Scripts\Merge-Worktree.ps1

.EXAMPLE
    # 指定 worktree 路径先演练（不改动任何仓库状态）
    .\Tools\Scripts\Merge-Worktree.ps1 -WorktreePath ..\pvz-relay-fix-coop-sync-hud -DryRun

.EXAMPLE
    # 指定 worktree 合并并按「先内后外」推送远端
    .\Tools\Scripts\Merge-Worktree.ps1 -WorktreePath ..\pvz-relay-fix-coop-sync-hud -Push
#>
[CmdletBinding()]
param(
    [string]$WorktreePath = "",
    [string]$MainRepoRoot = "",
    [string]$MainBranch = "main",
    [string]$SubmodulePath = "client",
    [string]$SubmoduleBranch = "relay-dev",
    [ValidateSet("Auto", "FfOnly", "NoFf")]
    [string]$MergeStrategy = "Auto",
    [switch]$KeepWorktree,
    [switch]$KeepBranch,
    [switch]$Push,
    [switch]$IgnoreUntracked,
    [switch]$DryRun
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

# ---------- 工具函数 ----------

function Write-Step([string]$Msg) { Write-Host "`n==> $Msg" -ForegroundColor Cyan }
function Write-Ok([string]$Msg)   { Write-Host "  [OK] $Msg" -ForegroundColor Green }
function Write-Warn([string]$Msg) { Write-Host "  [WARN] $Msg" -ForegroundColor Yellow }
function Write-Fail([string]$Msg) { Write-Host "  [ERR] $Msg" -ForegroundColor Red }

function Invoke-Git {
    param(
        [Parameter(Mandatory)][string]$RepoDir,
        [Parameter(Mandatory)][string[]]$GitArgs,
        [switch]$AllowFail
    )
    $prevEap = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        $raw = & git -C $RepoDir @GitArgs 2>&1
        $code = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $prevEap
    }
    $lines = @($raw | ForEach-Object { "$_" })
    $text = ($lines -join "`n").Trim()
    if (-not $AllowFail -and $code -ne 0) {
        throw "git -C `"$RepoDir`" $($GitArgs -join ' ') 失败 (exit $code):`n$text"
    }
    return [PSCustomObject]@{
        ExitCode = $code
        Output   = $text
        Lines    = $lines
    }
}

function Normalize-FullPath([string]$PathStr) {
    return ([System.IO.Path]::GetFullPath($PathStr)).TrimEnd('\', '/')
}

function Test-IsAncestor([string]$RepoDir, [string]$AncestorCommit, [string]$DescendantCommit) {
    $res = Invoke-Git $RepoDir @("merge-base", "--is-ancestor", $AncestorCommit, $DescendantCommit) -AllowFail
    return ($res.ExitCode -eq 0)
}

function Test-InProgressOperation([string]$RepoDir) {
    $markers = @("MERGE_HEAD", "REBASE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD")
    foreach ($m in $markers) {
        $p = (Invoke-Git $RepoDir @("rev-parse", "--git-path", $m)).Output
        if (-not [System.IO.Path]::IsPathRooted($p)) {
            $p = Join-Path $RepoDir $p
        }
        if (Test-Path $p) {
            return $m
        }
    }
    return $null
}

function Get-GitDirtyEntries([string]$RepoDir, [switch]$SkipUntracked) {
    $gitArgs = @("status", "--porcelain")
    if ($SkipUntracked) { $gitArgs += "--untracked-files=no" }
    $res = Invoke-Git $RepoDir $gitArgs
    return @($res.Lines | Where-Object { $_ -and $_.Trim().Length -gt 0 })
}

function Get-Worktrees([string]$RepoDir) {
    $res = Invoke-Git $RepoDir @("worktree", "list", "--porcelain")
    $items = @()
    $cur = $null
    foreach ($line in $res.Lines) {
        if ($line -match "^worktree\s+(.+)$") {
            if ($cur) { $items += [PSCustomObject]$cur }
            $cur = @{
                Path       = Normalize-FullPath $Matches[1].Trim()
                Head       = ""
                Branch     = ""
                IsDetached = $false
                IsPrunable = $false
            }
        } elseif ($cur -and $line -match "^HEAD\s+([0-9a-f]+)$") {
            $cur.Head = $Matches[1]
        } elseif ($cur -and $line -match "^branch\s+refs/heads/(.+)$") {
            $cur.Branch = $Matches[1]
        } elseif ($cur -and $line -eq "detached") {
            $cur.IsDetached = $true
        } elseif ($cur -and $line -match "^prunable") {
            $cur.IsPrunable = $true
        }
    }
    if ($cur) { $items += [PSCustomObject]$cur }
    return $items
}

function Merge-RefWithStrategy {
    param(
        [Parameter(Mandatory)][string]$RepoDir,
        [Parameter(Mandatory)][string]$TargetRef,
        [Parameter(Mandatory)][string]$MergeMessage,
        [Parameter(Mandatory)][string]$Strategy,
        [switch]$AllowConflictReturn
    )
    if ($Strategy -eq "FfOnly") {
        $r = Invoke-Git $RepoDir @("merge", "--ff-only", $TargetRef) -AllowFail
        if ($r.ExitCode -ne 0) {
            throw "[$RepoDir] 无法快进合并 ($TargetRef)，请改用 -MergeStrategy Auto 或 NoFf。`n$($r.Output)"
        }
        return [PSCustomObject]@{ Mode = "ff"; Conflicted = $false; Output = $r.Output }
    }

    if ($Strategy -eq "Auto") {
        $ff = Invoke-Git $RepoDir @("merge", "--ff-only", $TargetRef) -AllowFail
        if ($ff.ExitCode -eq 0) {
            return [PSCustomObject]@{ Mode = "ff"; Conflicted = $false; Output = $ff.Output }
        }
        Write-Warn "[$RepoDir] 分支已分叉，自动切换为 --no-ff 合并..."
    }

    $noff = Invoke-Git $RepoDir @("merge", "--no-ff", $TargetRef, "-m", $MergeMessage) -AllowFail
    if ($noff.ExitCode -eq 0) {
        return [PSCustomObject]@{ Mode = "no-ff"; Conflicted = $false; Output = $noff.Output }
    }
    if ($AllowConflictReturn) {
        return [PSCustomObject]@{ Mode = "no-ff"; Conflicted = $true; Output = $noff.Output }
    }
    throw "[$RepoDir] 合并发生冲突，已停止后续操作。请手动解决后提交，原 worktree 未删除。`n$($noff.Output)"
}

# ---------- 1. 定位主仓与目标 worktree ----------

if (-not $MainRepoRoot) {
    $probeDir = if ($PSScriptRoot) { $PSScriptRoot } else { (Get-Location).Path }
    $commonDir = (Invoke-Git $probeDir @("rev-parse", "--path-format=absolute", "--git-common-dir")).Output
    if ($commonDir -match "[\\/]\.git$") {
        $MainRepoRoot = Split-Path -Parent $commonDir
    } else {
        $MainRepoRoot = (Invoke-Git $probeDir @("rev-parse", "--show-toplevel")).Output
    }
}
$MainRepoRoot = Normalize-FullPath $MainRepoRoot
$MainSubmoduleDir = Join-Path $MainRepoRoot $SubmodulePath

$allWorktrees = @(Get-Worktrees $MainRepoRoot)
$candidateWorktrees = @($allWorktrees | Where-Object {
    $_.Path.ToLowerInvariant() -ne $MainRepoRoot.ToLowerInvariant() -and (-not $_.IsPrunable)
})

if (-not $WorktreePath) {
    if ($candidateWorktrees.Count -eq 0) {
        Write-Host "当前没有可合并的隔离 worktree（主仓：$MainRepoRoot）。" -ForegroundColor Yellow
        exit 0
    }
    Write-Host "`n检测到以下可合并的隔离 worktree（主仓：$MainRepoRoot）：" -ForegroundColor Cyan
    for ($i = 0; $i -lt $candidateWorktrees.Count; $i++) {
        $wt = $candidateWorktrees[$i]
        $bLabel = if ($wt.Branch) { $wt.Branch } else { "(detached @ $($wt.Head.Substring(0,7)))" }
        Write-Host ("  [{0}] {1}  -->  {2}" -f ($i + 1), $wt.Path, $bLabel)
    }
    $choice = Read-Host "`n请输入要合并的序号 (1-$($candidateWorktrees.Count))，或直接回车取消"
    if ([string]::IsNullOrWhiteSpace($choice)) { exit 0 }
    $idx = 0
    if (-not [int]::TryParse($choice, [ref]$idx) -or $idx -lt 1 -or $idx -gt $candidateWorktrees.Count) {
        throw "无效序号：$choice"
    }
    $targetWt = $candidateWorktrees[$idx - 1]
} else {
    $resolvedWt = Normalize-FullPath $WorktreePath
    $targetWt = $allWorktrees | Where-Object { $_.Path.ToLowerInvariant() -eq $resolvedWt.ToLowerInvariant() } | Select-Object -First 1
    if (-not $targetWt) {
        throw "未在 git worktree list 中找到路径：$resolvedWt"
    }
    if ($targetWt.Path.ToLowerInvariant() -eq $MainRepoRoot.ToLowerInvariant()) {
        throw "安全拦截：目标路径不能是主仓库本身 ($MainRepoRoot)。"
    }
}

$wtPath = $targetWt.Path
$wtBranch = $targetWt.Branch
$wtMainHead = $targetWt.Head
$wtMergeRef = if ($wtBranch) { $wtBranch } else { $wtMainHead }
$wtSubmoduleDir = Join-Path $wtPath $SubmodulePath
$hasWtSubmodule = Test-Path (Join-Path $wtSubmoduleDir ".git")
$hasMainSubmodule = Test-Path (Join-Path $MainSubmoduleDir ".git")

# 防止当前终端停留在即将删除的 worktree 内触发 Windows 文件锁
$curLoc = Normalize-FullPath (Get-Location).Path
if ($curLoc.ToLowerInvariant().StartsWith($wtPath.ToLowerInvariant())) {
    Set-Location $MainRepoRoot
}

# ---------- 2. 开工前全量安全体检 ----------

Write-Step "前置安全体检"
Write-Host "  主仓路径:     $MainRepoRoot ($MainBranch)"
Write-Host "  目标 Worktree: $wtPath ($wtMergeRef @ $($wtMainHead.Substring(0,7)))"

$opMain = Test-InProgressOperation $MainRepoRoot
if ($opMain) { throw "主仓正处于未完成的 $opMain 状态，请先处理完毕再运行脚本。" }

$opWt = Test-InProgressOperation $wtPath
if ($opWt) { throw "Worktree 正处于未完成的 $opWt 状态，请先处理完毕再运行脚本。" }

# 检查 worktree 自身是否干净
$wtDirty = @(Get-GitDirtyEntries $wtPath -SkipUntracked:$IgnoreUntracked)
if ($wtDirty.Count -gt 0) {
    throw "Worktree 存在未提交改动或未跟踪文件，已终止以防误删：`n$($wtDirty -join "`n")"
}

$wtClientHead = $null
$wtClientBranch = ""
if ($hasWtSubmodule) {
    $opWtSub = Test-InProgressOperation $wtSubmoduleDir
    if ($opWtSub) { throw "Worktree 子模块 $SubmodulePath 正处于未完成的 $opWtSub 状态。" }

    $wtSubDirty = @(Get-GitDirtyEntries $wtSubmoduleDir -SkipUntracked:$IgnoreUntracked)
    if ($wtSubDirty.Count -gt 0) {
        throw "Worktree 子模块 $SubmodulePath 存在未提交改动，已终止：`n$($wtSubDirty -join "`n")"
    }
    $wtClientHead = (Invoke-Git $wtSubmoduleDir @("rev-parse", "HEAD")).Output
    $wtClientBranchRes = Invoke-Git $wtSubmoduleDir @("symbolic-ref", "--short", "HEAD") -AllowFail
    if ($wtClientBranchRes.ExitCode -eq 0) { $wtClientBranch = $wtClientBranchRes.Output }
    Write-Host "  Worktree 子模块: $SubmodulePath ($(if ($wtClientBranch) { $wtClientBranch } else { 'detached' }) @ $($wtClientHead.Substring(0,7)))"
}

# 检查主仓子模块是否干净
if ($hasMainSubmodule) {
    $opMainSub = Test-InProgressOperation $MainSubmoduleDir
    if ($opMainSub) { throw "主仓子模块 $SubmodulePath 正处于未完成的 $opMainSub 状态。" }

    $mainSubDirty = @(Get-GitDirtyEntries $MainSubmoduleDir -SkipUntracked:$IgnoreUntracked)
    if ($mainSubDirty.Count -gt 0) {
        throw "主仓子模块 $SubmodulePath 存在未提交改动，已终止：`n$($mainSubDirty -join "`n")"
    }
}

# 检查主仓是否干净（特别兼容上次「client 已合入出现 M client，主仓待合入」的半完成态）
$mainDirty = @(Get-GitDirtyEntries $MainRepoRoot -SkipUntracked:$IgnoreUntracked)
$otherDirty = @($mainDirty | Where-Object { $_ -notmatch "^\s*M\s+$([regex]::Escape($SubmodulePath))$" })
if ($otherDirty.Count -gt 0) {
    throw "主仓存在未提交改动，已终止：`n$($otherDirty -join "`n")"
}
if ($mainDirty.Count -gt 0) {
    Write-Warn "检测到主仓仅存在 '$SubmodulePath' 指针漂移 (M $SubmodulePath)，将在子模块核验后继续断点续合。"
}

Write-Ok "前置安全体检通过"

# ---------- 3. 分析合并计划（支持 -DryRun） ----------

$needClientMerge = $false
if ($hasWtSubmodule -and $hasMainSubmodule) {
    $mainClientCurHead = (Invoke-Git $MainSubmoduleDir @("rev-parse", "HEAD")).Output
    $hasCommitInMainSub = (Invoke-Git $MainSubmoduleDir @("cat-file", "-e", $wtClientHead) -AllowFail).ExitCode -eq 0
    if ($hasCommitInMainSub -and (Test-IsAncestor $MainSubmoduleDir $wtClientHead $mainClientCurHead)) {
        Write-Ok "子模块提交 $($wtClientHead.Substring(0,7)) 已在主仓 $SubmodulePath 中，无需重复合入。"
    } else {
        $needClientMerge = $true
    }
}

$mainCurHead = (Invoke-Git $MainRepoRoot @("rev-parse", "HEAD")).Output
$needMainMerge = -not (Test-IsAncestor $MainRepoRoot $wtMainHead $mainCurHead)

if ($DryRun) {
    Write-Step "DryRun 演练计划（未修改任何文件或 Git 状态）"
    Write-Host "  1. 子模块 $SubmodulePath ($SubmoduleBranch): $(if ($needClientMerge) { "将从 worktree 拉取并合入 $($wtClientHead.Substring(0,7))（策略：$MergeStrategy）" } else { "跳过（无新提交或已合入）" })"
    Write-Host "  2. 主仓 ($MainBranch): $(if ($needMainMerge) { "将合入 $wtMergeRef @ $($wtMainHead.Substring(0,7))（策略：$MergeStrategy）" } else { "已包含目标提交，仅校验子模块指针一致性" })"
    Write-Host "  3. 清理动作: $(if ($KeepWorktree) { "保留 worktree" } else { "移除 worktree $wtPath" }) / $(if ($KeepBranch -or -not $wtBranch) { "保留分支" } else { "删除已合入分支 $wtBranch" })"
    Write-Host "  4. 推送远端: $(if ($Push) { "先推 $SubmodulePath ($SubmoduleBranch)，再推主仓 ($MainBranch)" } else { "否（仅本地合并）" })"
    exit 0
}

# ---------- 4. Step 1：先内（合入客户端子模块） ----------

if ($hasMainSubmodule) {
    Write-Step "Step 1：先内 —— 切换并合入子模块 $SubmodulePath -> $SubmoduleBranch"
    Invoke-Git $MainSubmoduleDir @("checkout", $SubmoduleBranch) | Out-Null

    if ($needClientMerge) {
        Invoke-Git $MainSubmoduleDir @("fetch", $wtSubmoduleDir, $wtClientHead) | Out-Null
        $clientMergeMsg = "Merge $(if ($wtClientBranch) { $wtClientBranch } else { $wtClientHead.Substring(0,7) }) into $SubmoduleBranch"
        $cRes = Merge-RefWithStrategy -RepoDir $MainSubmoduleDir -TargetRef "FETCH_HEAD" -MergeMessage $clientMergeMsg -Strategy $MergeStrategy
        Write-Ok "子模块合并完成 ($($cRes.Mode)) -> HEAD = $((Invoke-Git $MainSubmoduleDir @('rev-parse', '--short', 'HEAD')).Output)"
    } else {
        Write-Ok "子模块 $SubmoduleBranch 已是最新，跳过合并。"
    }

    if ($wtClientHead) {
        $finalClientHead = (Invoke-Git $MainSubmoduleDir @("rev-parse", "HEAD")).Output
        if (-not (Test-IsAncestor $MainSubmoduleDir $wtClientHead $finalClientHead)) {
            throw "严重校验失败：$wtClientHead 不是主仓子模块 $SubmoduleBranch ($finalClientHead) 的祖先！"
        }
        Write-Ok "子模块落库验签通过：$($wtClientHead.Substring(0,7)) <= $($finalClientHead.Substring(0,7))"
    }
}

# ---------- 5. Step 2：后外（合入主仓 + 自动处理纯 gitlink 冲突） ----------

Write-Step "Step 2：后外 —— 切换并合入主仓 -> $MainBranch"
Invoke-Git $MainRepoRoot @("checkout", $MainBranch) | Out-Null

if ($needMainMerge) {
    $mainMergeMsg = "Merge $wtMergeRef into $MainBranch"
    $mRes = Merge-RefWithStrategy -RepoDir $MainRepoRoot -TargetRef $wtMergeRef -MergeMessage $mainMergeMsg -Strategy $MergeStrategy -AllowConflictReturn

    if ($mRes.Conflicted) {
        $unmerged = @((Invoke-Git $MainRepoRoot @("diff", "--name-only", "--diff-filter=U")).Lines | Where-Object { $_ -and $_.Trim().Length -gt 0 })
        if ($hasMainSubmodule -and $unmerged.Count -eq 1 -and $unmerged[0] -eq $SubmodulePath) {
            Write-Warn "检测到纯子模块指针冲突 ($SubmodulePath)，正在验证双边祖先安全性..."
            $oursPtr   = (Invoke-Git $MainRepoRoot @("rev-parse", ":2:$SubmodulePath") -AllowFail).Output
            $theirsPtr = (Invoke-Git $MainRepoRoot @("rev-parse", ":3:$SubmodulePath") -AllowFail).Output
            $curSubHead = (Invoke-Git $MainSubmoduleDir @("rev-parse", "HEAD")).Output

            $oursOk   = (-not $oursPtr)   -or (Test-IsAncestor $MainSubmoduleDir $oursPtr $curSubHead)
            $theirsOk = (-not $theirsPtr) -or (Test-IsAncestor $MainSubmoduleDir $theirsPtr $curSubHead)

            if ($oursOk -and $theirsOk) {
                Invoke-Git $MainRepoRoot @("add", $SubmodulePath) | Out-Null
                Invoke-Git $MainRepoRoot @("commit", "--no-edit") | Out-Null
                Write-Ok "已自动安全解决 $SubmodulePath gitlink 冲突并提交 -> $($curSubHead.Substring(0,7))"
            } else {
                throw "子模块指针冲突无法自动收敛（当前 $SubmodulePath HEAD 未同时包含双方指针），请人工检查，worktree 未删除。"
            }
        } else {
            Write-Fail "主仓存在真实文件冲突，已停止自动清理（原 worktree 完整保留）："
            $unmerged | ForEach-Object { Write-Host "    - $_" -ForegroundColor Red }
            Write-Host "`n解决冲突后请执行：git -C `"$MainRepoRoot`" add <files> && git -C `"$MainRepoRoot`" commit" -ForegroundColor Yellow
            exit 2
        }
    } else {
        Write-Ok "主仓合并完成 ($($mRes.Mode)) -> HEAD = $((Invoke-Git $MainRepoRoot @('rev-parse', '--short', 'HEAD')).Output)"
    }
} else {
    Write-Ok "主仓 $MainBranch 已包含 $wtMergeRef，跳过合并。"
}

# 兜底核对三方子模块指针一致（例如子模块走了 --no-ff 而主仓无冲突快进时）
if ($hasMainSubmodule) {
    $treeSubSha = ((Invoke-Git $MainRepoRoot @("ls-tree", "HEAD", $SubmodulePath)).Output -split "\s+")[2]
    $actualSubSha = (Invoke-Git $MainSubmoduleDir @("rev-parse", "HEAD")).Output

    if ($treeSubSha -ne $actualSubSha) {
        Write-Warn "主仓记录指针 ($($treeSubSha.Substring(0,7))) 与 $SubmodulePath HEAD ($($actualSubSha.Substring(0,7))) 不一致，正在自动补齐同步提交..."
        Invoke-Git $MainRepoRoot @("add", $SubmodulePath) | Out-Null
        Invoke-Git $MainRepoRoot @("commit", "-m", "chore: sync $SubmodulePath pointer after merging $wtMergeRef") | Out-Null
        $treeSubSha = ((Invoke-Git $MainRepoRoot @("ls-tree", "HEAD", $SubmodulePath)).Output -split "\s+")[2]
    }

    if ($treeSubSha -ne $actualSubSha) {
        throw "三方指针核验失败：git ls-tree ($treeSubSha) != $SubmodulePath HEAD ($actualSubSha)，已中止清理！"
    }
    $subStatus = (Invoke-Git $MainRepoRoot @("submodule", "status", $SubmodulePath)).Output
    if ($subStatus -match "^[\+\-U]") {
        throw "git submodule status 仍存在偏移标记：$subStatus，已中止清理！"
    }
    Write-Ok "三方子模块指针严格一致：$($actualSubSha.Substring(0,7))"
}

# ---------- 6. 终验与安全清理 ----------

Write-Step "Step 3：终验与清理"

$finalMainHead = (Invoke-Git $MainRepoRoot @("rev-parse", "HEAD")).Output
if (-not (Test-IsAncestor $MainRepoRoot $wtMainHead $finalMainHead)) {
    throw "安全拦截：$wtMainHead 未被确认合入 $MainBranch，拒绝删除 worktree！"
}

if (-not $KeepWorktree) {
    Set-Location $MainRepoRoot
    $rmRes = Invoke-Git $MainRepoRoot @("worktree", "remove", "--force", $wtPath) -AllowFail
    if ($rmRes.ExitCode -ne 0) {
        Write-Warn "合并已全部成功，但移除 worktree 失败（通常是目录内有进程/终端占用，如 pvz-portable.exe 或编辑器）："
        Write-Host $rmRes.Output -ForegroundColor Yellow
        Write-Host "请关闭占用后手动运行：git -C `"$MainRepoRoot`" worktree remove --force `"$wtPath`"" -ForegroundColor Yellow
    } else {
        Write-Ok "已移除隔离 worktree：$wtPath"
    }
} else {
    Write-Warn "已按 -KeepWorktree 保留：$wtPath"
}

if (-not $KeepBranch -and $wtBranch) {
    $delRes = Invoke-Git $MainRepoRoot @("branch", "-d", $wtBranch) -AllowFail
    if ($delRes.ExitCode -eq 0) {
        Write-Ok "已删除主仓本地特性分支：$wtBranch"
    } else {
        Write-Warn "主仓分支 $wtBranch 未删除：$($delRes.Output)"
    }
    # 若主仓子模块恰好存在同名已合入特性分支，顺手安全清理
    if ($hasMainSubmodule -and $wtClientBranch -and $wtClientBranch -ne $SubmoduleBranch) {
        $hasBranchInMainSub = (Invoke-Git $MainSubmoduleDir @("show-ref", "--verify", "--quiet", "refs/heads/$wtClientBranch") -AllowFail).ExitCode -eq 0
        if ($hasBranchInMainSub) {
            $delSubRes = Invoke-Git $MainSubmoduleDir @("branch", "-d", $wtClientBranch) -AllowFail
            if ($delSubRes.ExitCode -eq 0) {
                Write-Ok "已删除子模块同名已合入分支：$wtClientBranch"
            }
        }
    }
}

# ---------- 7. 可选：先内后外推送远端 ----------

if ($Push) {
    Write-Step "Step 4：先内后外推送远端"
    if ($hasMainSubmodule) {
        Invoke-Git $MainSubmoduleDir @("push", "origin", $SubmoduleBranch) | Out-Null
        Write-Ok "已推送 $SubmodulePath -> origin/$SubmoduleBranch"
    }
    Invoke-Git $MainRepoRoot @("push", "origin", $MainBranch) | Out-Null
    Write-Ok "已推送主仓 -> origin/$MainBranch"
}

# ---------- 8. 输出最终汇总 ----------

Write-Step "合并完成摘要"
Write-Host "  主仓 ($MainBranch):       $((Invoke-Git $MainRepoRoot @('log', '-1', '--oneline')).Output)"
if ($hasMainSubmodule) {
    Write-Host "  子模块 ($SubmoduleBranch): $((Invoke-Git $MainSubmoduleDir @('log', '-1', '--oneline')).Output)"
}
Write-Host "  剩余 Worktree:"
(Invoke-Git $MainRepoRoot @("worktree", "list")).Lines | ForEach-Object { Write-Host "    $_" }
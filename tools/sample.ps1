# SafeRoom 资源采样器：循环输出 CSV 行到 stdout，由 monitor.mjs 收集。
#
# 应用是 Tauri：Rust 主进程（SafeRoom.exe）只占小头，界面跑在 msedgewebview2.exe
# 子进程里。只看主进程会严重低估内存与 CPU，所以这里一次拉全量进程表，
# 按父子关系 BFS 出整棵进程树，同时给「主进程」和「整棵树」两套数。
#
# 磁盘/网络走 Win32_PerfFormattedData（系统已算好每秒速率）。
# 全程 ASCII 输出，避免控制台代码页把行搞坏。

param(
  [int]$IntervalMs = 5000,
  [string]$ProcessName = 'SafeRoom'
)

$ErrorActionPreference = 'SilentlyContinue'
$cores = [Environment]::ProcessorCount
$procFilter = "Name='$ProcessName.exe'"
$prev = $null

[Console]::Out.WriteLine('ts,pid,cpu_pct,working_set_mb,private_mb,threads,handles,proc_read_mbps,proc_write_mbps,tree_procs,tree_ws_mb,tree_priv_mb,tree_threads,tree_cpu_pct,disk_read_mbps,disk_write_mbps,disk_idle_pct,net_mbps')

while ($true) {
  $loopStart = Get-Date
  $now = [DateTime]::UtcNow

  # 一次拿全量进程表：BFS 需要父子关系，单独查主进程拿不到子进程
  $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name, WorkingSetSize, PageFileUsage, UserModeTime, KernelModeTime, ReadTransferCount, WriteTransferCount, ThreadCount, HandleCount
  $root = $all | Where-Object { $_.Name -eq "$ProcessName.exe" } | Select-Object -First 1

  $pidStr = ''
  $cpuPct = ''
  $wsMb = ''
  $privMb = ''
  $threads = ''
  $handles = ''
  $rMbps = ''
  $wMbps = ''
  $treeProcs = ''
  $treeWs = ''
  $treePriv = ''
  $treeThreads = ''
  $treeCpu = ''

  if ($null -ne $root) {
    $pidStr = [string]$root.ProcessId
    $wsMb = [math]::Round($root.WorkingSetSize / 1MB, 1)
    $threads = [string]$root.ThreadCount
    $handles = [string]$root.HandleCount
    $cpu100ns = [double]$root.UserModeTime + [double]$root.KernelModeTime

    # BFS 找子孙进程；父进程表可能断链（进程退出后 pid 被复用），所以只认 pid 匹配
    $ids = New-Object 'System.Collections.Generic.List[int]'
    $queue = New-Object 'System.Collections.Generic.Queue[int]'
    $queue.Enqueue([int]$root.ProcessId)
    $ids.Add([int]$root.ProcessId)
    while ($queue.Count -gt 0) {
      $cur = $queue.Dequeue()
      foreach ($c in $all) {
        if ([int]$c.ParentProcessId -eq $cur -and -not $ids.Contains([int]$c.ProcessId)) {
          $queue.Enqueue([int]$c.ProcessId)
          $ids.Add([int]$c.ProcessId)
        }
      }
    }
    $members = $all | Where-Object { $ids.Contains([int]$_.ProcessId) }
    $sumWs = 0.0; $sumThreads = 0; $sumCpu = 0.0
    foreach ($m in $members) {
      $sumWs += [double]$m.WorkingSetSize
      $sumThreads += [int]$m.ThreadCount
      $sumCpu += ([double]$m.UserModeTime + [double]$m.KernelModeTime)
    }
    # 私有内存 CIM 的 PageFileUsage 在这台机器上一直是 0，改问 Get-Process
    # （PrivateMemorySize64 是准的，8 个进程一次问完只要几十毫秒）
    $procs = Get-Process -Id $ids.ToArray() -ErrorAction SilentlyContinue
    $sumPriv = 0.0
    foreach ($gp in $procs) { $sumPriv += [double]$gp.PrivateMemorySize64 }
    $rootProc = $procs | Where-Object { $_.Id -eq [int]$root.ProcessId } | Select-Object -First 1
    if ($null -ne $rootProc) { $privMb = [math]::Round($rootProc.PrivateMemorySize64 / 1MB, 1) }

    $treeProcs = [string]$ids.Count
    $treeWs = [math]::Round($sumWs / 1MB, 1)
    $treePriv = [math]::Round($sumPriv / 1MB, 1)
    $treeThreads = [string]$sumThreads

    if ($null -ne $prev) {
      $dt = ($now - $prev.at).TotalSeconds
      if ($dt -gt 0) {
        $cpuPct = [math]::Round((($cpu100ns - $prev.cpu) / 1e7) / $dt * 100 / $cores, 2)
        $treeCpu = [math]::Round((($sumCpu - $prev.treeCpu) / 1e7) / $dt * 100 / $cores, 2)
        $rMbps = [math]::Round(([double]$root.ReadTransferCount - $prev.read) / $dt / 1MB, 2)
        $wMbps = [math]::Round(([double]$root.WriteTransferCount - $prev.write) / $dt / 1MB, 2)
      }
    }
    $prev = [pscustomobject]@{
      at = $now
      cpu = $cpu100ns
      treeCpu = $sumCpu
      read = [double]$root.ReadTransferCount
      write = [double]$root.WriteTransferCount
    }
  }
  else {
    # 进程没起来（构建中 / 已退出）：留空值，报告里能看出这段空窗
    $prev = $null
  }

  $disk = Get-CimInstance Win32_PerfFormattedData_PerfDisk_PhysicalDisk -Filter "Name='_Total'" | Select-Object -First 1
  $diskR = if ($null -ne $disk) { [math]::Round([double]$disk.DiskReadBytesPersec / 1MB, 2) } else { '' }
  $diskW = if ($null -ne $disk) { [math]::Round([double]$disk.DiskWriteBytesPersec / 1MB, 2) } else { '' }
  $diskIdle = if ($null -ne $disk) { $disk.PercentIdleTime } else { '' }

  $net = Get-CimInstance Win32_PerfFormattedData_Tcpip_NetworkInterface
  $netMbps = ''
  if ($null -ne $net) {
    $sum = 0.0
    foreach ($n in $net) { $sum += [double]$n.BytesTotalPersec }
    $netMbps = [math]::Round($sum / 1MB, 2)
  }

  $ts = $now.ToString('yyyy-MM-ddTHH:mm:ss.fffZ')
  [Console]::Out.WriteLine("$ts,$pidStr,$cpuPct,$wsMb,$privMb,$threads,$handles,$rMbps,$wMbps,$treeProcs,$treeWs,$treePriv,$treeThreads,$treeCpu,$diskR,$diskW,$diskIdle,$netMbps")

  # 查询本身要花一秒左右，直接睡满间隔会让采样点漂走：
  # 按"本轮已经花掉多少"补差，时间戳才稳得住。
  $spent = ((Get-Date) - $loopStart).TotalMilliseconds
  $rest = $IntervalMs - $spent
  if ($rest -gt 0) { Start-Sleep -Milliseconds ([int]$rest) }
}

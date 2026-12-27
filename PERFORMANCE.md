# RustTask performance comparison

## CPU follow-up

The earlier whole-process CPU measurements below disagreed. A controlled comparison found lower median sampler cycles in both optimized versions than in the original baseline. This rules out a consistent increase **in these sampling loops on this PC**. It does not establish a change in whole-app CPU usage. The earlier runs were short, included different numbers of samples, and accumulated CPU time in coarse 15.625 ms steps. The exact cause of the earlier discrepancy is unresolved.

The follow-up stores image names and prior counters with each live process, keyed by PID and start time. It avoids decoding image names repeatedly and walks thread states only when needed. GPU counter lookup checks each UTF-16 name against the previous name at that position and reparses changed slots. Both caches drop inactive entries.

### Median millions of CPU cycles per sample

| Workload | Original ff9c444 | First pass 6b12025 | Follow-up | Change vs first pass |
|---|---:|---:|---:|---:|
| Processes | 26.878 | 25.971 | 25.245 | -2.8% |
| Settings | 27.052 | 24.124 | 23.526 | -2.5% |
| Minimized | 26.843 | 23.987 | 23.678 | -1.3% |

The Windows process query alone took 18.6 to 18.8 million median cycles in the follow-up. Keeping it on every tick preserves CPU and I/O history. GPU counter processing dropped by 24.6 to 25.1% across the three modes. Process handling after the Windows query dropped by 7.6% on Processes and about 33% on Settings and while minimized.

A temporary release harness compiled all three sampler loops into one binary. It ran each version once per round on the same thread, rotating which ran first. Each version had its own state, live Windows counters and 500 seeded history entries. Windows QueryThreadCycleTime measured from the start of collection through snapshot publication, excluding repaint, sleeping, startup, rendering and elevated network tracing. The table uses 36 rounds per mode after five warm-ups, with a 500 ms delay between rounds. A second workload with 60 measured rounds and a 15 ms delay gave reductions of 5.4%, 3.2% and 4.5% respectively. Minimized mode used the same test delay for comparison. The application still waits four seconds between minimized samples.

These are per-sample comparisons. CPU frequency, live processes and counter changes affect absolute cycle counts. The benchmark instructions below run the original UI and elapsed-time test, which measures a different workload.

## First pass findings

Services showed the largest consistent reduction in median frame preparation time, down 65% sequentially and 58% side by side. App history improved by 30% and 22% respectively. The sequential 95th percentile increased on History, Users and Startup, so typical frame improvements do not guarantee smoother worst-case interaction.

CPU time rose 31% sequentially and fell 37% in the paired check. Settings sampling also changed direction. These short runs do not establish an overall CPU saving. Private memory stayed within 1.3% in both comparisons. The cache limits address long-term retention, which needs a separate extended test.

## Sequential comparison

Compared release-mode test builds of `ff9c444` and the optimized checkout on the same Windows PC. The baseline includes the same benchmark harness and sample timer. Two runs per build, in optimized, baseline, baseline, optimized order. Each run used an isolated local data directory seeded with 500 synthetic history records. All four runs completed successfully.

Each column shows both runs. Change compares the arithmetic means of the two reported figures per build. Negative values mean less time or fewer resources. With just two runs and live Windows data, small differences and changes that reverse between runs are inconclusive.

## UI frame preparation

Median microseconds per frame for 300 pointer moves after 15 warm-up frames on each page at 1200 x 800. Includes egui layout and painting commands. Excludes native window presentation and GPU rendering.

| Workload | Baseline 1 / 2 | Optimized 1 / 2 | Change |
|---|---:|---:|---:|
| Processes | 91.6 / 99.4 | 89.4 / 63.7 | -19.8% |
| Services | 149.6 / 160.4 | 64.6 / 43.4 | -65.2% |
| Users | 45.4 / 39.9 | 29.3 / 36.3 | -23.1% |
| History | 84.4 / 82.9 | 53.0 / 64.6 | -29.7% |
| Startup | 109.8 / 54.1 | 52.0 / 69.7 | -25.7% |
| Settings | 62.7 / 45.3 | 51.1 / 55.3 | -1.5% |

### 95th percentile frame time in microseconds

| Workload | Baseline 1 / 2 | Optimized 1 / 2 | Change |
|---|---:|---:|---:|
| Processes | 199.5 / 357.3 | 126.3 / 102.8 | -58.9% |
| Services | 310.9 / 496.5 | 100.5 / 103.3 | -74.8% |
| Users | 71.1 / 136.0 | 251.3 / 72.8 | +56.5% |
| History | 129.0 / 130.3 | 164.5 / 256.2 | +62.2% |
| Startup | 278.8 / 96.5 | 278.5 / 213.4 | +31.1% |
| Settings | 137.0 / 86.4 | 124.1 / 97.0 | -1.0% |

## Sampler

Median elapsed milliseconds per sample during the separate sampling phase. Processes and Settings each run for eight seconds at the Fast setting (500 ms). Minimized runs for 18 seconds at four-second intervals. The first measurement on a page can include a service or session refresh. Elapsed times include scheduling delays.

| Workload | Baseline 1 / 2 | Optimized 1 / 2 | Change |
|---|---:|---:|---:|
| Processes | 14.26 / 8.68 | 9.07 / 9.80 | -17.7% |
| Settings | 12.12 / 9.51 | 19.50 / 11.59 | +43.7% |
| minimized | 17.75 / 13.26 | 11.08 / 19.90 | -0.1% |

Samples per run in table order (baseline 1, baseline 2, optimized 1, optimized 2).

- Processes - 15, 15, 16, 16
- Settings - 16, 16, 16, 16
- minimized - 5, 5, 5, 5

## Test-process resource use

Windows process counters sampled every 250 ms. CPU time covers the 34-second sampling phase after the pointer-move workload. Private bytes and handle counts are readings at the start of the minimized phase, since the final run exited during the last memory reading. CPU accounting is coarse and private bytes include the test harness. These readings cannot establish long-term memory growth.

| Workload | Baseline 1 / 2 | Optimized 1 / 2 | Change |
|---|---:|---:|---:|
| CPU time (ms) | 468.8 / 234.4 | 515.6 / 406.2 | +31.1% |
| Private memory (MiB) | 14.54 / 14.96 | 14.78 / 14.76 | +0.2% |
| Handles | 634 / 632 | 632 / 632 | -0.2% |

## Side-by-side check

To check the effect of changing Windows load, both executables also ran concurrently twice, reversing launch order in the second pair. The workloads used the same 500-record seed. Resource counters were polled about every 150 ms. The executables compete for CPU and Windows counters, so these results are separate from the sequential runs. Their page transitions and sample times need not coincide exactly.

| Workload | Baseline 1 / 2 | Optimized 1 / 2 | Change |
|---|---:|---:|---:|
| Processes sample (ms) | 5.75 / 5.50 | 5.82 / 5.40 | -0.3% |
| Settings sample (ms) | 6.86 / 10.30 | 7.48 / 7.84 | -10.7% |
| minimized sample (ms) | 12.47 / 10.51 | 9.34 / 7.82 | -25.3% |
| CPU time (ms) | 218.8 / 203.1 | 78.1 / 187.5 | -37.0% |
| Private memory (MiB) | 15.02 / 15.07 | 14.75 / 14.96 | -1.2% |
| Handles | 631 / 635 | 631 / 635 | +0.0% |

Median frame preparation time in microseconds during the paired runs.

| Workload | Baseline 1 / 2 | Optimized 1 / 2 | Change |
|---|---:|---:|---:|
| Processes | 74.7 / 79.0 | 72.3 / 70.5 | -7.1% |
| Services | 101.0 / 103.3 | 43.7 / 42.9 | -57.6% |
| Users | 36.4 / 29.9 | 30.1 / 25.0 | -16.9% |
| History | 71.2 / 60.6 | 55.9 / 47.2 | -21.8% |
| Startup | 58.3 / 54.5 | 50.2 / 47.2 | -13.7% |
| Settings | 44.3 / 36.6 | 40.5 / 35.7 | -5.8% |

## Changes and trade-offs

- Continue collecting process CPU and I/O counters and hardware graph data on every tick. Skip window enumeration, power-state checks, per-process GPU processing and selected service/session work when those details are hidden. Skip snapshot publication while minimized. Restore triggers a refresh. Paused manual refreshes populate all pages.
- Overlap initial service discovery with counter initialization when needed. Share service and session data, reuse counter buffers and maps, and compute process deltas once. Refresh drive mappings on demand after ten seconds.
- Cache sorted and filtered row indices, user totals and normalized queries. Reuse parent-chain results during process grouping. Use allocation-free ASCII comparisons with Unicode fallback.
- Limit icon textures to 512 and executable metadata to 2,048 entries. Every two minutes, trim history toward 500 entries while protecting active programs and programs used in the current save interval. Protected entries can temporarily exceed 500.
- Batch network counts per ETW buffer. Synthetic tests cover accumulation and filtering. Live elevated throughput, long-running memory retention, startup to first presented frame, and GPU utilization were outside this benchmark.

## Repeating the workload

Run from the repository root in PowerShell. The test writes history on exit, so this example creates a new data directory. Run without administrator rights to avoid starting a system-wide network trace.

```powershell
$oldData = $env:LOCALAPPDATA
$oldTimings = $env:RUSTTASK_TIMINGS
try {
    $env:LOCALAPPDATA = Join-Path $env:TEMP ([guid]::NewGuid().ToString())
    $dir = Join-Path $env:LOCALAPPDATA RustTask
    New-Item -ItemType Directory -Path $dir | Out-Null
    1..500 | ForEach-Object { "C:\Bench\App$_.exe`tApp $_`t$($_*123456)`t$($_*100)`t0" } |
        Set-Content (Join-Path $dir history.tsv) -Encoding ascii
    $env:RUSTTASK_TIMINGS = '1'
    cargo test --locked --release benchmark_pages -- --ignored --nocapture --test-threads=1
} finally {
    $env:LOCALAPPDATA = $oldData
    $env:RUSTTASK_TIMINGS = $oldTimings
}
```

The test prints frame and sampler timings. All reported runs used the same synthetic history seed. Earlier exploratory runs used empty history and intermediate versions of the UI code. For resource counters, sample the test executable's TotalProcessorTime, PrivateMemorySize64 and HandleCount from a separate process.

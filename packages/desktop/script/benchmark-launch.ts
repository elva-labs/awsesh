import { createHash } from "node:crypto"
import { mkdir, mkdtemp, readdir, rm, stat } from "node:fs/promises"
import os from "node:os"
import path from "node:path"
import { desktopDirectory } from "./shared"

type ScenarioName = "empty" | "populated" | "large" | "cold-metal"

interface LaunchMark {
  name: string
  msFromMain: number
  msFromOrigin: number | null
}

interface LaunchFrame {
  seq: number
  outcome: string
  msFromMain: number
  msFromOrigin: number | null
  updateMs: number | null
  encodeMs: number | null
  refreshHz: number | null
}

interface LaunchTrace {
  pid: number
  execToMainMs: number | null
  marks: LaunchMark[]
  marksByName: Record<string, { msFromMain: number; msFromOrigin: number | null }>
  metrics: Record<string, number>
  notes: Record<string, string>
  frames: LaunchFrame[]
  sessionsCount: number
  accountsCount: number
  theme: string
}

interface ReadyReceipt {
  pid: number
  bundle_id: string
  ready_ms: number
  rune: string
}

interface SampleRow {
  wallMs: number
  runeReadyMs: number | null
  execToMainMs: number | null
  preloadMs: number | null
  loopBuiltMs: number | null
  loopResumedMs: number | null
  windowNativeMs: number | null
  firstFramePresentedMs: number | null
  firstFrameGpuDoneMs: number | null
  appearanceReadyMs: number | null
  startupReadyMs: number | null
  contentDrawnMs: number | null
  onReadyMs: number | null
  firstFrameUpdateMs: number | null
  firstFrameEncodeMs: number | null
  framesToContent: number | null
  textShaped: number | null
  textGlyphs: number | null
  accountsCount: number | null
  sessionsCount: number | null
  theme: string | null
  notes: Record<string, string> | null
}

interface MetricSummary {
  median: number
  mad: number
  min: number
  max: number
}

interface TargetScenarioResult {
  binary: string
  binarySizeBytes: number
  rounds: number
  metrics: Record<string, MetricSummary>
  sampleNotes: Record<string, string> | null
  runs: SampleRow[]
}

interface ScenarioComparison {
  scenario: ScenarioName
  candidate: TargetScenarioResult
  baseline?: TargetScenarioResult
}

interface BenchmarkOptions {
  binary: string
  baseline: string | undefined
  scenarios: ScenarioName[]
  rounds: number
  warmup: number
  jsonOut: string | undefined
  maxContentMs: number | undefined
  maxReadyMs: number | undefined
  maxFramesToContent: number | undefined
}

const ALL_SCENARIOS: readonly ScenarioName[] = ["empty", "populated", "large", "cold-metal"]

const KEY_METRICS: readonly { key: keyof SampleRow; label: string; unit: string }[] = [
  { key: "execToMainMs", label: "exec -> main", unit: "ms" },
  { key: "preloadMs", label: "preload duration", unit: "ms" },
  { key: "loopBuiltMs", label: "loop.built", unit: "ms" },
  { key: "loopResumedMs", label: "loop.resumed", unit: "ms" },
  { key: "windowNativeMs", label: "window.native", unit: "ms" },
  { key: "appearanceReadyMs", label: "appearance.ready", unit: "ms" },
  { key: "startupReadyMs", label: "startup.ready", unit: "ms" },
  { key: "firstFramePresentedMs", label: "first frame presented", unit: "ms" },
  { key: "firstFrameGpuDoneMs", label: "first frame gpu_done", unit: "ms" },
  { key: "contentDrawnMs", label: "content drawn (TTI)", unit: "ms" },
  { key: "runeReadyMs", label: "rune on_ready", unit: "ms" },
  { key: "firstFrameUpdateMs", label: "frame 0 update", unit: "ms" },
  { key: "firstFrameEncodeMs", label: "frame 0 encode", unit: "ms" },
  { key: "framesToContent", label: "frames to content", unit: "" },
]

function defaultBinaryPath(): string {
  if (process.platform === "darwin" && process.arch === "arm64") {
    return path.join(desktopDirectory, "target", "aarch64-apple-darwin", "release", "sesh")
  }
  const executable = process.platform === "win32" ? "sesh.exe" : "sesh"
  return path.join(desktopDirectory, "target", "release", executable)
}

function isScenarioName(value: string): value is ScenarioName {
  return value === "empty" || value === "populated" || value === "large" || value === "cold-metal"
}

function parsePositiveInteger(value: string | undefined, flag: string): number {
  if (value === undefined || !/^[1-9]\d*$/.test(value)) {
    throw new Error(`${flag} requires a positive integer`)
  }
  return Number(value)
}

function parseNonNegativeNumber(value: string | undefined, flag: string): number {
  if (value === undefined) throw new Error(`${flag} requires a numeric value`)
  const parsed = Number(value)
  if (!Number.isFinite(parsed) || parsed < 0) {
    throw new Error(`${flag} requires a non-negative number`)
  }
  return parsed
}

function parseArguments(argv: string[]): BenchmarkOptions {
  let binary = defaultBinaryPath()
  let baseline: string | undefined
  let scenarios: ScenarioName[] = ["empty", "populated", "large"]
  let rounds = 7
  let warmup = 1
  let jsonOut: string | undefined
  let maxContentMs: number | undefined
  let maxReadyMs: number | undefined
  let maxFramesToContent: number | undefined

  for (let index = 0; index < argv.length; index++) {
    const arg = argv[index]
    if (arg === "--help" || arg === "-h") {
      console.log(`Usage: bun run script/benchmark-launch.ts [options]

Options:
  --binary <path>                 Desktop executable to benchmark (default: release build)
  --baseline <path>               Baseline executable for interleaved A/B comparison
  --scenarios <list>              Comma-separated: empty,populated,large,cold-metal (default: empty,populated,large)
  --rounds <n>                    Measured rounds per scenario (default: 7)
  --warmup <n>                    Warmup rounds discarded before measurement (default: 1)
  --json <path>                   Write full structured benchmark report to JSON
  --max-content-ms <ms>           Fail if median content-drawn latency exceeds budget
  --max-ready-ms <ms>             Fail if median Rune on_ready latency exceeds budget
  --max-frames-to-content <n>     Fail if median frames-to-content exceeds count`)
      process.exit(0)
    } else if (arg === "--binary") {
      const next = argv[++index]
      if (!next) throw new Error("--binary requires a path")
      binary = path.resolve(next)
    } else if (arg === "--baseline") {
      const next = argv[++index]
      if (!next) throw new Error("--baseline requires a path")
      baseline = path.resolve(next)
    } else if (arg === "--scenarios") {
      const next = argv[++index]
      if (!next) throw new Error("--scenarios requires a comma-separated list")
      const parsed: ScenarioName[] = []
      for (const entry of next.split(",").map((item) => item.trim()).filter(Boolean)) {
        if (entry === "all") {
          for (const item of ALL_SCENARIOS) {
            if (!parsed.includes(item)) parsed.push(item)
          }
          continue
        }
        if (!isScenarioName(entry)) {
          throw new Error(`Unknown scenario: ${entry} (expected one of: ${ALL_SCENARIOS.join(", ")})`)
        }
        if (!parsed.includes(entry)) parsed.push(entry)
      }
      if (parsed.length === 0) throw new Error("--scenarios must select at least one scenario")
      scenarios = parsed
    } else if (arg === "--rounds") {
      rounds = parsePositiveInteger(argv[++index], "--rounds")
    } else if (arg === "--warmup") {
      const next = argv[++index]
      if (next === undefined || !/^\d+$/.test(next)) {
        throw new Error("--warmup requires a non-negative integer")
      }
      warmup = Number(next)
    } else if (arg === "--json") {
      const next = argv[++index]
      if (!next) throw new Error("--json requires a file path")
      jsonOut = path.resolve(next)
    } else if (arg === "--max-content-ms") {
      maxContentMs = parseNonNegativeNumber(argv[++index], "--max-content-ms")
    } else if (arg === "--max-ready-ms") {
      maxReadyMs = parseNonNegativeNumber(argv[++index], "--max-ready-ms")
    } else if (arg === "--max-frames-to-content") {
      maxFramesToContent = parsePositiveInteger(argv[++index], "--max-frames-to-content")
    } else {
      throw new Error(`Unknown argument: ${arg}`)
    }
  }

  return {
    binary,
    baseline,
    scenarios,
    rounds,
    warmup,
    jsonOut,
    maxContentMs,
    maxReadyMs,
    maxFramesToContent,
  }
}

function sha256Hex(value: string): string {
  return createHash("sha256").update(value).digest("hex")
}

async function createFixture(
  root: string,
  sessionCount: number,
  accountsPerSession: number,
  credentialCount: number,
): Promise<{ configHome: string; dataHome: string }> {
  const configHome = path.join(root, "config")
  const dataHome = path.join(root, "data")
  if (sessionCount === 0) {
    await mkdir(configHome, { recursive: true })
    await mkdir(dataHome, { recursive: true })
    return { configHome, dataHome }
  }

  const appConfig = path.join(configHome, "awsesh")
  const appData = path.join(dataHome, "awsesh")
  const sessionsDir = path.join(appConfig, "sessions")
  const groupsDir = path.join(appConfig, "profile-groups")
  const accountsDir = path.join(appData, "storage", "accounts", "by-name")
  const tokenDir = path.join(appData, "storage", "token")
  const preferenceDir = path.join(appData, "storage", "preference")
  const credentialsDir = path.join(appData, "storage", "credentials")

  await Promise.all([
    mkdir(sessionsDir, { recursive: true }),
    mkdir(groupsDir, { recursive: true }),
    mkdir(accountsDir, { recursive: true }),
    mkdir(tokenDir, { recursive: true }),
    mkdir(preferenceDir, { recursive: true }),
    mkdir(credentialsDir, { recursive: true }),
  ])

  await Bun.write(
    path.join(appConfig, "desktop.json"),
    JSON.stringify({
      theme: "tokyonight",
      mode: "dark",
      translucency: 10,
      sidebarVisible: true,
      sidebarWidth: 216,
      accessSetListWidth: 286,
      inspectorWidth: null,
      compactAccounts: false,
      shortcuts: {},
    }),
  )

  const sessionNames: string[] = []
  for (let sessionIndex = 0; sessionIndex < sessionCount; sessionIndex++) {
    const name = `Organization-${String(sessionIndex).padStart(2, "0")}`
    sessionNames.push(name)
    const startUrl = `https://org-${sessionIndex}.awsapps.com/start`
    const signInId = `signin-${sessionIndex}`
    await Bun.write(
      path.join(sessionsDir, `${name.toLowerCase()}.json`),
      JSON.stringify({
        name,
        startUrl,
        ssoRegion: "eu-north-1",
        defaultRegion: "eu-north-1",
      }),
    )

    const tokenKey = sha256Hex(startUrl).slice(0, 16)
    await Bun.write(
      path.join(tokenDir, `${tokenKey}.json`),
      JSON.stringify({
        startUrl,
        token: `benchmark-token-${sessionIndex}`,
        expiresAt: "2099-01-01T00:00:00.000Z",
        signInId,
      }),
    )

    const roleScope = sha256Hex(JSON.stringify([startUrl, "eu-north-1", signInId])).slice(0, 16)
    const accounts = Array.from({ length: accountsPerSession }, (_, accountIndex) => ({
      accountId: `${sessionIndex + 1}${String(accountIndex).padStart(11, "0")}`,
      name: `${name} Account ${String(accountIndex).padStart(3, "0")}`,
      roles: ["AdministratorAccess", "PowerUserAccess", "ReadOnlyAccess", "SecurityAudit"],
      rolesLoaded: true,
    }))
    await Bun.write(
      path.join(accountsDir, `${sha256Hex(name)}.json`),
      JSON.stringify({
        accounts,
        lastUpdated: 1700000000000,
        roleScope,
      }),
    )
  }

  await Bun.write(
    path.join(preferenceDir, "last-session.json"),
    JSON.stringify({ session: sessionNames[0] }),
  )

  const credentials = Array.from({ length: credentialCount }, (_, index) => ({
    profileName: `org-admin-${index}`,
    accountId: `1${String(index).padStart(11, "0")}`,
    accountName: `${sessionNames[0]} Account ${String(index).padStart(3, "0")}`,
    roleName: "AdministratorAccess",
    sessionName: sessionNames[0],
    expiration: "2099-01-01T00:00:00.000Z",
    isDefault: index === 0,
    region: "eu-north-1",
  }))
  await Bun.write(path.join(credentialsDir, "active.json"), JSON.stringify(credentials))

  await Bun.write(
    path.join(groupsDir, "group-platform.json"),
    JSON.stringify({
      name: "platform",
      profiles: [
        {
          alias: "platform-admin",
          sessionName: sessionNames[0],
          accountId: "100000000000",
          roleName: "AdministratorAccess",
        },
      ],
    }),
  )

  return { configHome, dataHome }
}

async function clearMacosMetalCaches(): Promise<void> {
  if (process.platform !== "darwin") return
  const lookup = Bun.spawnSync(["getconf", "DARWIN_USER_CACHE_DIR"], { stdout: "pipe", stderr: "pipe" })
  if (lookup.exitCode !== 0) return
  const cacheRoot = lookup.stdout.toString().trim()
  if (!cacheRoot) return
  const identifiers = ["sesh", "se.elva.awsesh.desktop"]
  const targets: string[] = []
  for (const id of identifiers) {
    targets.push(path.join(cacheRoot, "com.apple.metal", id))
    targets.push(path.join(cacheRoot, id, "com.apple.metal"))
    targets.push(path.join(cacheRoot, id, "com.apple.metalfe"))
    targets.push(path.join(cacheRoot, id, "com.apple.gpuarchiver"))
  }
  await Promise.all(targets.map((target) => rm(target, { recursive: true, force: true })))
}

function isObjectRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

function parseReadyReceipt(raw: unknown): ReadyReceipt | null {
  if (!isObjectRecord(raw)) return null
  if (
    typeof raw.pid === "number" &&
    typeof raw.bundle_id === "string" &&
    typeof raw.ready_ms === "number" &&
    typeof raw.rune === "string"
  ) {
    return {
      pid: raw.pid,
      bundle_id: raw.bundle_id,
      ready_ms: raw.ready_ms,
      rune: raw.rune,
    }
  }
  return null
}

function parseLaunchTrace(raw: unknown): LaunchTrace | null {
  if (!isObjectRecord(raw)) return null
  if (typeof raw.pid !== "number" || !Array.isArray(raw.marks) || !isObjectRecord(raw.marksByName)) {
    return null
  }
  const marks: LaunchMark[] = []
  for (const item of raw.marks) {
    if (isObjectRecord(item) && typeof item.name === "string" && typeof item.msFromMain === "number") {
      marks.push({
        name: item.name,
        msFromMain: item.msFromMain,
        msFromOrigin: typeof item.msFromOrigin === "number" ? item.msFromOrigin : null,
      })
    }
  }
  const marksByName: Record<string, { msFromMain: number; msFromOrigin: number | null }> = {}
  for (const [key, value] of Object.entries(raw.marksByName)) {
    if (isObjectRecord(value) && typeof value.msFromMain === "number") {
      marksByName[key] = {
        msFromMain: value.msFromMain,
        msFromOrigin: typeof value.msFromOrigin === "number" ? value.msFromOrigin : null,
      }
    }
  }
  const metrics: Record<string, number> = {}
  if (isObjectRecord(raw.metrics)) {
    for (const [key, value] of Object.entries(raw.metrics)) {
      if (typeof value === "number") metrics[key] = value
    }
  }
  const notes: Record<string, string> = {}
  if (isObjectRecord(raw.notes)) {
    for (const [key, value] of Object.entries(raw.notes)) {
      if (typeof value === "string") notes[key] = value
    }
  }
  const frames: LaunchFrame[] = []
  if (Array.isArray(raw.frames)) {
    for (const item of raw.frames) {
      if (isObjectRecord(item) && typeof item.seq === "number" && typeof item.outcome === "string" && typeof item.msFromMain === "number") {
        frames.push({
          seq: item.seq,
          outcome: item.outcome,
          msFromMain: item.msFromMain,
          msFromOrigin: typeof item.msFromOrigin === "number" ? item.msFromOrigin : null,
          updateMs: typeof item.updateMs === "number" ? item.updateMs : null,
          encodeMs: typeof item.encodeMs === "number" ? item.encodeMs : null,
          refreshHz: typeof item.refreshHz === "number" ? item.refreshHz : null,
        })
      }
    }
  }
  return {
    pid: raw.pid,
    execToMainMs: typeof raw.execToMainMs === "number" ? raw.execToMainMs : null,
    marks,
    marksByName,
    metrics,
    notes,
    frames,
    sessionsCount: typeof raw.sessionsCount === "number" ? raw.sessionsCount : 0,
    accountsCount: typeof raw.accountsCount === "number" ? raw.accountsCount : 0,
    theme: typeof raw.theme === "string" ? raw.theme : "",
  }
}

function markOriginMs(trace: LaunchTrace | null, name: string): number | null {
  if (!trace) return null
  const entry = trace.marksByName[name]
  if (!entry) return null
  return entry.msFromOrigin
}

async function readReadyReceipt(readyDir: string): Promise<ReadyReceipt | null> {
  const entries = await readdir(readyDir)
  for (const name of entries) {
    if (name.startsWith(".")) continue
    try {
      const content = await Bun.file(path.join(readyDir, name)).text()
      const parsed: unknown = JSON.parse(content)
      const receipt = parseReadyReceipt(parsed)
      if (receipt) return receipt
    } catch {
      // File may still be flushing.
    }
  }
  return null
}

async function runSingleLaunch(
  binary: string,
  configHome: string,
  dataHome: string,
  scratchDir: string,
  clearColdCache: boolean,
): Promise<SampleRow> {
  if (clearColdCache) {
    await clearMacosMetalCaches()
  }
  const runId = `${Date.now()}-${Math.random().toString(16).slice(2, 10)}`
  const readyDir = path.join(scratchDir, `ready-${runId}`)
  const tracePath = path.join(scratchDir, `trace-${runId}.json`)
  await mkdir(readyDir, { recursive: true })

  const originNs = BigInt(Date.now()) * 1_000_000n
  const startNs = Bun.nanoseconds()
  const proc = Bun.spawn([binary], {
    env: {
      ...Bun.env,
      XDG_CONFIG_HOME: configHome,
      XDG_DATA_HOME: dataHome,
      RUNE_READY_DIR: readyDir,
      AWSESH_LAUNCH_TRACE: tracePath,
      AWSESH_LAUNCH_TRACE_EXIT: "1",
      AWSESH_LAUNCH_ORIGIN_NS: originNs.toString(),
    },
    stdout: "pipe",
    stderr: "pipe",
  })

  let receipt: ReadyReceipt | null = null
  let exited = false
  const exitPromise = proc.exited.then(() => {
    exited = true
  })

  const deadlineNs = startNs + 15_000_000_000
  let readyDetectedAtNs: number | null = null
  while (Bun.nanoseconds() < deadlineNs) {
    if (receipt === null) {
      receipt = await readReadyReceipt(readyDir)
      if (receipt !== null) {
        readyDetectedAtNs = Bun.nanoseconds()
      }
    }
    if (exited) break
    if (readyDetectedAtNs !== null && Bun.nanoseconds() - readyDetectedAtNs > 250_000_000) {
      if (!(await Bun.file(tracePath).exists())) {
        proc.kill("SIGTERM")
        break
      }
    }
    await Bun.sleep(2)
  }

  if (!exited) {
    proc.kill("SIGTERM")
    const settled = await Promise.race([
      exitPromise.then(() => true),
      Bun.sleep(2000).then(() => false),
    ])
    if (!settled) {
      proc.kill("SIGKILL")
      await exitPromise
    }
  }

  const endNs = readyDetectedAtNs ?? Bun.nanoseconds()
  const wallMs = round2((endNs - startNs) / 1_000_000)

  let trace: LaunchTrace | null = null
  if (await Bun.file(tracePath).exists()) {
    try {
      const parsed: unknown = await Bun.file(tracePath).json()
      trace = parseLaunchTrace(parsed)
    } catch {
      trace = null
    }
  }

  const mainMs = markOriginMs(trace, "sesh.main")
  const preloadDoneMs = markOriginMs(trace, "sesh.preload.done")
  const preloadMs = mainMs !== null && preloadDoneMs !== null ? round2(preloadDoneMs - mainMs) : null
  const contentDrawnMs = markOriginMs(trace, "sesh.content.drawn")
  const firstFrameGpuDoneMs = markOriginMs(trace, "frame.first.gpu_done")

  let framesToContent: number | null = null
  if (trace && contentDrawnMs !== null) {
    const drawnFrames = trace.frames.filter((frame) => frame.outcome === "drawn")
    if (firstFrameGpuDoneMs !== null && Math.abs(contentDrawnMs - firstFrameGpuDoneMs) <= 1.0) {
      framesToContent = 1
    } else if (drawnFrames.length > 0) {
      const count = drawnFrames.filter(
        (frame) => frame.msFromOrigin !== null && frame.msFromOrigin <= contentDrawnMs + 1.0,
      ).length
      framesToContent = Math.max(1, count)
    }
  }

  const frame0 = trace?.frames.find((frame) => frame.seq === 0 && frame.outcome === "drawn")

  await rm(readyDir, { recursive: true, force: true })
  await rm(tracePath, { force: true })

  return {
    wallMs,
    runeReadyMs: receipt ? receipt.ready_ms : null,
    execToMainMs: mainMs,
    preloadMs,
    loopBuiltMs: markOriginMs(trace, "loop.built"),
    loopResumedMs: markOriginMs(trace, "loop.resumed"),
    windowNativeMs: markOriginMs(trace, "window.native"),
    firstFramePresentedMs: markOriginMs(trace, "frame.first.presented"),
    firstFrameGpuDoneMs,
    appearanceReadyMs: markOriginMs(trace, "sesh.appearance.ready"),
    startupReadyMs: markOriginMs(trace, "sesh.startup.ready"),
    contentDrawnMs,
    onReadyMs: markOriginMs(trace, "sesh.on_ready"),
    firstFrameUpdateMs: frame0 ? frame0.updateMs : null,
    firstFrameEncodeMs: frame0 ? frame0.encodeMs : null,
    framesToContent,
    textShaped: trace && typeof trace.metrics["text.shaped"] === "number" ? trace.metrics["text.shaped"] : null,
    textGlyphs: trace && typeof trace.metrics["text.glyphs"] === "number" ? trace.metrics["text.glyphs"] : null,
    accountsCount: trace ? trace.accountsCount : null,
    sessionsCount: trace ? trace.sessionsCount : null,
    theme: trace ? trace.theme : null,
    notes: trace ? trace.notes : null,
  }
}

function round2(value: number): number {
  return Math.round(value * 100) / 100
}

function computeMedian(values: number[]): number {
  const sorted = [...values].sort((a, b) => a - b)
  const mid = Math.floor(sorted.length / 2)
  if (sorted.length % 2 === 1) return sorted[mid]
  return (sorted[mid - 1] + sorted[mid]) / 2
}

function summarize(values: number[]): MetricSummary {
  const median = computeMedian(values)
  const deviations = values.map((value) => Math.abs(value - median))
  return {
    median: round2(median),
    mad: round2(computeMedian(deviations)),
    min: round2(Math.min(...values)),
    max: round2(Math.max(...values)),
  }
}

function aggregateRuns(binary: string, binarySizeBytes: number, runs: SampleRow[]): TargetScenarioResult {
  const metrics: Record<string, MetricSummary> = {}
  const numericKeys: (keyof SampleRow)[] = [
    "wallMs",
    "runeReadyMs",
    "execToMainMs",
    "preloadMs",
    "loopBuiltMs",
    "loopResumedMs",
    "windowNativeMs",
    "firstFramePresentedMs",
    "firstFrameGpuDoneMs",
    "appearanceReadyMs",
    "startupReadyMs",
    "contentDrawnMs",
    "onReadyMs",
    "firstFrameUpdateMs",
    "firstFrameEncodeMs",
    "framesToContent",
    "textShaped",
    "textGlyphs",
  ]
  for (const key of numericKeys) {
    const values: number[] = []
    for (const row of runs) {
      const candidate = row[key]
      if (typeof candidate === "number" && Number.isFinite(candidate)) {
        values.push(candidate)
      }
    }
    if (values.length > 0) {
      metrics[String(key)] = summarize(values)
    }
  }
  const sampleNotes = runs.find((row) => row.notes !== null)?.notes ?? null
  return {
    binary,
    binarySizeBytes,
    rounds: runs.length,
    metrics,
    sampleNotes,
    runs,
  }
}

function formatMegabytes(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`
}

function padRight(text: string, width: number): string {
  return text.length >= width ? text : text + " ".repeat(width - text.length)
}

function padLeft(text: string, width: number): string {
  return text.length >= width ? text : " ".repeat(width - text.length) + text
}

function printScenarioReport(comparison: ScenarioComparison): void {
  const { scenario, candidate, baseline } = comparison
  console.log(`\n=== Scenario: ${scenario} (${candidate.rounds} measured rounds) ===`)
  if (baseline) {
    const sizeDelta = candidate.binarySizeBytes - baseline.binarySizeBytes
    const sizePct = ((sizeDelta / baseline.binarySizeBytes) * 100).toFixed(1)
    console.log(
      `Binary size: ${formatMegabytes(baseline.binarySizeBytes)} -> ${formatMegabytes(candidate.binarySizeBytes)} (${sizeDelta >= 0 ? "+" : ""}${sizePct}%)`,
    )
    console.log(
      `${padRight("Metric", 24)} ${padLeft("Baseline", 12)} ${padLeft("Candidate", 12)} ${padLeft("Delta", 12)} ${padLeft("MAD (cand)", 12)}`,
    )
    console.log("-".repeat(76))
    for (const spec of KEY_METRICS) {
      const baseMetric = baseline.metrics[String(spec.key)]
      const candMetric = candidate.metrics[String(spec.key)]
      if (!baseMetric && !candMetric) continue
      const suffix = spec.unit ? ` ${spec.unit}` : ""
      const baseText = baseMetric ? `${baseMetric.median.toFixed(2)}${suffix}` : "-"
      const candText = candMetric ? `${candMetric.median.toFixed(2)}${suffix}` : "-"
      let deltaText = "-"
      if (baseMetric && candMetric) {
        const diff = candMetric.median - baseMetric.median
        const sign = diff > 0 ? "+" : ""
        deltaText = `${sign}${diff.toFixed(2)}${suffix}`
      }
      const madText = candMetric ? `±${candMetric.mad.toFixed(2)}${suffix}` : "-"
      console.log(
        `${padRight(spec.label, 24)} ${padLeft(baseText, 12)} ${padLeft(candText, 12)} ${padLeft(deltaText, 12)} ${padLeft(madText, 12)}`,
      )
    }
  } else {
    console.log(`Binary size: ${formatMegabytes(candidate.binarySizeBytes)}`)
    console.log(`${padRight("Metric", 24)} ${padLeft("Median", 12)} ${padLeft("MAD", 12)} ${padLeft("Min", 12)} ${padLeft("Max", 12)}`)
    console.log("-".repeat(76))
    for (const spec of KEY_METRICS) {
      const metric = candidate.metrics[String(spec.key)]
      if (!metric) continue
      const suffix = spec.unit ? ` ${spec.unit}` : ""
      console.log(
        `${padRight(spec.label, 24)} ${padLeft(`${metric.median.toFixed(2)}${suffix}`, 12)} ${padLeft(`±${metric.mad.toFixed(2)}${suffix}`, 12)} ${padLeft(`${metric.min.toFixed(2)}${suffix}`, 12)} ${padLeft(`${metric.max.toFixed(2)}${suffix}`, 12)}`,
      )
    }
  }
}

async function main(): Promise<void> {
  const options = parseArguments(process.argv.slice(2))
  const candidateStat = await stat(options.binary).catch(() => null)
  if (!candidateStat || !candidateStat.isFile()) {
    throw new Error(`Desktop binary not found at ${options.binary}. Run "bun run build:desktop" or cargo build --release first.`)
  }
  let baselineSize = 0
  if (options.baseline) {
    const baseStat = await stat(options.baseline).catch(() => null)
    if (!baseStat || !baseStat.isFile()) {
      throw new Error(`Baseline binary not found at ${options.baseline}`)
    }
    baselineSize = baseStat.size
  }

  const tempRoot = await mkdtemp(path.join(os.tmpdir(), "awsesh-desktop-bench-"))
  const comparisons: ScenarioComparison[] = []
  try {
    for (const scenario of options.scenarios) {
      const fixtureDir = path.join(tempRoot, `fixture-${scenario}`)
      const scratchDir = path.join(tempRoot, `scratch-${scenario}`)
      await mkdir(scratchDir, { recursive: true })

      const fixture =
        scenario === "empty"
          ? await createFixture(fixtureDir, 0, 0, 0)
          : scenario === "large"
            ? await createFixture(fixtureDir, 8, 250, 10)
            : await createFixture(fixtureDir, 5, 100, 3)

      const clearColdCache = scenario === "cold-metal"
      const candidateRuns: SampleRow[] = []
      const baselineRuns: SampleRow[] = []

      const totalIterations = options.warmup + options.rounds
      for (let round = 0; round < totalIterations; round++) {
        const measured = round >= options.warmup
        if (options.baseline) {
          const candidateFirst = round % 2 === 0
          if (candidateFirst) {
            const cand = await runSingleLaunch(options.binary, fixture.configHome, fixture.dataHome, scratchDir, clearColdCache)
            const base = await runSingleLaunch(options.baseline, fixture.configHome, fixture.dataHome, scratchDir, clearColdCache)
            if (measured) {
              candidateRuns.push(cand)
              baselineRuns.push(base)
            }
          } else {
            const base = await runSingleLaunch(options.baseline, fixture.configHome, fixture.dataHome, scratchDir, clearColdCache)
            const cand = await runSingleLaunch(options.binary, fixture.configHome, fixture.dataHome, scratchDir, clearColdCache)
            if (measured) {
              baselineRuns.push(base)
              candidateRuns.push(cand)
            }
          }
        } else {
          const cand = await runSingleLaunch(options.binary, fixture.configHome, fixture.dataHome, scratchDir, clearColdCache)
          if (measured) candidateRuns.push(cand)
        }
      }

      const comparison: ScenarioComparison = {
        scenario,
        candidate: aggregateRuns(options.binary, candidateStat.size, candidateRuns),
        baseline: options.baseline ? aggregateRuns(options.baseline, baselineSize, baselineRuns) : undefined,
      }
      comparisons.push(comparison)
      printScenarioReport(comparison)
    }

    if (options.jsonOut) {
      await mkdir(path.dirname(options.jsonOut), { recursive: true })
      await Bun.write(
        options.jsonOut,
        JSON.stringify(
          {
            timestamp: new Date().toISOString(),
            platform: process.platform,
            arch: process.arch,
            rounds: options.rounds,
            warmup: options.warmup,
            comparisons,
          },
          null,
          2,
        ) + "\n",
      )
      console.log(`\nWrote benchmark report to ${options.jsonOut}`)
    }

    const failures: string[] = []
    for (const comparison of comparisons) {
      const content = comparison.candidate.metrics.contentDrawnMs?.median
      const ready = comparison.candidate.metrics.runeReadyMs?.median
      const frames = comparison.candidate.metrics.framesToContent?.median
      if (options.maxContentMs !== undefined && content !== undefined && content > options.maxContentMs) {
        failures.push(`${comparison.scenario}: contentDrawnMs ${content} ms > budget ${options.maxContentMs} ms`)
      }
      if (options.maxReadyMs !== undefined && ready !== undefined && ready > options.maxReadyMs) {
        failures.push(`${comparison.scenario}: runeReadyMs ${ready} ms > budget ${options.maxReadyMs} ms`)
      }
      if (options.maxFramesToContent !== undefined && frames !== undefined && frames > options.maxFramesToContent) {
        failures.push(`${comparison.scenario}: framesToContent ${frames} > budget ${options.maxFramesToContent}`)
      }
    }
    if (failures.length > 0) {
      console.error("\nPerformance budget failed:")
      for (const failure of failures) console.error(`  - ${failure}`)
      process.exit(1)
    }
  } finally {
    await rm(tempRoot, { recursive: true, force: true })
  }
}

await main()
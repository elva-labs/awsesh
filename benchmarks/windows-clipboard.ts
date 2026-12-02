import { pathToFileURL } from "node:url"
import { resolve } from "node:path"
const { copyToClipboard } = await import(pathToFileURL(resolve("packages/awsesh/src/util/clipboard.ts")).href)
const value = 'Profile "Région" €\r\n'.repeat(2200)
const reported = await copyToClipboard(value)
const reader = Bun.spawn(["powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
  "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); [Console]::Write((Get-Clipboard -Raw))"],
  { stdout: "pipe" })
const contents = await new Response(reader.stdout).text()
if (await reader.exited !== 0) throw new Error("Cannot read Windows clipboard")
console.log(`RESULT clipboard reported=${reported} exact=${value === contents} UTF-16 units=${value.length}`)

export const prebuildTargets = {
  "aarch64-apple-darwin": "darwin-arm64",
  "x86_64-apple-darwin": "darwin-x64",
  "aarch64-unknown-linux-gnu": "linux-arm64-gnu",
  "x86_64-unknown-linux-gnu": "linux-x64-gnu",
  "aarch64-unknown-linux-musl": "linux-arm64-musl",
  "x86_64-unknown-linux-musl": "linux-x64-musl",
  "x86_64-pc-windows-msvc": "win32-x64",
}

export function prebuildName(target: string) {
  return `sesh-node-${target}.node`
}

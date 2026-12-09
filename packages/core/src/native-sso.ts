import { loadNativeFunction } from "./native-addon.js"

export function ssoEndpoints(): { oidc?: string; portal?: string } {
  if (process.env.AWS_IGNORE_CONFIGURED_ENDPOINT_URLS?.toLowerCase() === "true") return {}
  return {
    oidc: process.env.AWS_ENDPOINT_URL_SSO_OIDC || process.env.AWS_ENDPOINT_URL || undefined,
    portal: process.env.AWS_ENDPOINT_URL_SSO || process.env.AWS_ENDPOINT_URL || undefined,
  }
}

export async function callNativeSso(
  region: string, operation: string, args: unknown[], signal?: AbortSignal,
): Promise<unknown> {
  const abortError = () => Object.assign(new Error("Request aborted"), { name: "AbortError" })
  if (signal?.aborted) throw abortError()
  const createRequest = loadNativeFunction("createNativeSsoRequest", "SSO")
  const request = createRequest()
  if (!request || typeof request !== "object" || !("run" in request) || typeof request.run !== "function"
    || !("cancel" in request) || typeof request.cancel !== "function") {
    throw new Error("Invalid native SSO request")
  }
  const cancel = request.cancel.bind(request)
  signal?.addEventListener("abort", cancel, { once: true })
  try {
    const endpoints = ssoEndpoints()
    const endpoint = operation === "startSSOLogin" || operation === "pollForToken" ? endpoints.oidc : endpoints.portal
    const json: unknown = await request.run(region, operation, JSON.stringify(args), endpoint)
    if (signal?.aborted) throw abortError()
    return decode(json, operation, args)
  } finally {
    signal?.removeEventListener("abort", cancel)
  }
}

export function nativeSsoUrl(operation: string, args: unknown[]): string {
  const call = loadNativeFunction("nativeSsoUrl", "SSO")
  return ssoString(decode(call(operation, JSON.stringify(args)), operation, args))
}

function decode(json: unknown, operation: string, args: unknown[]): unknown {
  const envelope = ssoRecord(JSON.parse(ssoString(json)))
  if ("error" in envelope) {
    const details = ssoRecord(envelope.error)
    const name = ssoString(details.name)
    const message = ssoString(details.message)
    if (operation === "getRoleCredentials" && name === "Error" && message === "No credentials returned") {
      throw new Error(`No credentials returned for ${args[1]}/${args[2]}`)
    }
    if (name === "TypeError") throw new TypeError(message)
    const error = new Error(message)
    if (typeof details.status === "number") {
      throw Object.assign(error, {
        name: name === "Error" ? "Unknown" : name,
        $metadata: { httpStatusCode: details.status },
        $fault: details.status >= 500 ? "server" : "client",
      })
    }
    error.name = name
    throw error
  }
  if (!("result" in envelope)) throw new Error("Invalid native SSO response")
  return envelope.result
}

export function ssoRecord(value: unknown): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error("Invalid native SSO response")
  }
  return Object.fromEntries(Object.entries(value))
}

export function ssoString(value: unknown): string {
  if (typeof value !== "string") throw new Error("Invalid native SSO response")
  return value
}

export function ssoDate(value: unknown): Date {
  const date = new Date(ssoString(value))
  if (Number.isNaN(date.getTime())) throw new Error("Invalid native SSO response")
  return date
}
